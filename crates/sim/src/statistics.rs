//! `StatsCounter`: what a player has done, which commands, predicates and the objectives that
//! count a statistic look at, and the objectives the game itself keeps up (`ObjectiveCriteria`).

use crate::Sim;
use crate::living::DamageSource;
use crate::world::Stack;
use rdk_core::data::StateId;

/// `Stats.CUSTOM`.
pub(crate) const CUSTOM: &[&str] = &[
    "leave_game", "play_time", "total_world_time", "time_since_death", "time_since_rest", "sneak_time", "walk_one_cm",
    "crouch_one_cm", "sprint_one_cm", "walk_on_water_one_cm", "fall_one_cm", "climb_one_cm", "fly_one_cm",
    "walk_under_water_one_cm", "minecart_one_cm", "boat_one_cm", "pig_one_cm", "happy_ghast_one_cm", "horse_one_cm",
    "aviate_one_cm", "swim_one_cm", "strider_one_cm", "nautilus_one_cm", "jump", "drop", "damage_dealt",
    "damage_dealt_absorbed", "damage_dealt_resisted", "damage_taken", "damage_blocked_by_shield", "damage_absorbed",
    "damage_resisted", "deaths", "mob_kills", "animals_bred", "player_kills", "fish_caught", "talked_to_villager",
    "traded_with_villager", "eat_cake_slice", "fill_cauldron", "use_cauldron", "clean_armor", "clean_banner",
    "clean_shulker_box", "interact_with_brewingstand", "interact_with_beacon", "inspect_dropper", "inspect_hopper",
    "inspect_dispenser", "play_noteblock", "tune_noteblock", "pot_flower", "trigger_trapped_chest",
    "open_enderchest", "enchant_item", "play_record", "interact_with_furnace", "interact_with_crafting_table",
    "open_chest", "sleep_in_bed", "sleep_in_straw_bed", "open_shulker_box", "open_barrel",
    "interact_with_blast_furnace", "interact_with_smoker", "interact_with_lectern", "interact_with_campfire",
    "interact_with_cartography_table", "interact_with_loom", "interact_with_stonecutter", "bell_ring", "raid_trigger",
    "raid_win", "interact_with_anvil", "interact_with_grindstone", "target_hit", "interact_with_smithing_table",
];

/// The custom statistics nothing here awards.
const NOT_AWARDED: &[&str] =
    &["leave_game", "talked_to_villager", "traded_with_villager", "enchant_item", "raid_trigger", "raid_win"];

/// What a player's use of a block without an item counts, by the block's class. A subclass
/// comes before the class it extends.
const USED_BLOCKS: &[(&str, &str)] = &[
    ("BeaconBlock", "interact_with_beacon"),
    ("DropperBlock", "inspect_dropper"),
    ("DispenserBlock", "inspect_dispenser"),
    ("SmithingTableBlock", "interact_with_smithing_table"),
    ("CraftingTableBlock", "interact_with_crafting_table"),
    ("BarrelBlock", "open_barrel"),
    ("BlastFurnaceBlock", "interact_with_blast_furnace"),
    ("SmokerBlock", "interact_with_smoker"),
    ("FurnaceBlock", "interact_with_furnace"),
    ("HopperBlock", "inspect_hopper"),
    ("GrindstoneBlock", "interact_with_grindstone"),
    ("LoomBlock", "interact_with_loom"),
    ("StonecutterBlock", "interact_with_stonecutter"),
    ("CartographyTableBlock", "interact_with_cartography_table"),
    ("AnvilBlock", "interact_with_anvil"),
    ("BrewingStandBlock", "interact_with_brewingstand"),
    ("NoteBlock", "tune_noteblock"),
    ("CakeBlock", "eat_cake_slice"),
    ("CandleCakeBlock", "eat_cake_slice"),
];

/// The blocks whose `useItemOn` counts the item as used.
const USING_BLOCKS: &[&str] = &[
    "BeehiveBlock", "PumpkinBlock", "ChiseledBookShelfBlock", "DecoratedPotBlock", "CakeBlock",
];

/// `Player`'s scores last told to the objectives that show them: `lastRecordedHealthAndAbsorption`
/// and the rest, none of which a new player has told.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Recorded {
    health: Option<f32>,
    food: Option<i32>,
    air: Option<i32>,
    armour: Option<i32>,
    xp: Option<i32>,
    level: Option<i32>,
}

/// `Stat.buildName`: the name an objective counts the statistic by.
fn stat_name(kind: &str, what: &str) -> String {
    let what = crate::living::full_id(what).replace(':', ".");
    format!("minecraft.{kind}:{what}")
}

/// Whether the simulator counts the statistic of this name.
pub(crate) fn follows(name: &str) -> bool {
    match name.split_once(':') {
        Some(("minecraft.custom", what)) => !NOT_AWARDED.iter().any(|n| what.strip_prefix("minecraft.") == Some(*n)),
        Some((kind, _)) => kind != "minecraft.crafted",
        None => true,
    }
}

/// `Math.round(damage * 10.0F)`.
fn tenths(damage: f32) -> i32 {
    ((damage * 10.0) as f64 + 0.5).floor() as i32
}

impl Sim {
    /// The value of a player's statistic, such as `minecraft.custom:minecraft.jump`.
    pub fn player_stat(&self, uid: u64, name: &str) -> i32 {
        self.index_of(uid).and_then(|i| self.player_state(i)).and_then(|p| p.stats.get(name).copied()).unwrap_or(0)
    }

    /// `ServerPlayer.awardStat`; nothing for an entity that is no player.
    pub(crate) fn award_stat(&mut self, i: usize, kind: &str, what: &str, count: i32) {
        if self.entities[i].stand_in {
            self.with_original(i, |s, j| s.award_stat(j, kind, what, count));
            return;
        }
        // Every living entity comes here, so the name is only made for a player.
        let Some(p) = self.living_player_mut(i) else { return };
        let name = stat_name(kind, what);
        // `StatsCounter.increment` stops at the greatest number; `ScoreAccess.add` does not.
        let more = |v: i32| (v as i64 + count as i64).min(i32::MAX as i64) as i32;
        match p.stats.get_mut(&name) {
            Some(v) => *v = more(*v),
            None => _ = p.stats.insert(name.clone(), more(0)),
        }
        self.score_all(&name, i, |v| v.wrapping_add(count));
    }

    /// `forAllObjectives` for the entity `i`.
    fn score_all(&mut self, criteria: &str, i: usize, change: impl Fn(i32) -> i32) {
        if self.scoreboard.has_criteria(criteria) {
            let who = self.scoreboard_name(i);
            self.scoreboard.for_all_objectives(criteria, &who, change);
        }
    }

    pub(crate) fn award_custom(&mut self, i: usize, what: &str, count: i32) {
        self.award_stat(i, "custom", what, count);
    }

    /// `ServerPlayer.resetStat`.
    pub(crate) fn reset_stat(&mut self, i: usize, what: &str) {
        let name = stat_name("custom", what);
        let Some(p) = self.living_player_mut(i) else { return };
        p.stats.insert(name.clone(), 0);
        if what == "time_since_rest" {
            p.time_since_rest = 0;
        }
        self.score_all(&name, i, |_| 0);
    }

    fn living_player_mut(&mut self, i: usize) -> Option<&mut crate::mob::PlayerState> {
        match &mut self.entities[i].kind {
            crate::EntityKind::Living(l) => l.player.as_mut(),
            _ => None,
        }
    }

    /// `ITEM_USED` of a stack of player `i`.
    pub(crate) fn award_used(&mut self, i: usize, item: &str) {
        self.award_stat(i, "used", item, 1);
    }

    /// `ITEM_USED` of what is left of the stack in `hand`: air once it is used up.
    pub(crate) fn award_used_left(&mut self, i: usize, hand: crate::Slot) {
        let left = self.living(i).item(hand).filter(|s| s.count > 0).map(|s| s.item.clone());
        self.award_used(i, left.as_deref().unwrap_or("minecraft:air"));
    }

    /// Damage a statistic takes, in tenths: nothing for none or for all there is.
    pub(crate) fn award_damage(&mut self, i: usize, what: &str, damage: f32) {
        if damage > 0.0 && damage < f32::MAX {
            self.award_custom(i, what, tenths(damage));
        }
    }

    /// The player that causes `src`, for the statistics of the damage it deals.
    pub(crate) fn dealing_player(&self, src: &DamageSource) -> Option<usize> {
        src.causing.and_then(|u| self.met(u)).filter(|&k| self.is_player(k))
    }

    /// `ServerPlayer.doTick`: the time statistics after `Player.tick`.
    pub(crate) fn award_time_stats(&mut self, i: usize) {
        self.award_custom(i, "play_time", 1);
        self.award_custom(i, "total_world_time", 1);
        if self.is_alive(i) {
            self.award_custom(i, "time_since_death", 1);
        }
        if self.player_state(i).is_some_and(|p| p.crouching) {
            self.award_custom(i, "sneak_time", 1);
        }
        if !self.is_sleeping(i) {
            self.award_custom(i, "time_since_rest", 1);
            if let Some(p) = self.living_player_mut(i) {
                p.time_since_rest = p.time_since_rest.saturating_add(1);
            }
        }
    }

    /// `ServerPlayer.doTick`: `updateScoreForCriteria` of whatever has changed since it was last
    /// told, so that an objective made later has no score until then.
    pub(crate) fn update_player_criteria(&mut self, i: usize) {
        let l = self.living(i);
        let Some(p) = l.player.as_ref() else { return };
        let now = Recorded {
            health: Some(l.health + l.absorption),
            food: Some(p.food.food_level),
            air: Some(l.air),
            armour: Some(l.attributes.value("minecraft:armor").floor() as i32),
            xp: Some(p.experience.total),
            level: Some(p.experience.level),
        };
        let old = std::mem::replace(&mut self.living_player_mut(i).expect("a player").recorded, now);
        if now == old {
            return;
        }
        let health = now.health.map(|h| h.ceil() as i32);
        for (name, changed, value) in [
            ("health", now.health != old.health, health),
            ("food", now.food != old.food, now.food),
            ("air", now.air != old.air, now.air),
            ("armor", now.armour != old.armour, now.armour),
            ("xp", now.xp != old.xp, now.xp),
            ("level", now.level != old.level, now.level),
        ] {
            if let Some(value) = value.filter(|_| changed) {
                self.score_all(name, i, |_| value);
            }
        }
    }

    /// `ServerPlayer.die`: what it counts, and what its killer does.
    pub(crate) fn award_player_death(&mut self, i: usize, killer: Option<usize>) {
        self.score_all("deathCount", i, |v| v.wrapping_add(1));
        if let Some(k) = killer {
            let id = self.entity_type_id(k).to_string();
            self.award_stat(i, "killed_by", &id, 1);
            self.award_kill_score(k, i);
        }
        self.award_custom(i, "deaths", 1);
        self.reset_stat(i, "time_since_death");
        self.reset_stat(i, "time_since_rest");
    }

    /// `awardKillScore`, which only players count, and not of themselves.
    pub(crate) fn award_kill_score(&mut self, killer: usize, victim: usize) {
        if killer == victim || !self.is_player(killer) {
            return;
        }
        let more = |v: i32| v.wrapping_add(1);
        self.score_all("totalKillCount", killer, more);
        if self.is_player(victim) {
            self.award_custom(killer, "player_kills", 1);
            self.score_all("playerKillCount", killer, more);
        } else {
            self.award_custom(killer, "mob_kills", 1);
        }
        // `handleTeamKill` of each by the colour of the other's team.
        let colour = |sim: &Sim, i: usize| sim.team_of(i).and_then(|t| t.colour.clone());
        if let Some(c) = colour(self, victim) {
            self.score_all(&format!("teamkill.{c}"), killer, more);
        }
        if let Some(c) = colour(self, killer) {
            self.score_all(&format!("killedByTeam.{c}"), victim, more);
        }
    }

    /// `checkRidingStatistics`: how far its vehicle took player `i` from `from`.
    pub(crate) fn award_riding(&mut self, i: usize, from: [f64; 3]) {
        let Some(v) = self.entities[i].vehicle.and_then(|u| self.index_of(u)) else { return };
        let to = self.entities[i].pos;
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        if d == [0.0; 3] {
            return;
        }
        let what = [
            ("AbstractMinecart", "minecart_one_cm"),
            ("AbstractBoat", "boat_one_cm"),
            ("Pig", "pig_one_cm"),
            ("AbstractHorse", "horse_one_cm"),
            ("Strider", "strider_one_cm"),
            ("HappyGhast", "happy_ghast_one_cm"),
            ("AbstractNautilus", "nautilus_one_cm"),
        ];
        if let Some((_, what)) = what.into_iter().find(|(class, _)| self.entity_is_class(v, class)) {
            self.award_custom(i, what, centimetres(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]));
        }
    }

    /// What a block counts of a player's use without an item: a chest, an ender chest, a
    /// shulker box or a lectern only when it `opens`.
    pub(crate) fn award_block_use(&mut self, i: usize, s: StateId, opens: bool) {
        let info = self.p.info(s);
        let what = if info.is_a("TrappedChestBlock") {
            Some("trigger_trapped_chest").filter(|_| opens)
        } else if info.is_a("ChestBlock") {
            Some("open_chest").filter(|_| opens)
        } else if info.is_a("EnderChestBlock") {
            Some("open_enderchest").filter(|_| opens)
        } else if info.is_a("ShulkerBoxBlock") {
            Some("open_shulker_box").filter(|_| opens)
        } else if info.is_a("LecternBlock") {
            Some("interact_with_lectern").filter(|_| opens)
        } else {
            USED_BLOCKS.iter().find(|(class, _)| info.is_a(class)).map(|u| u.1)
        };
        if let Some(what) = what {
            self.award_custom(i, what, 1);
        }
    }

    /// What a block counts of a player's use with the stack `held`, which it took.
    pub(crate) fn award_block_item_use(&mut self, i: usize, s: StateId, held: &Stack) {
        let info = self.p.info(s);
        let item = held.item.as_str();
        if info.is_a("AbstractCauldronBlock") {
            let full = item.ends_with("_bucket");
            let what = match item {
                "minecraft:bucket" | "minecraft:glass_bottle" | "minecraft:potion" => "use_cauldron",
                _ if full => "fill_cauldron",
                _ if item.ends_with("shulker_box") => return self.award_custom(i, "clean_shulker_box", 1),
                _ if item.ends_with("_banner") => return self.award_custom(i, "clean_banner", 1),
                _ => return self.award_custom(i, "clean_armor", 1),
            };
            self.award_custom(i, what, 1);
            // Water poured onto water counts what the hand has left, which the last bottle leaves
            // as air; the other interactions remember the item.
            let last = held.count == 1 && !self.is_creative(i);
            let pours = item == "minecraft:potion" && self.p.info(s).id == "minecraft:water_cauldron";
            self.award_used(i, if last && pours { "minecraft:air" } else { item });
        } else if info.is_a("ComposterBlock") {
            // A full composter that has yet to turn takes the click but not the item.
            if self.p.data.get(s, "level") != Some("7") {
                self.award_used(i, item);
            }
        } else if info.is_a("FlowerPotBlock") {
            self.award_custom(i, "pot_flower", 1);
        } else if info.is_a("CampfireBlock") && self.p.data.cook("campfire_cooking", item).is_some() {
            self.award_custom(i, "interact_with_campfire", 1);
        } else if info.is_a("JukeboxBlock") {
            self.award_custom(i, "play_record", 1);
        } else if info.is_a("SignBlock") {
            // `SignApplicator`: anything else ran the sign's commands.
            let applies = item.ends_with("_dye") || item.ends_with("ink_sac") || item == "minecraft:honeycomb";
            if applies {
                self.award_used(i, item);
            }
        } else if USING_BLOCKS.iter().any(|class| info.is_a(class)) {
            self.award_used(i, item);
        }
    }
}

/// `Math.round((float)Math.sqrt(square) * 100.0F)`.
pub(crate) fn centimetres(square: f64) -> i32 {
    ((square.sqrt() as f32 * 100.0) as f64 + 0.5).floor() as i32
}

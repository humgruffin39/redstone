use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::{UPDATE_LIMIT, flag};
use crate::vibration::GameEvent;
use crate::world::{BlockEntity, Data, Stack};
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;

/// Each tool's item tag and the block tag it mines.
const TOOLS: &[(&str, &str)] = &[
    ("minecraft:pickaxes", "minecraft:mineable/pickaxe"),
    ("minecraft:axes", "minecraft:mineable/axe"),
    ("minecraft:shovels", "minecraft:mineable/shovel"),
    ("minecraft:hoes", "minecraft:mineable/hoe"),
];

/// As the `incorrect_for_*_tool` tags spell it.
pub(crate) fn material_of(id: &str) -> &str {
    match id.split('_').next().unwrap_or("") {
        "golden" => "gold",
        m => m,
    }
}

impl Sim {
    /// With an empty hand.
    pub fn mine(&mut self, pos: Pos) -> bool {
        self.mine_with(pos, None)
    }

    /// Without a `tool` the hand is empty. Air is broken as any block is, which a sculk sensor
    /// hears. Returns false only for a game master block and beyond the world border.
    pub fn mine_with(&mut self, pos: Pos, tool: Option<&Stack>) -> bool {
        let s = self.get(pos);
        if !self.border.contains_block(pos) {
            return false;
        }
        if self.p.info(s).is_a("GameMasterBlock") && !self.actor_game_master() {
            return false;
        }
        let be = self.bes.get(pos).cloned();
        let adjusted = self.player_will_destroy(pos, s, tool);
        // `playerWillDestroy` may fill the block entity, which the game holds on to.
        let be = self.bes.get(pos).cloned().or(be);
        let changed = self.remove_block(pos, false);
        if changed {
            self.block_destroy(pos, adjusted);
        }
        if !self.actor_creative() {
            // The drops are for the tool as it was before the block wore it.
            self.hand_mine_block(adjusted, tool);
            if changed && self.correct_tool_for_drops(adjusted, tool) {
                self.player_destroy(pos, adjusted, be, tool);
            }
        }
        // The game answers that the player broke it even when nothing changed.
        true
    }

    /// Breaking a block that breaks at once is left to [`Sim::mine`].
    pub fn attack(&mut self, pos: Pos) {
        if !self.border.contains_block(pos) {
            return;
        }
        if self.actor_creative() {
            self.mine(pos);
            return;
        }
        let s = self.get(pos);
        match self.p.info(s).declarer("attack") {
            Some("NoteBlock") => {
                self.play_note(s, pos, Some(self.actor_source()));
                if let Some(i) = self.actor() {
                    self.award_custom(i, "play_noteblock", 1);
                }
            }
            Some("RedStoneOreBlock") => self.redstone_ore_interact(s, pos),
            Some("DragonEggBlock") => self.dragon_egg_teleport(s, pos),
            _ => {}
        }
    }

    pub(crate) fn correct_tool_for_drops(&self, s: StateId, tool: Option<&Stack>) -> bool {
        let info = self.p.info(s);
        !info.requires_tool || self.tool_correct(s, tool)
    }

    fn tool_correct(&self, s: StateId, tool: Option<&Stack>) -> bool {
        let Some(t) = tool else { return false };
        let Some(item) = self.p.data.item(&t.item) else { return false };
        let info = self.p.info(s);
        if info.id == "minecraft:cobweb" && (item.has_tag("minecraft:swords") || t.item == "minecraft:shears") {
            return true;
        }
        let Some(&(_, mineable)) = TOOLS.iter().find(|(tag, _)| item.has_tag(tag)) else { return false };
        let material = material_of(t.item.trim_start_matches("minecraft:"));
        info.has_tag(mineable) && !info.has_tag(&format!("minecraft:incorrect_for_{material}_tool"))
    }

    /// Returns the state the break goes on with.
    fn player_will_destroy(&mut self, pos: Pos, s: StateId, tool: Option<&Stack>) -> StateId {
        let creative = self.actor_creative();
        if self.p.info(s).has_tag("minecraft:guarded_by_piglins") {
            self.actor_angers_piglins(pos, false);
        }
        let class = self.p.info(s).declarer("playerWillDestroy").map(str::to_string);
        let mut out = s;
        match class.as_deref() {
            Some("AbstractBedBlock") if creative && self.p.data.get(s, "part") == Some("foot") => {
                let head = pos.offset(self.p.dir(s, P::Facing));
                let hs = self.get(head);
                if self.block(hs) == self.block(s) && self.p.data.get(hs, "part") == Some("head") {
                    self.set_block(head, self.air(), flag::ALL | flag::SUPPRESS_DROPS);
                }
            }
            Some("BeehiveBlock") if creative && self.bes.get(pos).is_some() && self.rule_on("block_drops", true) => {
                let bees = matches!(self.be_tag(pos, "bees"), Some(Nbt::List(l)) if !l.is_empty());
                let honey = self.p.data.get(s, "honey_level").is_some_and(|h| h != "0");
                if bees || honey {
                    let mut stack = self.item_with_contents(pos, s);
                    let level = self.p.data.get(s, "honey_level").unwrap_or("0").to_string();
                    let state = [("honey_level".to_string(), Nbt::String(level))];
                    crate::loot::set_component(
                        &mut stack,
                        "minecraft:block_state",
                        Nbt::Compound(state.into_iter().collect()),
                    );
                    self.spawn_item([pos.x as f64, pos.y as f64, pos.z as f64], stack, 10);
                }
            }
            Some("CreakingHeartBlock") if self.bes.get(pos).is_some() => {
                let uid = self.acting.map(|a| a.uid);
                let src = crate::living::DamageSource {
                    kind: "minecraft:player_attack",
                    direct: uid,
                    causing: uid,
                    at: None,
                };
                self.heart_remove_protector(pos, Some(src));
                if !creative && self.p.data.get(s, "natural") == Some("true") {
                    let n = self.random.next_int_between(20, 24);
                    self.chance(pos, "a creaking heart gives an amount of experience drawn by chance");
                    self.pop_experience(pos, n);
                }
            }
            Some("DecoratedPotBlock")
                if self.held_tagged(tool, "minecraft:breaks_decorated_pots")
                    && !tool.is_some_and(|t| self.ench_has_tag(t, "minecraft:prevents_decorated_pot_shattering")) =>
            {
                out = self.p.data.with(s, "cracked", "true");
                self.set_block(pos, out, flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
            }
            Some("DoorBlock") if creative || !self.correct_tool_for_drops(s, tool) => {
                self.prevent_drop_from_bottom(pos, s)
            }
            // The plant drops here, before it goes, and not in `player_destroy`.
            Some("DoublePlantBlock") => {
                if creative {
                    self.prevent_drop_from_bottom(pos, s);
                } else {
                    self.drop_resources_with(pos, s, tool, true);
                }
            }
            Some("PistonHeadBlock") if creative => {
                let base = pos.offset(self.p.dir(s, P::Facing).opposite());
                if self.head_fits_base(s, self.get(base)) {
                    self.destroy_block(base, false, UPDATE_LIMIT);
                }
            }
            Some("ShulkerBoxBlock") => {
                // `isEmpty` rolls the loot table for no player before a creative player's box
                // drops.
                let by = if creative { None } else { self.actor() };
                self.unpack_container_loot(pos, by);
                let filled =
                    matches!(self.bes.get(pos).map(|b| &b.data), Some(Data::Container(inv)) if !inv.is_empty());
                if creative && filled {
                    let stack = self.item_with_contents(pos, s);
                    self.spawn_item([pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5], stack, 10);
                }
            }
            Some("TntBlock") if !creative && self.p.flag(s, P::Unstable) => {
                self.prime_tnt(pos, None);
            }
            Some("TripWireBlock") if tool.is_some_and(|t| t.item == "minecraft:shears") => {
                self.set_block(
                    pos,
                    self.p.data.with(s, "disarmed", "true"),
                    flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS,
                );
                self.player_event(GameEvent::Shear, pos, None);
            }
            _ => {}
        }
        self.player_event(GameEvent::BlockDestroy, pos, Some(s));
        out
    }

    fn item_with_contents(&self, pos: Pos, s: StateId) -> Stack {
        let mut stack = Stack { count: 1, ..self.held(&self.p.info(s).item) };
        if let Some(be) = self.bes.get(pos) {
            for (k, v) in self.be_components(be, Some(s)) {
                if !self.default_component(&stack.item, &k, &v) {
                    crate::loot::set_component(&mut stack, &k, v);
                }
            }
        }
        stack
    }

    fn prevent_drop_from_bottom(&mut self, pos: Pos, s: StateId) {
        if self.p.data.get(s, "half") != Some("upper") {
            return;
        }
        let below = pos.below();
        let bs = self.get(below);
        if self.block(bs) == self.block(s) && self.p.data.get(bs, "half") == Some("lower") {
            let water = self.fluid(bs).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
            let to = if water { self.p.default_of(self.p.t.water) } else { self.air() };
            self.set_block(below, to, flag::ALL | flag::SUPPRESS_DROPS);
        }
    }

    fn block_destroy(&mut self, pos: Pos, s: StateId) {
        if self.p.info(s).declarer("destroy") == Some("MovingPistonBlock") {
            let base = pos.offset(self.p.dir(s, P::Facing).opposite());
            let b = self.get(base);
            if self.p.kind(b) == Kind::Piston && self.p.flag(b, P::Extended) {
                self.remove_block(base, false);
            }
        }
    }

    /// `be` is the block entity the block had.
    fn player_destroy(&mut self, pos: Pos, s: StateId, be: Option<BlockEntity>, tool: Option<&Stack>) {
        let class = self.p.info(s).declarer("playerDestroy").map(str::to_string);
        if let Some(i) = self.actor() {
            let block = self.p.info(s).id.clone();
            self.award_stat(i, "mined", &block, 1);
            self.player_exhaust(i, 0.005);
        }
        // The plant dropped in `player_will_destroy`.
        if class.as_deref() != Some("DoublePlantBlock") {
            self.drop_resources_from(pos, s, be.clone(), tool, true);
        }
        let be = be.map(|b| b.nbt);
        match class.as_deref() {
            Some("BeehiveBlock") => {
                if let Some(tag) = be
                    && !tool.is_some_and(|t| self.ench_has_tag(t, "minecraft:prevents_bee_spawns_when_mining"))
                {
                    // The block entity is already gone.
                    if let Some(Nbt::Compound(m)) = &tag
                        && let Some(Nbt::List(bees)) = m.get("bees")
                        && !bees.is_empty()
                    {
                        let flower = crate::mob::kinds::nbt_pos(m.get("flower_pos"));
                        let status = crate::mob::kinds::BeeRelease::Emergency;
                        let (_, out) = self.beehive_release_list(pos, s, bees.clone(), flower, status);
                        self.beehive_released_near(pos, &out, self.actor());
                    }
                    self.update_neighbour_for_output_signal(pos, self.block(s));
                    self.beehive_anger_nearby_bees(pos);
                }
            }
            // Brittle ice melts into the air that is already there.
            Some("IceBlock") if self.block(s) == self.p.t.brittle_ice => {}
            Some("IceBlock") if !tool.is_some_and(|t| self.ench_has_tag(t, "minecraft:prevents_ice_melting")) => {
                let below = self.get(pos.below());
                if self.dimension_type().water_evaporates {
                    self.remove_block(pos, false);
                } else if self.p.info(below).has_tag("minecraft:ice_melts_when_destroyed_above")
                    || self.p.kind(below) == Kind::Liquid
                {
                    self.set_block(pos, self.p.default_of(self.p.t.water), flag::ALL);
                }
            }
            Some("TurtleEggBlock") => {
                // The sound's pitch.
                self.random.next_float();
                let eggs = self.p.data.get(s, "eggs").and_then(|e| e.parse::<u32>().ok()).unwrap_or(1);
                if eggs <= 1 {
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                } else {
                    let n = self.p.data.with(s, "eggs", &(eggs - 1).to_string());
                    self.set_block(pos, n, flag::CLIENTS);
                }
            }
            _ => {}
        }
    }
}

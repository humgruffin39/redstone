//! `Fox`: a shy animal that sleeps by day under cover, stalks chickens and rabbits and pounces
//! on them (face first into snow, sometimes), picks up items and eats the food among them, eats
//! sweet and glow berries, and trusts the players whose love made it, defending them. The
//! variant follows the biome.

use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::control::LookKind;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    ClimbOnTopOfPowderSnowGoal, FleeSunGoal, FollowParentGoal, LeapAtTargetGoal, LookAtPlayerGoal, MeleeAttackGoal,
    MoveToBlock, NearestAttackableTargetGoal, PanicGoal, RandomStrollGoal, StrollThroughVillageGoal, bright_outside,
    item_in_tag,
};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, cos, dist_sqr, reduced_tick_delay, sin, wrap_degrees};
use crate::mob::{MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::path::{Path, PathType, closer_to_center_than};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::flags;
use rdk_core::nbt::Nbt;
use std::any::Any;

const SITTING: u8 = 1;
const CROUCHING: u8 = 4;
const INTERESTED: u8 = 8;
const POUNCING: u8 = 16;
const SLEEPING: u8 = 32;
const FACEPLANTED: u8 = 64;
const DEFENDING: u8 = 128;

/// What a fox keeps of its own.
#[derive(Clone, Debug, Default)]
pub struct FoxExt {
    /// `Fox.Variant`: `red` or `snow`.
    pub variant: &'static str,
    /// `DATA_FLAGS_ID`: sitting 1, crouching 4, interested 8, pouncing 16, sleeping 32,
    /// faceplanted 64, defending 128.
    pub flags: u8,
    /// `DATA_TRUSTED_ID_0` and `DATA_TRUSTED_ID_1`, by entity id.
    pub trusted: [Option<u64>; 2],
    pub ticks_since_eaten: i32,
    pub crouch_amount: f32,
}

impl FoxExt {
    pub fn is_sitting(&self) -> bool {
        self.flags & SITTING != 0
    }
    pub fn is_crouching(&self) -> bool {
        self.flags & CROUCHING != 0
    }
    pub fn is_interested(&self) -> bool {
        self.flags & INTERESTED != 0
    }
    pub fn is_pouncing(&self) -> bool {
        self.flags & POUNCING != 0
    }
    pub fn is_sleeping(&self) -> bool {
        self.flags & SLEEPING != 0
    }
    pub fn is_faceplanted(&self) -> bool {
        self.flags & FACEPLANTED != 0
    }
    pub fn is_defending(&self) -> bool {
        self.flags & DEFENDING != 0
    }
}

impl MobExt for FoxExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &FoxExt {
    sim.mob_ext::<FoxExt>(i).expect("a fox")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut FoxExt {
    sim.mob_ext_mut::<FoxExt>(i).expect("a fox")
}

/// The fox state of mob `uid`.
pub fn fox_ext(sim: &Sim, uid: u64) -> Option<&FoxExt> {
    sim.index_of(uid).filter(|&i| sim.is_mob(i)).and_then(|i| sim.mob_ext::<FoxExt>(i))
}

fn set_flag(sim: &mut Sim, i: usize, f: u8, v: bool) {
    let e = ext_mut(sim, i);
    if v {
        e.flags |= f;
    } else {
        e.flags &= !f;
    }
}

/// `Entity.getLookAngle`: `calculateViewVector(xRot, yRot)`.
fn look_angle(sim: &Sim, i: usize) -> [f64; 3] {
    let l = sim.living(i);
    let x = (l.x_rot * (std::f32::consts::PI / 180.0)) as f64;
    let y = (-l.y_rot * (std::f32::consts::PI / 180.0)) as f64;
    let (yc, ys, xc, xs) = (cos(y), sin(y), cos(x), sin(x));
    [(ys * xc) as f64, -xs as f64, (yc * xc) as f64]
}

fn last_hurt_mob(sim: &Sim, j: usize) -> (Option<u64>, u32) {
    sim.last_hurt_mob_of(j)
}

/// `Fox.isConsumableFood`: the `FOOD` and `CONSUMABLE` components, which the foods have.
fn consumable_food(st: Option<&Stack>) -> bool {
    st.is_some_and(|s| super::tamable::food_nutrition(&s.item).is_some())
}

/// An effect id, its duration and amplifier.
type Effect = (&'static str, i32, i32);

/// The `ApplyStatusEffectsConsumeEffect`s of the foods that have one (`Consumables`): each
/// draws `user.getRandom().nextFloat() >= probability` once, then gives all its effects.
pub(crate) fn food_effects(item: &str) -> Option<(f32, &'static [Effect])> {
    Some(match item.trim_start_matches("minecraft:") {
        "chicken" => (0.3, &[("minecraft:hunger", 600, 0)]),
        "rotten_flesh" => (0.8, &[("minecraft:hunger", 600, 0)]),
        "poisonous_potato" => (0.6, &[("minecraft:poison", 100, 0)]),
        "spider_eye" => (1.0, &[("minecraft:poison", 100, 0)]),
        "pufferfish" => {
            (1.0, &[("minecraft:poison", 1200, 1), ("minecraft:hunger", 300, 2), ("minecraft:nausea", 300, 0)])
        }
        "golden_apple" => (1.0, &[("minecraft:regeneration", 100, 1), ("minecraft:absorption", 2400, 0)]),
        "enchanted_golden_apple" => (
            1.0,
            &[
                ("minecraft:regeneration", 400, 1),
                ("minecraft:resistance", 6000, 0),
                ("minecraft:fire_resistance", 6000, 0),
                ("minecraft:absorption", 2400, 3),
            ],
        ),
        _ => return None,
    })
}

/// `SuspiciousStewEffects` of a stew: each effect's id and duration, 160 unless given.
pub(crate) fn stew_effects(st: &Stack) -> Vec<(String, i32)> {
    let Some(Nbt::List(list)) = crate::loot::component(st, "minecraft:suspicious_stew_effects") else {
        return Vec::new();
    };
    let entry = |n: &Nbt| {
        let Nbt::Compound(m) = n else { return None };
        let Some(Nbt::String(id)) = m.get("id") else { return None };
        let duration = match m.get("duration") {
            Some(Nbt::Int(n)) => *n,
            _ => 160,
        };
        Some((format!("minecraft:{}", id.trim_start_matches("minecraft:")), duration))
    };
    list.iter().filter_map(entry).collect()
}

impl Sim {
    /// `Fox.clearStates`.
    fn fox_clear_states(&mut self, i: usize) {
        ext_mut(self, i).flags &= !(INTERESTED | CROUCHING | SITTING | SLEEPING | DEFENDING | FACEPLANTED);
    }

    /// `Fox.canMove`.
    fn fox_can_move(&self, i: usize) -> bool {
        ext(self, i).flags & (SLEEPING | SITTING | FACEPLANTED) == 0
    }

    /// `Fox.trusts(entity)`.
    pub fn fox_trusts(&self, i: usize, j: usize) -> bool {
        let uid = self.entities[j].uid;
        ext(self, i).trusted.contains(&Some(uid))
    }

    /// `Fox.addTrustedEntity`: the second slot once the first is taken.
    fn fox_add_trusted(&mut self, i: usize, uid: u64) {
        let e = ext_mut(self, i);
        if e.trusted[0].is_some() {
            e.trusted[1] = Some(uid);
        } else {
            e.trusted[0] = Some(uid);
        }
    }

    /// `Fox.readAdditionalSaveData`: whom it trusts, its variant, flags and target goals.
    pub(crate) fn load_fox(&mut self, i: usize, trusted: Vec<u64>, variant: &'static str, flags: [bool; 3]) {
        ext_mut(self, i).trusted = [None; 2];
        for uid in trusted {
            self.fox_add_trusted(i, uid);
        }
        ext_mut(self, i).variant = variant;
        for (f, v) in [SLEEPING, SITTING, CROUCHING].into_iter().zip(flags) {
            set_flag(self, i, f, v);
        }
        set_target_goals(self, i);
    }

    /// `FoxBehaviorGoal.hasShelter`: no sky over the top of its box, somewhere it would walk.
    fn fox_has_shelter(&self, i: usize) -> bool {
        let e = &self.entities[i];
        let top = e.aabb()[4];
        let p = Pos::new(e.pos[0].floor() as i32, top.floor() as i32, e.pos[2].floor() as i32);
        !self.can_see_sky(p) && self.walk_target_value(i, p) >= 0.0
    }

    /// `FoxBehaviorGoal.alertable`: a living thing within 12 (6 up or down) that a fox minds.
    fn fox_alertable(&mut self, i: usize) -> bool {
        let t = Targeting::combat().range(12.0).ignore_line_of_sight().selector(alertable_selector);
        let area = inflate(&self.entities[i].aabb(), 12.0, 6.0, 12.0);
        !self.nearby_targeted(EntityFilter::Living, &t, i, &area).is_empty()
    }

    /// `Fox.isPathClear(fox, target)`: six steps toward the target, three blocks up from each,
    /// all replaceable.
    fn fox_path_clear(&self, i: usize, t: usize) -> bool {
        let (f, g) = (self.entities[i].pos, self.entities[t].pos);
        let zdiff = g[2] - f[2];
        let xdiff = g[0] - f[0];
        let slope = zdiff / xdiff;
        for k in 0..6 {
            let part = (k as f32 / 6.0) as f64;
            let z = if slope == 0.0 { 0.0 } else { zdiff * part };
            let x = if slope == 0.0 { xdiff * part } else { z / slope };
            for j in 1..4 {
                let p =
                    Pos::new((f[0] + x).floor() as i32, (f[1] + j as f64).floor() as i32, (f[2] + z).floor() as i32);
                if !self.p.has_flag(self.get(p), flags::REPLACEABLE) {
                    return false;
                }
            }
        }
        true
    }

    /// `new ItemEntity(level, x, y, z, stack)` added to the level: the dropped item draws its
    /// yaw and speed from its own generator.
    fn fox_drop(&mut self, at: [f64; 3], st: Stack, pickup_delay: i32) -> usize {
        self.spawn_item(at, st, pickup_delay)
    }

    /// `Fox.spitOutItem`: thrown a block up, ahead, not to be picked up for 40 ticks.
    fn fox_spit_out(&mut self, i: usize, st: Option<Stack>) {
        let Some(st) = st.filter(|s| s.count > 0) else { return };
        let p = self.entities[i].pos;
        let l = look_angle(self, i);
        let item = self.fox_drop([p[0] + l[0], p[1] + 1.0, p[2] + l[2]], st, 40);
        // `setThrower(this)`.
        self.set_owner_ref(item, Some(self.entities[i].uid));
    }

    /// `ItemStack.finishUsingItem` of the food in a fox's mouth: `Consumable.onConsume`'s
    /// sounds and 16 particles, `FoodProperties.onConsume`'s sound, the food's effects, then one
    /// is used up (a bowl or bottle is left from a stew or honey).
    fn fox_finish_eating(&mut self, i: usize) {
        let Some(st) = self.living(i).item(Slot::MainHand).cloned() else { return };
        let r = &mut self.entities[i].random;
        // RANDOM: `emitParticlesAndSounds`: `random.nextBoolean()` (volume),
        // `random.triangle(1.0F, 0.2F)` (pitch), `Mth.randomBetween(random, 0.9F, 1.0F)`.
        r.next_bool();
        r.triangle_f(1.0, 0.2);
        r.next_float();
        for _ in 0..16 {
            // RANDOM: `spawnItemParticles`: two `nextFloat`s for the speed, two for the place.
            r.next_float();
            r.next_float();
            r.next_float();
            r.next_float();
        }
        // RANDOM: `FoodProperties.onConsume`: `random.triangle(1.0F, 0.4F)`, the eating pitch.
        r.triangle_f(1.0, 0.4);
        let uid = self.entities[i].uid;
        if let Some((probability, effects)) = food_effects(&st.item) {
            // RANDOM: `user.getRandom().nextFloat() >= this.probability`.
            if self.entities[i].random.next_float() < probability {
                for (id, duration, amplifier) in effects {
                    self.add_effect(uid, id, *duration, *amplifier);
                }
            }
        }
        match st.item.as_str() {
            "minecraft:chorus_fruit" => {
                self.consume_teleport_randomly(i);
            }
            // `RemoveStatusEffectsConsumeEffect(POISON)`.
            "minecraft:honey_bottle" => {
                self.living_remove_effect(i, "minecraft:poison");
            }
            // `SuspiciousStewEffects.onConsume`.
            "minecraft:suspicious_stew" => {
                for (id, duration) in stew_effects(&st) {
                    self.add_effect(uid, &id, duration, 0);
                }
            }
            _ => {}
        }
        self.entity_event(i, GameEvent::Eat, None);
        let remainder = match st.item.trim_start_matches("minecraft:") {
            "mushroom_stew" | "rabbit_stew" | "beetroot_soup" | "suspicious_stew" => Some("minecraft:bowl"),
            "honey_bottle" => Some("minecraft:glass_bottle"),
            _ => None,
        };
        let left = if st.count > 1 { Some(Stack { count: st.count - 1, ..st }) } else { None };
        let new = match (left, remainder) {
            (None, Some(r)) => Some(Stack { item: r.to_string(), count: 1, max: 64, components: None }),
            (l, _) => l,
        };
        // `if (!remainingFood.isEmpty()) setItemSlot(MAINHAND, remainingFood)`: an emptied
        // stack stays empty in the slot.
        self.living_mut(i).equipment[Slot::MainHand as usize] = new;
    }

    /// `FoxEatBerriesGoal.pickSweetBerries`.
    fn fox_pick_sweet_berries(&mut self, i: usize, pos: Pos) {
        let s = self.get(pos);
        let age = self.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        // RANDOM: `Fox.this.level().getRandom().nextInt(2)`.
        let mut count = 1 + self.random.next_int(2) + if age == 3 { 1 } else { 0 };
        if self.living(i).item(Slot::MainHand).is_none() {
            let st = Stack { item: "minecraft:sweet_berries".to_string(), count: 1, max: 64, components: None };
            self.living_mut(i).equipment[Slot::MainHand as usize] = Some(st);
            count -= 1;
        }
        if count > 0 {
            self.pop_resource(pos, "minecraft:sweet_berries", count as u32);
        }
        let ns = self.p.data.with(s, "age", "1");
        self.set_block(pos, ns, crate::level::flag::CLIENTS);
        let uid = self.entities[i].uid;
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.game_event(GameEvent::BlockChange, at, Context::of(Some(Source::Entity(uid)), None));
    }

    /// `CaveVines.use(fox, state, level, pos)`.
    fn fox_pick_glow_berry(&mut self, i: usize, pos: Pos) {
        let s = self.get(pos);
        // The `harvest_cave_vine` loot table gives one berry and draws nothing.
        self.pop_resource(pos, "minecraft:glow_berries", 1);
        // RANDOM: `Mth.randomBetween(serverLevel.random, 0.8F, 1.2F)`, the sound's pitch.
        self.random.next_float();
        let ns = self.p.data.with(s, "berries", "false");
        self.set_block(pos, ns, crate::level::flag::CLIENTS);
        let uid = self.entities[i].uid;
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.game_event(GameEvent::BlockChange, at, Context::of(Some(Source::Entity(uid)), Some(ns)));
    }

    /// `FoxBreedGoal.breed`: the offspring trusts the players whose love made it; then both
    /// parents wait, the child joins the level, and the experience orb comes after it.
    fn fox_breed(&mut self, i: usize, partner: usize) {
        let kind = self.mob_kind(i);
        let Some(c) = kind.breed_offspring(self, i, partner) else { return };
        let a = self.mob(i).love_cause.filter(|u| self.index_of(*u).is_some_and(|k| self.is_player(k)));
        let b = self.mob(partner).love_cause.filter(|u| self.index_of(*u).is_some_and(|k| self.is_player(k)));
        if let Some(u) = a {
            self.fox_add_trusted(c, u);
        }
        if let Some(u) = b
            && a != b
        {
            self.fox_add_trusted(c, u);
        }
        self.award_animals_bred(i, partner);
        self.mob_set_age(i, 6000);
        self.mob_set_age(partner, 6000);
        self.mob_mut(i).in_love = 0;
        self.mob_mut(partner).in_love = 0;
        self.mob_set_baby(c, true);
        let at = self.entities[i].pos;
        self.set_entity_pos(c, at);
        self.entities[c].old_pos = at;
        let l = self.living_mut(c);
        l.y_rot = 0.0;
        l.x_rot = 0.0;
        l.y_rot_o = 0.0;
        l.x_rot_o = 0.0;
        if self.rule_on("mob_drops", true) {
            // RANDOM: `this.animal.getRandom().nextInt(7) + 1`, after the child has joined.
            let xp = self.entities[i].random.next_int(7) + 1;
            self.new_orb(at, [0.0; 3], xp);
            let p = self.entities[i].block_pos();
            self.chance(p, "breeding drops experience worth an amount drawn by chance");
        }
    }
}

/// `Fox.FoxAlertableEntitiesSelector`.
fn alertable_selector(sim: &Sim, fox: Option<usize>, t: usize) -> bool {
    let id = sim.living(t).id.as_str();
    if id == "minecraft:fox" {
        return false;
    }
    if matches!(id, "minecraft:chicken" | "minecraft:rabbit") || sim.entity_is_class(t, "Monster") {
        return true;
    }
    if sim.entity_is_class(t, "TamableAnimal") {
        return !sim.is_tame(t);
    }
    if sim.is_player(t) && (sim.is_spectator(t) || sim.is_creative(t)) {
        return false;
    }
    if fox.is_some_and(|f| sim.fox_trusts(f, t)) {
        return false;
    }
    // `!isSleeping() && !isDiscrete()`: nothing sleeps here but foxes; a crouching player is
    // discrete.
    !sim.player_state(t).is_some_and(|p| p.crouching)
}

/// `Fox.TRUSTED_TARGET_SELECTOR`: something that hurt a mob less than 600 ticks ago.
fn trusted_target(sim: &Sim, fox: Option<usize>, t: usize) -> bool {
    let (hurt, ts) = last_hurt_mob(sim, t);
    hurt.is_some() && (ts as i64) < sim.entities[t].ticks as i64 + 600 && !fox.is_some_and(|f| sim.fox_trusts(f, t))
}

/// `(target, level) -> target instanceof Chicken || target instanceof Rabbit`.
fn land_prey(sim: &Sim, _me: Option<usize>, t: usize) -> bool {
    matches!(sim.living(t).id.as_str(), "minecraft:chicken" | "minecraft:rabbit")
}

/// `(target, level) -> target instanceof AbstractSchoolingFish`.
fn schooling_fish(sim: &Sim, _me: Option<usize>, t: usize) -> bool {
    sim.entity_is_class(t, "AbstractSchoolingFish")
}

/// `Fox.setTargetGoals`: a red fox goes for land prey first, a snow fox for fish. Goals it has
/// already stay as they are.
fn set_target_goals(sim: &mut Sim, i: usize) {
    if sim.mob(i).targets.goals.iter().any(|g| g.goal.name() == "NearestAttackableTargetGoal") {
        return;
    }
    let land = NearestAttackableTargetGoal::with(EntityFilter::Class("Animal"), 10, false, false, Some(land_prey));
    let turtle = NearestAttackableTargetGoal::with(
        EntityFilter::Type("minecraft:turtle"),
        10,
        false,
        false,
        Some(super::wolf::baby_turtle_on_land),
    );
    let fish = NearestAttackableTargetGoal::with(
        EntityFilter::Class("AbstractFish"),
        20,
        false,
        false,
        Some(schooling_fish),
    );
    let red = ext(sim, i).variant == "red";
    let t = &mut sim.mob_mut(i).targets;
    if red {
        t.add(4, land);
        t.add(4, turtle);
        t.add(6, fish);
    } else {
        t.add(4, fish);
        t.add(6, land);
        t.add(6, turtle);
    }
}

/// `minecraft:fox`.
#[derive(Debug)]
pub struct Fox;

impl MobKind for Fox {
    /// `Fox.canDispenserEquipIntoSlot`: only the main hand, and only when it picks up loot.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot == Slot::MainHand && self.can_pick_up_loot(sim, i)
    }

    /// `Fox.registerGoals`. The target goals for prey wait for `finalizeSpawn`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            // `FoxFloatGoal`'s `FloatGoal` constructor.
            n.set_can_float(true);
        }
        // `SleepGoal`'s constructor draws its first wait.
        // RANDOM: `Fox.this.random.nextInt(WAIT_TIME_BEFORE_SLEEP)`, `reducedTickDelay(140)`.
        let countdown = sim.entities[i].random.next_int(reduced_tick_delay(140));
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, FoxFloatGoal);
        g.add(0, ClimbOnTopOfPowderSnowGoal);
        g.add(1, FaceplantGoal { countdown: 0 });
        g.add(2, FoxPanicGoal { base: PanicGoal::new(2.2) });
        g.add(3, FoxBreedGoal { partner: None, love_time: 0, speed_modifier: 1.0 });
        g.add(4, FoxAvoidGoal::new(AvoidKind::Player, 16.0));
        g.add(4, FoxAvoidGoal::new(AvoidKind::Wolf, 8.0));
        g.add(4, FoxAvoidGoal::new(AvoidKind::PolarBear, 8.0));
        g.add(5, StalkPreyGoal);
        g.add(6, FoxPounceGoal);
        g.add(6, SeekShelterGoal { base: FleeSunGoal::new(1.25), interval: reduced_tick_delay(100) });
        g.add(7, FoxMeleeAttackGoal { base: MeleeAttackGoal::new(1.2f32 as f64, true) });
        g.add(7, SleepGoal { countdown });
        g.add(8, FoxFollowParentGoal { base: FollowParentGoal::new(1.25) });
        g.add(9, FoxStrollThroughVillageGoal { base: StrollThroughVillageGoal::new(200) });
        g.add(10, FoxEatBerriesGoal { base: MoveToBlock::with(1.2f32 as f64, 12, 1), ticks_waited: 0, reached: false });
        g.add(10, LeapAtTargetGoal::new(0.4));
        g.add(11, RandomStrollGoal::water_avoiding(1.0));
        g.add(11, FoxSearchForItemsGoal);
        g.add(12, FoxLookAtPlayerGoal { base: LookAtPlayerGoal::new(EntityFilter::Player, 24.0) });
        g.add(13, PerchAndSearchGoal { rel_x: 0.0, rel_z: 0.0, look_time: 0, looks_remaining: 0 });
        let mut defend =
            NearestAttackableTargetGoal::with(EntityFilter::Living, 10, false, false, Some(trusted_target));
        defend.target = None;
        sim.mob_mut(i).targets.add(
            3,
            DefendTrustedTargetGoal { base: defend, trusted_last_hurt_by: None, trusted_last_hurt: None, timestamp: 0 },
        );
    }

    /// The constructor: damaging blocks not avoided, loot picked up, paths up to 32 long.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let pm = sim.path_mob(i);
        let m = sim.mob_mut(i);
        m.set_malus(PathType::DamagingInNeighbor, 0.0);
        m.set_malus(PathType::Damaging, 0.0);
        m.can_pick_up_loot = true;
        if let Some(n) = m.nav.as_mut() {
            n.set_required_path_length(&pm, 32.0);
        }
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    /// `FoxMoveControl.tick`: only when it can move.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if sim.fox_can_move(i) {
            sim.default_move_tick(i);
        }
    }

    /// `FoxLookControl.tick`: not while asleep; the pitch is kept while pouncing, crouching,
    /// interested or face down.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        let e = ext(sim, i);
        if !e.is_sleeping() {
            let reset = !e.is_pouncing() && !e.is_crouching() && !e.is_interested() && !e.is_faceplanted();
            sim.default_look_tick(i, reset);
        }
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(FoxExt { variant: "red", ..Default::default() }))
    }

    /// `Fox.onOffspringSpawnedFromEgg`: it trusts who used the egg.
    fn offspring_from_egg(&self, sim: &mut Sim, _i: usize, player: usize, baby: usize) {
        let uid = sim.entities[player].uid;
        sim.fox_add_trusted(baby, uid);
    }

    /// `Fox.finalizeSpawn`: its group's variant, or the biome's for the first, the
    /// target goals for its prey, `populateDefaultEquipmentSlots` from the level's generator,
    /// then `AgeableMob`'s. From the third of a group on, foxes are kits.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        // `Fox.Variant.byBiome`.
        let snowy = sim.biome_is(p, "minecraft:spawns_snow_foxes", "whether a fox is snowy");
        let mut baby = false;
        let variant = match sim.group_data() {
            Some(GroupData { kind: GroupKind::Fox(v), size, .. }) => {
                baby = size >= 2;
                v
            }
            _ => {
                let v = if snowy { "snow" } else { "red" };
                sim.start_group(GroupData::new(GroupKind::Fox(v), None));
                v
            }
        };
        ext_mut(sim, i).variant = variant;
        if baby {
            sim.mob_set_age(i, -24000);
        }
        set_target_goals(sim, i);
        // RANDOM: `populateDefaultEquipmentSlots(level.getRandom(), ...)`: `random.nextFloat() <
        // 0.2F`, then `random.nextFloat()` for which item, and `random.nextBoolean()` between a
        // rabbit's foot and hide.
        if sim.random.next_float() < 0.2 {
            let odds = sim.random.next_float();
            let item = if odds < 0.05 {
                "emerald"
            } else if odds < 0.2 {
                "egg"
            } else if odds < 0.4 {
                if sim.random.next_bool() { "rabbit_foot" } else { "rabbit_hide" }
            } else if odds < 0.6 {
                "wheat"
            } else if odds < 0.8 {
                "leather"
            } else {
                "feather"
            };
            let id = format!("minecraft:{item}");
            let max = sim.p.data.item(&id).map_or(64, |it| it.max_stack);
            sim.living_mut(i).equipment[Slot::MainHand as usize] =
                Some(Stack { item: id, count: 1, max, components: None });
        }
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Fox.playAmbientSound`: `getAmbientSound` once to see whether it screeches, and if not
    /// `Mob.playAmbientSound` asks again; each time, awake and not in daylight, it draws for a
    /// screech. Then the voice pitch.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        let screech = fox_ambient_is_screech(sim, i);
        if !screech {
            fox_ambient_is_screech(sim, i);
        }
        sim.voice_pitch(i);
    }

    /// `Fox.aiStep` before `super.aiStep()`: eating the food in its mouth after 600 ticks,
    /// crouching and interest dropped without a target, and no moving while asleep.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        if sim.is_alive(i) && !sim.mob(i).no_ai {
            ext_mut(sim, i).ticks_since_eaten += 1;
            let mouth = sim.living(i).item(Slot::MainHand).cloned();
            let can_eat = consumable_food(mouth.as_ref())
                && sim.mob_target(i).is_none()
                && sim.entities[i].on_ground
                && !ext(sim, i).is_sleeping();
            if can_eat {
                let t = ext(sim, i).ticks_since_eaten;
                if t > 600 {
                    sim.fox_finish_eating(i);
                    ext_mut(sim, i).ticks_since_eaten = 0;
                } else if t > 560 {
                    // RANDOM: `this.random.nextFloat() < 0.1F`, for the eating sound.
                    sim.entities[i].random.next_float();
                }
            }
            if sim.mob_target(i).is_none_or(|t| !sim.is_alive(t)) {
                set_flag(sim, i, CROUCHING | INTERESTED, false);
            }
        }
        if ext(sim, i).is_sleeping() || sim.living(i).dead_or_dying() {
            let l = sim.living_mut(i);
            l.jumping = false;
            l.xxa = 0.0;
            l.zza = 0.0;
        }
    }

    /// `Fox.aiStep` after `super.aiStep()`: a defending fox growls now and then.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        if ext(sim, i).is_defending() {
            // RANDOM: `this.random.nextFloat() < 0.05F`, for the aggressive sound.
            sim.entities[i].random.next_float();
        }
    }

    /// `Fox.tick` after `super.tick()`: woken by water, a target or thunder, no sitting while asleep or
    /// in water, dirt flying from a face in the snow, and the crouch.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.mob(i).no_ai {
            let in_water = sim.is_in_water(i);
            if in_water || sim.mob_target(i).is_some() || sim.is_thundering() {
                set_flag(sim, i, SLEEPING, false);
            }
            if in_water || ext(sim, i).is_sleeping() {
                set_flag(sim, i, SITTING, false);
            }
            // RANDOM: `this.level().getRandom().nextFloat() < 0.2F`, for the block particles.
            if ext(sim, i).is_faceplanted() && sim.random.next_float() < 0.2 {
                // `levelEvent(2001, ...)` draws nothing on the server.
            }
        }
        let e = ext_mut(sim, i);
        if e.is_crouching() {
            e.crouch_amount = (e.crouch_amount + 0.2).min(5.0);
        } else {
            e.crouch_amount = 0.0;
        }
    }

    /// `Fox.setTarget`: a defending fox stops defending once its target is gone, then
    /// `Mob.setTarget`.
    fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
        if target.is_none() && ext(sim, i).is_defending() {
            set_flag(sim, i, DEFENDING, false);
        }
        sim.mob_set_target_default(i, target);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:fox_food")
    }

    /// `Mob.aiStep`'s pickup with `Fox.canHoldItem` (`wantsToPickUp`) and `Fox.pickUpItem`:
    /// one of the stack into its mouth (the rest dropped), the item it held spat out.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        let crate::entity::EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
        let st = stack.clone();
        let held = sim.living(i).item(Slot::MainHand).cloned();
        let can_hold = held.is_none()
            || ext(sim, i).ticks_since_eaten > 0 && consumable_food(Some(&st)) && !consumable_food(held.as_ref());
        if !can_hold {
            return;
        }
        let at = sim.entities[i].pos;
        if st.count > 1 {
            sim.fox_drop(at, Stack { count: st.count - 1, ..st.clone() }, 0);
        }
        sim.fox_spit_out(i, held);
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(Stack { count: 1, ..st });
        // `setGuaranteedDrop(MAINHAND)`; `take` only tells the clients.
        if let Some(k) = sim.entities.iter().position(|e| e.uid == sim.entities[item].uid) {
            sim.entities[k].alive = false;
        }
        ext_mut(sim, i).ticks_since_eaten = 0;
    }

    /// `Fox.dropAllDeathLoot`: the item in its mouth falls first.
    fn before_death_loot(&self, sim: &mut Sim, i: usize) {
        if let Some(st) = sim.living_mut(i).equipment[Slot::MainHand as usize].take().filter(|s| s.count > 0) {
            let at = sim.entities[i].pos;
            sim.fox_drop(at, st, 10);
        }
    }

    /// `Fox.BABY_DIMENSIONS`: the fox's 0.6 by 0.7, scaled by 0.6.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.6 * 0.6, 0.7 * 0.6, 0.34375))
    }

    /// `Fox.getBreedOffspring`: either parent's variant.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:fox", at, &opts)?;
        let c = sim.index_of(uid)?;
        // RANDOM: `this.random.nextBoolean() ? this.getVariant() : partner.getVariant()`.
        let v = if sim.entities[i].random.next_bool() { ext(sim, i).variant } else { ext(sim, partner).variant };
        ext_mut(sim, c).variant = v;
        Some(c)
    }
}

/// `Fox.getAmbientSound` is the screech: awake, not in daylight, a one-in-ten draw, and no
/// player (but spectators) within 16.
fn fox_ambient_is_screech(sim: &mut Sim, i: usize) -> bool {
    if ext(sim, i).is_sleeping() || bright_outside(sim) {
        return false;
    }
    // RANDOM: `this.random.nextFloat() < 0.1F`.
    if sim.entities[i].random.next_float() >= 0.1 {
        return false;
    }
    let area = inflate(&sim.entities[i].aabb(), 16.0, 16.0, 16.0);
    sim.entities_in(&area, |_| true).into_iter().all(|j| !sim.is_player(j) || sim.is_spectator(j))
}

/// `Fox.FoxFloatGoal`: a `FloatGoal` deeper than 0.25 in water, or in lava, which clears the
/// fox's states.
#[derive(Clone, Debug)]
pub struct FoxFloatGoal;

impl Goal for FoxFloatGoal {
    goal_basics!("FoxFloatGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `isInFluidDeeperThan(0.25, fluid) || isInLava()`.
        let e = &sim.entities[me];
        let lava = !e.first_tick && e.in_lava > 0.0;
        e.in_water.max(e.in_lava) > 0.25 || lava
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.fox_clear_states(me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `this.mob.getRandom().nextFloat() < 0.8F`.
        if sim.entities[me].random.next_float() < 0.8 {
            sim.mob_jump(me);
        }
    }
}

/// `Fox.FaceplantGoal`: face down in the snow for 40 ticks.
#[derive(Clone, Debug)]
pub struct FaceplantGoal {
    countdown: i32,
}

impl Goal for FaceplantGoal {
    goal_basics!("FaceplantGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK | Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext(sim, me).is_faceplanted()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext(sim, me).is_faceplanted() && self.countdown > 0
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.countdown = adjusted_tick_delay(false, 40);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, FACEPLANTED, false);
    }

    fn tick(&mut self, _sim: &mut Sim, _me: usize) {
        self.countdown -= 1;
    }
}

/// `Fox.FoxPanicGoal`: no panic while defending.
#[derive(Clone, Debug)]
pub struct FoxPanicGoal {
    pub base: PanicGoal,
}

impl Goal for FoxPanicGoal {
    goal_basics!("FoxPanicGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `shouldPanic`, the first thing `PanicGoal.canUse` asks.
        !ext(sim, me).is_defending() && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `Fox.FoxBreedGoal`: `BreedGoal`, clearing both foxes' states at the start, with its own
/// `breed`.
#[derive(Clone, Debug)]
pub struct FoxBreedGoal {
    pub partner: Option<u64>,
    love_time: i32,
    pub speed_modifier: f64,
}

impl Goal for FoxBreedGoal {
    goal_basics!("FoxBreedGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.animal_in_love(me) {
            return false;
        }
        // `getFreePartner`: the nearest fox in love within 8 that may mate.
        let t = Targeting::non_combat().range(8.0).ignore_line_of_sight();
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let found = sim.nearby_targeted(EntityFilter::Type("minecraft:fox"), &t, me, &area);
        let mut dist = f64::MAX;
        let mut partner = None;
        for j in found {
            if sim.animal_can_mate(me, j) && !sim.is_panicking(j) && sim.dist_sqr_between(me, j) < dist {
                partner = Some(j);
                dist = sim.dist_sqr_between(me, j);
            }
        }
        self.partner = partner.map(|j| sim.entities[j].uid);
        self.partner.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return false };
        sim.is_alive(j) && sim.animal_in_love(j) && self.love_time < 60 && !sim.is_panicking(j)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.fox_clear_states(me);
        if let Some(j) = self.partner.and_then(|u| sim.index_of(u)) {
            sim.fox_clear_states(j);
        }
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.partner = None;
        self.love_time = 0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return };
        let x = sim.mob_max_head_x_rot(me);
        sim.mob_look_at_entity_with(me, j, 10.0, x);
        sim.mob_move_to_entity(me, j, self.speed_modifier);
        self.love_time += 1;
        if self.love_time >= adjusted_tick_delay(false, 60) && sim.dist_sqr_between(me, j) < 9.0 {
            sim.fox_breed(me, j);
        }
    }
}

/// Which of a fox's three `AvoidEntityGoal`s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvoidKind {
    /// Players that are not discrete, creative or spectating, and that it does not trust.
    Player,
    /// Wolves that are not tame.
    Wolf,
    PolarBear,
}

/// The fox's `AvoidEntityGoal`s (16 for players, 8 for wolves and polar bears; walking at
/// 1.6, sprinting at 1.4), none while defending. The predicates read the fox, so the goal is
/// `AvoidEntityGoal` written out here.
#[derive(Clone, Debug)]
pub struct FoxAvoidGoal {
    pub kind: AvoidKind,
    pub max_dist: f32,
    pub to_avoid: Option<u64>,
    path: Option<Path>,
}

impl FoxAvoidGoal {
    fn new(kind: AvoidKind, max_dist: f32) -> FoxAvoidGoal {
        FoxAvoidGoal { kind, max_dist, to_avoid: None, path: None }
    }

    /// The goal's predicates on an entity of its class.
    fn avoids(&self, sim: &Sim, me: usize, j: usize) -> bool {
        if ext(sim, me).is_defending() {
            return false;
        }
        match self.kind {
            AvoidKind::Player => {
                !sim.player_state(j).is_some_and(|p| p.crouching)
                    && !sim.is_creative(j)
                    && !sim.is_spectator(j)
                    && !sim.fox_trusts(me, j)
            }
            AvoidKind::Wolf => !sim.is_tame(j),
            AvoidKind::PolarBear => true,
        }
    }
}

impl Goal for FoxAvoidGoal {
    fn name(&self) -> &'static str {
        "AvoidEntityGoal"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let d = self.max_dist as f64;
        let area = inflate(&sim.entities[me].aabb(), d, 3.0, d);
        let filter = match self.kind {
            AvoidKind::Player => EntityFilter::Player,
            AvoidKind::Wolf => EntityFilter::Type("minecraft:wolf"),
            AvoidKind::PolarBear => EntityFilter::Type("minecraft:polar_bear"),
        };
        let list: Vec<usize> = sim.living_in(&area, filter).into_iter().filter(|&j| self.avoids(sim, me, j)).collect();
        let t = Targeting::combat().range(d);
        let at = sim.entities[me].pos;
        let found = sim.nearest_of(list, &t, Some(me), at);
        self.to_avoid = found.map(|j| sim.entities[j].uid);
        let Some(j) = found else { return false };
        let avoid = sim.entities[j].pos;
        let Some(pos) = sim.mob_default_random_pos_away(me, 16, 7, avoid) else { return false };
        if dist_sqr(avoid, pos) < sim.dist_sqr_between(j, me) {
            return false;
        }
        self.path = sim.mob_create_path_at(me, pos, 0);
        self.path.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let path = self.path.clone();
        sim.mob_move_to_path(me, path, 1.6);
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.to_avoid = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.to_avoid.and_then(|u| sim.index_of(u)) else { return };
        let speed = if sim.dist_sqr_between(me, j) < 49.0 { 1.4 } else { 1.6 };
        sim.mob_nav_set_speed(me, speed);
    }
}

/// `Fox.StalkPreyGoal`: creeps toward a chicken or rabbit it targets until within 6, then
/// crouches, interested.
#[derive(Clone, Debug)]
pub struct StalkPreyGoal;

impl Goal for StalkPreyGoal {
    goal_basics!("StalkPreyGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).is_sleeping() {
            return false;
        }
        let Some(t) = sim.mob_target(me) else { return false };
        sim.is_alive(t)
            && land_prey(sim, None, t)
            && sim.dist_sqr_between(me, t) > 36.0
            && !ext(sim, me).is_crouching()
            && !ext(sim, me).is_interested()
            && !sim.living(me).jumping
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, SITTING | FACEPLANTED, false);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        match sim.mob_target(me) {
            Some(t) if sim.fox_path_clear(me, t) => {
                set_flag(sim, me, INTERESTED | CROUCHING, true);
                sim.mob_nav_stop(me);
                let (y, x) = (sim.mob_max_head_y_rot(me), sim.mob_max_head_x_rot(me));
                sim.mob_look_at_entity_with(me, t, y, x);
            }
            _ => set_flag(sim, me, INTERESTED | CROUCHING, false),
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        let (y, x) = (sim.mob_max_head_y_rot(me), sim.mob_max_head_x_rot(me));
        sim.mob_look_at_entity_with(me, t, y, x);
        if sim.dist_sqr_between(me, t) <= 36.0 {
            set_flag(sim, me, INTERESTED | CROUCHING, true);
            sim.mob_nav_stop(me);
        } else {
            sim.mob_move_to_entity(me, t, 1.5);
        }
    }
}

/// `Fox.FoxPounceGoal` (a `JumpGoal`): fully crouched, with a clear path to its target, the
/// fox leaps at it, biting on landing, or ends face down in snow.
#[derive(Clone, Debug)]
pub struct FoxPounceGoal;

impl Goal for FoxPounceGoal {
    goal_basics!("FoxPounceGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).crouch_amount != 5.0 {
            return false;
        }
        let Some(t) = sim.mob_target(me).filter(|&t| sim.is_alive(t)) else { return false };
        // `target.getMotionDirection() != target.getDirection()`: the same for living things.
        let clear = sim.fox_path_clear(me, t);
        if !clear {
            // `getNavigation().createPath(target, 0)`, whose path is thrown away.
            sim.mob_create_path_to(me, t, 0);
            set_flag(sim, me, CROUCHING | INTERESTED, false);
        }
        clear
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_target(me).is_none_or(|t| !sim.is_alive(t)) {
            return false;
        }
        let yd = sim.entities[me].vel[1];
        let level = yd * yd < 0.05f32 as f64 && sim.living(me).x_rot.abs() < 15.0 && sim.entities[me].on_ground;
        !level && !ext(sim, me).is_faceplanted()
    }

    fn is_interruptable(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.living_mut(me).jumping = true;
        set_flag(sim, me, POUNCING, true);
        set_flag(sim, me, INTERESTED, false);
        if let Some(t) = sim.mob_target(me) {
            sim.mob_look_at_entity_with(me, t, 60.0, 30.0);
            let (a, b) = (sim.entities[me].pos, sim.entities[t].pos);
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let uv = if len < 1.0E-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
            let v = sim.entities[me].vel;
            sim.entities[me].vel = [v[0] + uv[0] * 0.8, v[1] + 0.9, v[2] + uv[2] * 0.8];
        }
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, CROUCHING | INTERESTED | POUNCING, false);
        ext_mut(sim, me).crouch_amount = 0.0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let t = sim.mob_target(me);
        if let Some(t) = t {
            sim.mob_look_at_entity_with(me, t, 60.0, 30.0);
        }
        if !ext(sim, me).is_faceplanted() {
            let v = sim.entities[me].vel;
            let x_rot = sim.living(me).x_rot;
            if v[1] * v[1] < 0.03f32 as f64 && x_rot != 0.0 {
                // `Mth.rotLerp(0.2F, xRot, 0.0F)`.
                sim.living_mut(me).x_rot = x_rot + 0.2 * wrap_degrees(0.0 - x_rot);
            } else {
                let direction = (v[0] * v[0] + v[2] * v[2]).sqrt();
                let bias = if sim.living(me).jumping && v[1] > 0.0 { 6.5 } else { 1.0 };
                let biased_y = v[1] * bias;
                let len = (direction * direction + biased_y * biased_y).sqrt();
                if len > 1.0E-5f32 as f64 {
                    let rotation =
                        (-biased_y).signum() * (direction / len).acos() * 180.0f32 as f64 / std::f32::consts::PI as f64;
                    sim.living_mut(me).x_rot = rotation as f32;
                }
            }
        }
        if let Some(t) = t
            && sim.distance_to(me, t) <= 2.0
        {
            sim.mob_do_hurt_target(me, t);
        } else if sim.living(me).x_rot > 0.0
            && sim.entities[me].on_ground
            && sim.entities[me].vel[1] as f32 != 0.0
            && sim.id_is(sim.get(sim.entities[me].block_pos()), "minecraft:snow")
        {
            sim.living_mut(me).x_rot = 60.0;
            sim.mob_set_target(me, None);
            set_flag(sim, me, FACEPLANTED, true);
        }
    }
}

/// `Fox.SeekShelterGoal`: under the open sky, in a thunderstorm at once, else by day every 100
/// ticks outside a village, the fox heads for shade.
#[derive(Clone, Debug)]
pub struct SeekShelterGoal {
    pub base: FleeSunGoal,
    interval: i32,
}

impl Goal for SeekShelterGoal {
    goal_basics!("SeekShelterGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if ext(sim, me).is_sleeping() || sim.mob_target(me).is_some() {
            return false;
        }
        let pos = sim.entities[me].block_pos();
        if sim.is_thundering() && sim.can_see_sky(pos) {
            return self.base.set_wanted_pos(sim, me);
        }
        if self.interval > 0 {
            self.interval -= 1;
            return false;
        }
        self.interval = 100;
        bright_outside(sim)
            && sim.can_see_sky(pos)
            && !crate::mob::goals::village::is_village(sim, pos)
            && self.base.set_wanted_pos(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.fox_clear_states(me);
        self.base.start(sim, me);
    }
}

/// `Fox.FoxMeleeAttackGoal`: not while sitting, asleep, crouching or face down.
#[derive(Clone, Debug)]
pub struct FoxMeleeAttackGoal {
    pub base: MeleeAttackGoal,
}

impl Goal for FoxMeleeAttackGoal {
    goal_basics!("FoxMeleeAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        !e.is_sitting() && !e.is_sleeping() && !e.is_crouching() && !e.is_faceplanted() && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, INTERESTED, false);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        self.base.requires_update_every_tick()
    }

    /// `checkAndPerformAttack` only adds the bite sound, which draws nothing.
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Fox.SleepGoal`: still, by day, under cover, with nothing alarming near, after a drawn
/// wait, the fox sleeps.
#[derive(Clone, Debug)]
pub struct SleepGoal {
    countdown: i32,
}

impl SleepGoal {
    fn can_sleep(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.countdown > 0 {
            self.countdown -= 1;
            return false;
        }
        bright_outside(sim) && sim.fox_has_shelter(me) && !sim.fox_alertable(me) && !sim.living(me).in_powder_snow
    }
}

impl Goal for SleepGoal {
    goal_basics!("SleepGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let l = sim.living(me);
        if l.xxa == 0.0 && l.yya == 0.0 && l.zza == 0.0 {
            self.can_sleep(sim, me) || ext(sim, me).is_sleeping()
        } else {
            false
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_sleep(sim, me)
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `Fox.this.random.nextInt(WAIT_TIME_BEFORE_SLEEP)`.
        self.countdown = sim.entities[me].random.next_int(reduced_tick_delay(140));
        sim.fox_clear_states(me);
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, SITTING | CROUCHING | INTERESTED, false);
        sim.living_mut(me).jumping = false;
        set_flag(sim, me, SLEEPING, true);
        sim.mob_nav_stop(me);
        let p = sim.entities[me].pos;
        sim.mob_mut(me).move_control.set_wanted_position(p[0], p[1], p[2], 0.0);
    }
}

/// `Fox.FoxFollowParentGoal`: not while defending; clears the states at the start.
#[derive(Clone, Debug)]
pub struct FoxFollowParentGoal {
    pub base: FollowParentGoal,
}

impl Goal for FoxFollowParentGoal {
    goal_basics!("FoxFollowParentGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !ext(sim, me).is_defending() && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !ext(sim, me).is_defending() && self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.fox_clear_states(me);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Fox.FoxStrollThroughVillageGoal`: only a fox free to move.
#[derive(Clone, Debug)]
pub struct FoxStrollThroughVillageGoal {
    pub base: StrollThroughVillageGoal,
}

fn fox_free(sim: &Sim, me: usize) -> bool {
    let e = ext(sim, me);
    !e.is_sleeping() && !e.is_sitting() && !e.is_defending() && sim.mob_target(me).is_none()
}

impl Goal for FoxStrollThroughVillageGoal {
    goal_basics!("FoxStrollThroughVillageGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && fox_free(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me) && fox_free(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.fox_clear_states(me);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Fox.FoxEatBerriesGoal`: a `MoveToBlockGoal` to ripe sweet berries or glow berries within
/// 12, accepted 2 blocks off, where the fox waits 40 ticks and picks them.
#[derive(Clone, Debug)]
pub struct FoxEatBerriesGoal {
    pub base: MoveToBlock,
    pub ticks_waited: i32,
    reached: bool,
}

impl FoxEatBerriesGoal {
    /// `isValidTarget`.
    fn valid(sim: &Sim, p: Pos) -> bool {
        let s = sim.get(p);
        if sim.id_is(s, "minecraft:sweet_berry_bush") {
            return sim.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).is_some_and(|a| a >= 2);
        }
        // `CaveVines.hasGlowBerries`.
        sim.p.data.get(s, "berries") == Some("true")
            && (sim.id_is(s, "minecraft:cave_vines") || sim.id_is(s, "minecraft:cave_vines_plant"))
    }

    /// `onReachedTarget`.
    fn on_reached_target(&self, sim: &mut Sim, me: usize) {
        if !sim.rule_on("mob_griefing", true) {
            return;
        }
        let pos = self.base.block_pos;
        let s = sim.get(pos);
        if sim.id_is(s, "minecraft:sweet_berry_bush") {
            sim.fox_pick_sweet_berries(me, pos);
        } else if FoxEatBerriesGoal::valid(sim, pos) {
            sim.fox_pick_glow_berry(me, pos);
        }
    }
}

impl Goal for FoxEatBerriesGoal {
    goal_basics!("FoxEatBerriesGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !ext(sim, me).is_sleeping()
            && self.base.can_use(sim, me, FoxEatBerriesGoal::valid, MoveToBlock::default_next_start_tick)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        self.base.can_continue_to_use(sim, &FoxEatBerriesGoal::valid)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.ticks_waited = 0;
        set_flag(sim, me, SITTING, false);
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if self.reached {
            if self.ticks_waited >= 40 {
                self.on_reached_target(sim, me);
            } else {
                self.ticks_waited += 1;
            }
        } else {
            // RANDOM: `Fox.this.random.nextFloat() < 0.05F`, for the sniffing sound.
            sim.entities[me].random.next_float();
        }
        // `MoveToBlockGoal.tick` with `acceptedDistance` 2 and `shouldRecalculatePath` every
        // 100 tries.
        let target = self.base.block_pos.above();
        if !closer_to_center_than(target, sim.entities[me].pos, 2.0) {
            self.reached = false;
            self.base.try_ticks += 1;
            if self.base.try_ticks % 100 == 0 {
                let at = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
                sim.mob_move_to(me, at, self.base.speed_modifier);
            }
        } else {
            self.reached = true;
            self.base.try_ticks -= 1;
        }
    }
}

/// `Fox.FoxSearchForItemsGoal`: with an empty mouth and nothing to fight, now and then the fox
/// goes for an item within 8.
#[derive(Clone, Debug)]
pub struct FoxSearchForItemsGoal;

impl FoxSearchForItemsGoal {
    /// The items within 8 that can be picked up (`ALLOWED_ITEMS`), in the level's order.
    fn items(sim: &Sim, me: usize) -> Vec<usize> {
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        sim.entities_in(&area, |e| {
            e.alive && matches!(e.kind, crate::entity::EntityKind::Item { pickup_delay, .. } if pickup_delay == 0)
        })
    }
}

impl Goal for FoxSearchForItemsGoal {
    goal_basics!("FoxSearchForItemsGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).item(Slot::MainHand).is_some() {
            return false;
        }
        if sim.mob_target(me).is_some() || sim.living(me).last_hurt_by_mob.is_some() {
            return false;
        }
        if !sim.fox_can_move(me) {
            return false;
        }
        // RANDOM: `Fox.this.getRandom().nextInt(reducedTickDelay(10)) != 0`.
        if sim.entities[me].random.next_int(reduced_tick_delay(10)) != 0 {
            return false;
        }
        !FoxSearchForItemsGoal::items(sim, me).is_empty() && sim.living(me).item(Slot::MainHand).is_none()
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(&j) = FoxSearchForItemsGoal::items(sim, me).first() {
            sim.mob_move_to_entity(me, j, 1.2f32 as f64);
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let items = FoxSearchForItemsGoal::items(sim, me);
        if sim.living(me).item(Slot::MainHand).is_none()
            && let Some(&j) = items.first()
        {
            sim.mob_move_to_entity(me, j, 1.2f32 as f64);
        }
    }
}

/// `Fox.FoxLookAtPlayerGoal`: not while face down or interested.
#[derive(Clone, Debug)]
pub struct FoxLookAtPlayerGoal {
    pub base: LookAtPlayerGoal,
}

impl Goal for FoxLookAtPlayerGoal {
    goal_basics!("FoxLookAtPlayerGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && !ext(sim, me).is_faceplanted() && !ext(sim, me).is_interested()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me) && !ext(sim, me).is_faceplanted() && !ext(sim, me).is_interested()
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Fox.PerchAndSearchGoal`: now and then, idle and unalarmed, the fox sits and looks about
/// two to four times.
#[derive(Clone, Debug)]
pub struct PerchAndSearchGoal {
    rel_x: f64,
    rel_z: f64,
    look_time: i32,
    looks_remaining: i32,
}

impl PerchAndSearchGoal {
    /// `resetLook`.
    fn reset_look(&mut self, sim: &mut Sim, me: usize) {
        let r = &mut sim.entities[me].random;
        // RANDOM: `(Math.PI * 2) * Fox.this.getRandom().nextDouble()`.
        let rnd = std::f64::consts::TAU * r.next_double();
        self.rel_x = rnd.cos();
        self.rel_z = rnd.sin();
        // RANDOM: `this.adjustedTickDelay(80 + Fox.this.getRandom().nextInt(20))`.
        self.look_time = adjusted_tick_delay(false, 80 + r.next_int(20));
    }
}

impl Goal for PerchAndSearchGoal {
    goal_basics!("PerchAndSearchGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).last_hurt_by_mob.is_some() {
            return false;
        }
        // RANDOM: `Fox.this.getRandom().nextFloat() < 0.02F`.
        if sim.entities[me].random.next_float() >= 0.02 {
            return false;
        }
        let e = ext(sim, me);
        if e.is_sleeping() || sim.mob_target(me).is_some() || !sim.mob_nav_done(me) {
            return false;
        }
        !sim.fox_alertable(me) && !ext(sim, me).is_pouncing() && !ext(sim, me).is_crouching()
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.looks_remaining > 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.reset_look(sim, me);
        // RANDOM: `2 + Fox.this.getRandom().nextInt(3)`.
        self.looks_remaining = 2 + sim.entities[me].random.next_int(3);
        set_flag(sim, me, SITTING, true);
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        set_flag(sim, me, SITTING, false);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.look_time -= 1;
        if self.look_time <= 0 {
            self.looks_remaining -= 1;
            self.reset_look(sim, me);
        }
        let p = sim.entities[me].pos;
        let at = [p[0] + self.rel_x, sim.eye_y(me), p[2] + self.rel_z];
        let (y, x) = (sim.mob_max_head_y_rot(me), sim.mob_max_head_x_rot(me));
        sim.mob_mut(me).look.set_look_at(at, y, x);
    }
}

/// `Fox.DefendTrustedTargetGoal`: targets whatever last hurt a player the fox trusts, once per
/// hurt, defending meanwhile.
#[derive(Clone, Debug)]
pub struct DefendTrustedTargetGoal {
    pub base: NearestAttackableTargetGoal,
    trusted_last_hurt_by: Option<u64>,
    trusted_last_hurt: Option<u64>,
    timestamp: u32,
}

impl Goal for DefendTrustedTargetGoal {
    goal_basics!("DefendTrustedTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `this.mob.getRandom().nextInt(this.randomInterval) != 0`.
        let interval = self.base.random_interval;
        if interval > 0 && sim.entities[me].random.next_int(interval) != 0 {
            return false;
        }
        for t in ext(sim, me).trusted.into_iter().flatten() {
            let Some(j) = sim.index_of(t).filter(|&j| sim.is_living(j)) else { continue };
            self.trusted_last_hurt = Some(t);
            let by = sim.living(j).last_hurt_by_mob;
            self.trusted_last_hurt_by = by;
            let ts = sim.living(j).last_hurt_by_mob_time;
            let c = self.base.conditions(sim, me);
            let by = by.and_then(|u| sim.index_of(u));
            return ts != self.timestamp && self.base.base.can_attack(sim, me, by, &c);
        }
        false
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let by = self.trusted_last_hurt_by.and_then(|u| sim.index_of(u));
        sim.mob_set_target(me, by);
        self.base.target = self.trusted_last_hurt_by;
        if let Some(j) = self.trusted_last_hurt.and_then(|u| sim.index_of(u)) {
            self.timestamp = sim.living(j).last_hurt_by_mob_time;
        }
        set_flag(sim, me, DEFENDING, true);
        set_flag(sim, me, SLEEPING, false);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

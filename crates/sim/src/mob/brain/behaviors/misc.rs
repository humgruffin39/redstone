//! General behaviors: `EraseMemoryIf`, `CopyMemoryWithExpiry`, `SetLookAndInteract`,
//! `InteractWith`, `GoToWantedItem`, `Mount`, `DismountOrSkipMounting`, `TriggerGate`,
//! `BecomePassiveIfMemoryPresent`, `SetEntityLookTarget`, `SetWalkTargetAwayFrom`,
//! `StayCloseToTarget`, `GoToTargetLocation`, `BehaviorBuilder.triggerIf` and `sequence`; and
//! `MobCategory`, which `SetEntityLookTarget` can filter by.

use super::idle::sample;
use crate::Sim;
use crate::entity::EntityKind;
use crate::mob::brain::behavior::{BehaviorControl, OneShot, Status, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, WalkTarget};
use crate::random::LegacyRandom;

/// `MobCategory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobCategory {
    Monster,
    Creature,
    Ambient,
    Axolotls,
    UndergroundWaterCreature,
    WaterCreature,
    WaterAmbient,
    Misc,
}

/// `EntityType.getCategory()`, from `EntityTypes`' builders (every type not listed is `MISC`).
pub fn mob_category(id: &str) -> MobCategory {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    const CREATURE: &[&str] = &[
        "allay", "armadillo", "bee", "camel", "cat", "chicken", "cow", "donkey", "fox", "frog", "goat",
        "happy_ghast", "horse", "llama", "mooshroom", "mule", "ocelot", "panda", "parrot", "pig", "polar_bear",
        "rabbit", "sheep", "skeleton_horse", "sniffer", "strider", "tadpole", "trader_llama", "turtle",
        "wandering_trader", "wolf",
    ];
    const MONSTER: &[&str] = &[
        "blaze", "bogged", "breeze", "camel_husk", "cave_spider", "creaking", "creeper", "drowned",
        "elder_guardian", "ender_dragon", "enderman", "endermite", "evoker", "frostbite", "ghast", "giant", "guardian", "hoglin",
        "husk", "illusioner", "magma_cube", "parched", "phantom", "piglin", "piglin_brute", "pillager", "ravager",
        "shulker", "silverfish", "skeleton", "slime", "spider", "stray", "sulfur_cube", "vex", "vindicator",
        "warden", "witch", "wither", "wither_skeleton", "zoglin", "zombie", "zombie_horse", "zombie_nautilus",
        "zombie_villager", "zombified_piglin",
    ];
    if CREATURE.contains(&name) {
        MobCategory::Creature
    } else if MONSTER.contains(&name) {
        MobCategory::Monster
    } else {
        match name {
            "axolotl" => MobCategory::Axolotls,
            "bat" => MobCategory::Ambient,
            "cod" | "pufferfish" | "salmon" | "tropical_fish" => MobCategory::WaterAmbient,
            "dolphin" | "nautilus" | "squid" => MobCategory::WaterCreature,
            "glow_squid" => MobCategory::UndergroundWaterCreature,
            _ => MobCategory::Misc,
        }
    }
}

/// `EraseMemoryIf`: erases a memory that is present when a test of the mob passes.
#[derive(Clone, Debug)]
pub struct EraseMemoryIf {
    pub predicate: fn(&mut Sim, usize) -> bool,
    pub memory: Memory,
}

/// `EraseMemoryIf.create(predicate, memoryType)`.
pub fn erase_memory_if(predicate: fn(&mut Sim, usize) -> bool, memory: Memory) -> Box<dyn BehaviorControl> {
    OneShot::boxed(EraseMemoryIf { predicate, memory })
}

impl Trigger for EraseMemoryIf {
    fn name(&self) -> &'static str {
        "EraseMemoryIf"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).has_memory(self.memory) || !(self.predicate)(sim, me) {
            return false;
        }
        sim.brain_mut(me).erase(self.memory);
        true
    }
}

/// `CopyMemoryWithExpiry`: copies a memory into an absent one for a drawn time.
#[derive(Clone, Debug)]
pub struct CopyMemoryWithExpiry {
    pub copy_if: fn(&mut Sim, usize) -> bool,
    pub source: Memory,
    pub target: Memory,
    /// `durationOfCopy`, a `UniformInt` (both ends included).
    pub duration: (i32, i32),
}

/// `CopyMemoryWithExpiry.create(copyIfTrue, sourceMemory, targetMemory, durationOfCopy)`.
pub fn copy_memory_with_expiry(
    copy_if: fn(&mut Sim, usize) -> bool,
    source: Memory,
    target: Memory,
    duration: (i32, i32),
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(CopyMemoryWithExpiry { copy_if, source, target, duration })
}

impl Trigger for CopyMemoryWithExpiry {
    fn name(&self) -> &'static str {
        "CopyMemoryWithExpiry"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.source, self.target]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(self.source, MemoryStatus::ValuePresent), (self.target, MemoryStatus::ValueAbsent)];
        if !sim.brain(me).check_all(&conds) || !(self.copy_if)(sim, me) {
            return false;
        }
        let Some(v) = sim.brain(me).get(self.source).cloned() else { return false };
        // RANDOM: `durationOfCopy.sample(level.getRandom())`.
        let ttl = sample(&mut sim.random, self.duration.0, self.duration.1);
        sim.brain_mut(me).set_with_expiry(self.target, v, ttl as i64);
        true
    }
}

/// `SetLookAndInteract`: looks at and takes as its interaction target the nearest visible
/// entity of a type within a range.
#[derive(Clone, Debug)]
pub struct SetLookAndInteract {
    pub type_id: &'static str,
    pub range_sqr: i32,
}

/// `SetLookAndInteract.create(type, interactionRange)`.
pub fn set_look_and_interact(type_id: &'static str, range: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetLookAndInteract { type_id, range_sqr: range * range })
}

impl Trigger for SetLookAndInteract {
    fn name(&self) -> &'static str {
        "SetLookAndInteract"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::InteractionTarget, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::InteractionTarget, MemoryStatus::ValueAbsent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let (ty, r) = (self.type_id, self.range_sqr as f64);
        let Some(j) = sim.visible_find_closest(me, |s, j| s.dist_sqr_between(j, me) <= r && s.entity_type_id(j) == ty)
        else {
            return false;
        };
        let uid = sim.entities[j].uid;
        let b = sim.brain_mut(me);
        b.set(Memory::InteractionTarget, MemoryValue::Entity(uid));
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        true
    }
}

/// `InteractWith`: when a visible entity of a type that passes the target filter is about,
/// walks to the nearest such within range, remembering it in a memory.
#[derive(Clone, Debug)]
pub struct InteractWith {
    pub type_id: &'static str,
    pub range_sqr: i32,
    pub self_filter: fn(&mut Sim, usize) -> bool,
    pub target_filter: fn(&mut Sim, usize) -> bool,
    pub memory: Memory,
    pub speed: f32,
    pub stop_distance: i32,
}

/// `InteractWith.of(type, interactionRange, selfFilter, targetFilter, interactionTarget,
/// speedModifier, stopDistance)`.
pub fn interact_with(
    type_id: &'static str,
    range: i32,
    self_filter: fn(&mut Sim, usize) -> bool,
    target_filter: fn(&mut Sim, usize) -> bool,
    memory: Memory,
    speed: f32,
    stop_distance: i32,
) -> Box<dyn BehaviorControl> {
    let range_sqr = range * range;
    OneShot::boxed(InteractWith { type_id, range_sqr, self_filter, target_filter, memory, speed, stop_distance })
}

/// `InteractWith.of(type, interactionRange, interactionTarget, speedModifier, stopDistance)`.
pub fn interact_with_type(
    type_id: &'static str,
    range: i32,
    memory: Memory,
    speed: f32,
    stop_distance: i32,
) -> Box<dyn BehaviorControl> {
    interact_with(type_id, range, |_, _| true, |_, _| true, memory, speed, stop_distance)
}

impl Trigger for InteractWith {
    fn name(&self) -> &'static str {
        "InteractWith"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory, Memory::LookTarget, Memory::WalkTarget, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (self.memory, MemoryStatus::Registered),
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let (ty, tf) = (self.type_id, self.target_filter);
        let valid = move |s: &mut Sim, j: usize| s.entity_type_id(j) == ty && tf(s, j);
        // `selfFilter.test(body) && entities.contains(isTargetValid)`.
        if !(self.self_filter)(sim, me) || sim.visible_find_closest(me, valid).is_none() {
            return false;
        }
        let r = self.range_sqr as f64;
        if let Some(j) = sim.visible_find_closest(me, |s, j| s.dist_sqr_between(j, me) <= r && valid(s, j)) {
            let uid = sim.entities[j].uid;
            let w = WalkTarget { target: PositionTracker::entity(uid, false), speed: self.speed, close_enough: self.stop_distance };
            let b = sim.brain_mut(me);
            b.set(self.memory, MemoryValue::Entity(uid));
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
            b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
        true
    }
}

/// `GoToWantedItem`: walks to the wanted item it saw, when near enough and not cooling down.
#[derive(Clone, Debug)]
pub struct GoToWantedItem {
    pub predicate: fn(&mut Sim, usize) -> bool,
    pub speed: f32,
    pub interrupt_ongoing_walk: bool,
    pub max_dist: i32,
}

/// `GoToWantedItem.create(predicate, speedModifier, interruptOngoingWalk, maxDistToWalk)`.
pub fn go_to_wanted_item(
    predicate: fn(&mut Sim, usize) -> bool,
    speed: f32,
    interrupt_ongoing_walk: bool,
    max_dist: i32,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(GoToWantedItem { predicate, speed, interrupt_ongoing_walk, max_dist })
}

impl Trigger for GoToWantedItem {
    fn name(&self) -> &'static str {
        "GoToWantedItem"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::WalkTarget, Memory::NearestVisibleWantedItem, Memory::ItemPickupCooldownTicks]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let walk = if self.interrupt_ongoing_walk { MemoryStatus::Registered } else { MemoryStatus::ValueAbsent };
        let conds = [
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::WalkTarget, walk),
            (Memory::NearestVisibleWantedItem, MemoryStatus::ValuePresent),
            (Memory::ItemPickupCooldownTicks, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(item) = sim.brain_entity(me, Memory::NearestVisibleWantedItem) else { return false };
        if sim.brain(me).has_memory(Memory::ItemPickupCooldownTicks)
            || !(self.predicate)(sim, me)
            || !sim.closer_than(item, me, self.max_dist as f64)
            || !sim.world_border().contains_block(sim.entities[item].block_pos())
            || !sim.mob_kind(me).can_pick_up_loot(sim, me)
        {
            return false;
        }
        let uid = sim.entities[item].uid;
        let w = WalkTarget { target: PositionTracker::entity(uid, false), speed: self.speed, close_enough: 0 };
        let b = sim.brain_mut(me);
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        true
    }
}

/// `Mount`: walks to its ride target, and gets on within a block.
#[derive(Clone, Debug)]
pub struct Mount {
    pub speed: f32,
}

/// `Mount.create(speedModifier)`.
pub fn mount(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(Mount { speed })
}

impl Trigger for Mount {
    fn name(&self) -> &'static str {
        "Mount"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::WalkTarget, Memory::RideTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::RideTarget, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) || sim.entities[me].vehicle.is_some() {
            return false;
        }
        let Some(v) = sim.brain_entity(me, Memory::RideTarget) else { return false };
        if sim.closer_than(v, me, 1.0) {
            sim.entity_start_riding(me, v, false);
        } else {
            let uid = sim.entities[v].uid;
            let w = WalkTarget { target: PositionTracker::entity(uid, false), speed: self.speed, close_enough: 1 };
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
            b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
        true
    }
}

/// `DismountOrSkipMounting`: gets off (and forgets the ride target) when the vehicle is dead,
/// too far, or the test says not to ride it.
#[derive(Clone, Debug)]
pub struct DismountOrSkipMounting {
    pub max_walk_dist: i32,
    /// `dontRideIf`: given the simulator, the mob and the vehicle.
    pub dont_ride_if: fn(&mut Sim, usize, usize) -> bool,
}

/// `DismountOrSkipMounting.create(maxWalkDistToRideTarget, dontRideIf)`.
pub fn dismount_or_skip_mounting(max_walk_dist: i32, dont_ride_if: fn(&mut Sim, usize, usize) -> bool) -> Box<dyn BehaviorControl> {
    OneShot::boxed(DismountOrSkipMounting { max_walk_dist, dont_ride_if })
}

impl Trigger for DismountOrSkipMounting {
    fn name(&self) -> &'static str {
        "DismountOrSkipMounting"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::RideTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::RideTarget, MemoryStatus::Registered) {
            return false;
        }
        let current = sim.entities[me].vehicle.and_then(|u| sim.index_of(u));
        let target_uid = sim.brain(me).get_entity(Memory::RideTarget);
        if current.is_none() && target_uid.is_none() {
            return false;
        }
        // A remembered vehicle that is gone is not alive, so not valid.
        let vehicle = current.or_else(|| target_uid.and_then(|u| sim.index_of(u)));
        if let Some(v) = vehicle
            && sim.is_alive(v)
            && sim.closer_than(v, me, self.max_walk_dist as f64)
            && !(self.dont_ride_if)(sim, me, v)
        {
            return false;
        }
        sim.entity_stop_riding(me);
        sim.brain_mut(me).erase(Memory::RideTarget);
        true
    }
}

/// `TriggerGate`: runs its triggers (all, or until one fires), in a weighted shuffled order or
/// as given. Its `ShufflingList` draws from its own `RandomSource.create()`, which the game
/// seeds uniquely; the simulator seeds it as it seeds entities.
#[derive(Clone, Debug)]
pub struct TriggerGate {
    entries: Vec<(Box<dyn BehaviorControl>, i32, f64)>,
    shuffled: bool,
    run_one: bool,
    random: LegacyRandom,
}

/// `TriggerGate.triggerGate(weightedTriggers, orderPolicy, runningPolicy)`: each trigger is a
/// [`OneShot`] (as the other constructors here give), which is stopped again at once.
pub fn trigger_gate(
    sim: &mut Sim,
    triggers: Vec<(Box<dyn BehaviorControl>, i32)>,
    shuffled: bool,
    run_one: bool,
) -> Box<dyn BehaviorControl> {
    // `RandomSource.create()`: see the type's documentation.
    let random = LegacyRandom::new(sim.entity_seeds.next_long());
    let entries = triggers.into_iter().map(|(b, w)| (b, w, 0.0)).collect();
    OneShot::boxed(TriggerGate { entries, shuffled, run_one, random })
}

/// `TriggerGate.triggerOneShuffled(weightedTriggers)`.
pub fn trigger_one_shuffled(sim: &mut Sim, triggers: Vec<(Box<dyn BehaviorControl>, i32)>) -> Box<dyn BehaviorControl> {
    trigger_gate(sim, triggers, true, true)
}

impl Trigger for TriggerGate {
    fn name(&self) -> &'static str {
        "TriggerGate"
    }

    fn memories(&self) -> Vec<Memory> {
        self.entries.iter().flat_map(|(b, _, _)| b.required_memories()).collect()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if self.shuffled {
            for e in &mut self.entries {
                // RANDOM: `this.random.nextFloat()` on the list's own generator, which the game
                // seeds uniquely: the simulator cannot know it.
                let r = self.random.next_float();
                e.2 = -(r as f64).powf((1.0f32 / e.1 as f32) as f64);
            }
            self.entries.sort_by(|a, b| a.2.total_cmp(&b.2));
            let p = sim.entities[me].block_pos();
            sim.note(p, "a mob picks among triggers in an order drawn from a generator the game seeds uniquely");
        }
        for (b, _, _) in &mut self.entries {
            let fired = b.try_start(sim, me, time);
            if b.status() == Status::Running {
                b.do_stop(sim, me, time);
            }
            if fired && self.run_one {
                break;
            }
        }
        true
    }
}

/// `BecomePassiveIfMemoryPresent`: while a memory is present, forgets the attack target and
/// stays pacified for a while.
#[derive(Clone, Debug)]
pub struct BecomePassiveIfMemoryPresent {
    pub pacifying: Memory,
    pub duration: i32,
}

/// `BecomePassiveIfMemoryPresent.create(pacifyingMemory, pacifyDuration)`.
pub fn become_passive_if_memory_present(pacifying: Memory, duration: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(BecomePassiveIfMemoryPresent { pacifying, duration })
}

impl Trigger for BecomePassiveIfMemoryPresent {
    fn name(&self) -> &'static str {
        "BecomePassiveIfMemoryPresent"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::Pacified, self.pacifying]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::Registered),
            (Memory::Pacified, MemoryStatus::ValueAbsent),
            (self.pacifying, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let b = sim.brain_mut(me);
        b.set_with_expiry(Memory::Pacified, MemoryValue::Bool(true), self.duration as i64);
        b.erase(Memory::AttackTarget);
        true
    }
}

/// What `SetEntityLookTarget` looks for.
#[derive(Clone, Copy, Debug)]
pub enum LookFilter {
    /// `create(maxDist)`.
    Any,
    /// `create(EntityType, maxDist)`.
    Type(&'static str),
    /// `create(MobCategory, maxDist)`.
    Category(MobCategory),
    /// `create(Predicate, maxDist)`: a test of the other entity.
    Pred(fn(&Sim, usize) -> bool),
    /// `create(Predicate, maxDist)` with a predicate that knows the looker: a test of the
    /// looker and the other entity.
    PredOf(fn(&Sim, usize, usize) -> bool),
}

/// `SetEntityLookTarget`: looks at the nearest visible entity that passes the filter, within a
/// distance and not riding it.
#[derive(Clone, Debug)]
pub struct SetEntityLookTarget {
    pub filter: LookFilter,
    pub max_dist_sqr: f32,
}

/// `SetEntityLookTarget.create(...)`.
pub fn set_entity_look_target(filter: LookFilter, max_dist: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetEntityLookTarget { filter, max_dist_sqr: max_dist * max_dist })
}

impl Trigger for SetEntityLookTarget {
    fn name(&self) -> &'static str {
        "SetEntityLookTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::NearestVisibleLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::LookTarget, MemoryStatus::ValueAbsent),
            (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let (f, max) = (self.filter, self.max_dist_sqr as f64);
        let target = sim.visible_find_closest(me, |s, j| {
            let pass = match f {
                LookFilter::Any => true,
                LookFilter::Type(t) => s.entity_type_id(j) == t,
                LookFilter::Category(c) => mob_category(&s.entity_type_id(j)) == c,
                LookFilter::Pred(p) => p(s, j),
                LookFilter::PredOf(p) => p(s, me, j),
            };
            let uid = s.entities[j].uid;
            pass && s.dist_sqr_between(j, me) <= max && !s.entities[me].passengers.contains(&uid)
        });
        let Some(j) = target else { return false };
        let uid = sim.entities[j].uid;
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        true
    }
}

/// `SetWalkTargetAwayFrom`: flees a remembered block (`pos`, from its bottom center) or entity
/// (`entity`) that is too near, trying ten spots `LandRandomPos.getPosAway(body, 16, 7, ...)`.
#[derive(Clone, Debug)]
pub struct SetWalkTargetAwayFrom {
    pub memory: Memory,
    pub speed: f32,
    pub desired_distance: i32,
    pub interrupt_current_walk: bool,
}

/// `SetWalkTargetAwayFrom.pos` or `.entity`, by what the memory holds.
pub fn set_walk_target_away_from(
    memory: Memory,
    speed: f32,
    desired_distance: i32,
    interrupt_current_walk: bool,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetWalkTargetAwayFrom { memory, speed, desired_distance, interrupt_current_walk })
}

impl Trigger for SetWalkTargetAwayFrom {
    fn name(&self) -> &'static str {
        "SetWalkTargetAwayFrom"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::WalkTarget, MemoryStatus::Registered), (self.memory, MemoryStatus::ValuePresent)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let target = sim.brain(me).walk_target().cloned();
        if target.is_some() && !self.interrupt_current_walk {
            return false;
        }
        let body = sim.entities[me].pos;
        let avoid = match sim.brain(me).get(self.memory) {
            Some(MemoryValue::Pos(p)) => [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5],
            Some(MemoryValue::Entity(u)) => match sim.index_of(*u) {
                Some(j) => sim.entities[j].pos,
                None => return false,
            },
            _ => return false,
        };
        let d = [avoid[0] - body[0], avoid[1] - body[1], avoid[2] - body[2]];
        let dd = self.desired_distance as f64;
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= dd * dd {
            return false;
        }
        if let Some(t) = &target
            && t.speed == self.speed
        {
            let c = t.target.current_position(sim);
            let cur = [c[0] - body[0], c[1] - body[1], c[2] - body[2]];
            if cur[0] * d[0] + cur[1] * d[1] + cur[2] * d[2] < 0.0 {
                return false;
            }
        }
        for _ in 0..10 {
            // RANDOM: `LandRandomPos.getPosAway(body, 16, 7, avoidPosition)`, from the mob's
            // generator.
            if let Some(p) = sim.mob_land_random_pos_away(me, 16, 7, avoid) {
                sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget::to_point(p, self.speed, 0)));
                break;
            }
        }
        true
    }
}

/// `StayCloseToTarget`: walks back to a target that is too far.
#[derive(Clone, Debug)]
pub struct StayCloseToTarget {
    /// `targetPositionGetter`.
    pub target: fn(&mut Sim, usize) -> Option<PositionTracker>,
    /// `shouldRunPredicate`.
    pub should_run: fn(&mut Sim, usize) -> bool,
    pub close_enough: i32,
    pub too_far: i32,
    pub speed: f32,
}

/// `StayCloseToTarget.create(targetPositionGetter, shouldRunPredicate, closeEnough, tooFar,
/// speedModifier)`.
pub fn stay_close_to_target(
    target: fn(&mut Sim, usize) -> Option<PositionTracker>,
    should_run: fn(&mut Sim, usize) -> bool,
    close_enough: i32,
    too_far: i32,
    speed: f32,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StayCloseToTarget { target, should_run, close_enough, too_far, speed })
}

impl Trigger for StayCloseToTarget {
    fn name(&self) -> &'static str {
        "StayCloseToTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::LookTarget, MemoryStatus::Registered), (Memory::WalkTarget, MemoryStatus::Registered)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(t) = (self.target)(sim, me) else { return false };
        if !(self.should_run)(sim, me) {
            return false;
        }
        let at = t.current_position(sim);
        let body = sim.entities[me].pos;
        let d = [at[0] - body[0], at[1] - body[1], at[2] - body[2]];
        let far = self.too_far as f64;
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < far * far {
            return false;
        }
        let w = WalkTarget { target: t.clone(), speed: self.speed, close_enough: self.close_enough };
        let b = sim.brain_mut(me);
        b.set(Memory::LookTarget, MemoryValue::Look(t));
        b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        true
    }
}

/// `BehaviorBuilder.triggerIf(predicate)`, or `triggerIf(predicate, behavior)` (which is
/// `sequence(triggerIf(predicate), behavior)`): fires when the test of the mob passes and, with
/// a behavior, when that fires too. The behavior is a [`OneShot`], stopped again at once.
#[derive(Clone, Debug)]
pub struct TriggerIf {
    pub predicate: fn(&mut Sim, usize) -> bool,
    pub then: Option<Box<dyn BehaviorControl>>,
}

/// `BehaviorBuilder.triggerIf(predicate, behavior)`; `None` for `triggerIf(predicate)` alone.
pub fn trigger_if(
    predicate: fn(&mut Sim, usize) -> bool,
    then: Option<Box<dyn BehaviorControl>>,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(TriggerIf { predicate, then })
}

impl Trigger for TriggerIf {
    fn name(&self) -> &'static str {
        self.then.as_ref().map_or("TriggerIf", |b| b.name())
    }

    fn memories(&self) -> Vec<Memory> {
        self.then.as_ref().map(|b| b.required_memories()).unwrap_or_default()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !(self.predicate)(sim, me) {
            return false;
        }
        let Some(b) = self.then.as_mut() else { return true };
        let fired = b.try_start(sim, me, time);
        if b.status() == Status::Running {
            b.do_stop(sim, me, time);
        }
        fired
    }
}

/// `GoToTargetLocation`: with no attack or walk target, walks near a remembered block (one
/// beside it drawn at random) until within the distance.
#[derive(Clone, Debug)]
pub struct GoToTargetLocation {
    pub memory: Memory,
    pub close_enough: i32,
    pub speed: f32,
}

/// `GoToTargetLocation.create(locationMemory, closeEnoughDist, speedModifier)`.
pub fn go_to_target_location(memory: Memory, close_enough: i32, speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(GoToTargetLocation { memory, close_enough, speed })
}

impl Trigger for GoToTargetLocation {
    fn name(&self) -> &'static str {
        "GoToTargetLocation"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory, Memory::AttackTarget, Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (self.memory, MemoryStatus::ValuePresent),
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::LookTarget, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(at) = sim.brain(me).get_pos(self.memory) else { return false };
        let body = sim.entities[me].block_pos();
        // `Vec3i.closerThan(other, distance)`: the squared distance between the blocks.
        let (dx, dy, dz) = ((at.x - body.x) as f64, (at.y - body.y) as f64, (at.z - body.z) as f64);
        let d = self.close_enough as f64;
        if dx * dx + dy * dy + dz * dz >= d * d {
            // RANDOM: `getNearbyPos`: `random.nextInt(3) - 1` for x, then for z, on
            // `level.getRandom()`.
            let ox = sim.random.next_int(3) - 1;
            let oz = sim.random.next_int(3) - 1;
            let p = rdk_core::Pos::new(at.x + ox, at.y, at.z + oz);
            // `setWalkAndLookTargetMemories(body, pos, speed, closeEnough)`.
            let t = PositionTracker::block(p);
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(t.clone()));
            let w = WalkTarget { target: t, speed: self.speed, close_enough: self.close_enough };
            b.set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
        true
    }
}

impl Sim {
    /// Whether entity `i` is an item entity.
    pub fn is_item_entity(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Item { .. })
    }
}

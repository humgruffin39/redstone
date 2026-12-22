//! `Brain`: memories, sensors, activities and behaviors, as brain-driven mobs (armadillos,
//! villagers, piglins...) use them instead of goal selectors.
//!
//! - `memory.rs`: `MemoryModuleType` ([`Memory`]), `MemorySlot` and the remembered values.
//! - `sensor.rs`: `Sensor` and the sensors, and `NearestVisibleLivingEntities`' tests.
//! - `behavior.rs`: `BehaviorControl`, `Behavior`, `OneShot`, `GateBehavior` (`RunOne`) and
//!   `DoNothing`.
//! - `codec.rs`: `Brain.Packed.CODEC`, what a brain saves.
//! - `behaviors/`: the common behaviors (`Swim`, `AnimalPanic`, `MoveToTargetSink`...).
//!
//! A kind's `make_brain` builds a [`Brain`]: its behaviors first (a `RunOne` takes its own
//! generator's seed then, as `RandomSource.create()` does), then [`Brain::add_sensor`] for each
//! sensor in order (each draws its start delay from the entity's generator, as the `Brain`
//! constructor does), then [`Brain::add_activity`] for each activity, then [`Brain::finish`].
//! Its `custom_server_ai_step` calls [`Sim::brain_tick`] and updates the activities.
//!
//! While a brain ticks, its sensors and behaviors are taken out of it so that they can work on
//! the [`Sim`]; its memories and activities stay, so other code (and other mobs) see them.

pub mod behavior;
pub mod behaviors;
mod codec;
pub mod memory;
pub mod sensor;
pub mod sensors;

pub use behavior::{
    Behavior, BehaviorControl, DoNothing, GateBehavior, OneShot, OrderPolicy, RunningPolicy, Status, Task, Trigger,
    run_one,
};
pub use memory::{HurtBy, Memory, MemoryStatus, MemoryValue, NearestVisible, PositionTracker, Slot, WalkTarget};
pub use sensor::{AdultSensor, HurtBySensor, MobSensor, NearestLivingEntitySensor, Sensor, SensorSlot, TemptingSensor};

use super::util::{java_hash_order, java_string_hash};
use crate::Sim;
use crate::entity::EntityKind;
use crate::random::LegacyRandom;
use std::collections::BTreeMap;

/// `Activity`: hashed by name, so `HashMap`s and `HashSet`s of activities iterate in an order
/// [`java_hash_order`] gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Activity {
    Core,
    Idle,
    Work,
    Play,
    Rest,
    Meet,
    Panic,
    Raid,
    PreRaid,
    Hide,
    Fight,
    Celebrate,
    AdmireItem,
    Avoid,
    Ride,
    PlayDead,
    LongJump,
    Ram,
    Tongue,
    Swim,
    LaySpawn,
    Sniff,
    Investigate,
    Roar,
    Emerge,
    Dig,
}

impl Activity {
    /// `getName`.
    pub fn name(self) -> &'static str {
        match self {
            Activity::Core => "core",
            Activity::Idle => "idle",
            Activity::Work => "work",
            Activity::Play => "play",
            Activity::Rest => "rest",
            Activity::Meet => "meet",
            Activity::Panic => "panic",
            Activity::Raid => "raid",
            Activity::PreRaid => "pre_raid",
            Activity::Hide => "hide",
            Activity::Fight => "fight",
            Activity::Celebrate => "celebrate",
            Activity::AdmireItem => "admire_item",
            Activity::Avoid => "avoid",
            Activity::Ride => "ride",
            Activity::PlayDead => "play_dead",
            Activity::LongJump => "long_jump",
            Activity::Ram => "ram",
            Activity::Tongue => "tongue",
            Activity::Swim => "swim",
            Activity::LaySpawn => "lay_spawn",
            Activity::Sniff => "sniff",
            Activity::Investigate => "investigate",
            Activity::Roar => "roar",
            Activity::Emerge => "emerge",
            Activity::Dig => "dig",
        }
    }

    /// `hashCode`: the name's.
    pub fn hash_code(self) -> i32 {
        java_string_hash(self.name())
    }
}

/// The activities in a `HashSet` or a `HashMap`'s key set, given in insertion order, in the order
/// Java iterates them.
fn hash_ordered(acts: &[Activity]) -> Vec<Activity> {
    let hashes: Vec<i32> = acts.iter().map(|a| a.hash_code()).collect();
    java_hash_order(&hashes).into_iter().map(|k| acts[k]).collect()
}

/// The behaviors one activity has at one priority (`Set<BehaviorControl>`, a `LinkedHashSet`).
#[derive(Clone, Debug)]
pub struct BehaviorGroup {
    pub activity: Activity,
    pub behaviors: Vec<Box<dyn BehaviorControl>>,
}

/// `Brain`.
#[derive(Clone, Debug)]
pub struct Brain {
    /// `memories`: a slot for each registered memory, `None` for the unregistered.
    memories: Vec<Option<Slot>>,
    /// `sensors`, in the order given.
    pub(crate) sensors: Vec<SensorSlot>,
    /// `availableBehaviorsByPriority`: by priority, then by activity in the order the inner
    /// `HashMap` iterates.
    pub(crate) behaviors: BTreeMap<i32, Vec<BehaviorGroup>>,
    /// `activityRequirements`.
    requirements: Vec<(Activity, Vec<(Memory, MemoryStatus)>)>,
    /// `activityMemoriesToEraseWhenStopped`.
    erase_when_stopped: Vec<(Activity, Vec<Memory>)>,
    /// `coreActivities`.
    core: Vec<Activity>,
    /// `activeActivities`, in insertion order (a `HashSet`: iterate with [`Brain::active`]).
    active: Vec<Activity>,
    /// `defaultActivity`.
    default_activity: Activity,
    /// When a sensor of this brain last ranged the sensors' shared targeting conditions, and to
    /// what follow range (`Sensor.updateTargetingConditionRanges`).
    pub(crate) sensor_stamp: Option<(u64, f64)>,
    /// `getLastDamageSource().getEntity()` as of the last hurt, which `LivingEntity` keeps on the
    /// source itself.
    pub(crate) last_damage_entity: Option<u64>,
    /// `schedule`: the environment attribute naming the activity of the time of day.
    schedule: Option<Schedule>,
    /// `lastScheduleUpdate`.
    last_schedule_update: i64,
    /// Whether [`Sim::brain_tick`] has its sensors and behaviors out.
    ticking: bool,
    /// Set on a brain made while the brain it replaced was ticking: the old brain's active
    /// activities, which the rest of the old brain's tick goes by.
    replaced_active: Option<Vec<Activity>>,
}

/// The environment attributes a brain's schedule can follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    /// `EnvironmentAttributes.VILLAGER_ACTIVITY`.
    Villager,
    /// `EnvironmentAttributes.BABY_VILLAGER_ACTIVITY`.
    BabyVillager,
}

/// `Brain.Packed`: the memories that can be saved, with their times to live.
pub type PackedBrain = Vec<(Memory, MemoryValue, i64)>;

impl Default for Brain {
    fn default() -> Brain {
        Brain::new()
    }
}

impl Brain {
    /// An empty brain whose default activity is `IDLE`, to fill and then [`finish`](Self::finish).
    pub fn new() -> Brain {
        Brain {
            memories: vec![None; Memory::COUNT],
            sensors: Vec::new(),
            behaviors: BTreeMap::new(),
            requirements: Vec::new(),
            erase_when_stopped: Vec::new(),
            core: Vec::new(),
            active: Vec::new(),
            default_activity: Activity::Idle,
            sensor_stamp: None,
            last_damage_entity: None,
            schedule: None,
            last_schedule_update: -9999,
            ticking: false,
            replaced_active: None,
        }
    }

    /// `setSchedule`.
    pub fn set_schedule(&mut self, schedule: Schedule) {
        self.schedule = Some(schedule);
    }

    /// The schedule followed, if any.
    pub fn schedule(&self) -> Option<Schedule> {
        self.schedule
    }

    /// `pack`: the memories with a codec that have a value.
    pub fn pack(&self) -> PackedBrain {
        let mut out = Vec::new();
        for m in Memory::ALL {
            if !m.can_serialize() {
                continue;
            }
            if let Some(s) = self.slot(m)
                && let Some(v) = &s.value
            {
                out.push((m, v.clone(), s.ttl));
            }
        }
        out
    }

    /// The constructor's `setMemoryInternal` for each packed memory: kept only if registered.
    pub fn unpack(&mut self, packed: PackedBrain) {
        for (m, v, ttl) in packed {
            self.set_inner(m, Some(v), ttl);
        }
    }

    /// `registerMemory`.
    pub fn register(&mut self, m: Memory) {
        let s = &mut self.memories[m as usize];
        if s.is_none() {
            *s = Some(Slot::new());
        }
    }

    /// Whether memory `m` is registered.
    pub fn is_registered(&self, m: Memory) -> bool {
        self.memories[m as usize].is_some()
    }

    /// `randomlyDelayStart` and adding the sensor, as the constructor does: draws its start
    /// delay from `random` (the entity's generator) and registers the memories it sets.
    pub fn add_sensor(&mut self, random: &mut LegacyRandom, sensor: Box<dyn Sensor>) {
        let scan_rate = sensor.scan_rate();
        // RANDOM: `this.timeToTick = randomSource.nextInt(this.scanRate)` on `body.getRandom()`.
        let delay = random.next_int(scan_rate) as i64;
        for m in sensor.requires() {
            self.register(m);
        }
        self.sensors.push(SensorSlot { scan_rate, time_to_tick: delay, sensor });
    }

    /// `addActivity`: the requirements, the memories to erase when it stops, and the behaviors
    /// by priority, registering each behavior's memories.
    pub fn add_activity(
        &mut self,
        activity: Activity,
        behaviors: Vec<(i32, Box<dyn BehaviorControl>)>,
        conditions: Vec<(Memory, MemoryStatus)>,
        erase_when_stopped: Vec<Memory>,
    ) {
        match self.requirements.iter_mut().find(|(a, _)| *a == activity) {
            Some(r) => r.1 = conditions,
            None => self.requirements.push((activity, conditions)),
        }
        if !erase_when_stopped.is_empty() {
            match self.erase_when_stopped.iter_mut().find(|(a, _)| *a == activity) {
                Some(r) => r.1 = erase_when_stopped,
                None => self.erase_when_stopped.push((activity, erase_when_stopped)),
            }
        }
        for (priority, b) in behaviors {
            for m in b.required_memories() {
                self.register(m);
            }
            let groups = self.behaviors.entry(priority).or_default();
            match groups.iter_mut().find(|g| g.activity == activity) {
                Some(g) => g.behaviors.push(b),
                None => {
                    // A new key of the priority's `HashMap`: the order is the map's, of the keys
                    // in insertion order; the vector holds them in insertion order until sorted.
                    groups.push(BehaviorGroup { activity, behaviors: vec![b] });
                }
            }
        }
        self.sort_groups();
    }

    /// Puts each priority's activities in `HashMap` order. Every activity is added whole before
    /// the next, so the insertion order of a priority's activities is the order the activities
    /// were first added, which `requirements` keeps.
    fn sort_groups(&mut self) {
        let order: Vec<Activity> = self.requirements.iter().map(|(a, _)| *a).collect();
        for groups in self.behaviors.values_mut() {
            groups.sort_by_key(|g| order.iter().position(|a| *a == g.activity));
            let acts: Vec<Activity> = groups.iter().map(|g| g.activity).collect();
            let sorted = hash_ordered(&acts);
            groups.sort_by_key(|g| sorted.iter().position(|a| *a == g.activity));
        }
    }

    /// The end of the constructor: `setCoreActivities(CORE)` and `useDefaultActivity`.
    pub fn finish(&mut self) {
        self.set_core_activities(vec![Activity::Core]);
        self.use_default_activity();
    }

    /// `setCoreActivities`.
    pub fn set_core_activities(&mut self, core: Vec<Activity>) {
        self.core = core;
    }

    /// `defaultActivity`.
    pub fn default_activity(&self) -> Activity {
        self.default_activity
    }

    /// `setDefaultActivity`.
    pub fn set_default_activity(&mut self, a: Activity) {
        self.default_activity = a;
    }

    // Memories.

    fn slot(&self, m: Memory) -> Option<&Slot> {
        self.memories[m as usize].as_ref()
    }

    pub(crate) fn slot_mut(&mut self, m: Memory) -> Option<&mut Slot> {
        self.memories[m as usize].as_mut()
    }

    /// `hasMemoryValue`.
    pub fn has_memory(&self, m: Memory) -> bool {
        self.check(m, MemoryStatus::ValuePresent)
    }

    /// `checkMemory`.
    pub fn check(&self, m: Memory, status: MemoryStatus) -> bool {
        match self.slot(m) {
            None => false,
            Some(s) => match status {
                MemoryStatus::Registered => true,
                MemoryStatus::ValuePresent => s.value.is_some(),
                MemoryStatus::ValueAbsent => s.value.is_none(),
            },
        }
    }

    /// Whether every condition holds (`Behavior.hasRequiredMemories`).
    pub fn check_all(&self, conditions: &[(Memory, MemoryStatus)]) -> bool {
        conditions.iter().all(|&(m, s)| self.check(m, s))
    }

    /// `getMemory`: the value, `None` when absent or unregistered.
    pub fn get(&self, m: Memory) -> Option<&MemoryValue> {
        self.slot(m)?.value.as_ref()
    }

    /// `getTimeUntilExpiry`.
    pub fn time_until_expiry(&self, m: Memory) -> i64 {
        self.slot(m).map_or(memory::NEVER_EXPIRE, |s| s.ttl)
    }

    /// `setMemory(type, value)`: an empty list clears it; an unregistered memory is not kept.
    pub fn set(&mut self, m: Memory, v: MemoryValue) {
        self.set_inner(m, Some(v), memory::NEVER_EXPIRE);
    }

    /// `setMemory(type, Optional)`.
    pub fn set_opt(&mut self, m: Memory, v: Option<MemoryValue>) {
        self.set_inner(m, v, memory::NEVER_EXPIRE);
    }

    /// `setMemoryWithExpiry`.
    pub fn set_with_expiry(&mut self, m: Memory, v: MemoryValue, ttl: i64) {
        self.set_inner(m, Some(v), ttl);
    }

    fn set_inner(&mut self, m: Memory, v: Option<MemoryValue>, ttl: i64) {
        let Some(slot) = self.memories[m as usize].as_mut() else { return };
        let v = v.filter(|v| match v {
            MemoryValue::Entities(l) => !l.is_empty(),
            MemoryValue::Positions(l) => !l.is_empty(),
            _ => true,
        });
        match v {
            None => slot.clear(),
            Some(v) => {
                slot.value = Some(v);
                slot.ttl = ttl;
            }
        }
    }

    /// `eraseMemory`.
    pub fn erase(&mut self, m: Memory) {
        if let Some(s) = self.memories[m as usize].as_mut() {
            s.clear();
        }
    }

    /// `isMemoryValue`.
    pub fn is_memory_value(&self, m: Memory, v: &MemoryValue) -> bool {
        self.get(m) == Some(v)
    }

    /// `clearMemories`: every registered memory loses its value.
    pub fn clear_memories(&mut self) {
        for s in self.memories.iter_mut().flatten() {
            s.clear();
        }
    }

    /// `forgetOutdatedMemories`.
    pub fn forget_outdated_memories(&mut self) {
        for s in self.memories.iter_mut().flatten() {
            s.tick();
        }
    }

    /// A remembered entity (`HURT_BY_ENTITY`, `TEMPTING_PLAYER`, `BREED_TARGET`...).
    pub fn get_entity(&self, m: Memory) -> Option<u64> {
        match self.get(m)? {
            MemoryValue::Entity(u) => Some(*u),
            _ => None,
        }
    }

    /// A remembered game time.
    pub fn get_long(&self, m: Memory) -> Option<i64> {
        match self.get(m)? {
            MemoryValue::Long(v) => Some(*v),
            _ => None,
        }
    }

    /// A remembered position (`BlockPos` or `GlobalPos`).
    pub fn get_pos(&self, m: Memory) -> Option<rdk_core::Pos> {
        match self.get(m)? {
            MemoryValue::Pos(p) => Some(*p),
            _ => None,
        }
    }

    /// Remembered positions.
    pub fn get_positions(&self, m: Memory) -> Option<&Vec<rdk_core::Pos>> {
        match self.get(m)? {
            MemoryValue::Positions(p) => Some(p),
            _ => None,
        }
    }

    /// Remembered entities.
    pub fn get_entities(&self, m: Memory) -> Option<&Vec<u64>> {
        match self.get(m)? {
            MemoryValue::Entities(l) => Some(l),
            _ => None,
        }
    }

    /// A remembered count.
    pub fn get_int(&self, m: Memory) -> Option<i32> {
        match self.get(m)? {
            MemoryValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// `WALK_TARGET`.
    pub fn walk_target(&self) -> Option<&WalkTarget> {
        match self.get(Memory::WalkTarget)? {
            MemoryValue::Walk(w) => Some(w),
            _ => None,
        }
    }

    /// `LOOK_TARGET`.
    pub fn look_target(&self) -> Option<&PositionTracker> {
        match self.get(Memory::LookTarget)? {
            MemoryValue::Look(t) => Some(t),
            _ => None,
        }
    }

    // Activities.

    /// `activeActivities` in the order the `HashSet` iterates.
    pub fn active(&self) -> Vec<Activity> {
        hash_ordered(&self.active)
    }

    /// `isActive`.
    pub fn is_active(&self, a: Activity) -> bool {
        self.active.contains(&a)
    }

    /// `getActiveNonCoreActivity`.
    pub fn active_non_core_activity(&self) -> Option<Activity> {
        self.active().into_iter().find(|a| !self.core.contains(a))
    }

    /// `useDefaultActivity`.
    pub fn use_default_activity(&mut self) {
        self.set_active_activity(self.default_activity);
    }

    /// `setActiveActivityIfPossible`.
    pub fn set_active_activity_if_possible(&mut self, a: Activity) {
        if self.activity_requirements_are_met(a) {
            self.set_active_activity(a);
        } else {
            self.use_default_activity();
        }
    }

    /// `setActiveActivityToFirstValid`.
    pub fn set_active_activity_to_first_valid(&mut self, acts: &[Activity]) {
        if let Some(&a) = acts.iter().find(|&&a| self.activity_requirements_are_met(a)) {
            self.set_active_activity(a);
        }
    }

    /// `getSchedule`-driven `updateActivityFromSchedule`, given the activity the schedule's
    /// attribute has now (`IDLE` with no schedule): at most every 21 ticks, switches to it if it
    /// is not active and its requirements are met, else to the default.
    pub fn update_activity_from_schedule(&mut self, game_time: i64, scheduled: Activity) {
        if game_time - self.last_schedule_update > 20 {
            self.last_schedule_update = game_time;
            if !self.is_active(scheduled) {
                self.set_active_activity_if_possible(scheduled);
            }
        }
    }

    /// `setActiveActivity`: unless already active, erases what the other active activities
    /// erase when stopped, and makes the core activities and this one active.
    fn set_active_activity(&mut self, a: Activity) {
        if self.is_active(a) {
            return;
        }
        for old in self.active() {
            if old == a {
                continue;
            }
            let erase = self.erase_when_stopped.iter().find(|(x, _)| *x == old).map(|(_, m)| m.clone());
            for m in erase.into_iter().flatten() {
                self.erase(m);
            }
        }
        self.active.clear();
        // `addAll(coreActivities)` then `add(activity)`: the set's order is by hash anyway.
        for c in self.core.clone() {
            if !self.active.contains(&c) {
                self.active.push(c);
            }
        }
        if !self.active.contains(&a) {
            self.active.push(a);
        }
    }

    /// `activityRequirementsAreMet`: false for an activity the brain does not have.
    fn activity_requirements_are_met(&self, a: Activity) -> bool {
        match self.requirements.iter().find(|(x, _)| *x == a) {
            None => false,
            Some((_, conds)) => self.check_all(conds),
        }
    }

    /// `getRunningBehaviors`, by name, in the brain's order (empty while the brain ticks).
    pub fn running(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for groups in self.behaviors.values() {
            for g in groups {
                for b in &g.behaviors {
                    if b.status() == Status::Running {
                        out.push(b.name());
                    }
                }
            }
        }
        out
    }

    /// Each sensor's name, `scanRate` and `timeToTick`, in order (empty while the brain ticks).
    pub fn sensor_timers(&self) -> Vec<(&'static str, i32, i64)> {
        self.sensors.iter().map(|s| (s.sensor.name(), s.scan_rate, s.time_to_tick)).collect()
    }

    /// Whether [`Sim::brain_tick`] is ticking this brain now.
    pub fn is_ticking(&self) -> bool {
        self.ticking
    }

    /// `isBrainDead`.
    pub fn is_brain_dead(&self) -> bool {
        self.memories.iter().all(Option::is_none) && self.sensors.is_empty() && self.behaviors.is_empty()
    }
}

/// `Brain.stopAll`: each running behavior stops, in the brain's order.
fn stop_running(behaviors: &mut BTreeMap<i32, Vec<BehaviorGroup>>, sim: &mut Sim, me: usize, time: i64) {
    for groups in behaviors.values_mut() {
        for g in groups.iter_mut() {
            for b in g.behaviors.iter_mut() {
                if b.status() == Status::Running {
                    b.do_stop(sim, me, time);
                }
            }
        }
    }
}

/// `ActivityData.createPriorityPairs`: the behaviors at priorities from `first` up.
pub fn priorities(first: i32, list: Vec<Box<dyn BehaviorControl>>) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    list.into_iter().enumerate().map(|(k, b)| (first + k as i32, b)).collect()
}

impl Sim {
    /// The brain of mob `i`; panics if it has none.
    pub fn brain(&self, i: usize) -> &Brain {
        self.mob(i).brain.as_ref().expect("mob has no brain")
    }

    /// The brain of mob `i` to change; panics if it has none.
    pub fn brain_mut(&mut self, i: usize) -> &mut Brain {
        self.mob_mut(i).brain.as_mut().expect("mob has no brain")
    }

    /// The brain of entity `i` if it is a mob with one.
    pub fn brain_of(&self, i: usize) -> Option<&Brain> {
        match &self.entities.get(i)?.kind {
            EntityKind::Living(l) => l.mob.as_deref()?.brain.as_ref(),
            _ => None,
        }
    }

    /// The brain of entity `i` to change, if it is a mob with one.
    pub fn brain_of_mut(&mut self, i: usize) -> Option<&mut Brain> {
        match &mut self.entities.get_mut(i)?.kind {
            EntityKind::Living(l) => l.mob.as_deref_mut()?.brain.as_mut(),
            _ => None,
        }
    }

    /// Where entity `uid`'s brain is now, if it is still there: its index if it did not move.
    fn brain_index(&self, i: usize, uid: u64) -> Option<usize> {
        if self.entities.get(i).is_some_and(|e| e.uid == uid) {
            return self.brain_of(i).map(|_| i);
        }
        let j = self.entities.iter().position(|e| e.uid == uid)?;
        self.brain_of(j).map(|_| j)
    }

    /// `Brain.tick`: memories run down, the sensors tick, the behaviors of the active activities
    /// that are stopped try to start, by priority, and then each running behavior ticks or stops.
    ///
    /// A behavior may rebuild the brain ([`Sim::brain_rebuild`], as `Villager.refreshBrain`
    /// does): the old brain's running behaviors are then stopped, and the rest of the old
    /// brain's tick runs with the activities it had, as in the game; the new brain is kept.
    pub fn brain_tick(&mut self, me: usize) {
        let uid = self.entities[me].uid;
        let time = self.time as i64;
        let Some(b) = self.brain_of_mut(me) else { return };
        b.forget_outdated_memories();
        b.ticking = true;
        let mut sensors = std::mem::take(&mut b.sensors);
        for s in &mut sensors {
            s.tick(self, me);
        }
        let Some(me) = self.brain_index(me, uid) else { return };
        let b = self.brain_of_mut(me).expect("brain");
        b.sensors = sensors;
        let mut behaviors = std::mem::take(&mut b.behaviors);
        // The old brain's active activities, once a behavior has replaced it.
        let mut replaced: Option<Vec<Activity>> = None;
        let mut me = me;
        // `startEachNonRunningBehavior`.
        let keys: Vec<i32> = behaviors.keys().copied().collect();
        for p in &keys {
            for gi in 0..behaviors[p].len() {
                let activity = behaviors[p][gi].activity;
                let active = match &replaced {
                    Some(acts) => acts.contains(&activity),
                    None => self.brain_of(me).is_some_and(|b| b.is_active(activity)),
                };
                if !active {
                    continue;
                }
                for bi in 0..behaviors[p][gi].behaviors.len() {
                    let beh = &mut behaviors.get_mut(p).expect("priority")[gi].behaviors[bi];
                    if beh.status() == Status::Stopped {
                        beh.try_start(self, me, time);
                    }
                    let Some(j) = self.brain_index(me, uid) else { return };
                    me = j;
                    self.check_brain_replaced(me, &mut replaced, &mut behaviors, time);
                }
            }
        }
        // `tickEachRunningBehavior`: the behaviors running when it begins, whatever their
        // activity.
        let mut running = Vec::new();
        for (p, groups) in &behaviors {
            for (gi, g) in groups.iter().enumerate() {
                for (bi, beh) in g.behaviors.iter().enumerate() {
                    if beh.status() == Status::Running {
                        running.push((*p, gi, bi));
                    }
                }
            }
        }
        for (p, gi, bi) in running {
            let beh = &mut behaviors.get_mut(&p).expect("priority")[gi].behaviors[bi];
            // One stopped by the old brain's `stopAll` is not ticked again.
            if beh.status() == Status::Running {
                beh.tick_or_stop(self, me, time);
            }
            let Some(j) = self.brain_index(me, uid) else { return };
            me = j;
            self.check_brain_replaced(me, &mut replaced, &mut behaviors, time);
        }
        let b = self.brain_of_mut(me).expect("brain");
        if replaced.is_none() {
            b.ticking = false;
            b.behaviors = behaviors;
        }
    }

    /// Whether the brain ticking has just been replaced: if so, the old brain's running
    /// behaviors stop (`stopAll`, which the game runs before making the new brain; their
    /// draws are on the level's generator, the new brain's on the mob's, and the memories
    /// they erase are erased from the new brain instead, which comes to the same) and the old
    /// brain's activities are taken for the rest of its tick.
    fn check_brain_replaced(
        &mut self,
        me: usize,
        replaced: &mut Option<Vec<Activity>>,
        behaviors: &mut BTreeMap<i32, Vec<BehaviorGroup>>,
        time: i64,
    ) {
        if replaced.is_some() || self.brain_of(me).is_none_or(|b| b.ticking) {
            return;
        }
        let acts = self.brain_of_mut(me).and_then(|b| b.replaced_active.take()).unwrap_or_default();
        *replaced = Some(acts);
        stop_running(behaviors, self, me, time);
    }

    /// Rebuilds the brain of mob `i` as `Villager.refreshBrain` does: `stopAll` on the old
    /// brain, then `make` builds the new one (its sensors drawing their delays as a new brain's
    /// do), which gets the old brain's packed memories (`Brain.pack`, the saveable ones).
    pub fn brain_rebuild(&mut self, i: usize, make: impl FnOnce(&mut Sim, usize) -> Brain) {
        let time = self.time as i64;
        let Some(b) = self.brain_of_mut(i) else { return };
        let ticking = b.ticking;
        if !ticking {
            let mut behaviors = std::mem::take(&mut b.behaviors);
            stop_running(&mut behaviors, self, i, time);
        }
        let Some(b) = self.brain_of(i) else { return };
        let packed = b.pack();
        let active = b.active.clone();
        let mut nb = make(self, i);
        nb.unpack(packed);
        if ticking {
            nb.replaced_active = Some(active);
        }
        self.mob_mut(i).brain = Some(nb);
    }

    /// `Brain.stopAll` on mob `i`'s brain, outside its tick: each running behavior stops, in the
    /// brain's order.
    pub fn brain_stop_all(&mut self, i: usize) {
        let time = self.time as i64;
        let Some(b) = self.brain_of_mut(i) else { return };
        if b.ticking {
            let p = self.entities[i].block_pos();
            self.note(p, "a brain stopped while it ticks stops its behaviors when its tick ends, which is not copied");
            return;
        }
        let mut behaviors = std::mem::take(&mut b.behaviors);
        stop_running(&mut behaviors, self, i, time);
        if let Some(b) = self.brain_of_mut(i) {
            b.behaviors = behaviors;
        }
    }

    /// `/damage <target> <amount> <type> by <entity>`: hurts entity `uid` with a damage type
    /// whose direct and causing entity is `by`. `kind` is the full id (`minecraft:mob_attack`).
    pub fn damage_entity_by(&mut self, uid: u64, kind: &'static str, amount: f32, by: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        self.hurt_from(i, kind, amount, Some(by), Some(by))
    }
}

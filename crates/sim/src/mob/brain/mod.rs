//! A kind's `make_brain` must build a [`Brain`] in this order, because the first two steps draw
//! random numbers: its behaviours, [`Brain::add_sensor`] for each sensor in order,
//! [`Brain::add_activity`] for each activity, then [`Brain::finish`].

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

/// The game hashes activities by name, so their maps and sets iterate in [`java_hash_order`].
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

    pub fn hash_code(self) -> i32 {
        java_string_hash(self.name())
    }
}

/// Turns the insertion order of a `HashSet` or `HashMap` into the order Java iterates it.
fn hash_ordered(acts: &[Activity]) -> Vec<Activity> {
    let hashes: Vec<i32> = acts.iter().map(|a| a.hash_code()).collect();
    java_hash_order(&hashes).into_iter().map(|k| acts[k]).collect()
}

/// The behaviours one activity has at one priority.
#[derive(Clone, Debug)]
pub struct BehaviorGroup {
    pub activity: Activity,
    pub behaviors: Vec<Box<dyn BehaviorControl>>,
}

#[derive(Clone, Debug)]
pub struct Brain {
    /// `None` for a memory that is not registered.
    memories: Vec<Option<Slot>>,
    pub(crate) sensors: Vec<SensorSlot>,
    /// By priority, then by activity in the order the inner `HashMap` iterates.
    pub(crate) behaviors: BTreeMap<i32, Vec<BehaviorGroup>>,
    requirements: Vec<(Activity, Vec<(Memory, MemoryStatus)>)>,
    erase_when_stopped: Vec<(Activity, Vec<Memory>)>,
    core: Vec<Activity>,
    /// In insertion order; iterate with [`Brain::active`] for the order of the game's `HashSet`.
    active: Vec<Activity>,
    default_activity: Activity,
    /// `getLastDamageSource().getEntity()` as of the last hurt.
    pub(crate) last_damage_entity: Option<u64>,
    schedule: Option<Schedule>,
    last_schedule_update: i64,
    /// True while [`Sim::brain_tick`] has the sensors and behaviours out.
    ticking: bool,
    /// Set on a brain made while the brain it replaced was ticking: the active activities of the
    /// old brain, which the rest of that tick uses.
    replaced_active: Option<Vec<Activity>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Villager,
    BabyVillager,
}

/// The memories that can be saved, with their times to live.
pub type PackedBrain = Vec<(Memory, MemoryValue, i64)>;

impl Default for Brain {
    fn default() -> Brain {
        Brain::new()
    }
}

impl Brain {
    /// Fill it and then call [`finish`](Self::finish).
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
            last_damage_entity: None,
            schedule: None,
            last_schedule_update: -9999,
            ticking: false,
            replaced_active: None,
        }
    }

    pub fn set_schedule(&mut self, schedule: Schedule) {
        self.schedule = Some(schedule);
    }

    pub fn schedule(&self) -> Option<Schedule> {
        self.schedule
    }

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

    /// Keeps only the registered memories.
    pub fn unpack(&mut self, packed: PackedBrain) {
        for (m, v, ttl) in packed {
            self.set_inner(m, Some(v), ttl);
        }
    }

    pub fn register(&mut self, m: Memory) {
        let s = &mut self.memories[m as usize];
        if s.is_none() {
            *s = Some(Slot::new());
        }
    }

    pub fn is_registered(&self, m: Memory) -> bool {
        self.memories[m as usize].is_some()
    }

    pub fn add_sensor(&mut self, random: &mut LegacyRandom, sensor: Box<dyn Sensor>) {
        let scan_rate = sensor.scan_rate();
        // RANDOM: the constructor draws the start delay (`randomlyDelayStart`) from
        // `body.getRandom()`.
        let delay = random.next_int(scan_rate) as i64;
        for m in sensor.requires() {
            self.register(m);
        }
        self.sensors.push(SensorSlot { scan_rate, time_to_tick: delay, sensor });
    }

    /// `behaviors` holds pairs of a priority and a behaviour.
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
                    groups.push(BehaviorGroup { activity, behaviors: vec![b] });
                }
            }
        }
        self.sort_groups();
    }

    /// Puts each priority's activities in `HashMap` order. Each activity is added whole before the
    /// next, so their insertion order is the one `requirements` keeps.
    fn sort_groups(&mut self) {
        let order: Vec<Activity> = self.requirements.iter().map(|(a, _)| *a).collect();
        for groups in self.behaviors.values_mut() {
            groups.sort_by_key(|g| order.iter().position(|a| *a == g.activity));
            let acts: Vec<Activity> = groups.iter().map(|g| g.activity).collect();
            let sorted = hash_ordered(&acts);
            groups.sort_by_key(|g| sorted.iter().position(|a| *a == g.activity));
        }
    }

    pub fn finish(&mut self) {
        self.set_core_activities(vec![Activity::Core]);
        self.use_default_activity();
    }

    pub fn set_core_activities(&mut self, core: Vec<Activity>) {
        self.core = core;
    }

    pub fn default_activity(&self) -> Activity {
        self.default_activity
    }

    pub fn set_default_activity(&mut self, a: Activity) {
        self.default_activity = a;
    }

    fn slot(&self, m: Memory) -> Option<&Slot> {
        self.memories[m as usize].as_ref()
    }

    pub(crate) fn slot_mut(&mut self, m: Memory) -> Option<&mut Slot> {
        self.memories[m as usize].as_mut()
    }

    pub fn has_memory(&self, m: Memory) -> bool {
        self.check(m, MemoryStatus::ValuePresent)
    }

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

    pub fn check_all(&self, conditions: &[(Memory, MemoryStatus)]) -> bool {
        conditions.iter().all(|&(m, s)| self.check(m, s))
    }

    pub fn get(&self, m: Memory) -> Option<&MemoryValue> {
        self.slot(m)?.value.as_ref()
    }

    pub fn time_until_expiry(&self, m: Memory) -> i64 {
        self.slot(m).map_or(memory::NEVER_EXPIRE, |s| s.ttl)
    }

    /// An empty list clears the memory, and an unregistered memory is not kept.
    pub fn set(&mut self, m: Memory, v: MemoryValue) {
        self.set_inner(m, Some(v), memory::NEVER_EXPIRE);
    }

    pub fn set_opt(&mut self, m: Memory, v: Option<MemoryValue>) {
        self.set_inner(m, v, memory::NEVER_EXPIRE);
    }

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

    pub fn erase(&mut self, m: Memory) {
        if let Some(s) = self.memories[m as usize].as_mut() {
            s.clear();
        }
    }

    pub fn is_memory_value(&self, m: Memory, v: &MemoryValue) -> bool {
        self.get(m) == Some(v)
    }

    pub fn clear_memories(&mut self) {
        for s in self.memories.iter_mut().flatten() {
            s.clear();
        }
    }

    pub fn forget_outdated_memories(&mut self) {
        for s in self.memories.iter_mut().flatten() {
            s.tick();
        }
    }

    pub fn get_entity(&self, m: Memory) -> Option<u64> {
        match self.get(m)? {
            MemoryValue::Entity(u) => Some(*u),
            _ => None,
        }
    }

    pub fn get_long(&self, m: Memory) -> Option<i64> {
        match self.get(m)? {
            MemoryValue::Long(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_pos(&self, m: Memory) -> Option<rdk_core::Pos> {
        match self.get(m)? {
            MemoryValue::Pos(p) => Some(*p),
            _ => None,
        }
    }

    pub fn get_positions(&self, m: Memory) -> Option<&Vec<rdk_core::Pos>> {
        match self.get(m)? {
            MemoryValue::Positions(p) => Some(p),
            _ => None,
        }
    }

    pub fn get_entities(&self, m: Memory) -> Option<&Vec<u64>> {
        match self.get(m)? {
            MemoryValue::Entities(l) => Some(l),
            _ => None,
        }
    }

    pub fn get_int(&self, m: Memory) -> Option<i32> {
        match self.get(m)? {
            MemoryValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn walk_target(&self) -> Option<&WalkTarget> {
        match self.get(Memory::WalkTarget)? {
            MemoryValue::Walk(w) => Some(w),
            _ => None,
        }
    }

    pub fn look_target(&self) -> Option<&PositionTracker> {
        match self.get(Memory::LookTarget)? {
            MemoryValue::Look(t) => Some(t),
            _ => None,
        }
    }

    /// In the order the game's `HashSet` iterates.
    pub fn active(&self) -> Vec<Activity> {
        hash_ordered(&self.active)
    }

    pub fn is_active(&self, a: Activity) -> bool {
        self.active.contains(&a)
    }

    pub fn active_non_core_activity(&self) -> Option<Activity> {
        self.active().into_iter().find(|a| !self.core.contains(a))
    }

    pub fn use_default_activity(&mut self) {
        self.set_active_activity(self.default_activity);
    }

    pub fn set_active_activity_if_possible(&mut self, a: Activity) {
        if self.activity_requirements_are_met(a) {
            self.set_active_activity(a);
        } else {
            self.use_default_activity();
        }
    }

    pub fn set_active_activity_to_first_valid(&mut self, acts: &[Activity]) {
        if let Some(&a) = acts.iter().find(|&&a| self.activity_requirements_are_met(a)) {
            self.set_active_activity(a);
        }
    }

    /// `scheduled` is the activity the schedule's attribute has now (`IDLE` with no schedule).
    pub fn update_activity_from_schedule(&mut self, game_time: i64, scheduled: Activity) {
        if game_time - self.last_schedule_update > 20 {
            self.last_schedule_update = game_time;
            if !self.is_active(scheduled) {
                self.set_active_activity_if_possible(scheduled);
            }
        }
    }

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
        // The order does not matter, because the set iterates by hash.
        for c in self.core.clone() {
            if !self.active.contains(&c) {
                self.active.push(c);
            }
        }
        if !self.active.contains(&a) {
            self.active.push(a);
        }
    }

    /// False for an activity the brain does not have.
    fn activity_requirements_are_met(&self, a: Activity) -> bool {
        match self.requirements.iter().find(|(x, _)| *x == a) {
            None => false,
            Some((_, conds)) => self.check_all(conds),
        }
    }

    /// `getRunningBehaviors`, by name; empty while the brain ticks.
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

    /// The name, `scanRate` and `timeToTick` of each sensor; empty while the brain ticks.
    pub fn sensor_timers(&self) -> Vec<(&'static str, i32, i64)> {
        self.sensors.iter().map(|s| (s.sensor.name(), s.scan_rate, s.time_to_tick)).collect()
    }

    pub fn is_ticking(&self) -> bool {
        self.ticking
    }

    pub fn is_brain_dead(&self) -> bool {
        self.memories.iter().all(Option::is_none) && self.sensors.is_empty() && self.behaviors.is_empty()
    }
}

/// `Brain.stopAll`.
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

/// `ActivityData.createPriorityPairs`.
pub fn priorities(first: i32, list: Vec<Box<dyn BehaviorControl>>) -> Vec<(i32, Box<dyn BehaviorControl>)> {
    list.into_iter().enumerate().map(|(k, b)| (first + k as i32, b)).collect()
}

impl Sim {
    /// Panics if the mob has none.
    pub fn brain(&self, i: usize) -> &Brain {
        self.mob(i).brain.as_ref().expect("mob has no brain")
    }

    /// Panics if the mob has none.
    pub fn brain_mut(&mut self, i: usize) -> &mut Brain {
        self.mob_mut(i).brain.as_mut().expect("mob has no brain")
    }

    pub fn brain_of(&self, i: usize) -> Option<&Brain> {
        match &self.entities.get(i)?.kind {
            EntityKind::Living(l) => l.mob.as_deref()?.brain.as_ref(),
            _ => None,
        }
    }

    pub fn brain_of_mut(&mut self, i: usize) -> Option<&mut Brain> {
        match &mut self.entities.get_mut(i)?.kind {
            EntityKind::Living(l) => l.mob.as_deref_mut()?.brain.as_mut(),
            _ => None,
        }
    }

    /// The index of entity `uid` if it still has a brain; tries `i` first, in case it did not move.
    fn brain_index(&self, i: usize, uid: u64) -> Option<usize> {
        if self.entities.get(i).is_some_and(|e| e.uid == uid) {
            return self.brain_of(i).map(|_| i);
        }
        let j = self.entities.iter().position(|e| e.uid == uid)?;
        self.brain_of(j).map(|_| j)
    }

    /// A behaviour may rebuild the brain ([`Sim::brain_rebuild`]). The running behaviours of the
    /// old brain then stop, and the rest of its tick uses the activities it had. The new brain is
    /// kept.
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
        // The active activities of the old brain, once a behaviour has replaced it.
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
        // `tickEachRunningBehavior` ticks the behaviours running when it begins, whatever their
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
            // One stopped by `stopAll` of the old brain is not ticked again.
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

    /// The game runs `stopAll` before making the new brain. The order does not matter: `stopAll`
    /// draws from the level's generator and the new brain from the mob's, and the memories
    /// `stopAll` erases are erased from the new brain instead.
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

    /// `Villager.refreshBrain`: `make` builds the new brain, which gets the saveable memories of
    /// the old one.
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

    /// `Brain.stopAll`, outside the brain's tick.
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

    /// `kind` is the full id (`minecraft:mob_attack`), and `by` is both the direct and the causing
    /// entity.
    pub fn damage_entity_by(&mut self, uid: u64, kind: &'static str, amount: f32, by: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        self.hurt_from(i, kind, amount, Some(by), Some(by))
    }
}

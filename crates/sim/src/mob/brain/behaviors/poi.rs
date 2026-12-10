//! Behaviors around points of interest, homes and villages: `AcquirePoi`, `ValidateNearbyPoi`,
//! `StrollAroundPoi`, `StrollToPoi`, `StrollToPoiList`, `InteractWithDoor`, `SleepInBed`,
//! `WakeUp`, `SetClosestHomeAsWalkTarget`, `InsideBrownianWalk`, `GoToClosestVillage`,
//! `VillageBoundRandomStroll`, `MoveToSkySeeingSpot`, `LocateHidingPlace`, `SetHiddenState`,
//! `UpdateActivityFromSchedule`; and `AcquirePoi.findPathToPois`.
//!
//! A `GlobalPos` is a [`MemoryValue::Pos`]: the simulator has one dimension.

use crate::Sim;
use crate::blocks::P;
use crate::jhash::PosSet;
use crate::level::flag;
use crate::mob::brain::Activity;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, OneShot, Task, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, WalkTarget};
use crate::path::Path;
use crate::poi::{Occupancy, PoiRandom, PoiType};
use crate::random::LegacyRandom;
use crate::vibration::Source;
use rdk_core::Pos;
use rdk_core::data::flags;

/// A test of a point of interest's type.
pub type PoiPredicate = fn(PoiType) -> bool;

/// `BlockPos.closerToCenterThan(position, distance)`.
pub fn closer_to_center(p: Pos, at: [f64; 3], d: f64) -> bool {
    let (dx, dy, dz) = (p.x as f64 + 0.5 - at[0], p.y as f64 + 0.5 - at[1], p.z as f64 + 0.5 - at[2]);
    dx * dx + dy * dy + dz * dz < d * d
}

/// `Vec3.atBottomCenterOf(pos)`.
pub fn bottom_center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

/// `new WalkTarget(BlockPos, speedModifier, closeEnoughDist)`.
pub fn walk_to_block(p: Pos, speed: f32, close_enough: i32) -> MemoryValue {
    MemoryValue::Walk(WalkTarget { target: crate::mob::brain::PositionTracker::block(p), speed, close_enough })
}

/// `AcquirePoi.findPathToPois(body, pois)`: one path to the nearest of the points (the
/// targets in a `HashSet<BlockPos>`, given here in the order the points came), within the
/// largest `validRange`.
pub fn find_path_to_pois(sim: &mut Sim, me: usize, pois: &[(PoiType, Pos)]) -> Option<Path> {
    if pois.is_empty() {
        return None;
    }
    let mut set = PosSet::new();
    let mut max_range = 1;
    for &(t, p) in pois {
        max_range = max_range.max(t.valid_range());
        set.add(p);
    }
    let targets = set.list();
    sim.with_nav(me, |s, nav, pm, r| nav.create_path_to_any(s, pm, r, &targets, max_range))
}

/// `AcquirePoi.JitteredLinearRetry`.
#[derive(Clone, Debug)]
struct JitteredLinearRetry {
    previous_attempt: i64,
    next_scheduled_attempt: i64,
    current_delay: i32,
}

impl JitteredLinearRetry {
    fn new(r: &mut LegacyRandom, timestamp: i64) -> JitteredLinearRetry {
        let mut j = JitteredLinearRetry { previous_attempt: 0, next_scheduled_attempt: 0, current_delay: 0 };
        j.mark_attempt(r, timestamp);
        j
    }

    fn mark_attempt(&mut self, r: &mut LegacyRandom, timestamp: i64) {
        self.previous_attempt = timestamp;
        // RANDOM: `this.currentDelay + this.random.nextInt(40) + 40` on `level.getRandom()`.
        let suggested = self.current_delay + r.next_int(40) + 40;
        self.current_delay = suggested.min(400);
        self.next_scheduled_attempt = timestamp + self.current_delay as i64;
    }

    fn is_still_valid(&self, timestamp: i64) -> bool {
        timestamp - self.previous_attempt < 400
    }

    fn should_retry(&self, timestamp: i64) -> bool {
        timestamp >= self.next_scheduled_attempt
    }
}

/// `AcquirePoi`: every 20 to 39 ticks, looks for the five nearest free points of a type within
/// 48 blocks (not those it failed to reach lately), paths to the nearest reachable one, and
/// claims it.
#[derive(Clone, Debug)]
pub struct AcquirePoi {
    pub poi_type: PoiPredicate,
    pub memory_to_validate: Memory,
    pub memory_to_acquire: Memory,
    pub only_if_adult: bool,
    /// The entity event broadcast on claiming, which only clients see.
    pub event: Option<u8>,
    /// `validPoi`.
    pub valid_poi: fn(&Sim, Pos) -> bool,
    next_scheduled_start: i64,
    batch_cache: Vec<(Pos, JitteredLinearRetry)>,
}

/// `AcquirePoi.create(poiType, memoryToValidate, memoryToAcquire, onlyIfAdult,
/// onPoiAcquisitionEvent, validPoi)`; pass the same memory twice for the shorter forms.
pub fn acquire_poi(
    poi_type: PoiPredicate,
    memory_to_validate: Memory,
    memory_to_acquire: Memory,
    only_if_adult: bool,
    event: Option<u8>,
    valid_poi: fn(&Sim, Pos) -> bool,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(AcquirePoi {
        poi_type,
        memory_to_validate,
        memory_to_acquire,
        only_if_adult,
        event,
        valid_poi,
        next_scheduled_start: 0,
        batch_cache: Vec::new(),
    })
}

impl Trigger for AcquirePoi {
    fn name(&self) -> &'static str {
        "AcquirePoi"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory_to_validate, self.memory_to_acquire]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, timestamp: i64) -> bool {
        let b = sim.brain(me);
        if !b.check(self.memory_to_validate, MemoryStatus::ValueAbsent)
            || !b.check(self.memory_to_acquire, MemoryStatus::ValueAbsent)
        {
            return false;
        }
        if self.only_if_adult && sim.living(me).is_baby() {
            return false;
        }
        let game_time = sim.time as i64;
        if self.next_scheduled_start == 0 {
            // RANDOM: `level.getGameTime() + random.nextInt(20)` on `level.getRandom()`.
            self.next_scheduled_start = game_time + sim.random.next_int(20) as i64;
            return false;
        }
        if game_time < self.next_scheduled_start {
            return false;
        }
        // RANDOM: `timestamp + 20L + random.nextInt(20)`.
        self.next_scheduled_start = timestamp + 20 + sim.random.next_int(20) as i64;
        self.batch_cache.retain(|(_, r)| r.is_still_valid(timestamp));
        let center = sim.entities[me].block_pos();
        let mut cache = std::mem::take(&mut self.batch_cache);
        let found = sim.poi_find_all_closest_first_with_type(
            self.poi_type,
            |s, p| match cache.iter_mut().find(|(q, _)| *q == p) {
                None => true,
                Some((_, r)) => {
                    if !r.should_retry(timestamp) {
                        false
                    } else {
                        r.mark_attempt(&mut s.random, timestamp);
                        true
                    }
                }
            },
            center,
            48,
            Occupancy::HasSpace,
        );
        // `limit(5)` then `validPoi`, collected into a `HashSet` whose order (by the types'
        // identity hashes) cannot be known; the simulator keeps the nearest first.
        let pois: Vec<(PoiType, Pos)> = found.into_iter().take(5).filter(|&(_, p)| (self.valid_poi)(sim, p)).collect();
        let path = find_path_to_pois(sim, me, &pois);
        if let Some(path) = path.filter(|p| p.can_reach()) {
            let target = path.target();
            if sim.poi_type_at(target).is_some() {
                sim.poi_take(self.poi_type, |_, _, p| p == target, target, 1);
                sim.brain_mut(me).set(self.memory_to_acquire, MemoryValue::Pos(target));
                cache.clear();
            }
        } else {
            if pois.len() > 1 {
                let p = sim.entities[me].block_pos();
                sim.note(p, "a mob that failed to reach several points draws a retry delay for each in an order the game cannot fix");
            }
            for &(_, p) in &pois {
                if !cache.iter().any(|(q, _)| *q == p) {
                    let r = JitteredLinearRetry::new(&mut sim.random, timestamp);
                    cache.push((p, r));
                }
            }
        }
        self.batch_cache = cache;
        true
    }
}

/// `ValidateNearbyPoi`: forgets a remembered point within 16 blocks that is gone (or no longer
/// of the type), or a bed someone else sleeps in, which it frees unless a villager sleeps there.
#[derive(Clone, Debug)]
pub struct ValidateNearbyPoi {
    pub poi_type: fn(&Sim, usize, PoiType) -> bool,
    pub memory: Memory,
}

/// `ValidateNearbyPoi.create(poiType, memoryType)`; the type test gets the simulator and the
/// mob too, as a villager's job site depends on its profession.
pub fn validate_nearby_poi(poi_type: fn(&Sim, usize, PoiType) -> bool, memory: Memory) -> Box<dyn BehaviorControl> {
    OneShot::boxed(ValidateNearbyPoi { poi_type, memory })
}

impl Trigger for ValidateNearbyPoi {
    fn name(&self) -> &'static str {
        "ValidateNearbyPoi"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(pos) = sim.brain(me).get_pos(self.memory) else { return false };
        if !closer_to_center(pos, sim.entities[me].pos, 16.0) {
            return false;
        }
        let f = self.poi_type;
        if !sim.poi_type_at(pos).is_some_and(|t| f(sim, me, t)) {
            sim.brain_mut(me).erase(self.memory);
        } else if sim.bed_is_occupied(pos, me) {
            sim.brain_mut(me).erase(self.memory);
            if !sim.bed_is_occupied_by_villager(pos) {
                sim.poi_release(pos);
            }
        }
        true
    }
}

impl Sim {
    /// `ValidateNearbyPoi.bedIsOccupied`.
    fn bed_is_occupied(&self, pos: Pos, me: usize) -> bool {
        let s = self.get(pos);
        self.p.info(s).has_tag("minecraft:villagers_can_sleep_on_bed")
            && self.p.data.get(s, "occupied") == Some("true")
            && !self.is_sleeping(me)
    }

    /// `ValidateNearbyPoi.bedIsOccupiedByVillager`.
    fn bed_is_occupied_by_villager(&self, pos: Pos) -> bool {
        let area = [pos.x as f64, pos.y as f64, pos.z as f64, pos.x as f64 + 1.0, pos.y as f64 + 1.0, pos.z as f64 + 1.0];
        let found = self.living_in(&area, crate::mob::sensing::EntityFilter::Type("minecraft:villager"));
        found.into_iter().any(|j| self.is_sleeping(j))
    }

    /// `DoorBlock.setOpen(entity, level, state, pos, open)`.
    pub fn door_set_open(&mut self, by: usize, pos: Pos, open: bool) {
        let s = self.get(pos);
        if !self.p.info(s).is_a("DoorBlock") || self.p.flag(s, P::Open) == open {
            return;
        }
        self.set_block(pos, self.p.with_flag(s, P::Open, open), flag::CLIENTS | flag::IMMEDIATE);
        let uid = self.entities[by].uid;
        self.open_sound(pos, open, Some(Source::Entity(uid)));
    }

    /// Whether the block at `pos` is a door mobs open (`MOB_INTERACTABLE_DOORS`, a `DoorBlock`).
    fn mob_door(&self, pos: Pos) -> bool {
        let info = self.p.info(self.get(pos));
        info.has_tag("minecraft:mob_interactable_doors") && info.is_a("DoorBlock")
    }

    /// `InteractWithDoor.closeDoorsThatIHaveOpenedOrPassedThrough`: the doors in the memory,
    /// in its order, are closed (or dropped) unless the mob is passing through one, or one
    /// is too far or not open, or another of its type is coming through.
    pub fn close_doors_passed(&mut self, me: usize, from: Option<Pos>, to: Option<Pos>) {
        let Some(doors) = self.brain(me).get_positions(Memory::DoorsToClose).cloned() else { return };
        let nearest = self.brain(me).get_entities(Memory::NearestLivingEntities).cloned();
        let mut keep = Vec::new();
        for door in doors {
            if from == Some(door) || to == Some(door) {
                keep.push(door);
                continue;
            }
            if !closer_to_center(door, self.entities[me].pos, 3.0) || !self.mob_door(door) {
                continue;
            }
            if !self.p.flag(self.get(door), P::Open) {
                continue;
            }
            if self.other_mobs_coming_through_door(me, door, nearest.as_deref()) {
                continue;
            }
            self.door_set_open(me, door, false);
        }
        self.brain_mut(me).set(Memory::DoorsToClose, MemoryValue::Positions(keep));
    }

    /// `areOtherMobsComingThroughDoor`.
    fn other_mobs_coming_through_door(&self, me: usize, door: Pos, nearest: Option<&[u64]>) -> bool {
        let Some(list) = nearest else { return false };
        let ty = self.entity_type_id(me);
        list.iter().filter_map(|&u| self.index_of(u)).any(|j| {
            self.entity_type_id(j) == ty
                && closer_to_center(door, self.entities[j].pos, 2.0)
                && self.mob_coming_through_door(j, door)
        })
    }

    /// `isMobComingThroughDoor`: the other's path (its navigation's) goes from or to the door.
    fn mob_coming_through_door(&self, j: usize, door: Pos) -> bool {
        if !self.brain_of(j).is_some_and(|b| b.has_memory(Memory::Path)) {
            return false;
        }
        let Some(path) = self.mob(j).nav.as_ref().and_then(|n| n.path()) else { return false };
        if path.is_done() {
            return false;
        }
        let Some(prev) = path.previous_node() else { return false };
        let next = path.next_node();
        door == Pos::new(prev.x, prev.y, prev.z) || door == Pos::new(next.x, next.y, next.z)
    }
}

/// `InteractWithDoor`: opens the doors on its path as it walks, remembers them, and closes
/// those it has passed.
#[derive(Clone, Debug, Default)]
pub struct InteractWithDoor {
    last_checked_node: Option<Pos>,
    remaining_cooldown: i32,
}

/// `InteractWithDoor.create()`.
pub fn interact_with_door() -> Box<dyn BehaviorControl> {
    OneShot::boxed(InteractWithDoor::default())
}

impl Trigger for InteractWithDoor {
    fn name(&self) -> &'static str {
        "InteractWithDoor"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::Path, Memory::DoorsToClose, Memory::NearestLivingEntities]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::Path, MemoryStatus::ValuePresent),
            (Memory::DoorsToClose, MemoryStatus::Registered),
            (Memory::NearestLivingEntities, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        // The `PATH` memory holds the navigation's path.
        let Some(path) = sim.mob(me).nav.as_ref().and_then(|n| n.path()).cloned() else { return false };
        if path.not_started() || path.is_done() {
            return false;
        }
        let next = path.next_node();
        let next = Pos::new(next.x, next.y, next.z);
        if self.last_checked_node == Some(next) {
            self.remaining_cooldown = 20;
        } else {
            self.remaining_cooldown -= 1;
            if self.remaining_cooldown > 0 {
                return false;
            }
        }
        self.last_checked_node = Some(next);
        let from = path.previous_node().map(|n| Pos::new(n.x, n.y, n.z)).expect("a started path");
        let remember = |sim: &mut Sim, p: Pos| {
            let mut doors = sim.brain(me).get_positions(Memory::DoorsToClose).cloned().unwrap_or_default();
            if !doors.contains(&p) {
                doors.push(p);
                if doors.len() > 1 {
                    let at = sim.entities[me].block_pos();
                    sim.note(at, "a mob remembers several doors to close, in a set whose order the game cannot fix");
                }
            }
            sim.brain_mut(me).set(Memory::DoorsToClose, MemoryValue::Positions(doors));
        };
        if sim.mob_door(from) {
            if !sim.p.flag(sim.get(from), P::Open) {
                sim.door_set_open(me, from, true);
            }
            remember(sim, from);
        }
        if sim.mob_door(next) && !sim.p.flag(sim.get(next), P::Open) {
            sim.door_set_open(me, next, true);
            remember(sim, next);
        }
        if sim.brain(me).has_memory(Memory::DoorsToClose) {
            sim.close_doors_passed(me, Some(from), Some(next));
        }
        true
    }
}

/// `SleepInBed`: lies down in its home bed when close to it and it is free, and gets up when
/// its rest ends or it is moved off the bed.
#[derive(Clone, Debug, Default)]
pub struct SleepInBed {
    next_ok_start_time: i64,
}

/// `new SleepInBed()`.
pub fn sleep_in_bed() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::Home, MemoryStatus::ValuePresent),
        (Memory::LastWoken, MemoryStatus::Registered),
        (Memory::LastSlept, MemoryStatus::Registered),
        (Memory::WalkTarget, MemoryStatus::Registered),
        (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
    ];
    Behavior::with_default_duration(SleepInBed::default(), entry).boxed()
}

impl Task for SleepInBed {
    fn name(&self) -> &'static str {
        "SleepInBed"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.entities[me].vehicle.is_some() {
            return false;
        }
        let Some(home) = sim.brain(me).get_pos(Memory::Home) else { return false };
        if let Some(woken) = sim.brain(me).get_long(Memory::LastWoken) {
            let since = sim.time as i64 - woken;
            if since > 0 && since < 100 {
                return false;
            }
        }
        let s = sim.get(home);
        closer_to_center(home, sim.entities[me].pos, 2.0)
            && sim.p.info(s).has_tag("minecraft:villagers_can_sleep_on_bed")
            && sim.p.data.get(s, "occupied") != Some("true")
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(bed) = sim.brain(me).get_pos(Memory::Home) else { return false };
        sim.brain(me).is_active(Activity::Rest)
            && sim.entities[me].pos[1] > bed.y as f64 + 0.4
            && closer_to_center(bed, sim.entities[me].pos, 1.14)
    }

    fn times_out(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if time <= self.next_ok_start_time {
            return;
        }
        if sim.brain(me).has_memory(Memory::DoorsToClose) {
            sim.close_doors_passed(me, None, None);
        }
        let home = sim.brain(me).get_pos(Memory::Home).expect("home");
        if sim.start_sleeping(me, home) {
            sim.brain_mut(me).set(Memory::LastSlept, MemoryValue::Long(time));
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::CantReachWalkTargetSince);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if sim.is_sleeping(me) {
            sim.stop_sleeping(me);
            self.next_ok_start_time = time + 40;
        }
    }
}

/// `WakeUp`: a sleeper whose rest is over gets up.
#[derive(Clone, Debug)]
pub struct WakeUp;

/// `WakeUp.create()`.
pub fn wake_up() -> Box<dyn BehaviorControl> {
    OneShot::boxed(WakeUp)
}

impl Trigger for WakeUp {
    fn name(&self) -> &'static str {
        "WakeUp"
    }

    fn memories(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).is_active(Activity::Rest) && sim.is_sleeping(me) {
            sim.stop_sleeping(me);
            true
        } else {
            false
        }
    }
}

/// `SetClosestHomeAsWalkTarget`: with no home, walks to the nearest reachable bed, asking
/// about at most four a time and not about one again for 40 ticks.
#[derive(Clone, Debug)]
pub struct SetClosestHomeAsWalkTarget {
    pub speed: f32,
    batch_cache: Vec<(Pos, i64)>,
    last_update: i64,
}

/// `SetClosestHomeAsWalkTarget.create(speedModifier)`.
pub fn set_closest_home_as_walk_target(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetClosestHomeAsWalkTarget { speed, batch_cache: Vec::new(), last_update: 0 })
}

impl Trigger for SetClosestHomeAsWalkTarget {
    fn name(&self) -> &'static str {
        "SetClosestHomeAsWalkTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, Memory::Home]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::WalkTarget, MemoryStatus::ValueAbsent), (Memory::Home, MemoryStatus::ValueAbsent)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let game_time = sim.time as i64;
        if game_time - self.last_update < 20 {
            return false;
        }
        let center = sim.entities[me].block_pos();
        let home = |t| t == PoiType::Home;
        let Some(closest) = sim.poi_find_closest(home, |_, _| true, center, 48, Occupancy::Any) else { return false };
        let (dx, dy, dz) = ((closest.x - center.x) as f64, (closest.y - center.y) as f64, (closest.z - center.z) as f64);
        if dx * dx + dy * dy + dz * dz <= 4.0 {
            return false;
        }
        let mut tried = 0;
        // RANDOM: `level.getGameTime() + level.getRandom().nextInt(20)`.
        self.last_update = game_time + sim.random.next_int(20) as i64;
        let mut pois = Vec::new();
        for r in sim.poi_in_range(home, center, 48, Occupancy::Any) {
            if self.batch_cache.iter().any(|(p, _)| *p == r.pos) {
                continue;
            }
            tried += 1;
            if tried >= 5 {
                continue;
            }
            self.batch_cache.push((r.pos, self.last_update + 40));
            pois.push((r.kind, r.pos));
        }
        let path = find_path_to_pois(sim, me, &pois);
        if let Some(path) = path.filter(|p| p.can_reach()) {
            let target = path.target();
            if sim.poi_type_at(target).is_some() {
                sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(target, self.speed, 1));
            }
        } else if tried < 5 {
            let last = self.last_update;
            self.batch_cache.retain(|&(_, t)| t >= last);
        }
        true
    }
}

/// `InsideBrownianWalk`: indoors, steps to a random neighbouring block it can stand on that is
/// also indoors.
#[derive(Clone, Debug)]
pub struct InsideBrownianWalk {
    pub speed: f32,
}

/// `InsideBrownianWalk.create(speedModifier)`.
pub fn inside_brownian_walk(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(InsideBrownianWalk { speed })
}

impl Trigger for InsideBrownianWalk {
    fn name(&self) -> &'static str {
        "InsideBrownianWalk"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        let b = sim.entities[me].block_pos();
        if sim.can_see_sky(b) {
            return false;
        }
        // `BlockPos.betweenClosedStream`: x fastest, then y, then z.
        let mut poses = Vec::new();
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    poses.push(Pos::new(b.x + x, b.y + y, b.z + z));
                }
            }
        }
        // `Collections.shuffle(poses)` with the JDK's own unseeded generator: the simulator
        // shuffles the same way from a generator seeded as entities are.
        let mut r = LegacyRandom::new(sim.entity_seeds.next_long());
        for i in (2..=poses.len()).rev() {
            // RANDOM: `rnd.nextInt(i)` in `Collections.shuffle`, on a generator the game seeds
            // uniquely.
            let j = r.next_int(i as i32) as usize;
            poses.swap(i - 1, j);
        }
        sim.note(b, "a mob indoors picks a step in an order drawn from a generator the game seeds uniquely");
        // `level.noCollision(body)` tests the body where it is, the same for every block.
        let ctx = sim.coll_ctx(me);
        let free = sim.colliders(&sim.entities[me].aabb(), &ctx).is_empty();
        let target = poses
            .into_iter()
            .find(|&p| !sim.can_see_sky(p) && crate::world::in_bounds(p) && sim.collision_face_full(p, rdk_core::Dir::Up) && free);
        if let Some(t) = target {
            sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(t, self.speed, 0));
        }
        true
    }
}

/// `GoToClosestVillage`: outside a village, walks to a spot `LandRandomPos` finds that is
/// nearer one (in sections), trying five.
#[derive(Clone, Debug)]
pub struct GoToClosestVillage {
    pub speed: f32,
    pub close_enough: i32,
}

/// `GoToClosestVillage.create(speedModifier, closeEnoughDistance)`.
pub fn go_to_closest_village(speed: f32, close_enough: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(GoToClosestVillage { speed, close_enough })
}

impl Trigger for GoToClosestVillage {
    fn name(&self) -> &'static str {
        "GoToClosestVillage"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        let b = sim.entities[me].block_pos();
        if sim.poi_is_village(b) {
            return false;
        }
        let here = sim.poi_sections_to_village(b);
        let mut target = None;
        for _ in 0..5 {
            // RANDOM: `LandRandomPos.getPos(body, 15, 7, p -> -sectionsToVillage(p))`, from the
            // mob's generator.
            let land = sim.with_nav(me, |s, nav, pm, r| {
                crate::path::land_pos(s, pm, nav, r, 15, 7, &mut |p| -(s.poi_sections_to_village(p) as f64))
            });
            if let Some(l) = land {
                let there = sim.poi_sections_to_village(crate::path::containing(l[0], l[1], l[2]));
                if there < here {
                    target = Some(l);
                    break;
                }
                if there == here {
                    target = Some(l);
                }
            }
        }
        if let Some(t) = target {
            sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget::to_point(t, self.speed, self.close_enough)));
        }
        true
    }
}

impl Sim {
    /// `BehaviorUtils.findSectionClosestToVillage(level, center, radius)`: the section in the
    /// cube (`SectionPos.cube`: x fastest, then y, then z... as `betweenClosedStream`) nearest a
    /// village, if nearer than the center's.
    pub fn find_section_closest_to_village(&self, center: (i32, i32, i32), radius: i32) -> (i32, i32, i32) {
        let here = self.poi_section_distance_to_village(center);
        let mut best: Option<((i32, i32, i32), i32)> = None;
        for z in center.2 - radius..=center.2 + radius {
            for y in center.1 - radius..=center.1 + radius {
                for x in center.0 - radius..=center.0 + radius {
                    let d = self.poi_section_distance_to_village((x, y, z));
                    if d < here && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some(((x, y, z), d));
                    }
                }
            }
        }
        best.map_or(center, |b| b.0)
    }
}

/// `VillageBoundRandomStroll`: strolls anywhere in a village; outside one, toward the nearest
/// section nearer a village.
#[derive(Clone, Debug)]
pub struct VillageBoundRandomStroll {
    pub speed: f32,
    pub max_xz: i32,
    pub max_y: i32,
}

/// `VillageBoundRandomStroll.create(speedModifier, maxXyDist, maxYDist)` (10 and 7 by default).
pub fn village_bound_random_stroll(speed: f32, max_xz: i32, max_y: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(VillageBoundRandomStroll { speed, max_xz, max_y })
}

impl Trigger for VillageBoundRandomStroll {
    fn name(&self) -> &'static str {
        "VillageBoundRandomStroll"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        let b = sim.entities[me].block_pos();
        let land = if sim.poi_is_village(b) {
            // RANDOM: `LandRandomPos.getPos(body, maxXyDist, maxYDist)`, from the mob's generator.
            sim.mob_land_random_pos(me, self.max_xz, self.max_y)
        } else {
            let section = (b.x >> 4, b.y >> 4, b.z >> 4);
            let best = sim.find_section_closest_to_village(section, 2);
            if best != section {
                let c = [(best.0 * 16 + 8) as f64 + 0.5, (best.1 * 16 + 8) as f64, (best.2 * 16 + 8) as f64 + 0.5];
                // RANDOM: `DefaultRandomPos.getPosTowards(body, maxXyDist, maxYDist, center,
                // PI / 2)`, from the mob's generator.
                sim.mob_default_random_pos_towards(me, self.max_xz, self.max_y, c, std::f32::consts::FRAC_PI_2 as f64)
            } else {
                // RANDOM: `LandRandomPos.getPos(body, maxXyDist, maxYDist)`.
                sim.mob_land_random_pos(me, self.max_xz, self.max_y)
            }
        };
        let v = land.map(|p| MemoryValue::Walk(WalkTarget::to_point(p, self.speed, 0)));
        sim.brain_mut(me).set_opt(Memory::WalkTarget, v);
        true
    }
}

/// `MoveToSkySeeingSpot`: indoors, walks to one of ten random spots that sees the sky with
/// nothing above it higher than the mob.
#[derive(Clone, Debug)]
pub struct MoveToSkySeeingSpot {
    pub speed: f32,
}

/// `MoveToSkySeeingSpot.create(speedModifier)`.
pub fn move_to_sky_seeing_spot(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(MoveToSkySeeingSpot { speed })
}

impl Sim {
    /// `getHeightmapPos(MOTION_BLOCKING, pos).getY()`: one above the highest block in the column
    /// that blocks motion or holds a fluid.
    pub fn motion_blocking_height(&self, x: i32, z: i32) -> i32 {
        for y in (crate::world::MIN_Y..=crate::world::MAX_Y).rev() {
            let p = Pos::new(x, y, z);
            let s = self.get(p);
            let id = self.p.info(s).id.as_str();
            let blocks = self.p.has_flag(s, flags::SOLID) && id != "minecraft:cobweb" && id != "minecraft:bamboo_sapling";
            if blocks || self.fluid_at(p).is_some() {
                return y + 1;
            }
        }
        crate::world::MIN_Y
    }

    /// `MoveToSkySeeingSpot.hasNoBlocksAbove`.
    pub fn has_no_blocks_above(&self, me: usize, target: Pos) -> bool {
        self.can_see_sky(target) && self.motion_blocking_height(target.x, target.z) as f64 <= self.entities[me].pos[1]
    }
}

impl Trigger for MoveToSkySeeingSpot {
    fn name(&self) -> &'static str {
        "MoveToSkySeeingSpot"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        let b = sim.entities[me].block_pos();
        if sim.can_see_sky(b) {
            return false;
        }
        for _ in 0..10 {
            let r = &mut sim.entities[me].random;
            // RANDOM: `random.nextInt(20) - 10`, `random.nextInt(6) - 3`, `random.nextInt(20) - 10`
            // on `body.getRandom()`.
            let (x, y, z) = (r.next_int(20) - 10, r.next_int(6) - 3, r.next_int(20) - 10);
            let p = Pos::new(b.x + x, b.y + y, b.z + z);
            if sim.has_no_blocks_above(me, p) {
                sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget::to_point(bottom_center(p), self.speed, 0)));
                break;
            }
        }
        true
    }
}

/// `LocateHidingPlace`: on hearing the bell, picks a bed to hide at: one within reach, else a
/// random one within the radius, else its home; forgets what it was doing and walks there.
#[derive(Clone, Debug)]
pub struct LocateHidingPlace {
    pub radius: i32,
    pub speed: f32,
    pub close_enough: i32,
}

/// `LocateHidingPlace.create(radius, speedModifier, closeEnoughDist)`.
pub fn locate_hiding_place(radius: i32, speed: f32, close_enough: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(LocateHidingPlace { radius, speed, close_enough })
}

impl Trigger for LocateHidingPlace {
    fn name(&self) -> &'static str {
        "LocateHidingPlace"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![
            Memory::WalkTarget,
            Memory::Home,
            Memory::HidingPlace,
            Memory::Path,
            Memory::LookTarget,
            Memory::BreedTarget,
            Memory::InteractionTarget,
        ]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let mut conds: Vec<(Memory, MemoryStatus)> =
            self.memories().into_iter().map(|m| (m, MemoryStatus::Registered)).collect();
        conds[0].1 = MemoryStatus::ValueAbsent;
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let center = sim.entities[me].block_pos();
        let at = sim.entities[me].pos;
        let home = |t| t == PoiType::Home;
        let close = self.close_enough as f64;
        let near = sim
            .poi_find(home, |_, _| true, center, self.close_enough + 1, Occupancy::Any)
            .filter(|&p| closer_to_center(p, at, close));
        let pos = match near {
            Some(p) => Some(p),
            // RANDOM: `Util.toShuffledList` on `body.getRandom()` in `PoiManager.getRandom`.
            None => match sim.poi_get_random(home, |_, _| true, Occupancy::Any, center, self.radius, PoiRandom::Entity(me)) {
                Some(p) => Some(p),
                None => sim.brain(me).get_pos(Memory::Home),
            },
        };
        if let Some(p) = pos {
            let b = sim.brain_mut(me);
            b.erase(Memory::Path);
            b.erase(Memory::LookTarget);
            b.erase(Memory::BreedTarget);
            b.erase(Memory::InteractionTarget);
            b.set(Memory::HidingPlace, MemoryValue::Pos(p));
            if !closer_to_center(p, at, close) {
                b.set(Memory::WalkTarget, walk_to_block(p, self.speed, self.close_enough));
            }
        }
        true
    }
}

/// `SetHiddenState`: counts the ticks spent at the hiding place; after the time (or 300 ticks
/// since the bell), stops hiding and goes back to its schedule.
#[derive(Clone, Debug)]
pub struct SetHiddenState {
    pub stay_hidden_ticks: i32,
    pub close_enough: i32,
    ticks_hidden: i32,
}

/// `SetHiddenState.create(seconds, closeEnoughDist)`.
pub fn set_hidden_state(seconds: i32, close_enough: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetHiddenState { stay_hidden_ticks: seconds * 20, close_enough, ticks_hidden: 0 })
}

impl Trigger for SetHiddenState {
    fn name(&self) -> &'static str {
        "SetHiddenState"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::HidingPlace, Memory::HeardBellTime]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let b = sim.brain(me);
        let (Some(hide), Some(heard)) = (b.get_pos(Memory::HidingPlace), b.get_long(Memory::HeardBellTime)) else {
            return false;
        };
        let timed_out = heard + 300 <= time;
        if self.ticks_hidden <= self.stay_hidden_ticks && !timed_out {
            let me_at = sim.entities[me].block_pos();
            let (dx, dy, dz) = ((hide.x - me_at.x) as f64, (hide.y - me_at.y) as f64, (hide.z - me_at.z) as f64);
            let c = self.close_enough as f64;
            if dx * dx + dy * dy + dz * dz < c * c {
                self.ticks_hidden += 1;
            }
        } else {
            let b = sim.brain_mut(me);
            b.erase(Memory::HeardBellTime);
            b.erase(Memory::HidingPlace);
            sim.brain_update_activity_from_schedule(me);
            self.ticks_hidden = 0;
        }
        true
    }
}

/// `UpdateActivityFromSchedule`.
#[derive(Clone, Debug)]
pub struct UpdateActivityFromSchedule;

/// `UpdateActivityFromSchedule.create()`.
pub fn update_activity_from_schedule() -> Box<dyn BehaviorControl> {
    OneShot::boxed(UpdateActivityFromSchedule)
}

impl Trigger for UpdateActivityFromSchedule {
    fn name(&self) -> &'static str {
        "UpdateActivityFromSchedule"
    }

    fn memories(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain_update_activity_from_schedule(me);
        true
    }
}

/// `StrollAroundPoi`: near a remembered point, strolls to a random spot every 180 ticks.
#[derive(Clone, Debug)]
pub struct StrollAroundPoi {
    pub memory: Memory,
    pub speed: f32,
    pub max_distance: i32,
    next_ok_start_time: i64,
}

/// `StrollAroundPoi.create(memoryType, speedModifier, maxDistanceFromPoi)`.
pub fn stroll_around_poi(memory: Memory, speed: f32, max_distance: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StrollAroundPoi { memory, speed, max_distance, next_ok_start_time: 0 })
}

impl Trigger for StrollAroundPoi {
    fn name(&self) -> &'static str {
        "StrollAroundPoi"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::Registered) {
            return false;
        }
        let Some(pos) = sim.brain(me).get_pos(self.memory) else { return false };
        if !closer_to_center(pos, sim.entities[me].pos, self.max_distance as f64) {
            return false;
        }
        if time <= self.next_ok_start_time {
            return true;
        }
        // RANDOM: `LandRandomPos.getPos(body, 8, 6)`, from the mob's generator.
        let land = sim.mob_land_random_pos(me, 8, 6);
        let v = land.map(|p| MemoryValue::Walk(WalkTarget::to_point(p, self.speed, 1)));
        sim.brain_mut(me).set_opt(Memory::WalkTarget, v);
        self.next_ok_start_time = time + 180;
        true
    }
}

/// `StrollToPoi`: near a remembered point, walks to it every 80 ticks.
#[derive(Clone, Debug)]
pub struct StrollToPoi {
    pub memory: Memory,
    pub speed: f32,
    pub close_enough: i32,
    pub max_distance: i32,
    next_ok_start_time: i64,
}

/// `StrollToPoi.create(memoryType, speedModifier, closeEnoughDist, maxDistanceFromPoi)`.
pub fn stroll_to_poi(memory: Memory, speed: f32, close_enough: i32, max_distance: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StrollToPoi { memory, speed, close_enough, max_distance, next_ok_start_time: 0 })
}

impl Trigger for StrollToPoi {
    fn name(&self) -> &'static str {
        "StrollToPoi"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, self.memory]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::Registered) {
            return false;
        }
        let Some(pos) = sim.brain(me).get_pos(self.memory) else { return false };
        if !closer_to_center(pos, sim.entities[me].pos, self.max_distance as f64) {
            return false;
        }
        if time <= self.next_ok_start_time {
            return true;
        }
        sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(pos, self.speed, self.close_enough));
        self.next_ok_start_time = time + 80;
        true
    }
}

/// `StrollToPoiList`: near a remembered point, walks every 100 ticks to a random one of a
/// remembered list (a farmer's farmland).
#[derive(Clone, Debug)]
pub struct StrollToPoiList {
    pub list: Memory,
    pub speed: f32,
    pub close_enough: i32,
    pub max_distance: i32,
    pub must_be_close_to: Memory,
    next_ok_start_time: i64,
}

/// `StrollToPoiList.create(strollToMemoryType, speedModifier, closeEnoughDist,
/// maxDistanceFromPoi, mustBeCloseToMemoryType)`.
pub fn stroll_to_poi_list(
    list: Memory,
    speed: f32,
    close_enough: i32,
    max_distance: i32,
    must_be_close_to: Memory,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(StrollToPoiList { list, speed, close_enough, max_distance, must_be_close_to, next_ok_start_time: 0 })
}

impl Trigger for StrollToPoiList {
    fn name(&self) -> &'static str {
        "StrollToPoiList"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, self.list, self.must_be_close_to]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::Registered) {
            return false;
        }
        let b = sim.brain(me);
        let (Some(list), Some(close_to)) = (b.get_positions(self.list).cloned(), b.get_pos(self.must_be_close_to)) else {
            return false;
        };
        if list.is_empty() {
            return false;
        }
        // RANDOM: `level.getRandom().nextInt(strollTo.size())`.
        let target = list[sim.random.next_int(list.len() as i32) as usize];
        if !closer_to_center(close_to, sim.entities[me].pos, self.max_distance as f64) {
            return false;
        }
        if time > self.next_ok_start_time {
            sim.brain_mut(me).set(Memory::WalkTarget, walk_to_block(target, self.speed, self.close_enough));
            self.next_ok_start_time = time + 100;
        }
        true
    }
}

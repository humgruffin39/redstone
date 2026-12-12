//! Behaviors of idle animals: `SetEntityLookTargetSometimes`, `AnimalMakeLove`,
//! `FollowTemptation`, `BabyFollowAdult`, `RandomLookAround`, `RandomStroll.stroll`,
//! `SetWalkTargetFromLookTarget`.

use crate::Sim;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, OneShot, Task, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker, WalkTarget};
use crate::mob::util::{clamp, cos, sin, wrap_degrees};
use crate::random::LegacyRandom;

/// `UniformInt.sample`: `Mth.randomBetweenInclusive`.
pub fn sample(r: &mut LegacyRandom, min: i32, max: i32) -> i32 {
    r.next_int(max - min + 1) + min
}

/// `SetEntityLookTargetSometimes`: now and then looks at the nearest visible entity of a type
/// within a distance.
#[derive(Clone, Debug)]
pub struct SetEntityLookTargetSometimes {
    /// The entity type, or `None` for any.
    pub type_id: Option<&'static str>,
    /// `maxDistSqr`, a float.
    pub max_dist_sqr: f32,
    /// `Ticker.interval`.
    pub interval: (i32, i32),
    /// `Ticker.ticksUntilNextStart`.
    ticks_until_next_start: i32,
}

/// `SetEntityLookTargetSometimes.create(type, maxDist, interval)`.
pub fn set_entity_look_target_sometimes(
    type_id: Option<&'static str>,
    max_dist: f32,
    interval: (i32, i32),
) -> Box<dyn BehaviorControl> {
    assert!(interval.0 > 1, "the ticker needs an interval above 1");
    OneShot::boxed(SetEntityLookTargetSometimes {
        type_id,
        max_dist_sqr: max_dist * max_dist,
        interval,
        ticks_until_next_start: 0,
    })
}

impl SetEntityLookTargetSometimes {
    /// `Ticker.tickDownAndCheck`.
    fn tick_down_and_check(&mut self, r: &mut LegacyRandom) -> bool {
        if self.ticks_until_next_start == 0 {
            // RANDOM: `this.interval.sample(random)` on `level.getRandom()`.
            self.ticks_until_next_start = sample(r, self.interval.0, self.interval.1) - 1;
            false
        } else {
            self.ticks_until_next_start -= 1;
            self.ticks_until_next_start == 0
        }
    }
}

impl Trigger for SetEntityLookTargetSometimes {
    fn name(&self) -> &'static str {
        "SetEntityLookTargetSometimes"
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
        let (ty, max) = (self.type_id, self.max_dist_sqr as f64);
        let target = sim.visible_find_closest(me, |s, j| {
            ty.is_none_or(|t| s.entity_type_id(j) == t) && s.dist_sqr_between(j, me) <= max
        });
        let Some(j) = target else { return false };
        if !self.tick_down_and_check(&mut sim.random) {
            return false;
        }
        let uid = sim.entities[j].uid;
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        true
    }
}

/// `AnimalMakeLove`: in love, walks to a visible partner of a type that is too, and breeds
/// after a drawn time.
#[derive(Clone, Debug)]
pub struct AnimalMakeLove {
    pub partner_type: &'static str,
    pub speed: f32,
    pub close_enough: i32,
    spawn_child_at: i64,
}

/// `new AnimalMakeLove(partnerType, speedModifier, closeEnoughDistance)`.
pub fn animal_make_love(partner_type: &'static str, speed: f32, close_enough: i32) -> Box<dyn BehaviorControl> {
    animal_make_love_behavior(partner_type, speed, close_enough).boxed()
}

/// [`animal_make_love`], unboxed.
pub fn animal_make_love_behavior(
    partner_type: &'static str,
    speed: f32,
    close_enough: i32,
) -> Behavior<AnimalMakeLove> {
    let entry = vec![
        (Memory::NearestVisibleLivingEntities, MemoryStatus::ValuePresent),
        (Memory::BreedTarget, MemoryStatus::ValueAbsent),
        (Memory::WalkTarget, MemoryStatus::Registered),
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::IsPanicking, MemoryStatus::ValueAbsent),
    ];
    let t = AnimalMakeLove { partner_type, speed, close_enough, spawn_child_at: 0 };
    Behavior::new(t, entry, 110, 110)
}

impl AnimalMakeLove {
    /// `findValidBreedPartner`.
    fn find_partner(&self, sim: &mut Sim, me: usize) -> Option<usize> {
        let ty = self.partner_type;
        sim.visible_find_closest(me, |s, j| {
            s.entity_type_id(j) == ty
                && s.is_mob(j)
                && s.entity_is_class(j, "Animal")
                && s.animal_can_mate(me, j)
                && !s.is_panicking(j)
        })
    }

    /// `getBreedTarget`, if it is still there.
    fn breed_target(sim: &Sim, me: usize) -> Option<usize> {
        sim.brain(me).get_entity(Memory::BreedTarget).and_then(|u| sim.index_of(u))
    }
}

impl Task for AnimalMakeLove {
    fn name(&self) -> &'static str {
        "AnimalMakeLove"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.animal_in_love(me) && self.find_partner(sim, me).is_some()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(partner) = self.find_partner(sim, me) else { return };
        let (mu, pu) = (sim.entities[me].uid, sim.entities[partner].uid);
        sim.brain_mut(me).set(Memory::BreedTarget, MemoryValue::Entity(pu));
        if let Some(b) = sim.brain_of_mut(partner) {
            b.set(Memory::BreedTarget, MemoryValue::Entity(mu));
        }
        sim.brain_lock_gaze_and_walk_to_each_other(me, partner, self.speed, self.close_enough);
        // RANDOM: `60 + body.getRandom().nextInt(50)`.
        let duration = 60 + sim.entities[me].random.next_int(50);
        self.spawn_child_at = time + duration as i64;
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        // `hasBreedTargetOfRightType`.
        let Some(partner) = AnimalMakeLove::breed_target(sim, me) else { return false };
        if sim.entity_type_id(partner) != self.partner_type {
            return false;
        }
        sim.is_alive(partner)
            && sim.animal_can_mate(me, partner)
            && sim.brain_entity_is_visible(me, partner)
            && time <= self.spawn_child_at
            && !sim.is_panicking(me)
            && !sim.is_panicking(partner)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let Some(partner) = AnimalMakeLove::breed_target(sim, me) else { return };
        sim.brain_lock_gaze_and_walk_to_each_other(me, partner, self.speed, self.close_enough);
        if sim.closer_than(me, partner, 3.0) && time >= self.spawn_child_at {
            sim.animal_spawn_child(me, partner);
            sim.brain_mut(me).erase(Memory::BreedTarget);
            if let Some(b) = sim.brain_of_mut(partner) {
                b.erase(Memory::BreedTarget);
            }
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.erase(Memory::BreedTarget);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::LookTarget);
        self.spawn_child_at = 0;
    }
}

/// `FollowTemptation`: follows `TEMPTING_PLAYER` until close enough, then cools down.
#[derive(Clone, Debug)]
pub struct FollowTemptation {
    /// `speedModifier` of the mob.
    pub speed: fn(&Sim, usize) -> f32,
    /// `closeEnoughDistance` of the mob.
    pub close_enough: fn(&Sim, usize) -> f64,
    pub look_in_the_eyes: bool,
}

/// `new FollowTemptation(speedModifier, closeEnoughDistance)`.
pub fn follow_temptation(
    speed: fn(&Sim, usize) -> f32,
    close_enough: fn(&Sim, usize) -> f64,
) -> Box<dyn BehaviorControl> {
    follow_temptation_looking(speed, close_enough, false)
}

/// `new FollowTemptation(speedModifier, closeEnoughDistance, lookInTheEyes)`: with
/// `look_in_the_eyes`, it walks to the player's eyes (a flier).
pub fn follow_temptation_looking(
    speed: fn(&Sim, usize) -> f32,
    close_enough: fn(&Sim, usize) -> f64,
    look_in_the_eyes: bool,
) -> Box<dyn BehaviorControl> {
    follow_temptation_behavior(speed, close_enough, look_in_the_eyes).boxed()
}

/// [`follow_temptation_looking`], unboxed.
pub fn follow_temptation_behavior(
    speed: fn(&Sim, usize) -> f32,
    close_enough: fn(&Sim, usize) -> f64,
    look_in_the_eyes: bool,
) -> Behavior<FollowTemptation> {
    let entry = vec![
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::WalkTarget, MemoryStatus::Registered),
        (Memory::TemptationCooldownTicks, MemoryStatus::ValueAbsent),
        (Memory::TemptingPlayer, MemoryStatus::ValuePresent),
        (Memory::BreedTarget, MemoryStatus::ValueAbsent),
        (Memory::IsPanicking, MemoryStatus::ValueAbsent),
    ];
    Behavior::with_default_duration(FollowTemptation { speed, close_enough, look_in_the_eyes }, entry)
}

impl Task for FollowTemptation {
    fn name(&self) -> &'static str {
        "FollowTemptation"
    }

    fn times_out(&self) -> bool {
        false
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        b.has_memory(Memory::TemptingPlayer) && !b.has_memory(Memory::BreedTarget) && !b.has_memory(Memory::IsPanicking)
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.set(Memory::TemptationCooldownTicks, MemoryValue::Int(100));
        b.erase(Memory::WalkTarget);
        b.erase(Memory::LookTarget);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(uid) = sim.brain(me).get_entity(Memory::TemptingPlayer) else { return };
        let Some(player) = sim.index_of(uid) else { return };
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        let close = (self.close_enough)(sim, me);
        if sim.dist_sqr_between(me, player) < close * close {
            sim.brain_mut(me).erase(Memory::WalkTarget);
        } else {
            let eyes = self.look_in_the_eyes;
            let target = PositionTracker::Entity { uid, track_eye: eyes, target_eye: eyes };
            let w = WalkTarget { target, speed: (self.speed)(sim, me), close_enough: 2 };
            sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
    }
}

/// `BabyFollowAdult`: a baby walks to the nearest visible adult when it is within the follow
/// range but not too near.
#[derive(Clone, Debug)]
pub struct BabyFollowAdult {
    /// `followRange`, inclusive.
    pub range: (i32, i32),
    pub speed: f32,
    /// The `Function<LivingEntity, Float>` form of the speed, which `speed` stands for if none.
    pub speed_fn: Option<fn(&Sim, usize) -> f32>,
    /// `nearestVisibleType`.
    pub memory: Memory,
    pub target_eye: bool,
}

/// `BabyFollowAdult.create(followRange, speedModifier)`.
pub fn baby_follow_adult(range: (i32, i32), speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(BabyFollowAdult { range, speed, speed_fn: None, memory: Memory::NearestVisibleAdult, target_eye: false })
}

/// `BabyFollowAdult.create(followRange, speedModifier, nearestVisibleType, targetEyeHeight)`
/// with the speed given by a function of the mob.
pub fn baby_follow_adult_with(
    range: (i32, i32),
    speed: fn(&Sim, usize) -> f32,
    memory: Memory,
    target_eye: bool,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(BabyFollowAdult { range, speed: 0.0, speed_fn: Some(speed), memory, target_eye })
}

impl Trigger for BabyFollowAdult {
    fn name(&self) -> &'static str {
        "BabyFollowAdult"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![self.memory, Memory::LookTarget, Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (self.memory, MemoryStatus::ValuePresent),
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
        ];
        if !sim.brain(me).check_all(&conds) || !sim.living(me).is_baby() {
            return false;
        }
        let Some(uid) = sim.brain(me).get_entity(self.memory) else { return false };
        let Some(adult) = sim.index_of(uid) else { return false };
        let (min, max) = self.range;
        if sim.closer_than(me, adult, (max + 1) as f64) && !sim.closer_than(me, adult, min as f64) {
            let eye = self.target_eye;
            let speed = self.speed_fn.map_or(self.speed, |f| f(sim, me));
            let w = WalkTarget {
                target: PositionTracker::Entity { uid, track_eye: eye, target_eye: eye },
                speed,
                close_enough: min - 1,
            };
            let b = sim.brain_mut(me);
            b.set(
                Memory::LookTarget,
                MemoryValue::Look(PositionTracker::Entity { uid, track_eye: true, target_eye: eye }),
            );
            b.set(Memory::WalkTarget, MemoryValue::Walk(w));
            true
        } else {
            false
        }
    }
}

/// `RandomLookAround`: looks a drawn way, then waits a drawn time.
#[derive(Clone, Debug)]
pub struct RandomLookAround {
    pub interval: (i32, i32),
    pub max_yaw: f32,
    pub min_pitch: f32,
    pub pitch_range: f32,
}

/// `new RandomLookAround(interval, maxYaw, minPitch, maxPitch)`.
pub fn random_look_around(
    interval: (i32, i32),
    max_yaw: f32,
    min_pitch: f32,
    max_pitch: f32,
) -> Box<dyn BehaviorControl> {
    assert!(min_pitch <= max_pitch, "Minimum pitch is larger than maximum pitch!");
    let entry =
        vec![(Memory::LookTarget, MemoryStatus::ValueAbsent), (Memory::GazeCooldownTicks, MemoryStatus::ValueAbsent)];
    let t = RandomLookAround { interval, max_yaw, min_pitch, pitch_range: max_pitch - min_pitch };
    Behavior::with_default_duration(t, entry).boxed()
}

/// `Vec3.directionFromRotation(rotX, rotY)`.
pub(crate) fn direction_from_rotation(rot_x: f32, rot_y: f32) -> [f64; 3] {
    let rad = std::f32::consts::PI / 180.0;
    let y_cos = cos((-rot_y * rad - std::f32::consts::PI) as f64);
    let y_sin = sin((-rot_y * rad - std::f32::consts::PI) as f64);
    let x_cos = -cos((-rot_x * rad) as f64);
    let x_sin = sin((-rot_x * rad) as f64);
    [(y_sin * x_cos) as f64, x_sin as f64, (y_cos * x_cos) as f64]
}

impl Task for RandomLookAround {
    fn name(&self) -> &'static str {
        "RandomLookAround"
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let y_rot = sim.living(me).y_rot;
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextFloat() * this.pitchRange + this.minPitch` on `body.getRandom()`.
        let pitch = clamp(r.next_float() * self.pitch_range + self.min_pitch, -90.0, 90.0);
        // RANDOM: `body.getYRot() + 2.0F * random.nextFloat() * this.maxYaw - this.maxYaw`.
        let rotation = wrap_degrees(y_rot + 2.0 * r.next_float() * self.max_yaw - self.max_yaw);
        // RANDOM: `this.interval.sample(random)`.
        let cooldown = sample(r, self.interval.0, self.interval.1);
        let d = direction_from_rotation(pitch, rotation);
        let e = &sim.entities[me];
        let eye = [e.pos[0] + d[0], e.pos[1] + e.eye_height() as f64 + d[1], e.pos[2] + d[2]];
        let b = sim.brain_mut(me);
        b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::point(eye)));
        b.set(Memory::GazeCooldownTicks, MemoryValue::Int(cooldown));
    }
}

/// `RandomStroll.stroll`: sets a walk target `LandRandomPos.getPos(body, 10, 7)` picks, or
/// erases it when none is found.
#[derive(Clone, Debug)]
pub struct RandomStroll {
    pub speed: f32,
    pub may_stroll_from_water: bool,
    /// `LandRandomPos.getPos`'s horizontal and vertical distances: 10 and 7 by default.
    pub max_xz: i32,
    pub max_y: i32,
}

/// `RandomStroll.stroll(speedModifier)`.
pub fn random_stroll(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(RandomStroll { speed, may_stroll_from_water: true, max_xz: 10, max_y: 7 })
}

/// `RandomStroll.stroll(speedModifier, mayStrollFromWater)`.
pub fn random_stroll_from_water(speed: f32, may_stroll_from_water: bool) -> Box<dyn BehaviorControl> {
    OneShot::boxed(RandomStroll { speed, may_stroll_from_water, max_xz: 10, max_y: 7 })
}

/// `RandomStroll.stroll(speedModifier, maxHorizontalDistance, maxVerticalDistance)`.
pub fn random_stroll_within(speed: f32, max_xz: i32, max_y: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(RandomStroll { speed, may_stroll_from_water: true, max_xz, max_y })
}

impl Trigger for RandomStroll {
    fn name(&self) -> &'static str {
        "RandomStroll"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        if !self.may_stroll_from_water && sim.is_in_water(me) {
            return false;
        }
        // RANDOM: `LandRandomPos.getPos(body, maxXz, maxY)`, from the mob's generator.
        let p = sim.mob_land_random_pos(me, self.max_xz, self.max_y);
        let v = p.map(|p| MemoryValue::Walk(WalkTarget::to_point(p, self.speed, 0)));
        sim.brain_mut(me).set_opt(Memory::WalkTarget, v);
        true
    }
}

/// `SetWalkTargetFromLookTarget`: walks to what it looks at.
#[derive(Clone, Debug)]
pub struct SetWalkTargetFromLookTarget {
    pub speed: f32,
    pub close_enough: i32,
    /// `canSetWalkTargetPredicate` and the speed as a function of the mob, if given.
    pub can_set: Option<fn(&Sim, usize) -> bool>,
    pub speed_fn: Option<fn(&Sim, usize) -> f32>,
}

/// `SetWalkTargetFromLookTarget.create(speedModifier, closeEnoughDistance)`.
pub fn set_walk_target_from_look_target(speed: f32, close_enough: i32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetWalkTargetFromLookTarget { speed, close_enough, can_set: None, speed_fn: None })
}

/// `SetWalkTargetFromLookTarget.create(canSetWalkTargetPredicate, speedModifier,
/// closeEnoughDistance)`.
pub fn set_walk_target_from_look_target_if(
    can_set: fn(&Sim, usize) -> bool,
    speed: fn(&Sim, usize) -> f32,
    close_enough: i32,
) -> Box<dyn BehaviorControl> {
    OneShot::boxed(SetWalkTargetFromLookTarget { speed: 0.0, close_enough, can_set: Some(can_set), speed_fn: Some(speed) })
}

impl Trigger for SetWalkTargetFromLookTarget {
    fn name(&self) -> &'static str {
        "SetWalkTargetFromLookTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::WalkTarget, MemoryStatus::ValueAbsent), (Memory::LookTarget, MemoryStatus::ValuePresent)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        if self.can_set.is_some_and(|f| !f(sim, me)) {
            return false;
        }
        let Some(t) = sim.brain(me).look_target().cloned() else { return false };
        let speed = self.speed_fn.map_or(self.speed, |f| f(sim, me));
        let w = WalkTarget { target: t, speed, close_enough: self.close_enough };
        sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(w));
        true
    }
}

//! The common behaviors (`net.minecraft.world.entity.ai.behavior`), each a [`Task`] wrapped in a
//! [`Behavior`](super::Behavior) or a [`Trigger`] wrapped in a [`OneShot`](super::OneShot),
//! with a constructor function named as the Java one.
//!
//! - `basic.rs`: `Swim`, `AnimalPanic`, `LookAtTargetSink`, `MoveToTargetSink`,
//!   `CountDownCooldownTicks`.
//! - `idle.rs`: `SetEntityLookTargetSometimes`, `AnimalMakeLove`, `FollowTemptation`,
//!   `BabyFollowAdult`, `RandomLookAround`, `RandomStroll`, `SetWalkTargetFromLookTarget`.
//! - `stroll.rs`: `RandomStroll.fly` and `RandomStroll.swim`.
//! - `charge.rs`: `ChargeAttack`.
//! - `spear.rs`: `SpearApproach`, `SpearAttack` and `SpearRetreat`.
//! - `jump.rs`: `LongJumpMidJump`, `LongJumpToRandomPos` and `LongJumpToPreferredBlock`.
//!
//! [`Task`]: super::Task
//! [`Trigger`]: super::Trigger

mod basic;
mod charge;
pub mod combat;
mod idle;
pub mod jump;
pub mod misc;
pub mod poi;
pub mod ram;
pub mod spear;
mod stroll;

pub use basic::{
    AnimalPanic, CountDownCooldownTicks, LookAtTargetSink, MoveToTargetSink, Swim, animal_panic,
    animal_panic_flying,
    count_down_cooldown_ticks, look_at_target_sink, move_to_target_sink, move_to_target_sink_timed, swim,
};
pub use idle::{
    AnimalMakeLove, BabyFollowAdult, FollowTemptation, RandomLookAround, RandomStroll, SetEntityLookTargetSometimes,
    SetWalkTargetFromLookTarget, animal_make_love, animal_make_love_behavior, baby_follow_adult,
    baby_follow_adult_with, follow_temptation, follow_temptation_behavior, follow_temptation_looking,
    random_look_around, random_stroll, random_stroll_from_water, random_stroll_within,
    set_entity_look_target_sometimes, set_walk_target_from_look_target, set_walk_target_from_look_target_if,
};

pub use charge::{ChargeAttack, charge_attack};
pub use idle::sample;
pub(crate) use idle::direction_from_rotation;
pub use stroll::{RandomFlyOrSwim, StrollIn, random_stroll_fly, random_stroll_swim, target_fly_pos, target_swim_pos};

use super::memory::{Memory, MemoryValue, PositionTracker, WalkTarget};
use crate::Sim;

impl Sim {
    /// `BehaviorUtils.lookAtEntity`: `looker` remembers to look at `target`'s eyes.
    pub fn brain_look_at_entity(&mut self, looker: usize, target: usize) {
        let uid = self.entities[target].uid;
        if let Some(b) = self.brain_of_mut(looker) {
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::entity(uid, true)));
        }
    }

    /// `BehaviorUtils.setWalkAndLookTargetMemories(walker, entity, speed, closeEnough)`.
    pub fn brain_set_walk_and_look_target(&mut self, walker: usize, target: usize, speed: f32, close_enough: i32) {
        let t = PositionTracker::entity(self.entities[target].uid, true);
        if let Some(b) = self.brain_of_mut(walker) {
            b.set(Memory::LookTarget, MemoryValue::Look(t.clone()));
            b.set(Memory::WalkTarget, MemoryValue::Walk(WalkTarget { target: t, speed, close_enough }));
        }
    }

    /// `BehaviorUtils.lockGazeAndWalkToEachOther`.
    pub fn brain_lock_gaze_and_walk_to_each_other(&mut self, a: usize, b: usize, speed: f32, close_enough: i32) {
        self.brain_look_at_entity(a, b);
        self.brain_look_at_entity(b, a);
        self.brain_set_walk_and_look_target(a, b, speed, close_enough);
        self.brain_set_walk_and_look_target(b, a, speed, close_enough);
    }

    /// `BehaviorUtils.entityIsVisible(brain, target)`.
    pub fn brain_entity_is_visible(&mut self, me: usize, target: usize) -> bool {
        let uid = self.entities[target].uid;
        self.visible_contains(me, uid)
    }

    /// `Entity.closerThan(other, distance)`.
    pub fn closer_than(&self, i: usize, j: usize, d: f64) -> bool {
        self.dist_sqr_between(i, j) < d * d
    }
}

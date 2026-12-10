//! The game's common goals (`net.minecraft.world.entity.ai.goal`), each a struct with the fields
//! its Java class keeps and a constructor taking what the Java constructor takes (without the
//! mob, which every method gets as an index).
//!
//! - `basic.rs`: floating, strolling, looking around and at players, panicking, climbing out of
//!   powder snow, moving back home.
//! - `animal.rs`: breeding, being tempted, following a parent.
//! - `combat.rs`: melee attacks, leaping at a target.
//! - `target.rs`: `TargetGoal` and the target selector's goals.

mod animal;
mod basic;
mod combat;
mod target;

pub use animal::{BreedGoal, FollowParentGoal, TemptGoal};
pub use basic::{
    ClimbOnTopOfPowderSnowGoal, FloatGoal, LookAtPlayerGoal, MoveTowardsRestrictionGoal, PanicGoal,
    RandomLookAroundGoal, RandomStrollGoal, StrollPosition,
};
pub use combat::{LeapAtTargetGoal, MeleeAttackGoal};
pub use target::{HurtByTargetGoal, NearestAttackableTargetGoal, TargetGoal};

use crate::Sim;
use crate::world::Stack;

/// `Predicate<ItemStack>` as goals take it.
pub type ItemTest = fn(&Sim, &Stack) -> bool;

/// Whether an item is in an item tag, for [`ItemTest`]s.
pub fn item_in_tag(sim: &Sim, stack: &Stack, tag: &str) -> bool {
    sim.p.data.item(&stack.item).is_some_and(|i| i.has_tag(tag))
}

impl Sim {
    /// `Entity.hasControllingPassenger` for a mob: its first passenger is a mob, and it has AI.
    pub fn mob_has_controlling_passenger(&self, i: usize) -> bool {
        if self.mob(i).no_ai {
            return false;
        }
        self.entities[i].passengers.first().and_then(|u| self.index_of(*u)).is_some_and(|j| self.is_mob(j))
    }

    /// `getLastDamageSource`: the damage type of the last hurt, forgotten after 40 ticks.
    pub fn last_damage_source(&self, i: usize) -> Option<&str> {
        let (kind, at) = self.living(i).last_damage.as_ref()?;
        if self.time.saturating_sub(*at) > 40 {
            return None;
        }
        Some(kind.as_str())
    }

    /// `DefaultRandomPos.getPos(mob, h, v)`, weighed by the mob's walk target value.
    pub fn mob_default_random_pos(&mut self, i: usize, h: i32, v: i32) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::default_pos(sim, pm, nav, r, h, v, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }

    /// `LandRandomPos.getPos(mob, h, v)`.
    pub fn mob_land_random_pos(&mut self, i: usize, h: i32, v: i32) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::land_pos(sim, pm, nav, r, h, v, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }

    /// `DefaultRandomPos.getPosTowards(mob, h, v, towards, maxRadians)`.
    pub fn mob_default_random_pos_towards(
        &mut self,
        i: usize,
        h: i32,
        v: i32,
        towards: [f64; 3],
        max_radians: f64,
    ) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::default_pos_towards(sim, pm, nav, r, h, v, towards, max_radians, &mut |p| {
                sim.walk_target_value(i, p) as f64
            })
        })
    }

    /// `DefaultRandomPos.getPosAway(mob, h, v, avoid)`.
    pub fn mob_default_random_pos_away(&mut self, i: usize, h: i32, v: i32, avoid: [f64; 3]) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::default_pos_away(sim, pm, nav, r, h, v, avoid, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }

    /// `LandRandomPos.getPosAway(mob, h, v, avoid)`.
    pub fn mob_land_random_pos_away(&mut self, i: usize, h: i32, v: i32, avoid: [f64; 3]) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::land_pos_away(sim, pm, nav, r, h, v, avoid, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }

    /// `LandRandomPos.getPosTowards(mob, h, v, towards)`.
    pub fn mob_land_random_pos_towards(&mut self, i: usize, h: i32, v: i32, towards: [f64; 3]) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::land_pos_towards(sim, pm, nav, r, h, v, towards, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }
}

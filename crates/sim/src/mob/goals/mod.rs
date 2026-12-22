//! The game's common goals (`net.minecraft.world.entity.ai.goal`), each a struct with the fields
//! its Java class keeps and a constructor taking what the Java constructor takes (without the
//! mob, which every method gets as an index).
//!
//! - `basic.rs`: floating, strolling (on land, in water, in the air, back to a village), looking
//!   around and at players, panicking, climbing out of powder snow, moving back home.
//! - `animal.rs`: breeding, being tempted, following a parent.
//! - `combat.rs`: melee attacks (and the zombie's and ocelot's), leaping at a target, moving
//!   toward it.
//! - `ranged.rs`: ranged attacks, with a bow or a crossbow, and using an item.
//! - `flee.rs`: avoiding entities, fleeing and avoiding the sun.
//! - `door.rs`: opening and breaking doors.
//! - `block.rs`: moving to a block, removing or eating it, cats lying and sitting on one.
//! - `water.rs`: finding a liquid, breathing air, dolphin jumps.
//! - `tame.rs`: what tame animals do: sitting, following the owner, landing on its shoulder,
//!   begging, and the owner's fights.
//! - `follow.rs`: following mobs, a fish school's leader, a boat, a llama caravan.
//! - `horse.rs`: an untamed horse throwing its rider, standing on its hind legs.
//! - `village.rs`: villages, trading, iron golems.
//! - `raid.rs`: raiders.
//! - `target.rs`: `TargetGoal` and the target selector's goals.

mod animal;
mod basic;
mod block;
mod combat;
mod door;
mod flee;
mod follow;
mod horse;
mod raid;
mod ranged;
mod tame;
mod target;
pub(crate) mod village;
pub(crate) mod water;

pub use animal::{BreedGoal, FollowParentGoal, TemptGoal, TemptNav};
pub use basic::{
    ClimbOnTopOfPowderSnowGoal, FloatGoal, LookAtPlayerGoal, LookVariant, MoveTowardsRestrictionGoal, PanicGoal,
    RandomLookAroundGoal, RandomStrollGoal, StrollPosition,
};
pub use block::{
    BlockSound, BlockTest, CatLieOnBlockGoal, CatSitOnBlockGoal, EatBlockGoal, MoveToBlock, MoveToBlockGoal,
    RemoveBlockGoal,
};
pub use combat::{LeapAtTargetGoal, MeleeAttackGoal, MoveTowardsTargetGoal, OcelotAttackGoal, ZombieAttackGoal};
pub use door::{BreakDoorGoal, DifficultyTest, OpenDoorGoal, is_wooden_door};
pub use flee::{AvoidEntityGoal, FleeSunGoal, RestrictSunGoal};
pub use follow::{FollowFlockLeaderGoal, FollowMobGoal, FollowPlayerRiddenEntityGoal, LlamaFollowCaravanGoal};
pub use horse::{RandomStandGoal, RunAroundLikeCrazyGoal};
pub use raid::{NearestAttackableWitchTargetGoal, NearestHealableRaiderTargetGoal, PathfindToRaidGoal};
pub use ranged::{CrossbowState, RangedAttackGoal, RangedBowAttackGoal, RangedCrossbowAttackGoal, UseItemGoal};
pub use tame::{
    BegGoal, FollowOwnerGoal, LandOnOwnersShoulderGoal, NonTameRandomTargetGoal, OwnerHurtByTargetGoal,
    OwnerHurtTargetGoal, SitWhenOrderedToGoal,
};
pub use target::{HurtByTargetGoal, NearestAttackableTargetGoal, ResetUniversalAngerTargetGoal, TargetGoal};
pub use village::{
    DefendVillageTargetGoal, MoveThroughVillageGoal, OfferFlowerGoal, StrollThroughVillageGoal, TradeWithPlayerGoal,
};
pub use water::{BreathAirGoal, DolphinJumpGoal, TryFindLiquidGoal, random_swimmable_pos, view_vector_old};

use crate::Sim;
use crate::path::NavKind;
use crate::world::Stack;

/// `Predicate<LivingEntity>` as goals take it, given the simulator and the entity.
pub type LivingTest = fn(&Sim, usize) -> bool;

/// `EntitySelector.NO_CREATIVE_OR_SPECTATOR`.
pub fn no_creative_or_spectator(sim: &Sim, j: usize) -> bool {
    !sim.is_spectator(j) && !sim.is_creative(j)
}

/// `Level.isBrightOutside`: no fixed time (the overworld has none) and a sky darkened by less
/// than 4.
pub(crate) fn bright_outside(sim: &Sim) -> bool {
    !sim.dimension_type().has_fixed_time && sim.sky_darken() < 4
}

/// `Predicate<ItemStack>` as goals take it.
pub type ItemTest = fn(&Sim, &Stack) -> bool;

/// Whether an item is in an item tag, for [`ItemTest`]s.
pub fn item_in_tag(sim: &Sim, stack: &Stack, tag: &str) -> bool {
    sim.p.data.item(&stack.item).is_some_and(|i| i.has_tag(tag))
}

impl Sim {
    /// `Mob.getControllingPassenger`: its first passenger, if that is a mob that can control a
    /// vehicle (`#non_controlling_rider` cannot) and mob `i` has AI.
    pub(crate) fn mob_controller(&self, i: usize) -> Option<usize> {
        if self.mob(i).no_ai {
            return None;
        }
        let j = self.entities[i].passengers.first().and_then(|u| self.index_of(*u))?;
        (self.is_mob(j) && !self.entity_type_is(j, "minecraft:non_controlling_rider")).then_some(j)
    }

    /// `Entity.hasControllingPassenger` for a mob ridden by mobs.
    pub fn mob_has_controlling_passenger(&self, i: usize) -> bool {
        self.mob_controller(i).is_some()
    }

    /// `getControlledVehicle() instanceof Mob`: the mob that mob `i` rides and steers.
    pub(crate) fn mob_steered_vehicle(&self, i: usize) -> Option<usize> {
        let v = self.entities[i].vehicle.and_then(|u| self.index_of(u))?;
        (self.is_mob(v) && self.mob_controller(v) == Some(i)).then_some(v)
    }

    /// The mob whose navigation and move control `Mob.getNavigation` and `Mob.getMoveControl` of
    /// mob `i` give: the vehicle it steers, else its own.
    pub(crate) fn mob_steered(&self, i: usize) -> usize {
        self.mob_steered_vehicle(i).unwrap_or(i)
    }

    /// `getLastDamageSource`: the damage type of the last hurt, forgotten after 40 ticks.
    pub fn last_damage_source(&self, i: usize) -> Option<&str> {
        let (kind, at) = self.living(i).last_damage.as_ref()?;
        if self.time.saturating_sub(*at) > 40 {
            return None;
        }
        Some(kind.as_str())
    }

    /// `getLastDamageSource().getEntity()`: who caused the last hurt, forgotten with it.
    pub fn last_damage_entity(&self, i: usize) -> Option<u64> {
        self.last_damage_source(i)?;
        self.living(i).last_damage_by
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

    /// `navigation.createPath(x, y, z, reach)`.
    pub fn mob_create_path_at(&mut self, i: usize, at: [f64; 3], reach: i32) -> Option<crate::path::Path> {
        let i = self.mob_steered(i);
        self.with_nav(i, |sim, nav, pm, r| nav.create_path_xyz(sim, pm, r, at, reach))
    }

    /// `navigation.setSpeedModifier(speed)`.
    pub fn mob_nav_set_speed(&mut self, i: usize, speed: f64) {
        let i = self.mob_steered(i);
        if let Some(n) = self.mob_mut(i).nav.as_mut() {
            n.set_speed_modifier(speed);
        }
    }

    /// `GoalUtils.hasGroundPathNavigation`: `canNavigateGround`, true for a
    /// `GroundPathNavigation` (a wall climber's is one) and an `AmphibiousPathNavigation`.
    pub fn mob_has_ground_nav(&self, i: usize) -> bool {
        let nav = self.mob(self.mob_steered(i)).nav.as_ref();
        nav.is_some_and(|n| matches!(n.kind, NavKind::Ground | NavKind::WallClimber | NavKind::Amphibious))
    }

    /// `isPathFinding`: the navigation is not done.
    pub fn mob_is_path_finding(&self, i: usize) -> bool {
        !self.mob_nav_done(i)
    }

    /// `LandRandomPos.getPosTowards(mob, h, v, towards)`.
    pub fn mob_land_random_pos_towards(&mut self, i: usize, h: i32, v: i32, towards: [f64; 3]) -> Option<[f64; 3]> {
        self.with_nav(i, |sim, nav, pm, r| {
            crate::path::land_pos_towards(sim, pm, nav, r, h, v, towards, &mut |p| sim.walk_target_value(i, p) as f64)
        })
    }
}

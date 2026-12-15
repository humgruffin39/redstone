//! How mobs find their way: the game's `net.minecraft.world.level.pathfinder` package (`PathFinder`
//! and its node evaluators), the block classification it rests on, the world-facing parts of the
//! `PathNavigation` classes, and the random target picking of `world.entity.ai.util`.
//!
//! Nothing here knows about living entities. A mob hands in a [`PathMob`] with what the game reads
//! of it, and keeps a [`Navigation`] as the game's `Mob.navigation`.

// The searches keep Java's negated comparisons, which differ from the plain ones on NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub(crate) mod blocks;
pub(crate) use blocks::{is_burning, top_face_full};
mod eval;
mod finder;
mod nav;
mod node;
mod random_pos;

pub use blocks::{PathTypeCache, is_pathfindable, path_type_from_state, path_type_static};
pub use eval::{EvaluatorKind, NodeEvaluator};
pub use finder::PathFinder;
pub use nav::{NavKind, Navigation, Wanted};
pub use node::{Node, Path};
pub(crate) use node::BinaryHeap;
pub use random_pos::{
    air_and_water_pos, air_pos_towards, default_pos, default_pos_away, default_pos_towards, hover_pos, land_pos,
    land_pos_away, land_pos_away_between, land_pos_towards,
};

use crate::entity::Aabb;
use rdk_core::Pos;

/// `Level.getSeaLevel` of the overworld, which the bench world is.
pub const SEA_LEVEL: i32 = 63;

/// `PathType`: what a mob makes of a block, in the game's order, with each type's default malus.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum PathType {
    Blocked,
    Open,
    Walkable,
    WalkableDoor,
    Trapdoor,
    PowderSnow,
    OnTopOfPowderSnow,
    Fence,
    Lava,
    Water,
    WaterBorder,
    Rail,
    UnpassableRail,
    FireInNeighbor,
    Fire,
    DamagingInNeighbor,
    Damaging,
    DoorOpen,
    DoorWoodClosed,
    DoorIronClosed,
    Breach,
    Leaves,
    StickyHoney,
    Cocoa,
    DamageCautious,
    OnTopOfTrapdoor,
    BigMobsCloseToDanger,
}

impl PathType {
    pub const ALL: [PathType; 27] = [
        PathType::Blocked,
        PathType::Open,
        PathType::Walkable,
        PathType::WalkableDoor,
        PathType::Trapdoor,
        PathType::PowderSnow,
        PathType::OnTopOfPowderSnow,
        PathType::Fence,
        PathType::Lava,
        PathType::Water,
        PathType::WaterBorder,
        PathType::Rail,
        PathType::UnpassableRail,
        PathType::FireInNeighbor,
        PathType::Fire,
        PathType::DamagingInNeighbor,
        PathType::Damaging,
        PathType::DoorOpen,
        PathType::DoorWoodClosed,
        PathType::DoorIronClosed,
        PathType::Breach,
        PathType::Leaves,
        PathType::StickyHoney,
        PathType::Cocoa,
        PathType::DamageCautious,
        PathType::OnTopOfTrapdoor,
        PathType::BigMobsCloseToDanger,
    ];

    /// `PathType.getMalus`: the cost a mob gives the type unless it says otherwise; negative is
    /// never entered.
    pub fn malus(self) -> f32 {
        use PathType::*;
        match self {
            Blocked | PowderSnow | Fence | Lava | UnpassableRail | Damaging | DoorWoodClosed | DoorIronClosed
            | Leaves => -1.0,
            Water | WaterBorder | FireInNeighbor | DamagingInNeighbor | StickyHoney => 8.0,
            Fire => 16.0,
            Breach | BigMobsCloseToDanger => 4.0,
            Open | Walkable | WalkableDoor | Trapdoor | OnTopOfPowderSnow | Rail | DoorOpen | Cocoa
            | DamageCautious | OnTopOfTrapdoor => 0.0,
        }
    }
}

/// `PathComputationType`: what kind of travel `isPathfindable` is asked about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathComputationType {
    Land,
    Water,
    Air,
}

/// What the pathfinder and the navigation read of a mob, taken when they run.
#[derive(Clone, Debug)]
pub struct PathMob {
    /// `getX`, `getY`, `getZ`.
    pub pos: [f64; 3],
    /// `getBbWidth` and `getBbHeight`, the entity's dimensions.
    pub width: f32,
    pub height: f32,
    pub on_ground: bool,
    /// `isInWater`, also read as `isInFloatableFluid` (water is the only floatable fluid).
    pub in_water: bool,
    /// `isInLava`; with `in_water` it makes `isInLiquid`.
    pub in_lava: bool,
    /// `isPassenger`.
    pub passenger: bool,
    /// `maxUpStep`.
    pub max_up_step: f32,
    /// `getMaxFallDistance`, which for a mob depends on its target and health.
    pub max_fall_distance: i32,
    /// `getSpeed`: the movement speed its move control last set.
    pub speed: f32,
    /// The `FOLLOW_RANGE` attribute's value and its base value.
    pub follow_range: f64,
    pub follow_range_base: f64,
    /// `Mob.pathfindingMalus`: the malus set for each type, by `PathType` order; `None` takes the
    /// type's default. A mob riding a mob whose passengers inherit its malus passes the vehicle's.
    pub malus: [Option<f32>; 27],
    /// `canStandOnFluid` for lava, as a strider; it also gives lava sources the strider's
    /// `getLiquidCollisionShape`.
    pub stands_on_lava: bool,
    /// `PowderSnowBlock.canEntityWalkOnPowderSnow`: in `powder_snow_walkable_mobs` or wearing
    /// leather boots.
    pub walks_on_powder_snow: bool,
    /// `fallDistance`, which powder snow's collision shape reads.
    pub fall_distance: f64,
    /// `Mob.homePosition` and `homeRadius`; a radius of -1 is no home.
    pub home_pos: Pos,
    pub home_radius: i32,
    /// An amphibious navigation's `isStableDestination` takes only water (`TurtlePathNavigation`
    /// while the turtle travels).
    pub stable_in_water: bool,
    /// `StriderPathNavigation.isStableDestination`: lava too.
    pub stable_in_lava: bool,
    /// A sniffer's `onPathfindingStart`: water costs nothing while a walking search runs (it
    /// is on fire or in water), and `onPathfindingDone` puts it back.
    pub water_free_while_pathing: bool,
    /// `Creaking.HomeNodeEvaluator`'s home: a place more than 32 blocks from it, and no nearer
    /// than the mob, is blocked.
    pub creaking_home: Option<Pos>,
}

impl PathMob {
    /// A mob of the given size standing at `pos`, with the game's defaults for the rest.
    pub fn new(pos: [f64; 3], width: f32, height: f32) -> PathMob {
        PathMob {
            pos,
            width,
            height,
            on_ground: true,
            in_water: false,
            in_lava: false,
            passenger: false,
            max_up_step: 0.6,
            max_fall_distance: 3,
            speed: 0.0,
            follow_range: 16.0,
            follow_range_base: 16.0,
            malus: [None; 27],
            stands_on_lava: false,
            walks_on_powder_snow: false,
            fall_distance: 0.0,
            home_pos: Pos::ZERO,
            home_radius: -1,
            stable_in_water: false,
            stable_in_lava: false,
            water_free_while_pathing: false,
            creaking_home: None,
        }
    }

    /// `Mob.getPathfindingMalus`.
    pub fn get_malus(&self, t: PathType) -> f32 {
        self.malus[t as usize].unwrap_or_else(|| t.malus())
    }

    /// `Mob.setPathfindingMalus`.
    pub fn set_malus(&mut self, t: PathType, cost: f32) {
        self.malus[t as usize] = Some(cost);
    }

    /// `blockPosition`.
    pub fn block_pos(&self) -> Pos {
        Pos::new(self.pos[0].floor() as i32, self.pos[1].floor() as i32, self.pos[2].floor() as i32)
    }

    /// `getBoundingBox`, as `EntityDimensions.makeBoundingBox` makes it.
    pub fn bb(&self) -> Aabb {
        let r = (self.width / 2.0) as f64;
        let [x, y, z] = self.pos;
        [x - r, y, z - r, x + r, y + self.height as f64, z + r]
    }

    /// `isInLiquid`.
    pub fn in_liquid(&self) -> bool {
        self.in_water || self.in_lava
    }

    /// `hasHome`.
    pub fn has_home(&self) -> bool {
        self.home_radius != -1
    }

    /// `Mob.isWithinHome(BlockPos)`.
    pub fn is_within_home(&self, p: Pos) -> bool {
        if self.home_radius == -1 {
            return true;
        }
        let h = self.home_pos;
        let d = |a: i32, b: i32| (a as f64 - b as f64) * (a as f64 - b as f64);
        d(h.x, p.x) + d(h.y, p.y) + d(h.z, p.z) < self.home_radius.wrapping_mul(self.home_radius) as f64
    }
}

/// `Mth.floor` for a double.
pub(crate) fn floor(v: f64) -> i32 {
    v.floor() as i32
}

/// `BlockPos.containing`.
pub(crate) fn containing(x: f64, y: f64, z: f64) -> Pos {
    Pos::new(floor(x), floor(y), floor(z))
}

/// `Vec3i.distToCenterSqr(Position)`.
pub(crate) fn dist_to_center_sqr(p: Pos, v: [f64; 3]) -> f64 {
    let dx = p.x as f64 + 0.5 - v[0];
    let dy = p.y as f64 + 0.5 - v[1];
    let dz = p.z as f64 + 0.5 - v[2];
    dx * dx + dy * dy + dz * dz
}

/// `Vec3i.closerToCenterThan`.
pub(crate) fn closer_to_center_than(p: Pos, v: [f64; 3], dist: f64) -> bool {
    dist_to_center_sqr(p, v) < dist * dist
}

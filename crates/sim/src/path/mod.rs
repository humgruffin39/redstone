//! Nothing here knows about living entities. A mob passes a [`PathMob`] with what the game reads of
//! it, and keeps a [`Navigation`].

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

/// In the order of the game, which [`PathType::ALL`] must match.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum PathType {
    Blocked,
    Open,
    Walkable,
    WalkableDoor,
    DropDown,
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
    Sticky,
    AvoidInAir,
    DamageCautious,
    OnTopOfDropDown,
    BigMobsCloseToDanger,
}

impl PathType {
    pub const ALL: [PathType; 27] = [
        PathType::Blocked,
        PathType::Open,
        PathType::Walkable,
        PathType::WalkableDoor,
        PathType::DropDown,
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
        PathType::Sticky,
        PathType::AvoidInAir,
        PathType::DamageCautious,
        PathType::OnTopOfDropDown,
        PathType::BigMobsCloseToDanger,
    ];

    /// The default cost. A type with a negative cost is never entered.
    pub fn malus(self) -> f32 {
        use PathType::*;
        match self {
            Blocked | PowderSnow | Fence | Lava | UnpassableRail | Damaging | DoorWoodClosed | DoorIronClosed
            | Leaves => -1.0,
            Water | WaterBorder | FireInNeighbor | DamagingInNeighbor | Sticky => 8.0,
            Fire => 16.0,
            Breach | BigMobsCloseToDanger => 4.0,
            Open | Walkable | WalkableDoor | DropDown | OnTopOfPowderSnow | Rail | DoorOpen | AvoidInAir
            | DamageCautious | OnTopOfDropDown => 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathComputationType {
    Land,
    Water,
    Air,
}

#[derive(Clone, Debug)]
pub struct PathMob {
    pub pos: [f64; 3],
    pub width: f32,
    pub height: f32,
    pub on_ground: bool,
    /// Also stands for `isInFloatableFluid`, as water is the only floatable fluid.
    pub in_water: bool,
    pub in_lava: bool,
    pub passenger: bool,
    pub max_up_step: f32,
    /// For a mob, this depends on its target and health.
    pub max_fall_distance: i32,
    /// The movement speed that the move control last set.
    pub speed: f32,
    pub follow_range: f64,
    pub follow_range_base: f64,
    /// The malus set for each [`PathType`]; `None` takes the default of the type. A mob on a
    /// vehicle whose passengers inherit its malus passes the vehicle's.
    pub malus: [Option<f32>; 27],
    /// As for a strider, lava sources then also have a collision shape
    /// (`Strider.getLiquidCollisionShape`).
    pub stands_on_lava: bool,
    /// In `powder_snow_walkable_mobs`, or wearing leather boots.
    pub walks_on_powder_snow: bool,
    /// Read by the collision shape of powder snow.
    pub fall_distance: f64,
    /// There is no home if `home_radius` is -1.
    pub home_pos: Pos,
    pub home_radius: i32,
    /// Only water is a stable destination, as for a turtle that travels.
    pub stable_in_water: bool,
    /// Lava is also a stable destination, as for a strider.
    pub stable_in_lava: bool,
    /// Water costs nothing while a walking search runs, as for a sniffer that is on fire or in
    /// water.
    pub water_free_while_pathing: bool,
    /// A place over 32 blocks from this home, and no nearer to it than the mob, is blocked
    /// (`Creaking.HomeNodeEvaluator`).
    pub creaking_home: Option<Pos>,
}

impl PathMob {
    /// Everything else has the default of the game.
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

    pub fn get_malus(&self, t: PathType) -> f32 {
        self.malus[t as usize].unwrap_or_else(|| t.malus())
    }

    pub fn set_malus(&mut self, t: PathType, cost: f32) {
        self.malus[t as usize] = Some(cost);
    }

    pub fn block_pos(&self) -> Pos {
        Pos::new(self.pos[0].floor() as i32, self.pos[1].floor() as i32, self.pos[2].floor() as i32)
    }

    pub fn bb(&self) -> Aabb {
        let r = (self.width / 2.0) as f64;
        let [x, y, z] = self.pos;
        [x - r, y, z - r, x + r, y + self.height as f64, z + r]
    }

    pub fn in_liquid(&self) -> bool {
        self.in_water || self.in_lava
    }

    pub fn has_home(&self) -> bool {
        self.home_radius != -1
    }

    pub fn is_within_home(&self, p: Pos) -> bool {
        if self.home_radius == -1 {
            return true;
        }
        let h = self.home_pos;
        let d = |a: i32, b: i32| (a as f64 - b as f64) * (a as f64 - b as f64);
        d(h.x, p.x) + d(h.y, p.y) + d(h.z, p.z) < self.home_radius.wrapping_mul(self.home_radius) as f64
    }
}

pub(crate) fn floor(v: f64) -> i32 {
    v.floor() as i32
}

pub(crate) fn containing(x: f64, y: f64, z: f64) -> Pos {
    Pos::new(floor(x), floor(y), floor(z))
}

pub(crate) fn dist_to_center_sqr(p: Pos, v: [f64; 3]) -> f64 {
    let dx = p.x as f64 + 0.5 - v[0];
    let dy = p.y as f64 + 0.5 - v[1];
    let dz = p.z as f64 + 0.5 - v[2];
    dx * dx + dy * dy + dz * dz
}

pub(crate) fn closer_to_center_than(p: Pos, v: [f64; 3], dist: f64) -> bool {
    dist_to_center_sqr(p, v) < dist * dist
}

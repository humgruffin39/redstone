//! `WorldBorder`: where a level ends for entities, players and block entities, its size and how
//! it grows or shrinks, and the tests the rest of the game asks of it.

use crate::Sim;
use crate::entity::{Aabb, EPS};
use rdk_core::Pos;

/// `WorldBorder.MAX_SIZE`.
pub const MAX_SIZE: f64 = 5.999997E7f32 as f64;
/// `WorldBorder.MAX_CENTER_COORDINATE`.
pub const MAX_CENTER_COORDINATE: f64 = 2.9999984E7;
/// The float `1.0E-5F` the far edges are held back by.
const EDGE: f64 = 1.0e-5f32 as f64;

/// `WorldBorder.BorderExtent`.
#[derive(Clone, Debug)]
enum Extent {
    Static { size: f64 },
    /// `MovingBorderExtent`, whose edges are those of `previousSize`, a tick behind its size.
    Moving { from: f64, to: f64, duration: f64, progress: i64, size: f64, previous: f64 },
}

/// The world border of the simulated level.
#[derive(Clone, Debug)]
pub struct WorldBorder {
    /// `damagePerBlock` and `safeZone`: how a player outside is hurt, and how far out it starts.
    pub damage_per_block: f64,
    pub safe_zone: f64,
    /// `warningTime` in ticks and `warningBlocks`, which only a client shows.
    pub warning_time: i32,
    pub warning_blocks: i32,
    center: [f64; 2],
    absolute_max_size: i32,
    extent: Extent,
}

impl Default for WorldBorder {
    /// `WorldBorder.Settings.DEFAULT`.
    fn default() -> WorldBorder {
        WorldBorder {
            damage_per_block: 0.2,
            safe_zone: 5.0,
            warning_time: 300,
            warning_blocks: 5,
            center: [0.0, 0.0],
            absolute_max_size: 29_999_984,
            extent: Extent::Static { size: MAX_SIZE },
        }
    }
}

impl WorldBorder {
    pub fn center(&self) -> (f64, f64) {
        (self.center[0], self.center[1])
    }

    /// `setCenter`.
    pub fn set_center(&mut self, x: f64, z: f64) {
        self.center = [x, z];
    }

    /// `getSize`.
    pub fn size(&self) -> f64 {
        match self.extent {
            Extent::Static { size } | Extent::Moving { size, .. } => size,
        }
    }

    /// `getLerpTarget`: the size it is changing to, or its size when it stands still.
    pub fn lerp_target(&self) -> f64 {
        match self.extent {
            Extent::Static { size } => size,
            Extent::Moving { to, .. } => to,
        }
    }

    /// `getLerpTime`: the ticks left until it stands still.
    pub fn lerp_time(&self) -> i64 {
        match self.extent {
            Extent::Static { .. } => 0,
            Extent::Moving { progress, .. } => progress,
        }
    }

    /// `getLerpSpeed`: how many blocks its size changes each tick.
    pub fn lerp_speed(&self) -> f64 {
        match self.extent {
            Extent::Static { .. } => 0.0,
            Extent::Moving { from, to, duration, .. } => (from - to).abs() / duration,
        }
    }

    /// `setSize`.
    pub fn set_size(&mut self, size: f64) {
        self.extent = Extent::Static { size };
    }

    /// `lerpSizeBetween`: from now on it goes from one size to the other in `ticks`.
    pub fn lerp_size_between(&mut self, from: f64, to: f64, ticks: i64) {
        self.extent = if from == to {
            Extent::Static { size: to }
        } else {
            let mut e = Extent::Moving { from, to, duration: ticks as f64, progress: ticks, size: 0.0, previous: 0.0 };
            let now = e.calculate_size();
            if let Extent::Moving { size, previous, .. } = &mut e {
                (*size, *previous) = (now, now);
            }
            e
        };
    }

    /// `setAbsoluteMaxSize`: how far from the origin an edge may be (`max-world-size`).
    pub fn set_absolute_max_size(&mut self, size: i32) {
        self.absolute_max_size = size;
    }

    /// `WorldBorder.tick`.
    pub(crate) fn tick(&mut self) {
        let next = self.extent.calculate_next();
        if let Extent::Moving { to, progress, size, previous, .. } = &mut self.extent {
            *progress -= 1;
            *previous = *size;
            *size = next;
            if *progress <= 0 {
                self.extent = Extent::Static { size: *to };
            }
        }
    }

    /// `getMinX`, `getMinZ`, `getMaxX` and `getMaxZ`.
    pub fn edges(&self) -> [f64; 4] {
        // `getMinX(0.0F)` is at the previous size of a border that moves.
        let size = match self.extent {
            Extent::Static { size } => size,
            Extent::Moving { previous, .. } => previous,
        };
        let far = self.absolute_max_size as f64;
        let at = |v: f64| if v < -far { -far } else { v.min(far) };
        let [x, z] = self.center;
        [at(x - size / 2.0), at(z - size / 2.0), at(x + size / 2.0), at(z + size / 2.0)]
    }

    /// `isWithinBounds(x, z)`.
    pub fn contains(&self, x: f64, z: f64) -> bool {
        self.contains_with_margin(x, z, 0.0)
    }

    /// `isWithinBounds(x, z, margin)`.
    pub fn contains_with_margin(&self, x: f64, z: f64, margin: f64) -> bool {
        let [x0, z0, x1, z1] = self.edges();
        x >= x0 - margin && x < x1 + margin && z >= z0 - margin && z < z1 + margin
    }

    /// `isWithinBounds(BlockPos)`.
    pub fn contains_block(&self, p: Pos) -> bool {
        self.contains(p.x as f64, p.z as f64)
    }

    /// `isWithinBounds(ChunkPos)`.
    pub fn contains_chunk(&self, x: i32, z: i32) -> bool {
        self.contains((x << 4) as f64, (z << 4) as f64) && self.contains(((x << 4) + 15) as f64, ((z << 4) + 15) as f64)
    }

    /// `isWithinBounds(AABB)`.
    pub fn contains_box(&self, b: &[f64; 6]) -> bool {
        self.contains(b[0], b[2]) && self.contains(b[3] - EDGE, b[5] - EDGE)
    }

    /// `clampVec3ToBound`.
    pub fn clamp(&self, p: [f64; 3]) -> [f64; 3] {
        let [x0, z0, x1, z1] = self.edges();
        let at = |v: f64, lo: f64, hi: f64| if v < lo { lo } else { v.min(hi) };
        [at(p[0], x0, x1 - EDGE), p[1], at(p[2], z0, z1 - EDGE)]
    }

    /// `clampToBounds`.
    pub fn clamp_to_block(&self, p: [f64; 3]) -> Pos {
        let [x, y, z] = self.clamp(p).map(|v| v.floor() as i32);
        Pos::new(x, y, z)
    }

    /// `getDistanceToBorder`: to the nearest edge, below zero outside.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        let [x0, z0, x1, z1] = self.edges();
        (x - x0).min(x1 - x).min(z - z0).min(z1 - z)
    }

    /// `isInsideCloseToBorder` for an entity at `at`.
    pub(crate) fn is_inside_close(&self, at: [f64; 3], b: &Aabb) -> bool {
        let widest = (b[3] - b[0]).abs().max((b[5] - b[2]).abs()).max(1.0);
        self.distance(at[0], at[2]) < widest * 2.0 && self.contains_with_margin(at[0], at[2], widest)
    }

    /// `getCollisionShape`: everything outside the border's whole blocks, as the eight cells the
    /// game's shape has around the hole.
    pub(crate) fn collision_shape(&self) -> [Aabb; 8] {
        let [x0, z0, x1, z1] = self.edges();
        let xs = [f64::NEG_INFINITY, x0.floor(), x1.ceil(), f64::INFINITY];
        let zs = [f64::NEG_INFINITY, z0.floor(), z1.ceil(), f64::INFINITY];
        [(0, 0), (0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1), (2, 2)].map(|(i, k)| {
            [xs[i], f64::NEG_INFINITY, zs[k], xs[i + 1], f64::INFINITY, zs[k + 1]]
        })
    }
}

impl Extent {
    /// `MovingBorderExtent.calculateSize`.
    fn calculate_size(&self) -> f64 {
        match *self {
            Extent::Static { size } => size,
            Extent::Moving { from, to, duration, progress, .. } => {
                let done = (duration - progress as f64) / duration;
                if done < 1.0 { from + done * (to - from) } else { to }
            }
        }
    }

    /// The size once another tick has passed.
    fn calculate_next(&self) -> f64 {
        let mut e = self.clone();
        if let Extent::Moving { progress, .. } = &mut e {
            *progress -= 1;
        }
        e.calculate_size()
    }
}

impl Sim {
    /// `ServerLevel.getWorldBorder`.
    pub fn world_border(&self) -> &WorldBorder {
        &self.border
    }

    /// The world border, to set as `/worldborder` does.
    pub fn world_border_mut(&mut self) -> &mut WorldBorder {
        &mut self.border
    }

    /// The border's shape when an entity at `at`, moving through `area`, is inside and close enough
    /// to it to run into it (`CollisionGetter.borderCollision`).
    pub(crate) fn border_colliders(&self, at: Option<[f64; 3]>, area: &Aabb) -> Vec<Aabb> {
        match at {
            Some(at) if self.border.is_inside_close(at, area) => self.border.collision_shape().to_vec(),
            _ => Vec::new(),
        }
    }

    /// `CollisionGetter.noBorderCollision` for an entity at `at`; nothing stops at it without one.
    pub(crate) fn no_border_collision(&self, at: Option<[f64; 3]>, b: &Aabb) -> bool {
        // `Shapes.joinIsNotEmpty` takes edges within 1.0E-7 of each other for one.
        !self
            .border_colliders(at, b)
            .iter()
            .any(|c| c[0] < b[3] - EPS && c[3] > b[0] + EPS && c[2] < b[5] - EPS && c[5] > b[2] + EPS)
    }
}

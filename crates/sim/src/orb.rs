//! Experience orbs, as `ExperienceOrb`: awarded in the game's sizes, each first trying to merge
//! into an orb near by, thrown up at a speed drawn by chance and pushed out of blocks they start
//! in (`unstuckIfPossible`, with `CollisionGetter.findFreePosition`); then falling, floating,
//! sliding and bouncing, merging with orbs whose id matches theirs, and gone after 6000 ticks.
//!
//! An orb follows the nearest player within 8 blocks, which takes it in its own tick (see
//! [`crate::mob::inventory`]).

use crate::Sim;
use crate::entity::{Aabb, CollCtx, EntityKind, cell, len_sqr, normalize};
use crate::level::experience_value;
use crate::projectile::empty_ctx;
use rdk_core::Pos;

/// `ExperienceOrb.LIFETIME`.
const LIFETIME: i32 = 6000;

/// `AABB.ofSize`.
pub(crate) fn of_size(c: [f64; 3], x: f64, y: f64, z: f64) -> Aabb {
    [c[0] - x / 2.0, c[1] - y / 2.0, c[2] - z / 2.0, c[0] + x / 2.0, c[1] + y / 2.0, c[2] + z / 2.0]
}

/// `BitSetDiscreteVoxelShape.forAllBoxes` with `mergeNeighbors`: the full cells of a grid of
/// `n` cells along x, y and z, as the boxes it hands out, in its order.
fn for_all_boxes(full: &mut [bool], n: [usize; 3]) -> Vec<[usize; 6]> {
    let [nx, ny, nz] = n;
    let at = |x: usize, y: usize, z: usize| (x * ny + y) * nz + z;
    let strip_full = |full: &[bool], z0: usize, z1: usize, x: usize, y: usize| {
        x < nx && y < ny && (z0..z1).all(|z| full[at(x, y, z)])
    };
    let clear = |full: &mut [bool], z0: usize, z1: usize, x: usize, y: usize| {
        for z in z0..z1 {
            full[at(x, y, z)] = false;
        }
    };
    let mut out = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            let mut start: Option<usize> = None;
            for z in 0..=nz {
                if z < nz && full[at(x, y, z)] {
                    start.get_or_insert(z);
                } else if let Some(z0) = start.take() {
                    let (mut ex, mut ey) = (x, y);
                    clear(full, z0, z, x, y);
                    while strip_full(full, z0, z, ex + 1, y) {
                        clear(full, z0, z, ex + 1, y);
                        ex += 1;
                    }
                    while (x..=ex).all(|cx| strip_full(full, z0, z, cx, ey + 1)) {
                        for cx in x..=ex {
                            clear(full, z0, z, cx, ey + 1);
                        }
                        ey += 1;
                    }
                    out.push([x, y, z0, ex + 1, ey + 1, z]);
                }
            }
        }
    }
    out
}

/// The corners of a shape along one axis as `IndirectMerger` joins them: sorted, and a corner
/// within 1e-7 of the one before it taken as that one. Only those inside `lo..hi` can split
/// the allowed box.
fn merged_coords(lo: f64, hi: f64, more: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut all: Vec<f64> =
        std::iter::once(lo).chain(std::iter::once(hi)).chain(more.filter(|&v| v > lo && v < hi)).collect();
    all.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for v in all {
        if out.last().is_none_or(|&last| last < v - 1.0e-7) {
            out.push(v);
        }
    }
    out
}

impl Sim {
    /// `ExperienceOrb.award`: `amount` experience at `at`, in orbs of the game's sizes.
    pub fn award_experience(&mut self, at: [f64; 3], amount: i32) {
        self.award_experience_toward(at, [0.0; 3], amount);
    }

    /// `ExperienceOrb.awardWithDirection`: each orb merges into one near by when it can, or a new
    /// one is thrown roughly along `dir`.
    pub(crate) fn award_experience_toward(&mut self, at: [f64; 3], dir: [f64; 3], mut amount: i32) {
        while amount > 0 {
            let value = experience_value(amount);
            amount -= value;
            if !self.orb_merge_to_existing(at, value) {
                self.new_orb(at, dir, value);
            }
        }
    }

    /// `ExperienceOrb.tryMergeToExisting`: the first orb of the same value in a block around
    /// `at` whose id is a number drawn from the level's generator, give or take forties, counts
    /// one more orb and starts its age again.
    fn orb_merge_to_existing(&mut self, at: [f64; 3], value: i32) -> bool {
        let area = of_size(at, 1.0, 1.0, 1.0);
        // RANDOM: `int id = level.getRandom().nextInt(40)`.
        let id = self.random.next_int(40) as i64;
        let same = |e: &crate::Entity| matches!(e.kind, EntityKind::ExperienceOrb { value: v, .. } if v == value);
        if !self.entities_in(&area, same).is_empty() {
            let p = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
            self.chance(p, "experience merges into an orb near by when the orb's id matches a number drawn by chance");
        }
        let found = self.entities_in(&area, |e| same(e) && (e.uid as i64 - id) % 40 == 0);
        let Some(&j) = found.first() else { return false };
        if let EntityKind::ExperienceOrb { count, age, .. } = &mut self.entities[j].kind {
            *count += 1;
            *age = 0;
        }
        true
    }

    /// `new ExperienceOrb(level, pos, roughly, value)`: thrown up and to the side at a speed drawn
    /// from its own generator, turned to go along `roughly`, put a quarter block that way, and
    /// pushed out of a block it starts in.
    pub(crate) fn new_orb(&mut self, at: [f64; 3], roughly: [f64; 3], value: i32) -> usize {
        let i = self.add_entity(EntityKind::ExperienceOrb { value, count: 1, age: 0, following: None }, at, [0.0; 3]);
        let r = &mut self.entities[i].random;
        // RANDOM: `this.setYRot(this.random.nextFloat() * 360.0F)`.
        r.next_float();
        // RANDOM: `(this.random.nextDouble() * 0.2 - 0.1) * 2.0`, `this.random.nextDouble() * 0.2 *
        // 2.0`, `(this.random.nextDouble() * 0.2 - 0.1) * 2.0`.
        let x = (r.next_double() * 0.2 - 0.1) * 2.0;
        let y = r.next_double() * 0.2 * 2.0;
        let z = (r.next_double() * 0.2 - 0.1) * 2.0;
        let mut m = [x, y, z];
        let dot = roughly[0] * m[0] + roughly[1] * m[1] + roughly[2] * m[2];
        if len_sqr(roughly) > 0.0 && dot < 0.0 {
            m = m.map(|v| -v);
        }
        let b = self.entities[i].aabb();
        // `AABB.getSize`.
        let size = ((b[3] - b[0]) + (b[4] - b[1]) + (b[5] - b[2])) / 3.0;
        let n = normalize(roughly);
        let k = size * 0.5;
        self.set_entity_pos(i, [at[0] + n[0] * k, at[1] + n[1] * k, at[2] + n[2] * k]);
        self.entities[i].vel = m;
        let p = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
        self.chance(p, "an experience orb is thrown out at a speed drawn by chance");
        if !self.no_collision(&self.entities[i].aabb(), &empty_ctx()) {
            self.orb_unstuck(i, size);
        }
        i
    }

    /// `ExperienceOrb.unstuckIfPossible`: the free spot nearest its middle within `max` of it.
    fn orb_unstuck(&mut self, i: usize, max: f64) {
        let (w, h) = self.entities[i].size();
        let half = h as f64 / 2.0;
        let p = self.entities[i].pos;
        let center = [p[0], p[1] + half, p[2]];
        let allowed = of_size(center, max, max, max);
        if let Some(c) = self.find_free_position(i, &allowed, center, w as f64, h as f64, w as f64) {
            self.set_entity_pos(i, [c[0], c[1] + -half, c[2]]);
        }
    }

    /// `VoxelShape.bounds` of the collision shape of the block at `p`, which has one.
    fn block_bounds(&self, p: Pos, ctx: &CollCtx) -> Aabb {
        let mut out = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
        for b in self.collision_boxes(self.get(p), p, ctx) {
            for (k, at) in [p.x, p.y, p.z].into_iter().enumerate() {
                out[k] = out[k].min(b[k] + at as f64);
                out[k + 3] = out[k + 3].max(b[k + 3] + at as f64);
            }
        }
        out
    }

    /// `CollisionGetter.findFreePosition`: the point of `allowed` nearest `preferred` that leaves
    /// a box of the given size clear of the blocks inside the world border entity `i` collides with. The free part is cut
    /// into boxes as the game's voxel shapes do, and the first nearest corner wins a tie.
    pub(crate) fn find_free_position(
        &self,
        i: usize,
        allowed: &Aabb,
        preferred: [f64; 3],
        sx: f64,
        sy: f64,
        sz: f64,
    ) -> Option<[f64; 3]> {
        self.free_position(&self.coll_ctx(i), allowed, preferred, sx, sy, sz)
    }

    /// [`Sim::find_free_position`] for what `ctx` tells of an entity.
    pub(crate) fn free_position(
        &self,
        ctx: &CollCtx,
        allowed: &Aabb,
        preferred: [f64; 3],
        sx: f64,
        sy: f64,
        sz: f64,
    ) -> Option<[f64; 3]> {
        // `Shapes.create` makes nothing of a box thinner than `Shapes.EPSILON`.
        if (0..3).any(|k| allowed[k + 3] - allowed[k] < 1.0e-7) {
            return None;
        }
        let search =
            [allowed[0] - sx, allowed[1] - sy, allowed[2] - sz, allowed[3] + sx, allowed[4] + sy, allowed[5] + sz];
        let (hx, hy, hz) = (sx / 2.0, sy / 2.0, sz / 2.0);
        let walls: Vec<Aabb> = self
            .colliders_at(&search, ctx)
            .into_iter()
            .filter(|(p, _)| self.border.contains_box(&self.block_bounds(*p, ctx)))
            .map(|(_, b)| [b[0] - hx, b[1] - hy, b[2] - hz, b[3] + hx, b[4] + hy, b[5] + hz])
            .collect();
        let coords: Vec<Vec<f64>> = (0..3)
            .map(|k| merged_coords(allowed[k], allowed[k + 3], walls.iter().flat_map(|w| [w[k], w[k + 3]])))
            .collect();
        let n = [coords[0].len() - 1, coords[1].len() - 1, coords[2].len() - 1];
        let mut full = vec![false; n[0] * n[1] * n[2]];
        for x in 0..n[0] {
            for y in 0..n[1] {
                for z in 0..n[2] {
                    let mid = [
                        (coords[0][x] + coords[0][x + 1]) / 2.0,
                        (coords[1][y] + coords[1][y + 1]) / 2.0,
                        (coords[2][z] + coords[2][z + 1]) / 2.0,
                    ];
                    let blocked = walls.iter().any(|w| (0..3).all(|k| w[k] < mid[k] && mid[k] < w[k + 3]));
                    full[(x * n[1] + y) * n[2] + z] = !blocked;
                }
            }
        }
        // `VoxelShape.closestPointTo`.
        let mut best: Option<[f64; 3]> = None;
        let dist = |p: [f64; 3]| {
            let d = [preferred[0] - p[0], preferred[1] - p[1], preferred[2] - p[2]];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        for b in for_all_boxes(&mut full, n) {
            let p = [0, 1, 2].map(|k| preferred[k].clamp(coords[k][b[k]], coords[k][b[k + 3]]));
            if best.is_none_or(|c| dist(p) < dist(c)) {
                best = Some(p);
            }
        }
        best
    }

    /// Puts an experience orb of `value` at `at` and still, as `/summon` would. Its id is the
    /// next entity id.
    pub fn summon_experience_orb(&mut self, at: [f64; 3], value: i32) -> u64 {
        let i = self.add_entity(EntityKind::ExperienceOrb { value, count: 1, age: 0, following: None }, at, [0.0; 3]);
        self.entities[i].uid
    }

    /// A generator after `Entity.setSynchronizedRandomSeed`, which the server and the clients seed
    /// alike from the entity's UUID and the game time.
    pub(crate) fn synchronized_random(&self, i: usize) -> crate::LegacyRandom {
        crate::LegacyRandom::new(self.entity_uuid(i) as u64 as i64 ^ self.game_time() as i64)
    }

    /// `ExperienceOrb.tick` on the server.
    pub(crate) fn orb_tick(&mut self, i: usize) {
        if !self.base_tick(i) {
            return;
        }
        let colliding = !self.no_collision(&self.entities[i].aabb(), &empty_ctx());
        if self.entities[i].eye_in_water {
            // `setUnderwaterMovement`.
            let v = self.entities[i].vel;
            self.entities[i].vel =
                [v[0] * 0.99f32 as f64, (v[1] + 5.0e-4f32 as f64).min(0.06f32 as f64), v[2] * 0.99f32 as f64];
        } else if !colliding {
            self.entities[i].vel[1] -= self.entities[i].gravity();
        }
        let at = self.entities[i].block_pos();
        if self.fluid_at(at).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava) {
            // RANDOM: `synchronizedRandom`: `(nextFloat() - nextFloat()) * 0.2F` for x, then the
            // same for z.
            let mut r = self.synchronized_random(i);
            let x = (r.next_float() - r.next_float()) * 0.2f32;
            let z = (r.next_float() - r.next_float()) * 0.2f32;
            self.entities[i].vel = [x as f64, 0.2f32 as f64, z as f64];
            if !self.entities[i].rest.contains_key("UUID") {
                self.chance(at, "an experience orb in lava jumps out at a speed that its UUID decides");
            }
        }
        if self.entities[i].ticks % 20 == 1 {
            self.orb_scan_for_merges(i);
        }
        self.orb_follow_nearby_player(i);
        // With no player to follow, an orb stuck in a block that would still be stuck after its
        // move is pushed toward open space.
        let following = matches!(self.entities[i].kind, EntityKind::ExperienceOrb { following: Some(_), .. });
        if !following && colliding {
            let b = self.entities[i].aabb();
            let v = self.entities[i].vel;
            let moved = [b[0] + v[0], b[1] + v[1], b[2] + v[2], b[3] + v[0], b[4] + v[1], b[5] + v[2]];
            if !self.no_collision(&moved, &empty_ctx()) {
                let p = self.entities[i].pos;
                self.move_towards_closest_space(i, p[0], (b[1] + b[4]) / 2.0, p[2]);
            }
        }
        let fall_speed = self.entities[i].vel[1];
        self.entity_move(i, self.entities[i].vel);
        self.apply_block_effects(i);
        if !self.entities[i].alive {
            return;
        }
        let mut friction = 0.98f32;
        if self.entities[i].on_ground {
            friction *= self.friction_below(i);
        }
        let v = self.entities[i].vel;
        let f = friction as f64;
        self.entities[i].vel = [v[0] * f, v[1] * f, v[2] * f];
        // `verticalCollisionBelow`, which the move left as whether it landed.
        if self.entities[i].on_ground && fall_speed < -self.entities[i].gravity() {
            self.entities[i].vel[1] = -fall_speed * 0.4;
        }
        if let EntityKind::ExperienceOrb { age, .. } = &mut self.entities[i].kind {
            *age += 1;
            if *age >= LIFETIME {
                self.entities[i].alive = false;
            }
        }
    }

    /// `followNearbyPlayer`: a player that is gone, a spectator or more than 8 blocks off is
    /// let go of, and the nearest within 8 that is no spectator and not dying taken up; the orb
    /// speeds toward half the player's eye height, the more the closer.
    fn orb_follow_nearby_player(&mut self, i: usize) {
        let EntityKind::ExperienceOrb { following, .. } = self.entities[i].kind else { return };
        let me = self.entities[i].pos;
        let dist = |s: &Sim, j: usize| {
            let p = s.entities[j].pos;
            (p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2) + (p[2] - me[2]).powi(2)
        };
        let mut f = following.and_then(|u| self.index_of(u)).filter(|&j| self.is_living(j) && self.is_player(j));
        if f.is_none_or(|j| self.is_spectator(j) || dist(self, j) > 64.0) {
            // `getNearestPlayer(this, 8.0)`: no spectators, the nearest under 8 blocks.
            let mut best: Option<(usize, f64)> = None;
            for j in self.player_indices() {
                if self.is_spectator(j) {
                    continue;
                }
                let d = dist(self, j);
                if d < 64.0 && best.is_none_or(|b| d < b.1) {
                    best = Some((j, d));
                }
            }
            f = best.map(|b| b.0).filter(|&j| !self.living(j).dead_or_dying());
        }
        let uid = f.map(|j| self.entities[j].uid);
        if let EntityKind::ExperienceOrb { following, .. } = &mut self.entities[i].kind {
            *following = uid;
        }
        let Some(j) = f else { return };
        let p = self.entities[j].pos;
        let eye = self.living(j).eye_height() as f64;
        let d = [p[0] - me[0], p[1] + eye / 2.0 - me[1], p[2] - me[2]];
        let length = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        let power = 1.0 - length.sqrt() / 8.0;
        let n = normalize(d);
        let s = power * power * 0.1;
        let v = &mut self.entities[i].vel;
        v[0] += n[0] * s;
        v[1] += n[1] * s;
        v[2] += n[2] * s;
    }

    /// `ExperienceOrb.scanForMerges`: orbs of the same value within half a block whose ids are
    /// this one's give or take forties join it.
    fn orb_scan_for_merges(&mut self, i: usize) {
        let EntityKind::ExperienceOrb { value, .. } = self.entities[i].kind else { return };
        let uid = self.entities[i].uid as i64;
        let b = self.entities[i].aabb();
        let area = [b[0] - 0.5, b[1] - 0.5, b[2] - 0.5, b[3] + 0.5, b[4] + 0.5, b[5] + 0.5];
        let found = self.entities_in(&area, |e| {
            matches!(e.kind, EntityKind::ExperienceOrb { value: v, .. } if v == value) && (e.uid as i64 - uid) % 40 == 0
        });
        for j in found {
            if j == i {
                continue;
            }
            // `merge`.
            let EntityKind::ExperienceOrb { count: c, age: a, .. } = self.entities[j].kind else { continue };
            if let EntityKind::ExperienceOrb { count, age, .. } = &mut self.entities[i].kind {
                *count += c;
                *age = (*age).min(a);
            }
            self.entities[j].alive = false;
        }
    }

    /// `ExperienceOrb.hurtServer`: its health goes down by the damage, and at none it is gone.
    pub(crate) fn orb_hurt(&mut self, i: usize, amount: f32) -> bool {
        let e = &mut self.entities[i];
        if !e.alive {
            return false;
        }
        e.health = (e.health as f32 - amount) as i32;
        if e.health <= 0 {
            e.alive = false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{for_all_boxes, merged_coords};

    /// Two rows of two cells with one corner empty come out as the game's greedy boxes: first
    /// the strip along z, grown in x and y as far as whole strips go.
    #[test]
    fn the_greedy_boxes_grow_along_z_then_x_then_y() {
        // x, y, z each 2 cells; all full but (1, 1, 1).
        let mut full = vec![true; 8];
        full[7] = false;
        let boxes = for_all_boxes(&mut full, [2, 2, 2]);
        assert_eq!(boxes, vec![[0, 0, 0, 2, 1, 2], [0, 1, 0, 1, 2, 2], [1, 1, 0, 2, 2, 1]]);
    }

    #[test]
    fn corners_within_a_ten_millionth_are_one() {
        assert_eq!(merged_coords(0.0, 1.0, [0.5, 0.50000001, 2.0].into_iter()), vec![0.0, 0.5, 1.0]);
    }
}

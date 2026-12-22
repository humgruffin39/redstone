//! Moving blocks pushing entities, as `PistonMovingBlockEntity`: each tick a moving block shoves
//! what its next half block of travel would overlap, slime launches what it hits, honey drags
//! what sits on it, and a moving block's own collision shape follows its progress. While one
//! entity is being pushed, blocks moving the same way do not block it (`NOCLIP`).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::entity::{Aabb, intersects};
use crate::world::Moving;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

fn step(d: Dir) -> [f64; 3] {
    let v = d.vec();
    [v.x as f64, v.y as f64, v.z as f64]
}

/// `PistonMovingBlockEntity.getExtendedProgress`.
fn extended(m: &Moving, progress: f32) -> f32 {
    if m.extending { progress - 1.0 } else { 1.0 - progress }
}

/// `SupportType.isSupporting` for a shape given as boxes in block space, which may reach out of
/// the block: the face is the slice of the shape just inside the block's side
/// (`VoxelShape.getFaceShape`), and it must cover the whole side, its centre column
/// (`CENTER_SUPPORT_SHAPE`), or its outer ring (`RIGID_SUPPORT_SHAPE`).
pub(crate) fn boxes_support(boxes: &[Aabb], face: Dir, support: rdk_core::data::Support) -> bool {
    use rdk_core::data::Support;
    let a = match face.axis() {
        rdk_core::Axis::X => 0,
        rdk_core::Axis::Y => 1,
        rdk_core::Axis::Z => 2,
    };
    let c = if matches!(face, Dir::Up | Dir::South | Dir::East) { 0.9999999 } else { 1.0e-7 };
    // The two other axes, in order.
    let (u, v) = match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let rects: Vec<[f64; 4]> =
        boxes.iter().filter(|b| b[a] <= c && c < b[a + 3]).map(|b| [b[u], b[v], b[u + 3], b[v + 3]]).collect();
    let px = |n: f64| n / 16.0;
    let need: Vec<[f64; 4]> = match (support, a) {
        (Support::Full, _) | (Support::Rigid, 0 | 2) => vec![[0.0, 0.0, 1.0, 1.0]],
        (Support::Center, 1) => vec![[px(7.0), px(7.0), px(9.0), px(9.0)]],
        // The column is 10 high: y is the first of the two axes for an x face, the second for z.
        (Support::Center, 0) => vec![[0.0, px(7.0), px(10.0), px(9.0)]],
        (Support::Center, _) => vec![[px(7.0), 0.0, px(9.0), px(10.0)]],
        (Support::Rigid, _) => vec![
            [0.0, 0.0, 1.0, px(2.0)],
            [0.0, px(14.0), 1.0, 1.0],
            [0.0, 0.0, px(2.0), 1.0],
            [px(14.0), 0.0, 1.0, 1.0],
        ],
    };
    need.iter().all(|r| covered(&rects, r))
}

/// `Block.isShapeFullBlock` of a shape given as boxes that do not overlap.
pub(crate) fn fills_block(boxes: &[Aabb]) -> bool {
    let inside = |b: &Aabb| (0..3).all(|k| b[k] > -1.0e-7 && b[k + 3] < 1.0 + 1.0e-7);
    let volume = |b: &Aabb| (0..3).map(|k| b[k + 3] - b[k]).product::<f64>();
    boxes.iter().all(inside) && (boxes.iter().map(volume).sum::<f64>() - 1.0).abs() < 1.0e-6
}

/// Whether the rectangles together cover `r`.
fn covered(rects: &[[f64; 4]], r: &[f64; 4]) -> bool {
    let cuts = |lo: usize, hi: usize| {
        let mut v: Vec<f64> = vec![r[lo], r[hi]];
        for q in rects {
            v.extend([q[lo], q[hi]].into_iter().filter(|&x| x > r[lo] && x < r[hi]));
        }
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let (us, vs) = (cuts(0, 2), cuts(1, 3));
    us.windows(2).all(|uw| {
        vs.windows(2).all(|vw| {
            let (mu, mv) = ((uw[0] + uw[1]) / 2.0, (vw[0] + vw[1]) / 2.0);
            rects.iter().any(|q| q[0] <= mu && mu < q[2] && q[1] <= mv && mv < q[3])
        })
    })
}

/// `PistonMath.getMovementArea`: the slab a box sweeps through moving `amount` toward `d`.
fn movement_area(b: &Aabb, d: Dir, amount: f64) -> Aabb {
    let delta = amount * if matches!(d, Dir::Up | Dir::South | Dir::East) { 1.0 } else { -1.0 };
    let (lo, hi) = (delta.min(0.0), delta.max(0.0));
    match d {
        Dir::West => [b[0] + lo, b[1], b[2], b[0] + hi, b[4], b[5]],
        Dir::East => [b[3] + lo, b[1], b[2], b[3] + hi, b[4], b[5]],
        Dir::Down => [b[0], b[1] + lo, b[2], b[3], b[1] + hi, b[5]],
        Dir::Up => [b[0], b[4] + lo, b[2], b[3], b[4] + hi, b[5]],
        Dir::North => [b[0], b[1], b[2] + lo, b[3], b[4], b[2] + hi],
        Dir::South => [b[0], b[1], b[5] + lo, b[3], b[4], b[5] + hi],
    }
}

/// `PistonMovingBlockEntity.getMovement`: how far `b` must go toward `d` to leave `outside`.
fn movement(outside: &Aabb, d: Dir, b: &Aabb) -> f64 {
    match d {
        Dir::East => outside[3] - b[0],
        Dir::West => b[3] - outside[0],
        Dir::Up => outside[4] - b[1],
        Dir::Down => b[4] - outside[1],
        Dir::South => outside[5] - b[2],
        Dir::North => b[5] - outside[2],
    }
}

fn shifted(b: &Aabb, d: [f64; 3]) -> Aabb {
    [b[0] + d[0], b[1] + d[1], b[2] + d[2], b[3] + d[0], b[4] + d[1], b[5] + d[2]]
}

fn bounds(boxes: &[Aabb]) -> Aabb {
    let mut b = boxes[0];
    for x in &boxes[1..] {
        for k in 0..3 {
            b[k] = b[k].min(x[k]);
            b[k + 3] = b[k + 3].max(x[k + 3]);
        }
    }
    b
}

fn minmax(a: &Aabb, b: &Aabb) -> Aabb {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3].max(b[3]), a[4].max(b[4]), a[5].max(b[5])]
}

impl Sim {
    fn is_piston_base(&self, s: StateId) -> bool {
        self.p.kind(s) == Kind::Piston
    }

    fn head_state(&self, facing: Dir, short: bool, sticky: bool) -> StateId {
        let head = self.p.default_of(self.p.t.piston_head);
        let head = self.p.with_dir(head, P::Facing, facing);
        let head = self.p.with_flag(head, P::Short, short);
        self.p.with_text(head, P::Type, if sticky { "sticky" } else { "normal" })
    }

    /// `PistonMovingBlockEntity.getCollisionShape`, relative to the block's own position.
    pub(crate) fn moving_boxes(&self, m: &Moving) -> Vec<Aabb> {
        let mut base = Vec::new();
        if !m.extending && m.source && self.is_piston_base(m.moved) {
            base.extend_from_slice(self.p.data.boxes(self.p.with_flag(m.moved, P::Extended, true)));
        }
        if m.progress < 1.0 && self.noclip == Some(m.push_dir()) {
            return base;
        }
        let state = if m.source {
            self.head_state(m.dir, m.extending != (1.0f32 - m.progress < 0.25f32), false)
        } else {
            m.moved
        };
        let e = extended(m, m.progress) as f64;
        let v = step(m.dir);
        let d = [v[0] * e, v[1] * e, v[2] * e];
        crate::solid::joined(base, self.p.data.boxes(state).iter().map(|b| shifted(b, d)).collect())
    }

    /// `PistonMovingBlockEntity.getCollisionRelatedBlockState`.
    fn collision_related(&self, m: &Moving) -> StateId {
        if !m.extending && m.source && self.is_piston_base(m.moved) {
            let sticky = self.is(m.moved, self.p.t.sticky_piston);
            self.head_state(self.p.dir(m.moved, P::Facing), m.progress > 0.25f32, sticky)
        } else {
            m.moved
        }
    }

    /// `moveByPositionAndProgress`.
    fn at_progress(pos: Pos, b: &Aabb, m: &Moving) -> Aabb {
        let e = extended(m, m.progress) as f64;
        let v = step(m.dir);
        shifted(b, [pos.x as f64 + e * v[0], pos.y as f64 + e * v[1], pos.z as f64 + e * v[2]])
    }

    /// `moveEntityByPiston`.
    fn piston_shove(&mut self, noclip: Dir, i: usize, delta: f64, d: Dir) {
        self.noclip = Some(noclip);
        let v = step(d);
        let before = self.entities[i].pos;
        let d = [delta * v[0], delta * v[1], delta * v[2]];
        if matches!(self.entities[i].kind, crate::entity::EntityKind::Attached(_)) {
            // `BlockAttachedEntity.move`, which never gets as far as `limitPistonMovement`.
            self.attached_moved(i, d);
        } else if matches!(self.entities[i].kind, crate::entity::EntityKind::Minecart(_)) {
            self.minecart_move(i, d, true);
        } else {
            self.entity_move_by(i, d, true);
        }
        self.projectile_pushed(i);
        let after = self.entities[i].pos;
        self.apply_effects_between(i, before, after);
        self.entities[i].moves.pop();
        self.noclip = None;
    }

    /// `moveCollidedEntities` and `moveStuckEntities`, before a moving block advances to `next`.
    pub(crate) fn push_entities(&mut self, pos: Pos, next: f32) {
        let Some(m) = self.bes.moving(pos).cloned() else { return };
        self.move_collided(pos, next, &m);
        self.move_stuck(pos, next, &m);
    }

    fn move_collided(&mut self, pos: Pos, next: f32, m: &Moving) {
        let d = m.push_dir();
        let dp = (next - m.progress) as f64;
        let boxes: Vec<Aabb> = self.p.data.boxes(self.collision_related(m)).to_vec();
        if boxes.is_empty() {
            return;
        }
        let whole = Self::at_progress(pos, &bounds(&boxes), m);
        let area = minmax(&movement_area(&whole, d, dp), &whole);
        // `PushReaction.IGNORE_ENTITY` is passed by.
        let mut found = self.entities_in(&area, |e| !crate::entity::ignores_pistons(e));
        // `Level.getEntities(null, box)` passes spectators by.
        found.retain(|&i| !self.is_spectator(i));
        let bounce = self.is(m.moved, self.p.t.slime);
        for i in found {
            if !self.entities[i].alive {
                continue;
            }
            if bounce && self.can_simulate_movement(i) {
                let k = match d {
                    Dir::East | Dir::West => 0,
                    Dir::Up | Dir::Down => 1,
                    Dir::North | Dir::South => 2,
                };
                self.entities[i].vel[k] = step(d)[k];
            }
            let mut delta = 0.0f64;
            for b in &boxes {
                let moving = movement_area(&Self::at_progress(pos, b, m), d, dp);
                let eb = self.entities[i].aabb();
                if intersects(&moving, &eb) {
                    delta = delta.max(movement(&moving, d, &eb));
                    if delta >= dp {
                        break;
                    }
                }
            }
            if delta > 0.0 {
                let delta = delta.min(dp) + 0.01;
                self.piston_shove(d, i, delta, d);
                if !m.extending && m.source {
                    self.fix_within_base(pos, i, d, dp);
                }
            }
        }
    }

    /// `fixEntityWithinPistonBase`: an entity left inside a retracting piston's base is put back
    /// out in front of it.
    fn fix_within_base(&mut self, pos: Pos, i: usize, d: Dir, dp: f64) {
        let eb = self.entities[i].aabb();
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let block = [x, y, z, x + 1.0, y + 1.0, z + 1.0];
        if !intersects(&eb, &block) {
            return;
        }
        let back = d.opposite();
        let delta = movement(&block, back, &eb) + 0.01;
        let cut = [
            eb[0].max(block[0]),
            eb[1].max(block[1]),
            eb[2].max(block[2]),
            eb[3].min(block[3]),
            eb[4].min(block[4]),
            eb[5].min(block[5]),
        ];
        let inside = movement(&block, back, &cut) + 0.01;
        if (delta - inside).abs() < 0.01 {
            let delta = delta.min(dp) + 0.01;
            self.piston_shove(d, i, delta, back);
        }
    }

    /// `moveStuckEntities`: honey moving sideways carries what stands on it. Every entity the
    /// simulator moves can be pulled (`PushReaction.PUSH_PULL`).
    fn move_stuck(&mut self, pos: Pos, next: f32, m: &Moving) {
        if !self.is(m.moved, self.p.t.honey) {
            return;
        }
        let d = m.push_dir();
        if matches!(d, Dir::Up | Dir::Down) {
            return;
        }
        let top = self.p.data.boxes(m.moved).iter().map(|b| b[4]).fold(f64::NEG_INFINITY, f64::max);
        let area = Self::at_progress(pos, &[0.0, top, 0.0, 1.0, 1.5000010000000001, 1.0], m);
        let dp = (next - m.progress) as f64;
        let found = self.entities_in(&area, |e| {
            !crate::living::piston_ignores(e)
                && e.on_ground
                && (e.support == Some(pos)
                    || e.pos[0] >= area[0] && e.pos[0] <= area[3] && e.pos[2] >= area[2] && e.pos[2] <= area[5])
        });
        for i in found {
            self.piston_shove(d, i, dp, d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::boxes_support;
    use rdk_core::Dir;
    use rdk_core::data::Support;

    #[test]
    fn a_shape_holds_by_the_slice_just_inside_its_side() {
        let full = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        for d in Dir::ALL {
            for s in [Support::Full, Support::Center, Support::Rigid] {
                assert!(boxes_support(&full, d, s));
            }
        }
        // A piston base drawn back from the south with its head arriving: whole again.
        let base_and_head = [[0.0, 0.0, 0.0, 1.0, 1.0, 0.75], [0.0, 0.0, 0.75, 1.0, 1.0, 1.0]];
        assert!(boxes_support(&base_and_head, Dir::Up, Support::Full));
        assert!(boxes_support(&base_and_head, Dir::South, Support::Full));
        // Half a block along the way it covers neither its top nor its south side.
        let half = [[0.0, 0.0, 0.5, 1.0, 1.0, 1.5]];
        assert!(!boxes_support(&half, Dir::Up, Support::Full));
        assert!(!boxes_support(&half, Dir::Up, Support::Center));
        assert!(boxes_support(&half, Dir::South, Support::Full));
        assert!(!boxes_support(&half, Dir::North, Support::Center));
        // A bottom slab's top is not a face; a post holds by its centre only.
        let slab = [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]];
        assert!(!boxes_support(&slab, Dir::Up, Support::Center));
        let post = [[0.4, 0.0, 0.4, 0.6, 1.0, 0.6]];
        assert!(boxes_support(&post, Dir::Up, Support::Center));
        assert!(!boxes_support(&post, Dir::Up, Support::Rigid));
    }
}

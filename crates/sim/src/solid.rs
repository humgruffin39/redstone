//! Collision shapes as moving entities meet them (`VoxelShape.collide`). A shape is a grid of
//! cells, not a set of boxes: an entity stuck in a solid stops at the next full cell inside it.
//! The game data holds a shape's boxes, from which `Shapes.box` and `Shapes.or` make its grid.

use crate::Sim;
use crate::blocks::Kind;
use crate::entity::{Aabb, CollCtx, EPS, cell, intersects};
use crate::living::moved_box;
use crate::offset::Offset;
use rdk_core::Pos;
use rdk_core::data::StateId;

/// The full cells of a shape in the world, and its grid's planes along y.
#[derive(Clone, Debug)]
pub(crate) struct Solid {
    cells: Vec<Aabb>,
    pub(crate) ys: Vec<f64>,
}

/// `Shapes.findBits`: how many times an axis is halved for the box to lie on the grid.
fn find_bits(min: f64, max: f64) -> Option<u32> {
    if min < -EPS || max > 1.0000001 {
        return None;
    }
    let on_grid = |v: f64, n: f64| (v * n - (v * n).round()).abs() < EPS * n;
    (0..=3).find(|&bits| {
        let n = (1u32 << bits) as f64;
        on_grid(min, n) && on_grid(max, n)
    })
}

/// The planes along each axis of the grid of `boxes` joined with `Shapes.or`.
fn planes(boxes: &[Aabb]) -> [Vec<f64>; 3] {
    let mut out = [Vec::new(), Vec::new(), Vec::new()];
    for b in boxes {
        let bits = [0, 1, 2].map(|k| find_bits(b[k], b[k + 3]));
        for k in 0..3 {
            match bits {
                [Some(_), Some(_), Some(_)] => {
                    let n = 1u32 << bits[k].unwrap_or(0);
                    out[k].extend((0..=n).map(|j| j as f64 / n as f64));
                }
                _ => out[k].extend([b[k], b[k + 3]]),
            }
        }
    }
    for v in &mut out {
        v.sort_by(f64::total_cmp);
        v.dedup_by(|b, a| *a >= *b - EPS);
    }
    out
}

/// The cells of the grid `planes` that `boxes` fill.
fn cells(boxes: &[Aabb], planes: &[Vec<f64>; 3]) -> Vec<Aabb> {
    let mut out = Vec::new();
    for b in boxes {
        let spans = [0, 1, 2].map(|k| -> Vec<(f64, f64)> {
            planes[k].windows(2).map(|w| (w[0], w[1])).filter(|w| w.0 >= b[k] - EPS && w.1 <= b[k + 3] + EPS).collect()
        });
        for &(x0, x1) in &spans[0] {
            for &(y0, y1) in &spans[1] {
                out.extend(spans[2].iter().map(|&(z0, z1)| [x0, y0, z0, x1, y1, z1]));
            }
        }
    }
    out
}

/// `VoxelShape.optimize` of boxes that do not overlap: their space cut into boxes as
/// `BitSetDiscreteVoxelShape.forAllBoxes` cuts it, by y, then x, then z.
fn optimized(boxes: &[Aabb]) -> Vec<Aabb> {
    let g = planes(boxes);
    let n = [g[0].len() - 1, g[1].len() - 1, g[2].len() - 1];
    let at = |x: usize, y: usize, z: usize| (x * n[1] + y) * n[2] + z;
    let mut full = vec![false; n[0] * n[1] * n[2]];
    for x in 0..n[0] {
        for y in 0..n[1] {
            for z in 0..n[2] {
                let c = [(x, 0), (y, 1), (z, 2)].map(|(i, k)| (g[k][i] + g[k][i + 1]) / 2.0);
                full[at(x, y, z)] = boxes.iter().any(|b| (0..3).all(|k| b[k] < c[k] && c[k] < b[k + 3]));
            }
        }
    }
    let mut out = Vec::new();
    for y in 0..n[1] {
        for x in 0..n[0] {
            let mut z = 0;
            while z < n[2] {
                let z0 = z;
                while z < n[2] && full[at(x, y, z)] {
                    z += 1;
                }
                if z == z0 {
                    z += 1;
                    continue;
                }
                let strip = |full: &[bool], x: usize, y: usize| (z0..z).all(|z| full[at(x, y, z)]);
                let (mut x1, mut y1) = (x + 1, y + 1);
                while x1 < n[0] && strip(&full, x1, y) {
                    x1 += 1;
                }
                while y1 < n[1] && (x..x1).all(|x| strip(&full, x, y1)) {
                    y1 += 1;
                }
                for (x, y) in (x..x1).flat_map(|x| (y..y1).map(move |y| (x, y))) {
                    (z0..z).for_each(|z| full[at(x, y, z)] = false);
                }
                out.push([g[0][x], g[1][y], g[2][z0], g[0][x1], g[1][y1], g[2][z]]);
            }
        }
    }
    out
}

/// `Shapes.or` of two shapes given as boxes.
pub(crate) fn joined(a: Vec<Aabb>, b: Vec<Aabb>) -> Vec<Aabb> {
    if a.is_empty() || b.is_empty() {
        return if a.is_empty() { b } else { a };
    }
    optimized(&[a, b].concat())
}

impl Solid {
    /// A box in the world, as `Shapes.create` makes one of an entity's or the border's.
    pub(crate) fn one(b: Aabb) -> Solid {
        Solid { cells: vec![b], ys: vec![b[1], b[4]] }
    }

    /// The shape of `boxes`, moved by each of `moves` in turn.
    fn of(boxes: &[Aabb], moves: &[[f64; 3]]) -> Solid {
        let g = planes(boxes);
        let mut s = Solid { cells: cells(boxes, &g), ys: g.into_iter().nth(1).unwrap_or_default() };
        for d in moves {
            for c in &mut s.cells {
                *c = moved_box(c, *d);
            }
            s.ys.iter_mut().for_each(|y| *y += d[1]);
        }
        s
    }

    /// `VoxelShape.collide`: how much of `d` along `axis` the shape leaves `b` to go.
    fn collide(&self, axis: usize, b: &Aabb, d: f64) -> f64 {
        if d.abs() < EPS {
            return 0.0;
        }
        let (o1, o2) = ((axis + 1) % 3, (axis + 2) % 3);
        let overlaps = |s: &Aabb, o: usize| s[o] <= b[o + 3] - EPS && s[o + 3] > b[o] + EPS;
        let ahead = self.cells.iter().filter(|s| overlaps(s, o1) && overlaps(s, o2));
        if d > 0.0 {
            ahead.filter(|s| s[axis] > b[axis + 3] - EPS).map(|s| s[axis] - b[axis + 3]).fold(d, f64::min)
        } else {
            ahead.filter(|s| s[axis + 3] <= b[axis] + EPS).map(|s| s[axis + 3] - b[axis]).fold(d, f64::max)
        }
    }
}

/// `Shapes.collide` along one axis.
pub(crate) fn collide_axis(axis: usize, b: &Aabb, solids: &[Solid], mut d: f64) -> f64 {
    for s in solids {
        if d.abs() < EPS {
            return 0.0;
        }
        d = s.collide(axis, b, d);
    }
    d
}

/// `Entity.collideWithShapes`: each axis in `Direction.axisStepOrder`.
pub(crate) fn collide_with(d: [f64; 3], b: &Aabb, solids: &[Solid]) -> [f64; 3] {
    if solids.is_empty() {
        return d;
    }
    let order = if d[0].abs() < d[2].abs() { [1, 2, 0] } else { [1, 0, 2] };
    let mut done = [0.0; 3];
    for axis in order {
        if d[axis] != 0.0 {
            done[axis] = collide_axis(axis, &moved_box(b, done), solids, d[axis]);
        }
    }
    done
}

impl Sim {
    /// The blocks whose collision shapes meet `area`, as `BlockCollisions` finds them, with
    /// their boxes relative to them. `Cursor3D` goes along x first, then y, then z.
    pub(crate) fn touched_blocks(&self, area: &Aabb, ctx: &CollCtx, mut found: impl FnMut(Pos, StateId, Vec<Aabb>)) {
        let mut chunk = None;
        for z in cell(area[2] - EPS) - 1..=cell(area[5] + EPS) + 1 {
            for y in cell(area[1] - EPS) - 1..=cell(area[4] + EPS) + 1 {
                for x in cell(area[0] - EPS) - 1..=cell(area[3] + EPS) + 1 {
                    let p = Pos::new(x, y, z);
                    if ctx.ignored.contains(&Some(p)) {
                        continue;
                    }
                    // `CollisionGetter.getChunkForCollisions` loads nothing.
                    let c = (x >> 4, z >> 4);
                    if chunk != Some(c) {
                        if !self.chunks.now(c) {
                            continue;
                        }
                        chunk = Some(c);
                    }
                    let s = self.world.get(p);
                    let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                    let boxes = self.collision_boxes(s, p, ctx);
                    // `Shapes.block()` by `AABB.intersects`, other shapes by
                    // `Shapes.joinIsNotEmpty`, which an overlap of 1e-7 or less is not enough for.
                    let whole = boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
                    let meets = |b: &Aabb| {
                        let w = moved_box(b, [fx, fy, fz]);
                        let deep = |k: usize| w[k + 3].min(area[k + 3]) - w[k].max(area[k]) > EPS;
                        if whole { intersects(&w, area) } else { (0..3).all(deep) }
                    };
                    if boxes.iter().any(meets) {
                        found(p, s, boxes);
                    }
                }
            }
        }
    }

    /// `Level.getBlockCollisions`: the shapes a box moving through `area` may run into.
    pub(crate) fn block_solids(&self, area: &Aabb, ctx: &CollCtx) -> Vec<Solid> {
        let mut out = Vec::new();
        self.touched_blocks(area, ctx, |p, s, boxes| out.push(self.block_solid(p, s, &boxes)));
        out
    }

    /// The shape of block `s` at `p` in the world, of its collision `boxes`.
    fn block_solid(&self, p: Pos, s: StateId, boxes: &[Aabb]) -> Solid {
        let at = [p.x as f64, p.y as f64, p.z as f64];
        if boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] {
            return Solid::one(moved_box(&boxes[0], at));
        }
        // `BlockState.getOffset` moves the whole shape, grid and all.
        if self.p.offset(s) != Offset::None && self.p.kind(s) != Kind::MovingPiston {
            let origin = self.block_offset(s, Pos::new(0, 0, 0));
            let still: Vec<Aabb> =
                self.p.data.boxes(s).iter().map(|b| std::array::from_fn(|k| b[k] - origin[k % 3])).collect();
            return Solid::of(&still, &[self.block_offset(s, p), at]);
        }
        // `AnvilBlock.SHAPES`: along x it is the shape along z turned, whose grid is not the one
        // its own boxes would make.
        if self.p.info(s).is_a("AnvilBlock") && matches!(self.p.data.get(s, "facing"), Some("east" | "west")) {
            let along_z = self.p.data.with(s, "facing", "north");
            let mut solid = Solid::of(self.p.data.boxes(along_z), &[]);
            for c in &mut solid.cells {
                *c = moved_box(&[1.0 - c[5], c[1], c[0], 1.0 - c[2], c[4], c[3]], at);
            }
            solid.ys.iter_mut().for_each(|y| *y += at[1]);
            return solid;
        }
        // `PistonHeadBlock.SHAPES`: likewise a long head facing up is the one facing north turned.
        let prop = |key| self.p.data.get(s, key);
        if self.p.info(s).is_a("PistonHeadBlock") && prop("facing") == Some("up") && prop("short") == Some("false") {
            let north = self.p.data.with(s, "facing", "north");
            let mut solid = Solid::of(self.p.data.boxes(north), &[]);
            for c in &mut solid.cells {
                *c = moved_box(&[c[0], 1.0 - c[5], c[1], c[3], 1.0 - c[2], c[4]], at);
            }
            solid.ys = solid.cells.iter().flat_map(|c| [c[1], c[4]]).collect();
            solid.ys.sort_by(f64::total_cmp);
            solid.ys.dedup();
            return solid;
        }
        Solid::of(boxes, &[at])
    }

    /// `Entity.collectAllColliders`: what entity `ctx.who`, or nothing, may run into in `area`.
    pub(crate) fn all_solids(&self, area: &Aabb, ctx: &CollCtx) -> Vec<Solid> {
        self.solids_with(&self.entity_colliders(ctx.who, area), area, ctx)
    }

    /// `Entity.collectCollidersIgnoringWorldBorder`: the entities found already, the border when
    /// close to it, and the blocks.
    pub(crate) fn solids_with(&self, entities: &[Aabb], area: &Aabb, ctx: &CollCtx) -> Vec<Solid> {
        let mut out: Vec<Solid> = entities.iter().map(|b| Solid::one(*b)).collect();
        let border = self.border_colliders(ctx.who.map(|i| self.entities[i].pos), area);
        if !border.is_empty() {
            out.push(Solid { cells: border, ys: vec![f64::NEG_INFINITY, f64::INFINITY] });
        }
        out.extend(self.block_solids(area, ctx));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bottom step with its upper half to the south, `StairBlock.SHAPE_STRAIGHT`: joined from
    /// boxes on a grid of halves.
    const STAIRS: [Aabb; 2] = [[0.0, 0.0, 0.0, 1.0, 0.5, 1.0], [0.0, 0.5, 0.5, 1.0, 1.0, 1.0]];

    #[test]
    fn a_box_stuck_in_stairs_stops_at_the_cells_inside() {
        let s = Solid::of(&STAIRS, &[]);
        assert_eq!(s.ys, [0.0, 0.5, 1.0]);
        // Its front is in the lower north cell, so the lower south cell is ahead of it.
        let b = [0.4, 0.1, 0.1, 0.6, 0.3, 0.3];
        assert_eq!(collide_axis(2, &b, &[s], 1.0), 0.2);
        // A single slab has no cell inside to stop at.
        let slab = Solid::of(&STAIRS[..1], &[]);
        assert_eq!(collide_axis(2, &b, &[slab], 1.0), 1.0);
    }

    #[test]
    fn a_box_off_the_eighths_has_one_cell() {
        // Three quarters high is on the grid of quarters: three cells.
        assert_eq!(Solid::of(&[[0.0, 0.0, 0.0, 1.0, 0.75, 1.0]], &[]).cells.len(), 3);
        // Fifteen sixteenths is on none.
        let s = Solid::of(&[[0.0, 0.0, 0.0, 1.0, 0.9375, 1.0]], &[]);
        assert_eq!((s.cells.len(), s.ys), (1, vec![0.0, 0.9375]));
    }

    #[test]
    fn joining_boxes_cuts_their_space_anew() {
        let halves = [[0.0, 0.0, 0.0, 1.0, 1.0, 0.75], [0.0, 0.0, 0.75, 1.0, 1.0, 1.0]];
        assert_eq!(joined(vec![halves[0]], vec![halves[1]]), [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]);
        assert_eq!(joined(STAIRS[..1].to_vec(), STAIRS[1..].to_vec()), STAIRS);
    }
}

//! Which blocks a moving entity touches in a tick, and in what order, as `Entity.checkInsideBlocks`
//! and `BlockGetter.forEachBlockIntersectedBetween` walk them: the box where the entity started,
//! the blocks its leading corner crosses, then the box where it ended. The order matters when two
//! touched blocks push the same speed, and whether a block counts as touched "precisely" decides
//! if bubble columns act on it.

use crate::Sim;
use crate::burn::{Act, Effect, Effects};
use crate::entity::{Aabb, cell, len_sqr};
use crate::portal::Portal;
use rdk_core::Pos;
use rdk_core::data::StateId;
use std::collections::HashSet;

/// `Entity.Movement`: one recorded move, with the speed asked for when it came from `move`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Movement {
    pub(crate) from: [f64; 3],
    pub(crate) to: [f64; 3],
    pub(crate) asked: Option<[f64; 3]>,
}

/// `Direction.axisStepOrder`: y first, then the smaller of x and z.
fn axis_order(v: [f64; 3]) -> [usize; 3] {
    if v[0].abs() < v[2].abs() { [1, 2, 0] } else { [1, 0, 2] }
}

fn sign(v: f64) -> i32 {
    if v == 0.0 {
        0
    } else if v > 0.0 {
        1
    } else {
        -1
    }
}

fn frac(v: f64) -> f64 {
    v - v.floor()
}

/// `BlockPos.betweenCornersInDirection`: the blocks of a box, starting from the corner the
/// direction moves away from, sweeping the axes in `axisStepOrder`.
fn corners_in_direction(a: [i32; 3], b: [i32; 3], dir: [f64; 3], out: &mut Vec<Pos>) {
    let min = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
    let max = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])];
    let start = [0, 1, 2].map(|k| if dir[k] >= 0.0 { min[k] } else { max[k] });
    let step = [0, 1, 2].map(|k| if dir[k] >= 0.0 { 1 } else { -1 });
    let [f, s, t] = axis_order(dir);
    for i in 0..=(max[f] - min[f]) {
        for j in 0..=(max[s] - min[s]) {
            for k in 0..=(max[t] - min[t]) {
                let mut p = start;
                p[f] += step[f] * i;
                p[s] += step[s] * j;
                p[t] += step[t] * k;
                out.push(Pos::new(p[0], p[1], p[2]));
            }
        }
    }
}

fn box_cells(b: &Aabb) -> ([i32; 3], [i32; 3]) {
    ([cell(b[0]), cell(b[1]), cell(b[2])], [cell(b[3]), cell(b[4]), cell(b[5])])
}

/// `AABB.getCenter`, by `Mth.lerp`, which may round otherwise than the mean of the two sides.
fn centre(b: &Aabb) -> [f64; 3] {
    [0, 1, 2].map(|k| b[k] + 0.5 * (b[k + 3] - b[k]))
}

/// `AABB.clipPoint` for one face.
#[allow(clippy::too_many_arguments)]
fn clip_point(
    scale: &mut f64,
    hit: &mut bool,
    da: f64,
    db: f64,
    dc: f64,
    point: f64,
    min_b: f64,
    max_b: f64,
    min_c: f64,
    max_c: f64,
    from_a: f64,
    from_b: f64,
    from_c: f64,
) {
    let s = (point - from_a) / da;
    let pb = from_b + s * db;
    let pc = from_c + s * dc;
    if 0.0 < s && s < *scale && min_b - 1.0e-7 < pb && pb < max_b + 1.0e-7 && min_c - 1.0e-7 < pc && pc < max_c + 1.0e-7 {
        *scale = s;
        *hit = true;
    }
}

/// The static `AABB.clip`: where the segment first enters the box from outside.
pub(crate) fn clip(b: &Aabb, from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let mut scale = 1.0;
    let mut hit = false;
    let [fx, fy, fz] = from;
    let [dx, dy, dz] = d;
    if dx > 1.0e-7 {
        clip_point(&mut scale, &mut hit, dx, dy, dz, b[0], b[1], b[4], b[2], b[5], fx, fy, fz);
    } else if dx < -1.0e-7 {
        clip_point(&mut scale, &mut hit, dx, dy, dz, b[3], b[1], b[4], b[2], b[5], fx, fy, fz);
    }
    if dy > 1.0e-7 {
        clip_point(&mut scale, &mut hit, dy, dz, dx, b[1], b[2], b[5], b[0], b[3], fy, fz, fx);
    } else if dy < -1.0e-7 {
        clip_point(&mut scale, &mut hit, dy, dz, dx, b[4], b[2], b[5], b[0], b[3], fy, fz, fx);
    }
    if dz > 1.0e-7 {
        clip_point(&mut scale, &mut hit, dz, dx, dy, b[2], b[0], b[3], b[1], b[4], fz, fx, fy);
    } else if dz < -1.0e-7 {
        clip_point(&mut scale, &mut hit, dz, dx, dy, b[5], b[0], b[3], b[1], b[4], fz, fx, fy);
    }
    hit.then_some([fx + scale * dx, fy + scale * dy, fz + scale * dz])
}

/// `BlockGetter.getFurthestCorner`.
fn furthest_corner(d: [f64; 3]) -> [i32; 3] {
    let (xd, yd, zd) = (d[0].abs(), d[1].abs(), d[2].abs());
    let xs = if d[0] >= 0.0 { 1 } else { -1 };
    let ys = if d[1] >= 0.0 { 1 } else { -1 };
    let zs = if d[2] >= 0.0 { 1 } else { -1 };
    if xd <= yd && xd <= zd {
        [-xs, -zs, ys]
    } else if yd <= zd {
        [zs, -ys, -xs]
    } else {
        [-ys, xs, -zs]
    }
}

/// `BlockGetter.forEachBlockIntersectedBetween`: each block with the step it was reached in.
pub(crate) fn blocks_between(from: [f64; 3], to: [f64; 3], target: &Aabb) -> Vec<(Pos, i32)> {
    let travel = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let mut out = Vec::new();
    let tiny = 1.0e-5f32 as f64;
    if len_sqr(travel) < tiny * tiny {
        let (a, b) = box_cells(target);
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    out.push((Pos::new(x, y, z), 0));
                }
            }
        }
        return out;
    }
    let mut seen = HashSet::new();
    let start = [
        target[0] - travel[0],
        target[1] - travel[1],
        target[2] - travel[2],
        target[3] - travel[0],
        target[4] - travel[1],
        target[5] - travel[2],
    ];
    let mut cells = Vec::new();
    let (a, b) = box_cells(&start);
    corners_in_direction(a, b, travel, &mut cells);
    for p in cells.drain(..) {
        seen.insert(p);
        out.push((p, 0));
    }
    let size = [target[3] - target[0], target[4] - target[1], target[5] - target[2]];
    let corner = furthest_corner(travel);
    let centre = centre(target);
    let to_corner = [0, 1, 2].map(|k| centre[k] + size[k] * 0.5 * corner[k] as f64);
    let from_corner = [0, 1, 2].map(|k| to_corner[k] - travel[k]);
    let mut at = from_corner.map(cell);
    let sg = travel.map(sign);
    let t_delta = [0, 1, 2].map(|k| if sg[k] == 0 { f64::MAX } else { sg[k] as f64 / travel[k] });
    let mut t = [0, 1, 2].map(|k| {
        t_delta[k] * if sg[k] > 0 { 1.0 - frac(from_corner[k]) } else { frac(from_corner[k]) }
    });
    let mut iterations = 0;
    while t[0] <= 1.0 || t[1] <= 1.0 || t[2] <= 1.0 {
        let k = if t[0] < t[1] {
            if t[0] < t[2] { 0 } else { 2 }
        } else if t[1] < t[2] {
            1
        } else {
            2
        };
        at[k] += sg[k];
        t[k] += t_delta[k];
        let unit = [
            at[0] as f64,
            at[1] as f64,
            at[2] as f64,
            at[0] as f64 + 1.0,
            at[1] as f64 + 1.0,
            at[2] as f64 + 1.0,
        ];
        let Some(hit) = clip(&unit, from_corner, to_corner) else { continue };
        iterations += 1;
        let e = 1.0e-5f32 as f64;
        let ch = [0, 1, 2].map(|k| hit[k].clamp(at[k] as f64 + e, at[k] as f64 + 1.0 - e));
        let opposite = [0, 1, 2].map(|k| cell(ch[k] - size[k] * corner[k] as f64));
        corners_in_direction(at, opposite, travel, &mut cells);
        for p in cells.drain(..) {
            if seen.insert(p) {
                out.push((p, iterations));
            }
        }
    }
    let (a, b) = box_cells(target);
    corners_in_direction(a, b, travel, &mut cells);
    for p in cells.drain(..) {
        if seen.insert(p) {
            out.push((p, iterations + 1));
        }
    }
    out
}

/// Blocks whose `entityInside` acts only on bees and boats (handled before).
/// `AABB.intersects(BlockPos)`.
pub(crate) fn meets_block(b: &Aabb, p: Pos) -> bool {
    let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
    b[0] < x + 1.0 && b[3] > x && b[1] < y + 1.0 && b[4] > y && b[2] < z + 1.0 && b[5] > z
}

impl Sim {
    /// `Entity.addMovementThisTick`: long lists fold their first two moves together.
    pub(crate) fn record_move(&mut self, i: usize, m: Movement) {
        let moves = &mut self.entities[i].moves;
        if moves.len() >= 100 {
            let first = moves.remove(0);
            let second = moves.remove(0);
            moves.insert(0, Movement { from: first.from, to: second.to, asked: None });
        }
        moves.push(m);
    }

    /// `Entity.applyEffectsFromBlocks()`: this tick's moves, or the step from where the tick began.
    pub(crate) fn apply_block_effects(&mut self, i: usize) {
        let e = &mut self.entities[i];
        e.last_moves = std::mem::take(&mut e.moves);
        let pos = e.pos;
        match e.last_moves.last() {
            None => e.last_moves.push(Movement { from: e.old_pos, to: pos, asked: None }),
            Some(last) => {
                let d = [pos[0] - last.to[0], pos[1] - last.to[1], pos[2] - last.to[2]];
                if len_sqr(d) > 9.9999994e-11f32 as f64 {
                    let from = last.to;
                    e.last_moves.push(Movement { from, to: pos, asked: None });
                }
            }
        }
        let moves = self.entities[i].last_moves.clone();
        self.effects_for(i, &moves, true);
    }

    /// `Entity.applyEffectsFromBlocksForLastMovements`: an item lying still repeats the moves of
    /// the last tick it moved, and so its landing.
    pub(crate) fn apply_effects_along(&mut self, i: usize) {
        let moves = self.entities[i].last_moves.clone();
        self.effects_for(i, &moves, true);
    }

    /// `Entity.applyEffectsFromBlocks(from, to)`, after a piston push.
    pub(crate) fn apply_effects_between(&mut self, i: usize, from: [f64; 3], to: [f64; 3]) {
        self.effects_for(i, &[Movement { from, to, asked: None }], true);
    }

    /// `Entity.applyEffectsFromBlocks(List, accumulateFallDistance)`: the block it stands on, the
    /// blocks it went through, and then the fall, which may end on the first of them.
    pub(crate) fn effects_for(&mut self, i: usize, moves: &[Movement], falls: bool) {
        // `isAffectedByBlocks`: an entity being pushed out of a block touches nothing.
        if !self.affected_by_blocks(i) {
            return;
        }
        let under = self.on_pos(i, 0.2f32 as f64);
        let on = self.get(under);
        if self.entities[i].on_ground {
            self.step_on(i, on, under);
        }
        let burnt = self.on_fire(i);
        let froze = self.is_freezing(i);
        let fire_before = self.entities[i].fire;
        let mut fx = Effects::default();
        let mut visited = HashSet::new();
        for &m in moves {
            let mut pos = m.from;
            let delta = [m.to[0] - m.from[0], m.to[1] - m.from[1], m.to[2] - m.from[2]];
            let mut left = 16;
            match m.asked {
                Some(asked) if len_sqr(delta) > 0.0 => {
                    for k in axis_order(asked) {
                        if delta[k] != 0.0 {
                            let mut to = pos;
                            to[k] += delta[k];
                            left -= self.touch_between(i, pos, to, &mut visited, left, &mut fx);
                            pos = to;
                        }
                    }
                }
                _ => left -= self.touch_between(i, m.from, m.to, &mut visited, 16, &mut fx),
            }
            if left <= 0 {
                self.touch_between(i, m.to, m.to, &mut visited, 1, &mut fx);
            }
        }
        self.run_effects(i, fx);
        if falls && self.locally_moved(i) {
            let dy = moves.iter().fold(0.0, |y, m| y + (m.to[1] - m.from[1]));
            self.update_fall(i, dy, self.entities[i].on_ground, on, under);
        }
        // `isInRain`, `clearFire`.
        if self.is_in_rain(i) {
            self.entities[i].fire = self.entities[i].fire.min(0);
        }
        if burnt && !self.on_fire(i) || froze && !self.is_freezing(i) {
            self.extinguish_sound(i);
        }
        let lit_now = self.entities[i].fire > fire_before;
        if !self.on_fire(i) && !lit_now {
            // `getFireImmuneTicks`: a player stands in fire for 20 ticks before it burns.
            self.entities[i].fire = if self.is_player(i) { -20 } else { 0 };
        }
    }

    /// `Entity.onInsideBlock`, `ServerPlayer`'s and `ThrownEnderpearl`'s: what the middle of an
    /// entity's feet goes through on the leg `from` to `to` may end its fall.
    fn on_inside_block(&mut self, i: usize, s: StateId, p: Pos, leg: ([f64; 3], [f64; 3]), parts: Option<&[Aabb]>) {
        if self.stops_fall(s, p, leg, parts) || self.is_player(i) && self.portal_resets_fall(s) {
            self.entities[i].fall_distance = 0.0;
        }
        // A pearl takes its owner's fall away with it through a gateway.
        if self.p.info(s).id == "minecraft:end_gateway"
            && matches!(
                self.entities[i].kind,
                crate::entity::EntityKind::Thrown { what: crate::projectile::Throwable::EnderPearl, .. }
            )
            && let Some(o) = self.projectile_owner(i).filter(|&o| self.is_player(o))
        {
            self.entities[o].fall_distance = 0.0;
        }
    }

    /// Whether `s` is `#fall_damage_resetting` and its shape, `parts` or the whole block, is met on
    /// the way.
    fn stops_fall(&self, s: StateId, p: Pos, (from, to): ([f64; 3], [f64; 3]), parts: Option<&[Aabb]>) -> bool {
        if !self.p.info(s).has_tag("minecraft:fall_damage_resetting") {
            return false;
        }
        let back = [-p.x as f64, -p.y as f64, -p.z as f64];
        let own = parts.map(|b| b.iter().map(|b| crate::living::moved_box(b, back)).collect::<Vec<_>>());
        crate::entity::shape_clip(own.as_deref().unwrap_or(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]), p, from, to)
    }

    /// `ServerPlayer.fallDamageResettingHack`: a player's client moves it at once, so what ends its
    /// fall is looked for along the step `went`, before the step adds to the fall.
    pub(crate) fn reset_fall_on_the_way(&mut self, i: usize, went: [f64; 3]) {
        let to = self.entities[i].pos;
        let from = [to[0] - went[0], to[1] - went[1], to[2] - went[2]];
        for (p, _) in blocks_between(from, to, &self.entities[i].aabb()) {
            let s = self.get(p);
            if self.portal_resets_fall(s) || self.stops_fall(s, p, (from, to), None) {
                self.entities[i].fall_distance = 0.0;
            }
            if self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
                && self.sweeps_into(i, from, to, &self.fluid_box(p))
            {
                self.entities[i].touched_water = true;
            }
        }
    }

    /// `FluidState.getAABB` in the world.
    fn fluid_box(&self, p: Pos) -> Aabb {
        let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
        [x, y, z, x + 1.0, y + self.fluid_height(p) as f64, z + 1.0]
    }

    /// `Entity.isFreezing`.
    fn is_freezing(&self, i: usize) -> bool {
        let e = &self.entities[i];
        let ticks = match &e.kind {
            crate::entity::EntityKind::Living(l) => l.ticks_frozen,
            _ => e.ticks_frozen,
        };
        ticks > 0
    }

    /// `Entity.playEntityOnFireExtinguishedSound`, at most once in 20 ticks of `baseTick`; a
    /// `Fireball`, small or large, plays none.
    pub(crate) fn extinguish_sound(&mut self, i: usize) {
        use crate::entity::EntityKind;
        let e = &mut self.entities[i];
        if matches!(e.kind, EntityKind::SmallFireball { .. } | EntityKind::LargeFireball { .. }) || e.extinguish_cooldown > 0 {
            return;
        }
        e.extinguish_cooldown = 20;
        let silent = match &e.kind {
            EntityKind::Living(l) => l.silent,
            _ => e.silent,
        };
        if !silent {
            // RANDOM: 1.6F + (this.random.nextFloat() - this.random.nextFloat()) * 0.4F for the pitch.
            e.random.next_float();
            e.random.next_float();
        }
    }

    /// `Entity.collidedWithShapeMovingFrom`, against any of the boxes.
    fn sweeps_into_any(&self, i: usize, from: [f64; 3], to: [f64; 3], parts: &[Aabb]) -> bool {
        parts.iter().any(|part| self.sweeps_into(i, from, to, part))
    }

    /// `Entity.collidedWithShapeMovingFrom`, against one box.
    fn sweeps_into(&self, i: usize, from: [f64; 3], to: [f64; 3], part: &Aabb) -> bool {
        let b = self.entities[i].box_at(from);
        let c = centre(&b);
        let end = [0, 1, 2].map(|k| c[k] + (to[k] - from[k]));
        let half = [(b[3] - b[0]) * 0.5 - 1.0e-7, (b[4] - b[1]) * 0.5 - 1.0e-7, (b[5] - b[2]) * 0.5 - 1.0e-7];
        let grown = [
            part[0] - half[0],
            part[1] - half[1],
            part[2] - half[2],
            part[3] + half[0],
            part[4] + half[1],
            part[5] + half[2],
        ];
        let contains = |p: [f64; 3]| (0..3).all(|k| p[k] >= grown[k] && p[k] < grown[k + 3]);
        contains(end) || contains(c) || clip(&grown, c, end).is_some()
    }

    /// One leg of `Entity.checkInsideBlocks`; returns how many steps it used.
    fn touch_between(
        &mut self,
        i: usize,
        from: [f64; 3],
        to: [f64; 3],
        visited: &mut HashSet<Pos>,
        max: i32,
        fx: &mut Effects,
    ) -> i32 {
        let b = self.entities[i].box_at(to);
        let e = 1.0e-5f32 as f64;
        let target = [b[0] + e, b[1] + e, b[2] + e, b[3] - e, b[4] - e, b[5] - e];
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let far = 0.9999900000002526f64;
        let moved_far = len_sqr(d) > far * far;
        let mut last = 0;
        for (p, step) in blocks_between(from, to, &target) {
            if !self.is_alive(i) || step >= max {
                break;
            }
            last = step;
            let s = self.get(p);
            if self.p.is_air(s) {
                continue;
            }
            // `getEntityInsideCollisionShape`: the whole cell, but for the blocks that narrow it.
            let shape = self.inside_shape(i, s, p);
            let inside_block = shape.as_ref().is_none_or(|parts| self.sweeps_into_any(i, from, to, parts));
            let fluid = self.fluid(s).map(|f| (f, self.fluid_box(p)));
            let in_fluid = fluid.is_some_and(|(_, b)| self.sweeps_into(i, from, to, &b));
            if (inside_block || in_fluid) && visited.insert(p) {
                if inside_block {
                    fx.advance(step);
                    let precise = moved_far || meets_block(&target, p);
                    self.entity_inside(i, s, p, precise, fx);
                    self.on_inside_block(i, s, p, (from, to), shape.as_deref());
                }
                if in_fluid && let Some((f, _)) = fluid {
                    fx.advance(step);
                    if f.kind == crate::fluids::FluidKind::Lava {
                        fx.apply(Effect::ClearFreeze);
                        fx.apply(Effect::LavaIgnite);
                        fx.run_after(Effect::LavaIgnite, Act::LavaHurt);
                    } else {
                        self.entities[i].touched_water = true;
                        fx.apply(Effect::Extinguish);
                    }
                }
            }
        }
        last + 1
    }
}

impl Sim {
    /// `getEntityInsideCollisionShape` where it is narrower than the cell, as boxes in the world;
    /// `None` for `Shapes.block()`, which the game takes without sweeping.
    fn inside_shape(&mut self, i: usize, s: StateId, p: Pos) -> Option<Vec<Aabb>> {
        if self.is_tripwire(s) {
            return Some(vec![self.tripwire_box(s, p)]);
        }
        let declarer = self.p.info(s).declarer("getEntityInsideCollisionShape")?;
        let at = |b: Aabb| {
            let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
            [b[0] + x, b[1] + y, b[2] + z, b[3] + x, b[4] + y, b[5] + z]
        };
        // `Shapes.or(AbstractCauldronBlock.SHAPE, Block.column(12.0, 4.0, top))`: the cauldron's
        // own shape is its collision shape, which the data holds.
        let filled = |sim: &Self, top: f64| {
            let mut v: Vec<Aabb> = sim.p.data.boxes(s).iter().map(|&b| at(b)).collect();
            v.push(at([2.0 / 16.0, 4.0 / 16.0, 2.0 / 16.0, 14.0 / 16.0, top / 16.0, 14.0 / 16.0]));
            Some(v)
        };
        match declarer {
            // `EndPortalBlock`: its shape, `Block.column(16.0, 6.0, 12.0)`.
            "EndPortalBlock" => Some(vec![at([0.0, 6.0 / 16.0, 0.0, 1.0, 12.0 / 16.0, 1.0])]),
            // `LavaCauldronBlock.FILLED_SHAPE`.
            "LavaCauldronBlock" => filled(self, 15.0),
            // `LayeredCauldronBlock.FILLED_SHAPES`: 6 pixels and 3 more for each level.
            "LayeredCauldronBlock" => {
                let level = self.p.data.get(s, "level").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
                filled(self, 6.0 + level as f64 * 3.0)
            }
            // `PowderSnowBlock`: its collision shape for the entity, or `Shapes.block()` when that
            // is empty; a falling block gets `Shapes.block()` too.
            "PowderSnowBlock" => {
                let boxes = self.collision_boxes(s, p, &self.coll_ctx(i));
                if boxes.is_empty() || boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] {
                    None
                } else {
                    Some(boxes.into_iter().map(at).collect())
                }
            }
            _ => {
                self.note(p, "an entity meets a block that narrows where it feels entities, which the simulator does not copy");
                None
            }
        }
    }

    /// `Entity.isSteppingCarefully`: a player holding sneak (`isShiftKeyDown`), and a cat or an
    /// ocelot creeping (their `isCrouching` override).
    pub(crate) fn is_stepping_carefully(&self, i: usize) -> bool {
        if let Some(p) = self.player_state(i) {
            return p.crouching;
        }
        let id = self.entity_type_id(i);
        (id == "minecraft:cat" || id == "minecraft:ocelot") && self.feline_crouching(i)
    }

    /// `RedStoneOreBlock.interact`: it sparks on every open side, lit already or not, then lights.
    pub(crate) fn redstone_ore_interact(&mut self, s: StateId, at: Pos) {
        for d in rdk_core::Dir::ALL {
            if !self.p.has_flag(self.get(at.offset(d)), rdk_core::data::flags::SOLID_RENDER) {
                // RANDOM: `spawnParticles`: `level.getRandom().nextFloat()` for the two axes along
                // the side, which the server draws too.
                self.random.next_float();
                self.random.next_float();
            }
        }
        if !self.p.flag(s, crate::blocks::P::Lit) {
            self.set_block(at, self.p.with_flag(s, crate::blocks::P::Lit, true), crate::level::flag::ALL);
        }
    }

    /// `Entity.makeStuckInBlock`, which does nothing to a wither or a flying player.
    fn make_stuck(&mut self, i: usize, speed: [f64; 3]) {
        if self.entity_type_id(i) != "minecraft:wither" && !self.is_flying(i) {
            self.entities[i].fall_distance = 0.0;
            self.entities[i].stuck = speed;
        }
        if self.is_player(i) {
            self.try_reset_impulse(i);
        }
    }

    /// `Block.stepOn` for the block under an entity on the ground.
    fn step_on(&mut self, i: usize, s: StateId, at: Pos) {
        let info = self.p.info(s);
        let careful = self.is_stepping_carefully(i);
        if info.is_a("SlimeBlock") {
            let v = &mut self.entities[i].vel;
            let dy = v[1].abs();
            if dy < 0.1 && !careful {
                let scale = 0.4 + dy * 0.2;
                v[0] *= scale;
                v[2] *= scale;
            }
        } else if info.is_a("RedStoneOreBlock") {
            if !careful {
                self.redstone_ore_interact(s, at);
            }
        } else if info.is_a("SculkSensorBlock") {
            self.sensor_step_on(i, s, at);
        } else if info.is_a("SculkShriekerBlock") {
            // `SculkShriekerBlock.stepOn`: a player, or what a player rides, shot or threw.
            self.shrieker_step_on(i, at);
        } else if info.is_a("MagmaBlock") {
            // `MagmaBlock.stepOn`: hot for a living entity not stepping carefully.
            if self.is_living(i) && !careful {
                self.hurt(i, "minecraft:hot_floor", 1.0);
            }
        } else if info.is_a("BrittleIceBlock") {
            self.brittle_ice_step_on(i, s, at);
        } else if self.p.info(s).id == "minecraft:turtle_egg" {
            // `TurtleEggBlock.stepOn`.
            if !careful {
                self.destroy_egg(i, s, at, 100);
            }
        }
    }

    /// `BlockState.entityInside` for the blocks the simulator copies.
    pub(crate) fn entity_inside(&mut self, i: usize, s: StateId, p: Pos, precise: bool, fx: &mut Effects) {
        use crate::blocks::Kind;
        match self.p.kind(s) {
            Kind::Hopper => self.hopper_entity_inside(p, i),
            Kind::BubbleColumn => self.bubble_inside(i, s, p, precise),
            // `DetectorRailBlock.entityInside`: any entity makes an unpowered one look for minecarts.
            Kind::DetectorRail => {
                if !self.p.flag(s, crate::blocks::P::Powered) {
                    self.detector_check(s, p);
                }
            }
            Kind::Button => self.button_entity_inside(s, p),
            Kind::PressurePlate => {
                let old = self.own_signal(s, p);
                if old == 0 {
                    let by = Some(crate::vibration::Source::Entity(self.entities[i].uid));
                    self.plate_check(s, p, old, by);
                }
            }
            _ if self.is_tripwire(s) => {
                // `checkPressed(level, pos, List.of(entity))`: only this entity counts.
                if !self.p.flag(s, crate::blocks::P::Powered) && !self.ticks.has(p, self.block(s)) {
                    let pressed = !crate::entity::ignores_block_triggers(&self.entities[i]);
                    self.tripwire_check(p, pressed);
                }
            }
            _ if self.p.info(s).declarer("entityInside") == Some("BigDripleafBlock") => {
                self.dripleaf_entity_inside(i, s, p)
            }
            _ => {
                let info = self.p.info(s);
                if info.is_a("WebBlock") {
                    // `makeStuckInBlock`, which `Spider` (and so `CaveSpider`) skips for cobwebs.
                    let spider = self.is_mob(i) && self.entity_is_class(i, "Spider");
                    if !(spider && info.id == "minecraft:cobweb") {
                        // `WebBlock.entityInside`: weaving lets it through faster.
                        let weaving = self.is_living(i) && self.living(i).has_effect("minecraft:weaving");
                        self.make_stuck(i, if weaving { [0.5, 0.25, 0.5] } else { [0.25, 0.05f32 as f64, 0.25] });
                    }
                } else if info.is_a("BaseFireBlock") {
                    let damage = info.fields.get("fireDamage").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                    fx.apply(Effect::ClearFreeze);
                    fx.apply(Effect::FireIgnite);
                    fx.run_after(Effect::FireIgnite, Act::Hurt("minecraft:in_fire", damage));
                } else if info.is_a("CactusBlock") {
                    self.hurt(i, "minecraft:cactus", 1.0);
                } else if info.is_a("HoneyBlock") {
                    self.honey_inside(i, p);
                } else if info.is_a("PowderSnowBlock") {
                    // A living entity is held only once its feet are in the snow
                    // (`getInBlockState`).
                    let living = self.is_living(i);
                    let feet_in = self.p.info(self.get(self.entities[i].block_pos())).is_a("PowderSnowBlock");
                    if !living || feet_in {
                        // `Frostbite.makeStuckInBlock` skips powder snow.
                        if self.entity_type_id(i) != "minecraft:frostbite" {
                            self.make_stuck(i, [0.9f32 as f64, 1.5, 0.9f32 as f64]);
                        }
                        // `getKnownMovement`: moving sideways, it may throw a snowflake, drawn from
                        // the level's generator (`random.nextBoolean()`, then two
                        // `Mth.randomBetween` for its speed).
                        let v = self.known_movement(i);
                        if v[0] != 0.0 || v[2] != 0.0 {
                            if self.random.next_bool() {
                                self.random.next_float();
                                self.random.next_float();
                            }
                            self.chance(p, "whether an entity moving in powder snow throws a snowflake is drawn by chance");
                        }
                    }
                    fx.run_before(Effect::Extinguish, Act::Melt(p));
                    fx.apply(Effect::Freeze);
                    fx.apply(Effect::Extinguish);
                } else if info.is_a("LavaCauldronBlock") {
                    fx.apply(Effect::ClearFreeze);
                    fx.apply(Effect::LavaIgnite);
                    fx.run_after(Effect::LavaIgnite, Act::LavaHurt);
                } else if info.is_a("LayeredCauldronBlock") {
                    fx.run_before(Effect::Extinguish, Act::Douse(p, s));
                    fx.apply(Effect::Extinguish);
                } else if info.is_a("FrogspawnBlock") {
                    // `FrogspawnBlock.entityInside`: a falling block breaks it, dropping nothing.
                    if matches!(self.entities[i].kind, crate::entity::EntityKind::FallingBlock { .. }) {
                        self.destroy_block(p, false, crate::level::UPDATE_LIMIT);
                    }
                } else if info.is_a("NetherPortalBlock") || info.is_a("EndPortalBlock") {
                    // `NetherPortalBlock.entityInside` and `EndPortalBlock.entityInside`; only a
                    // player in the End sees the credits instead.
                    let end = info.is_a("EndPortalBlock");
                    if self.can_use_portal(i) && !(end && self.end_portal_shows_credits(i)) {
                        let portal = if end { Portal::End } else { Portal::Nether };
                        self.set_as_inside_portal(i, portal, p);
                    }
                } else if info.is_a("EndGatewayBlock") {
                    self.gateway_entity_inside(i, p);
                } else if info.is_a("LilyPadBlock") && matches!(self.entities[i].kind, crate::entity::EntityKind::Boat(_)) {
                    // `LilyPadBlock.entityInside`: a boat breaks it, dropping it.
                    let by = Some(crate::vibration::Source::Entity(self.entities[i].uid));
                    self.destroy_block_by(p, true, by, crate::level::UPDATE_LIMIT);
                } else if info.is_a("CampfireBlock") {
                    // `CampfireBlock.entityInside`: a lit one hurts what lives.
                    if self.p.data.get(s, "lit") == Some("true") && self.is_living(i) {
                        let damage = info.fields.get("fireDamage").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                        self.hurt(i, "minecraft:campfire", damage);
                    }
                } else if info.is_a("SweetBerryBushBlock") {
                    self.berry_bush_inside(i, s);
                } else if info.is_a("WitherRoseBlock") {
                    // `WitherRoseBlock.entityInside`: withering, unless peaceful or immune.
                    if self.is_living(i)
                        && self.difficulty_id() != 0
                        && !self.living_invulnerable_to(i, &crate::living::DamageSource::of("minecraft:wither"))
                    {
                        self.living_add_effect(i, crate::living::EffectInstance::new("minecraft:wither", 40, 0));
                    }
                } else if info.is_a("CropBlock") || info.is_a("PitcherCropBlock") {
                    // `CropBlock.entityInside` and `PitcherCropBlock.entityInside`: a ravager
                    // tramples crops, dropping them, when mobs may grief.
                    if self.entity_type_id(i) == "minecraft:ravager" && self.rule_on("mob_griefing", true) {
                        let by = Some(crate::vibration::Source::Entity(self.entities[i].uid));
                        self.destroy_block_by(p, true, by, crate::level::UPDATE_LIMIT);
                    }
                } else if info.is_a("EyeblossomBlock") {
                    // `EyeblossomBlock.entityInside`: an open one bees are drawn to poisons a bee
                    // for 25 ticks, but not on peaceful.
                    if self.entity_type_id(i) == "minecraft:bee"
                        && self.difficulty_id() != 0
                        && crate::mob::kinds::attracts_bees(self, p)
                        && !self.living(i).has_effect("minecraft:poison")
                    {
                        self.living_add_effect(i, crate::living::EffectInstance::new("minecraft:poison", 25, 0));
                    }
                } else if info.is_a("LilyPadBlock") {
                    // Only a boat breaks it.
                } else if info.overrides("entityInside") {
                    self.note(p, "an entity is inside a block whose effect on it is not simulated");
                }
            }
        }
    }
}

impl Sim {
    /// `SweetBerryBushBlock.entityInside`: it holds back what lives but foxes and bees, and
    /// pricks it once grown when it moved this tick.
    fn berry_bush_inside(&mut self, i: usize, s: StateId) {
        let id = self.entity_type_id(i);
        if !self.is_living(i) || id == "minecraft:fox" || id == "minecraft:bee" {
            return;
        }
        self.make_stuck(i, [0.8f32 as f64, 0.75, 0.8f32 as f64]);
        if self.p.data.get(s, "age") != Some("0") {
            // `oldPosition().subtract(position())`.
            let e = &self.entities[i];
            let (xs, zs) = ((e.old_pos[0] - e.pos[0]).abs(), (e.old_pos[2] - e.pos[2]).abs());
            if xs * xs + zs * zs > 0.0 && (xs >= 0.003f32 as f64 || zs >= 0.003f32 as f64) {
                self.hurt(i, "minecraft:sweet_berry_bush", 1.0);
            }
        }
    }

    /// `LayeredCauldronBlock.handleEntityOnFireInside`: a powder snow cauldron turns to water of
    /// its level first, then `lowerFillLevel` takes a level off, leaving an empty cauldron after
    /// the last.
    pub(crate) fn cauldron_douse(&mut self, p: Pos, s: StateId) {
        let info = self.p.info(s);
        let snow = info.fields.get("precipitationType").and_then(|v| v.as_str()) == Some("snow");
        let level = self.p.data.get(s, "level").unwrap_or("1").to_string();
        let s = if snow {
            let Some(b) = self.p.data.block_index("minecraft:water_cauldron") else { return };
            self.p.data.with(self.p.default_of(b), "level", &level)
        } else {
            s
        };
        let lower = level.parse::<i32>().unwrap_or(1) - 1;
        let new = if lower == 0 {
            let Some(b) = self.p.data.block_index("minecraft:cauldron") else { return };
            self.p.default_of(b)
        } else {
            self.p.data.with(s, "level", &lower.to_string())
        };
        self.set_block(p, new, crate::level::flag::ALL);
    }
}

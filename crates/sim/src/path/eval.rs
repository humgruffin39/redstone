use super::blocks::{Ctx, View, check_neighbour_blocks, floor_level, get_path_type_static, has_collisions};
use super::node::Node;
use super::{PathComputationType, PathMob, PathType, floor, is_pathfindable};
use crate::Sim;
use crate::fluids::{Fluid, FluidKind};
use crate::random::LegacyRandom;
use crate::world::FxMap;
use rdk_core::Pos;

/// `Amphibious` with `frog` stands for `FrogNodeEvaluator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvaluatorKind {
    Walk,
    Amphibious { prefers_shallow_swimming: bool, frog: bool },
    Swim { allow_breaching: bool },
    Fly,
}

#[derive(Clone, Debug)]
pub struct NodeEvaluator {
    pub kind: EvaluatorKind,
    pub can_pass_doors: bool,
    pub can_open_doors: bool,
    pub can_float: bool,
    pub can_walk_over_fences: bool,
}

impl NodeEvaluator {
    pub fn new(kind: EvaluatorKind) -> NodeEvaluator {
        NodeEvaluator {
            kind,
            can_pass_doors: true,
            can_open_doors: false,
            can_float: false,
            can_walk_over_fences: false,
        }
    }

    pub fn path_type(&self, sim: &Sim, mob: &PathMob, pos: Pos) -> PathType {
        let mut random = LegacyRandom::new(0);
        let ctx = Ctx { view: View::level(sim), mob_pos: mob.block_pos() };
        Search::new(ctx, mob, self, &mut random).path_type(pos.x, pos.y, pos.z)
    }

    pub fn path_type_of_mob(&self, sim: &Sim, mob: &PathMob, pos: Pos) -> PathType {
        let mut random = LegacyRandom::new(0);
        let ctx = Ctx { view: View::level(sim), mob_pos: mob.block_pos() };
        let mut s = Search::new(ctx, mob, self, &mut random);
        match self.kind {
            EvaluatorKind::Swim { .. } => s.swim_path_type_of_mob(pos.x, pos.y, pos.z),
            _ => s.path_type_of_mob(pos.x, pos.y, pos.z),
        }
    }
}

/// North, east, south and west as x and z steps. The next one must be the clockwise neighbour,
/// since the diagonals rely on it.
const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

fn water(f: Option<Fluid>) -> bool {
    f.is_some_and(|f| f.kind == FluidKind::Water)
}

pub(crate) struct Search<'a> {
    pub ctx: Ctx<'a>,
    pub mob: &'a PathMob,
    pub eval: &'a NodeEvaluator,
    pub random: &'a mut LegacyRandom,
    pub nodes: Vec<Node>,
    by_hash: FxMap<i32, usize>,
    types: FxMap<(i32, i32, i32), PathType>,
    width: i32,
    height: i32,
    depth: i32,
}

impl<'a> Search<'a> {
    pub fn new(ctx: Ctx<'a>, mob: &'a PathMob, eval: &'a NodeEvaluator, random: &'a mut LegacyRandom) -> Search<'a> {
        let w = (mob.width + 1.0).floor() as i32;
        let h = (mob.height + 1.0).floor() as i32;
        Search {
            ctx,
            mob,
            eval,
            random,
            nodes: Vec::new(),
            by_hash: FxMap::default(),
            types: FxMap::default(),
            width: w,
            height: h,
            depth: w,
        }
    }

    fn malus(&self, t: PathType) -> f32 {
        self.mob.get_malus(t)
    }

    fn amphibious(&self) -> bool {
        matches!(self.eval.kind, EvaluatorKind::Amphibious { .. })
    }

    pub fn get_node(&mut self, x: i32, y: i32, z: i32) -> usize {
        let hash = Node::create_hash(x, y, z);
        if let Some(&i) = self.by_hash.get(&hash) {
            return i;
        }
        self.nodes.push(Node::new(x, y, z));
        self.by_hash.insert(hash, self.nodes.len() - 1);
        self.nodes.len() - 1
    }

    pub fn get_target(&mut self, p: Pos) -> usize {
        let y = match self.eval.kind {
            EvaluatorKind::Amphibious { .. } => p.y as f64 + 0.5,
            _ => p.y as f64,
        };
        self.get_node(p.x, floor(y), p.z)
    }

    pub fn get_start(&mut self) -> Option<usize> {
        match self.eval.kind {
            EvaluatorKind::Walk => Some(self.walk_start()),
            EvaluatorKind::Amphibious { frog, .. } => {
                if !self.mob.in_water {
                    return Some(self.walk_start());
                }
                let bb = self.mob.bb();
                // `FrogNodeEvaluator.getStart` does not add half a block.
                let y = if frog { floor(bb[1]) } else { floor(bb[1] + 0.5) };
                Some(self.start_node(Pos::new(floor(bb[0]), y, floor(bb[2]))))
            }
            EvaluatorKind::Swim { .. } => {
                let bb = self.mob.bb();
                Some(self.get_node(floor(bb[0]), floor(bb[1] + 0.5), floor(bb[2])))
            }
            EvaluatorKind::Fly => Some(self.fly_start()),
        }
    }

    pub fn get_neighbors(&mut self, pos: usize) -> Vec<usize> {
        match self.eval.kind {
            EvaluatorKind::Walk => self.walk_neighbors(pos),
            EvaluatorKind::Amphibious { prefers_shallow_swimming, .. } => {
                self.amphibious_neighbors(pos, prefers_shallow_swimming)
            }
            EvaluatorKind::Swim { allow_breaching } => self.swim_neighbors(pos, allow_breaching),
            EvaluatorKind::Fly => self.fly_neighbors(pos),
        }
    }

    pub fn path_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        match self.eval.kind {
            EvaluatorKind::Walk => {
                if let Some(h) = self.mob.creaking_home {
                    let d = |a: Pos, x: i32, y: i32, z: i32| {
                        let (dx, dy, dz) = ((a.x - x) as f64, (a.y - y) as f64, (a.z - z) as f64);
                        dx * dx + dy * dy + dz * dz
                    };
                    let home = d(h, x, y, z);
                    let m = self.ctx.mob_pos;
                    if home > 1024.0 && home >= d(h, m.x, m.y, m.z) {
                        return PathType::Blocked;
                    }
                }
                get_path_type_static(&self.ctx, x, y, z)
            }
            EvaluatorKind::Amphibious { frog: true, .. }
                if self
                    .ctx
                    .view
                    .sim
                    .p
                    .info(self.ctx.state(Pos::new(x, y - 1, z)))
                    .has_tag("minecraft:frog_prefer_jump_to") =>
            {
                PathType::Open
            }
            EvaluatorKind::Amphibious { .. } => self.amphibious_path_type(x, y, z),
            EvaluatorKind::Swim { .. } => self.swim_path_type_of_mob(x, y, z),
            EvaluatorKind::Fly => self.fly_path_type(x, y, z),
        }
    }

    fn cached(&mut self, x: i32, y: i32, z: i32) -> PathType {
        if let Some(&t) = self.types.get(&(x, y, z)) {
            return t;
        }
        let t = match self.eval.kind {
            EvaluatorKind::Swim { .. } => self.swim_path_type_of_mob(x, y, z),
            _ => self.path_type_of_mob(x, y, z),
        };
        self.types.insert((x, y, z), t);
        t
    }

    fn walk_start(&mut self) -> usize {
        let mob = self.mob;
        let (fx, fz) = (floor(mob.pos[0]), floor(mob.pos[2]));
        let stands_on = |f: Option<Fluid>| mob.stands_on_lava && f.is_some_and(|f| f.kind == FluidKind::Lava);
        let fluid_at = |s: &Self, y: i32| s.ctx.view.fluid(Pos::new(fx, y, fz));
        let mut start_y = mob.block_pos().y;
        if !stands_on(fluid_at(self, start_y)) {
            if self.eval.can_float && mob.in_water {
                while water(fluid_at(self, start_y)) {
                    start_y += 1;
                }
                start_y -= 1;
            } else if mob.on_ground {
                start_y = floor(mob.pos[1] + 0.5);
            } else {
                let mut y = floor(mob.pos[1] + 1.0);
                while y > self.ctx.view.sim.min_y() {
                    start_y = y;
                    y -= 1;
                    let below = self.ctx.state(Pos::new(fx, y, fz));
                    let sim = self.ctx.view.sim;
                    if !sim.p.is_air(below) && !is_pathfindable(sim, below, PathComputationType::Land) {
                        break;
                    }
                }
            }
        } else {
            while stands_on(fluid_at(self, start_y)) {
                start_y += 1;
            }
            start_y -= 1;
        }
        let at = mob.block_pos();
        if !self.can_start_at(Pos::new(at.x, start_y, at.z)) {
            let bb = mob.bb();
            for (x, z) in [(bb[0], bb[2]), (bb[0], bb[5]), (bb[3], bb[2]), (bb[3], bb[5])] {
                let p = Pos::new(floor(x), start_y, floor(z));
                if self.can_start_at(p) {
                    return self.start_node(p);
                }
            }
        }
        self.start_node(Pos::new(at.x, start_y, at.z))
    }

    fn start_node(&mut self, p: Pos) -> usize {
        let n = self.get_node(p.x, p.y, p.z);
        let (x, y, z) = (self.nodes[n].x, self.nodes[n].y, self.nodes[n].z);
        let t = self.cached(x, y, z);
        self.nodes[n].path_type = t;
        self.nodes[n].cost_malus = self.malus(t);
        n
    }

    fn can_start_at(&mut self, p: Pos) -> bool {
        let t = self.cached(p.x, p.y, p.z);
        (self.eval.kind == EvaluatorKind::Fly || t != PathType::Open) && self.malus(t) >= 0.0
    }

    fn walk_neighbors(&mut self, pos: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let Node { x, y, z, .. } = self.nodes[pos];
        let above = self.cached(x, y + 1, z);
        let current = self.cached(x, y, z);
        let jump = self.jump_size(above, current);
        let pos_height = self.floor_level(Pos::new(x, y, z));
        let mut sides = [None; 4];
        for (i, &(dx, dz)) in HORIZONTAL.iter().enumerate() {
            let n = self.find_accepted_node(x + dx, y, z + dz, jump, pos_height, (dx, dz), current);
            sides[i] = n;
            if self.is_neighbor_valid(n, pos) {
                out.extend(n);
            }
        }
        for (i, &(dx, dz)) in HORIZONTAL.iter().enumerate() {
            let second = (i + 1) % 4;
            let (sx, sz) = HORIZONTAL[second];
            if self.is_diagonal_valid(pos, sides[i], sides[second]) {
                let d = self.find_accepted_node(x + dx + sx, y, z + dz + sz, jump, pos_height, (dx, dz), current);
                if self.is_diagonal_node_valid(d) {
                    out.extend(d);
                }
            }
        }
        out
    }

    fn jump_size(&self, above: PathType, current: PathType) -> i32 {
        if self.malus(above) >= 0.0 && current != PathType::Sticky {
            self.mob.max_up_step.max(1.0).floor() as i32
        } else {
            0
        }
    }

    fn is_neighbor_valid(&self, n: Option<usize>, current: usize) -> bool {
        n.is_some_and(|n| {
            let n = &self.nodes[n];
            !n.closed && (n.cost_malus >= 0.0 || self.nodes[current].cost_malus < 0.0)
        })
    }

    fn is_diagonal_valid(&self, pos: usize, ew: Option<usize>, ns: Option<usize>) -> bool {
        let (Some(ew), Some(ns)) = (ew, ns) else { return false };
        let (pos, ew, ns) = (&self.nodes[pos], &self.nodes[ew], &self.nodes[ns]);
        if ns.y > pos.y || ew.y > pos.y {
            return false;
        }
        if ew.path_type == PathType::WalkableDoor || ns.path_type == PathType::WalkableDoor {
            return false;
        }
        let width = self.mob.width;
        if width > 1.0 && (ew.cost_malus > 0.0 || ns.cost_malus > 0.0) {
            return false;
        }
        let between_posts = ns.path_type == PathType::Fence && ew.path_type == PathType::Fence && (width as f64) < 0.5;
        (ns.y < pos.y || ns.cost_malus >= 0.0 || between_posts)
            && (ew.y < pos.y || ew.cost_malus >= 0.0 || between_posts)
    }

    fn is_diagonal_node_valid(&self, d: Option<usize>) -> bool {
        d.is_some_and(|d| {
            let d = &self.nodes[d];
            !d.closed && d.path_type != PathType::WalkableDoor && d.cost_malus >= 0.0
        })
    }

    fn can_reach_without_collision(&self, to: usize) -> bool {
        let mob = self.mob;
        let mut bb = mob.bb();
        let size = [bb[3] - bb[0], bb[4] - bb[1], bb[5] - bb[2]];
        let n = &self.nodes[to];
        let mut delta = [
            n.x as f64 - mob.pos[0] + size[0] / 2.0,
            n.y as f64 - mob.pos[1] + size[1] / 2.0,
            n.z as f64 - mob.pos[2] + size[2] / 2.0,
        ];
        let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
        let steps = (length / ((size[0] + size[1] + size[2]) / 3.0)).ceil() as i32;
        let scale = (1.0f32 / steps as f32) as f64;
        delta = delta.map(|v| v * scale);
        for _ in 1..=steps {
            bb = [
                bb[0] + delta[0],
                bb[1] + delta[1],
                bb[2] + delta[2],
                bb[3] + delta[0],
                bb[4] + delta[1],
                bb[5] + delta[2],
            ];
            if has_collisions(self.ctx.view, mob, &bb) {
                return false;
            }
        }
        true
    }

    fn floor_level(&self, p: Pos) -> f64 {
        if (self.eval.can_float || self.amphibious()) && water(self.ctx.view.fluid(p)) {
            p.y as f64 + 0.5
        } else {
            floor_level(self.ctx.view, p)
        }
    }

    /// `height` is the floor the mob steps from, and `dir` the direction of the step.
    #[allow(clippy::too_many_arguments)]
    fn find_accepted_node(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        jump: i32,
        height: f64,
        dir: (i32, i32),
        current: PathType,
    ) -> Option<usize> {
        let max_y_target = self.floor_level(Pos::new(x, y, z));
        if max_y_target - height > (self.mob.max_up_step as f64).max(1.125) {
            return None;
        }
        let t = self.cached(x, y, z);
        let cost = self.malus(t);
        let mut best = None;
        if cost >= 0.0 {
            best = Some(self.node_with_cost_to_max(x, y, z, t, cost));
        }
        if let Some(b) = best
            && partial_collision(current)
            && self.nodes[b].cost_malus >= 0.0
            && !self.can_reach_without_collision(b)
        {
            best = None;
        }
        if t == PathType::Walkable || self.amphibious() && t == PathType::Water {
            return best;
        }
        if best.is_none_or(|b| self.nodes[b].cost_malus < 0.0)
            && jump > 0
            && (t != PathType::Fence || self.eval.can_walk_over_fences)
            && t != PathType::UnpassableRail
            && t != PathType::DropDown
            && t != PathType::PowderSnow
        {
            best = self.try_jump_on(x, y, z, jump, height, dir, current);
        } else if !self.amphibious() && t == PathType::Water && !self.eval.can_float {
            best = self.try_find_first_non_water_below(x, y, z, best);
        } else if t == PathType::Open {
            best = Some(self.try_find_first_ground_node_below(x, y, z));
        } else if partial_collision(t) && best.is_none() {
            best = Some(self.closed_node(x, y, z, t));
        }
        best
    }

    fn node_with_cost_to_max(&mut self, x: i32, y: i32, z: i32, t: PathType, cost: f32) -> usize {
        let n = self.get_node(x, y, z);
        self.nodes[n].path_type = t;
        self.nodes[n].cost_malus = self.nodes[n].cost_malus.max(cost);
        n
    }

    fn blocked_node(&mut self, x: i32, y: i32, z: i32) -> usize {
        let n = self.get_node(x, y, z);
        self.nodes[n].path_type = PathType::Blocked;
        self.nodes[n].cost_malus = -1.0;
        n
    }

    /// The cost is the default of the type, not the mob's own malus.
    fn closed_node(&mut self, x: i32, y: i32, z: i32, t: PathType) -> usize {
        let n = self.get_node(x, y, z);
        self.nodes[n].closed = true;
        self.nodes[n].path_type = t;
        self.nodes[n].cost_malus = t.malus();
        n
    }

    #[allow(clippy::too_many_arguments)]
    fn try_jump_on(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        jump: i32,
        height: f64,
        dir: (i32, i32),
        current: PathType,
    ) -> Option<usize> {
        let above = self.find_accepted_node(x, y + 1, z, jump - 1, height, dir, current)?;
        if self.mob.width >= 1.0 {
            return Some(above);
        }
        let a = self.nodes[above];
        if a.path_type != PathType::Open && a.path_type != PathType::Walkable {
            return Some(above);
        }
        let cx = (x - dir.0) as f64 + 0.5;
        let cz = (z - dir.1) as f64 + 0.5;
        let half = self.mob.width as f64 / 2.0;
        let grow = [
            cx - half,
            self.floor_level(Pos::new(floor(cx), y + 1, floor(cz))) + 0.001,
            cz - half,
            cx + half,
            self.mob.height as f64 + self.floor_level(Pos::new(a.x, a.y, a.z)) - 0.002,
            cz + half,
        ];
        if has_collisions(self.ctx.view, self.mob, &grow) { None } else { Some(above) }
    }

    fn try_find_first_non_water_below(&mut self, x: i32, mut y: i32, z: i32, mut best: Option<usize>) -> Option<usize> {
        y -= 1;
        while y > self.ctx.view.sim.min_y() {
            let t = self.cached(x, y, z);
            if t != PathType::Water {
                return best;
            }
            let cost = self.malus(t);
            best = Some(self.node_with_cost_to_max(x, y, z, t, cost));
            y -= 1;
        }
        best
    }

    fn try_find_first_ground_node_below(&mut self, x: i32, y: i32, z: i32) -> usize {
        let mut cy = y - 1;
        while cy >= self.ctx.view.sim.min_y() {
            if y - cy > self.mob.max_fall_distance {
                return self.blocked_node(x, cy, z);
            }
            let t = self.cached(x, cy, z);
            let cost = self.malus(t);
            if t != PathType::Open {
                if cost >= 0.0 {
                    return self.node_with_cost_to_max(x, cy, z, t, cost);
                }
                return self.blocked_node(x, cy, z);
            }
            cy -= 1;
        }
        self.blocked_node(x, y, z)
    }

    fn path_type_of_mob(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let set = self.path_types_within_mob_bb(x, y, z);
        if set.count_ones() == 1 {
            return PathType::ALL[set.trailing_zeros() as usize];
        }
        if set & bit(PathType::Fence) != 0 {
            return PathType::Fence;
        }
        if set & bit(PathType::UnpassableRail) != 0 {
            return PathType::UnpassableRail;
        }
        let mut highest_type = PathType::Blocked;
        let mut highest = self.malus(highest_type);
        for t in PathType::ALL.into_iter().filter(|&t| set & bit(t) != 0) {
            let m = self.malus(t);
            if m < 0.0 {
                return t;
            }
            if m >= highest {
                highest = m;
                highest_type = t;
            }
        }
        let current = self.path_type(x, y, z);
        if self.width > 1 {
            let cheaper = self.malus(current) < highest;
            if cheaper && self.malus(PathType::BigMobsCloseToDanger) < highest {
                PathType::BigMobsCloseToDanger
            } else {
                highest_type
            }
        } else if current == PathType::Open && highest_type != PathType::Open && highest == 0.0 {
            PathType::Open
        } else {
            highest_type
        }
    }

    /// The types under the mob's box as a set of `PathType` bits.
    fn path_types_within_mob_bb(&mut self, x: i32, y: i32, z: i32) -> u32 {
        let mut set = 0;
        for dx in 0..self.width {
            for dy in 0..self.height {
                for dz in 0..self.depth {
                    let mut t = self.path_type(x + dx, y + dy, z + dz);
                    let at = self.mob.block_pos();
                    let pass = self.eval.can_pass_doors;
                    if t == PathType::DoorWoodClosed && self.eval.can_open_doors && pass {
                        t = PathType::WalkableDoor;
                    }
                    if t == PathType::DoorOpen && !pass {
                        t = PathType::Blocked;
                    }
                    if t == PathType::Rail
                        && self.path_type(at.x, at.y, at.z) != PathType::Rail
                        && self.path_type(at.x, at.y - 1, at.z) != PathType::Rail
                    {
                        t = PathType::UnpassableRail;
                    }
                    set |= bit(t);
                }
            }
        }
        set
    }

    fn amphibious_neighbors(&mut self, pos: usize, prefers_shallow: bool) -> Vec<usize> {
        let mut out = self.walk_neighbors(pos);
        let Node { x, y, z, .. } = self.nodes[pos];
        let above = self.cached(x, y + 1, z);
        let current = self.cached(x, y, z);
        let jump = self.jump_size(above, current);
        let pos_height = self.floor_level(Pos::new(x, y, z));
        let up = self.find_accepted_node(x, y + 1, z, (jump - 1).max(0), pos_height, (0, 0), current);
        let down = self.find_accepted_node(x, y - 1, z, jump, pos_height, (0, 0), current);
        if self.is_vertical_neighbor_valid(up, pos) {
            out.extend(up);
        }
        if self.is_vertical_neighbor_valid(down, pos) && current != PathType::DropDown {
            out.extend(down);
        }
        let sea_level = self.ctx.view.sim.dimension_type().sea_level;
        for &n in &out {
            let n = &mut self.nodes[n];
            if n.path_type == PathType::Water && prefers_shallow && n.y < sea_level - 10 {
                n.cost_malus += 1.0;
            }
        }
        out
    }

    fn is_vertical_neighbor_valid(&self, n: Option<usize>, pos: usize) -> bool {
        self.is_neighbor_valid(n, pos) && n.is_some_and(|n| self.nodes[n].path_type == PathType::Water)
    }

    fn amphibious_path_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let t = self.ctx.type_from_state(x, y, z);
        if t != PathType::Water {
            return get_path_type_static(&self.ctx, x, y, z);
        }
        // The order of `Direction.values()`.
        for (dx, dy, dz) in [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)] {
            if self.ctx.type_from_state(x + dx, y + dy, z + dz) == PathType::Blocked {
                return PathType::WaterBorder;
            }
        }
        PathType::Water
    }

    fn swim_neighbors(&mut self, pos: usize, allow_breaching: bool) -> Vec<usize> {
        let mut out = Vec::new();
        let Node { x, y, z, .. } = self.nodes[pos];
        let valid = |s: &Self, n: Option<usize>| n.is_some_and(|n| !s.nodes[n].closed);
        let has_malus = |s: &Self, n: Option<usize>| n.is_some_and(|n| s.nodes[n].cost_malus >= 0.0);
        // The order of `Direction.values()`, while `sides` is in the order of `HORIZONTAL`.
        let mut sides = [None; 4];
        for (dx, dy, dz) in [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)] {
            let n = self.find_accepted_swim(x + dx, y + dy, z + dz, allow_breaching);
            if let Some(i) = HORIZONTAL.iter().position(|&h| dy == 0 && h == (dx, dz)) {
                sides[i] = n;
            }
            if valid(self, n) {
                out.extend(n);
            }
        }
        for (i, &(dx, dz)) in HORIZONTAL.iter().enumerate() {
            let second = (i + 1) % 4;
            let (sx, sz) = HORIZONTAL[second];
            if has_malus(self, sides[i]) && has_malus(self, sides[second]) {
                let d = self.find_accepted_swim(x + dx + sx, y, z + dz + sz, allow_breaching);
                if valid(self, d) {
                    out.extend(d);
                }
            }
        }
        out
    }

    fn find_accepted_swim(&mut self, x: i32, y: i32, z: i32, allow_breaching: bool) -> Option<usize> {
        let t = self.cached(x, y, z);
        if !(allow_breaching && t == PathType::Breach || t == PathType::Water) {
            return None;
        }
        let cost = self.malus(t);
        if cost < 0.0 {
            return None;
        }
        let n = self.get_node(x, y, z);
        self.nodes[n].path_type = t;
        self.nodes[n].cost_malus = self.nodes[n].cost_malus.max(cost);
        if self.ctx.view.fluid(Pos::new(x, y, z)).is_none() {
            self.nodes[n].cost_malus += 8.0;
        }
        Some(n)
    }

    fn swim_path_type_of_mob(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let sim = self.ctx.view.sim;
        let mut last = Pos::ZERO;
        for xx in x..x + self.width {
            for yy in y..y + self.height {
                for zz in z..z + self.depth {
                    last = Pos::new(xx, yy, zz);
                    let s = self.ctx.state(last);
                    let fluid = sim.fluid(s);
                    let below = self.ctx.state(last.below());
                    if fluid.is_none() && is_pathfindable(sim, below, PathComputationType::Water) && sim.p.is_air(s) {
                        return PathType::Breach;
                    }
                    if !water(fluid) {
                        return PathType::Blocked;
                    }
                }
            }
        }
        if is_pathfindable(sim, self.ctx.state(last), PathComputationType::Water) {
            PathType::Water
        } else {
            PathType::Blocked
        }
    }

    fn fly_start(&mut self) -> usize {
        let mob = self.mob;
        let start_y = if self.eval.can_float && mob.in_water {
            let (fx, fz) = (floor(mob.pos[0]), floor(mob.pos[2]));
            let mut y = mob.block_pos().y;
            let water_block = self.ctx.view.sim.p.t.water;
            while self.ctx.view.sim.p.is(self.ctx.state(Pos::new(fx, y, fz)), water_block) {
                y += 1;
            }
            y
        } else {
            floor(mob.pos[1] + 0.5)
        };
        let start = Pos::new(floor(mob.pos[0]), start_y, floor(mob.pos[2]));
        if !self.can_start_at(start) {
            let bb = mob.bb();
            let size = (bb[3] - bb[0] + bb[4] - bb[1] + bb[5] - bb[2]) / 3.0;
            if size >= 1.0 {
                let y = mob.block_pos().y;
                for (x, z) in [(bb[0], bb[2]), (bb[0], bb[5]), (bb[3], bb[2]), (bb[3], bb[5])] {
                    let p = Pos::new(floor(x), y, floor(z));
                    if self.can_start_at(p) {
                        return self.start_node(p);
                    }
                }
            } else {
                // `iteratePathfindingStartNodeCandidatePositions`: each block is drawn only if the
                // one before will not do.
                let pad = |len: f64| (1.1f32 as f64 - len).max(0.0);
                let (xp, yp, zp) = (pad(bb[3] - bb[0]), pad(bb[4] - bb[1]), pad(bb[5] - bb[2]));
                let lo = [floor(bb[0] - xp), floor(bb[1] - yp), floor(bb[2] - zp)];
                let hi = [floor(bb[3] + xp), floor(bb[4] + yp), floor(bb[5] + zp)];
                for _ in 0..10 {
                    let x = lo[0] + self.random.next_int(hi[0] - lo[0] + 1);
                    let y = lo[1] + self.random.next_int(hi[1] - lo[1] + 1);
                    let z = lo[2] + self.random.next_int(hi[2] - lo[2] + 1);
                    let p = Pos::new(x, y, z);
                    if self.can_start_at(p) {
                        return self.start_node(p);
                    }
                }
            }
        }
        self.start_node(start)
    }

    fn fly_neighbors(&mut self, pos: usize) -> Vec<usize> {
        let Node { x, y, z, .. } = self.nodes[pos];
        let mut out = Vec::new();
        let mut take = |s: &mut Self, n: Option<usize>, need: &[Option<usize>]| {
            let open = n.is_some_and(|n| !s.nodes[n].closed);
            if open && need.iter().all(|&m| m.is_some_and(|m| s.nodes[m].cost_malus >= 0.0)) {
                out.extend(n);
            }
        };
        let south = self.find_accepted_fly(x, y, z + 1);
        take(self, south, &[]);
        let west = self.find_accepted_fly(x - 1, y, z);
        take(self, west, &[]);
        let east = self.find_accepted_fly(x + 1, y, z);
        take(self, east, &[]);
        let north = self.find_accepted_fly(x, y, z - 1);
        take(self, north, &[]);
        let up = self.find_accepted_fly(x, y + 1, z);
        take(self, up, &[]);
        let down = self.find_accepted_fly(x, y - 1, z);
        take(self, down, &[]);
        let south_up = self.find_accepted_fly(x, y + 1, z + 1);
        take(self, south_up, &[south, up]);
        let west_up = self.find_accepted_fly(x - 1, y + 1, z);
        take(self, west_up, &[west, up]);
        let east_up = self.find_accepted_fly(x + 1, y + 1, z);
        take(self, east_up, &[east, up]);
        let north_up = self.find_accepted_fly(x, y + 1, z - 1);
        take(self, north_up, &[north, up]);
        let south_down = self.find_accepted_fly(x, y - 1, z + 1);
        take(self, south_down, &[south, down]);
        let west_down = self.find_accepted_fly(x - 1, y - 1, z);
        take(self, west_down, &[west, down]);
        let east_down = self.find_accepted_fly(x + 1, y - 1, z);
        take(self, east_down, &[east, down]);
        let north_down = self.find_accepted_fly(x, y - 1, z - 1);
        take(self, north_down, &[north, down]);
        let north_east = self.find_accepted_fly(x + 1, y, z - 1);
        take(self, north_east, &[north, east]);
        let south_east = self.find_accepted_fly(x + 1, y, z + 1);
        take(self, south_east, &[south, east]);
        let north_west = self.find_accepted_fly(x - 1, y, z - 1);
        take(self, north_west, &[north, west]);
        let south_west = self.find_accepted_fly(x - 1, y, z + 1);
        take(self, south_west, &[south, west]);
        let n = self.find_accepted_fly(x + 1, y + 1, z - 1);
        take(self, n, &[north_east, north, east, up, north_up, east_up]);
        let n = self.find_accepted_fly(x + 1, y + 1, z + 1);
        take(self, n, &[south_east, south, east, up, south_up, east_up]);
        let n = self.find_accepted_fly(x - 1, y + 1, z - 1);
        take(self, n, &[north_west, north, west, up, north_up, west_up]);
        let n = self.find_accepted_fly(x - 1, y + 1, z + 1);
        take(self, n, &[south_west, south, west, up, south_up, west_up]);
        let n = self.find_accepted_fly(x + 1, y - 1, z - 1);
        take(self, n, &[north_east, north, east, down, north_down, east_down]);
        let n = self.find_accepted_fly(x + 1, y - 1, z + 1);
        take(self, n, &[south_east, south, east, down, south_down, east_down]);
        let n = self.find_accepted_fly(x - 1, y - 1, z - 1);
        take(self, n, &[north_west, north, west, down, north_down, west_down]);
        let n = self.find_accepted_fly(x - 1, y - 1, z + 1);
        take(self, n, &[south_west, south, west, down, south_down, west_down]);
        out
    }

    fn find_accepted_fly(&mut self, x: i32, y: i32, z: i32) -> Option<usize> {
        let t = self.cached(x, y, z);
        let cost = self.malus(t);
        if cost < 0.0 {
            return None;
        }
        let n = self.get_node(x, y, z);
        self.nodes[n].path_type = t;
        self.nodes[n].cost_malus = self.nodes[n].cost_malus.max(cost);
        if t == PathType::Walkable {
            self.nodes[n].cost_malus += 1.0;
        }
        Some(n)
    }

    fn fly_path_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let mut t = self.ctx.type_from_state(x, y, z);
        if t == PathType::Open && y > self.ctx.view.sim.min_y() {
            let below = self.ctx.type_from_state(x, y - 1, z);
            t = match below {
                PathType::Fire | PathType::Lava => PathType::Fire,
                PathType::Damaging => PathType::Damaging,
                PathType::AvoidInAir => PathType::AvoidInAir,
                PathType::Fence if Pos::new(x, y - 1, z) != self.ctx.mob_pos => PathType::Fence,
                PathType::Fence => PathType::Open,
                PathType::Walkable | PathType::Open | PathType::Water => PathType::Open,
                _ => PathType::Walkable,
            };
        }
        if t == PathType::Walkable || t == PathType::Open {
            t = check_neighbour_blocks(&self.ctx, x, y, z, t);
        }
        t
    }
}

fn bit(t: PathType) -> u32 {
    1 << t as u32
}

fn partial_collision(t: PathType) -> bool {
    matches!(t, PathType::Fence | PathType::DoorWoodClosed | PathType::DoorIronClosed)
}

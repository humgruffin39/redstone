//! `PathNavigation` and its `GroundPathNavigation`, `WallClimberNavigation`,
//! `WaterBoundPathNavigation`, `AmphibiousPathNavigation` and `FlyingPathNavigation`: making paths
//! for a mob, following them node by node and noticing when it is stuck. The mob keeps one as
//! its `navigation` and applies the [`Wanted`] position its move control is given.

use super::blocks::{View, floor_level, mob_boxes, top_face_full};
use super::eval::{EvaluatorKind, NodeEvaluator};
use super::finder::PathFinder;
use super::node::Path;
use super::{PathMob, PathType, closer_to_center_than, containing, floor};
use crate::Sim;
use crate::entity::{shape_clip, traverse_blocks};
use crate::fluids::FluidKind;
use crate::random::LegacyRandom;
use rdk_core::Pos;
use rdk_core::data::flags;

/// Which navigation class the mob made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKind {
    /// `GroundPathNavigation`.
    Ground,
    /// `WallClimberNavigation`, a ground navigation for spiders.
    WallClimber,
    /// `WaterBoundPathNavigation`; `allow_breaching` is true for dolphins.
    WaterBound { allow_breaching: bool },
    /// `AmphibiousPathNavigation`.
    Amphibious,
    /// `FlyingPathNavigation`.
    Flying,
}

/// `MoveControl.setWantedPosition`: where the navigation sends the mob, and how fast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub speed: f64,
}

/// A mob's `PathNavigation`: its path finder, the path it follows and its stuck timers.
#[derive(Clone, Debug)]
pub struct Navigation {
    pub kind: NavKind,
    pub finder: PathFinder,
    path: Option<Path>,
    /// The path the `PATH` memory still holds when it is not the one being followed.
    held: Option<Path>,
    speed_modifier: f64,
    tick: i32,
    last_stuck_check: i32,
    last_stuck_check_pos: [f64; 3],
    timeout_cached_node: Pos,
    timeout_timer: i64,
    last_timeout_check: i64,
    timeout_limit: f64,
    max_distance_to_waypoint: f32,
    has_delayed_recomputation: bool,
    time_last_recompute: i64,
    target_pos: Option<Pos>,
    reach_range: i32,
    max_visited_nodes_multiplier: f32,
    is_stuck: bool,
    required_path_length: f32,
    /// `GroundPathNavigation.avoidSun` and `canPathToTargetsBelowSurface`.
    pub avoid_sun: bool,
    pub can_path_to_targets_below_surface: bool,
    /// `WallClimberNavigation.pathToPosition`.
    pub path_to_position: Option<Pos>,
    /// `HappyGhast.BabyFlyingPathNavigation.canMoveDirectly`: a flight straight through fluids.
    pub flies_through_fluids: bool,
    /// A bee's `FlyingPathNavigation.isStableDestination`: anything but air below.
    pub stable_over_non_air: bool,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len_sqr(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = len_sqr(v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

/// `Vec3.atBottomCenterOf`.
fn bottom_center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

impl Navigation {
    /// The navigation the mob's `createNavigation` makes, with a path finder that may visit
    /// `FOLLOW_RANGE` base value times 16 nodes.
    pub fn new(kind: NavKind, mob: &PathMob) -> Navigation {
        let mut evaluator = NodeEvaluator::new(match kind {
            NavKind::Ground | NavKind::WallClimber => EvaluatorKind::Walk,
            NavKind::WaterBound { allow_breaching } => EvaluatorKind::Swim { allow_breaching },
            NavKind::Amphibious => EvaluatorKind::Amphibious { prefers_shallow_swimming: false, frog: false },
            NavKind::Flying => EvaluatorKind::Fly,
        });
        if let NavKind::WaterBound { .. } = kind {
            evaluator.can_pass_doors = false;
        }
        Navigation {
            kind,
            finder: PathFinder::new(evaluator, floor(mob.follow_range_base * 16.0)),
            path: None,
            held: None,
            speed_modifier: 0.0,
            tick: 0,
            last_stuck_check: 0,
            last_stuck_check_pos: [0.0; 3],
            timeout_cached_node: Pos::ZERO,
            timeout_timer: 0,
            last_timeout_check: 0,
            timeout_limit: 0.0,
            max_distance_to_waypoint: 0.5,
            has_delayed_recomputation: false,
            time_last_recompute: 0,
            target_pos: None,
            reach_range: 0,
            max_visited_nodes_multiplier: 1.0,
            is_stuck: false,
            required_path_length: 16.0,
            avoid_sun: false,
            can_path_to_targets_below_surface: false,
            path_to_position: None,
            flies_through_fluids: false,
            stable_over_non_air: false,
        }
    }

    fn ground(&self) -> bool {
        matches!(self.kind, NavKind::Ground | NavKind::WallClimber)
    }

    /// `updatePathfinderMaxVisitedNodes`.
    pub fn update_pathfinder_max_visited_nodes(&mut self, mob: &PathMob) {
        self.finder.max_visited_nodes = (self.max_path_length(mob) * 16.0).floor() as i32;
    }

    /// `setRequiredPathLength`.
    pub fn set_required_path_length(&mut self, mob: &PathMob, length: f32) {
        self.required_path_length = length;
        self.update_pathfinder_max_visited_nodes(mob);
    }

    /// `getMaxPathLength`: the follow range, or the length asked for if longer.
    fn max_path_length(&self, mob: &PathMob) -> f32 {
        (mob.follow_range as f32).max(self.required_path_length)
    }

    pub fn reset_max_visited_nodes_multiplier(&mut self) {
        self.max_visited_nodes_multiplier = 1.0;
    }

    pub fn set_max_visited_nodes_multiplier(&mut self, m: f32) {
        self.max_visited_nodes_multiplier = m;
    }

    pub fn target_pos(&self) -> Option<Pos> {
        self.target_pos
    }

    pub fn set_speed_modifier(&mut self, speed: f64) {
        self.speed_modifier = speed;
    }

    /// `recomputePath`: at most once a second, and only when the path can be updated.
    pub fn recompute_path(&mut self, sim: &Sim, mob: &mut PathMob, random: &mut LegacyRandom) {
        let time = sim.time as i64;
        if time - self.time_last_recompute <= 20 || !self.can_update_path(mob) {
            self.has_delayed_recomputation = true;
        } else if let Some(target) = self.target_pos {
            self.replace_path(None);
            self.path = self.create_path(sim, mob, random, target, self.reach_range);
            self.time_last_recompute = time;
            self.has_delayed_recomputation = false;
        }
    }

    /// `createPath(double, double, double, int)`.
    pub fn create_path_xyz(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        at: [f64; 3],
        reach: i32,
    ) -> Option<Path> {
        self.create_path(sim, mob, random, containing(at[0], at[1], at[2]), reach)
    }

    /// `createPath(BlockPos, int)`: a ground navigation heads for the surface of the column
    /// unless it may path below it, and a wall climber remembers the block.
    pub fn create_path(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        mut pos: Pos,
        reach: i32,
    ) -> Option<Path> {
        if self.kind == NavKind::WallClimber {
            self.path_to_position = Some(pos);
        }
        if self.ground() && !sim.chunks.now((pos.x >> 4, pos.z >> 4)) {
            return None;
        }
        if self.ground() && !self.can_path_to_targets_below_surface {
            pos = find_surface_position(sim, pos);
        }
        self.create_path_inner(sim, mob, random, &[pos], 8, false, reach, None)
    }

    /// `createPath(BlockPos, int, int)`: with its own longest path.
    pub fn create_path_limited(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        pos: Pos,
        reach: i32,
        max_path_length: i32,
    ) -> Option<Path> {
        self.create_path_inner(sim, mob, random, &[pos], 8, false, reach, Some(max_path_length as f32))
    }

    /// `createPath(Set<BlockPos>, int)`: the nearest of several blocks, in the set's iteration
    /// order.
    pub fn create_path_to_any(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        targets: &[Pos],
        reach: i32,
    ) -> Option<Path> {
        self.create_path_inner(sim, mob, random, targets, 8, false, reach, None)
    }

    /// `createPath(Entity, int)` for an entity standing in block `target`: ground and flying
    /// navigations treat it as the block; others search further, from the block above the mob.
    pub fn create_path_to_entity(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        target: Pos,
        reach: i32,
    ) -> Option<Path> {
        match self.kind {
            NavKind::Ground | NavKind::WallClimber | NavKind::Flying => {
                self.create_path(sim, mob, random, target, reach)
            }
            _ => self.create_path_inner(sim, mob, random, &[target], 16, true, reach, None),
        }
    }

    /// `PathNavigation.createPath(Set, int, boolean, int, float)`: keeps the path being followed
    /// if it heads for one of the targets, else searches the region around the mob.
    #[allow(clippy::too_many_arguments)]
    fn create_path_inner(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        targets: &[Pos],
        radius_offset: i32,
        above: bool,
        reach: i32,
        max_path_length: Option<f32>,
    ) -> Option<Path> {
        let max_path_length = max_path_length.unwrap_or_else(|| self.max_path_length(mob));
        if targets.is_empty() || mob.pos[1] < sim.min_y() as f64 || !self.can_update_path(mob) {
            return None;
        }
        if let Some(p) = &self.path
            && !p.is_done()
            && self.target_pos.is_some_and(|t| targets.contains(&t))
        {
            return Some(p.clone());
        }
        let at = mob.block_pos();
        let from = if above { at.above() } else { at };
        let r = (max_path_length + radius_offset as f32) as i32;
        let region = (Pos::new(from.x - r, from.y - r, from.z - r), Pos::new(from.x + r, from.y + r, from.z + r));
        let multiplier = self.max_visited_nodes_multiplier;
        let path = self.finder.find_path(sim, mob, random, region, targets, max_path_length, reach, multiplier);
        if let Some(p) = &path {
            self.target_pos = Some(p.target());
            self.reach_range = reach;
            self.reset_timeout();
        }
        path
    }

    /// `moveTo(double, double, double, int, double)`.
    #[allow(clippy::too_many_arguments)]
    pub fn move_to(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        at: [f64; 3],
        reach: i32,
        speed: f64,
    ) -> bool {
        let path = self.create_path_xyz(sim, mob, random, at, reach);
        self.move_to_path(sim, mob, path, speed)
    }

    /// `moveTo(Entity, double)`: within one block; a wall climber with no path still heads
    /// straight for the block.
    pub fn move_to_entity(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        target: Pos,
        speed: f64,
    ) -> bool {
        if self.kind != NavKind::WallClimber {
            return self.move_to_entity_within(sim, mob, random, target, 1, speed);
        }
        match self.create_path_to_entity(sim, mob, random, target, 0) {
            Some(p) => self.move_to_path(sim, mob, Some(p), speed),
            None => {
                self.path_to_position = Some(target);
                self.speed_modifier = speed;
                true
            }
        }
    }

    /// `moveTo(Entity, int, double)`.
    #[allow(clippy::too_many_arguments)]
    pub fn move_to_entity_within(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        target: Pos,
        reach: i32,
        speed: f64,
    ) -> bool {
        let path = self.create_path_to_entity(sim, mob, random, target, reach);
        path.is_some() && self.move_to_path(sim, mob, path, speed)
    }

    /// `moveTo(Path, double)`: takes the path unless it is the one being followed, trims it, and
    /// for another path starts the stuck check from here.
    pub fn move_to_path(&mut self, sim: &Sim, mob: &PathMob, path: Option<Path>, speed: f64) -> bool {
        let Some(p) = path else {
            self.replace_path(None);
            return false;
        };
        let changed = !p.same_as(self.path.as_ref());
        if changed {
            self.replace_path(Some(p));
        }
        if self.is_done() {
            return false;
        }
        self.trim_path(sim, mob);
        if self.path.as_ref().is_none_or(|p| p.node_count() == 0) {
            return false;
        }
        self.speed_modifier = speed;
        if changed {
            self.reset_stuck_check(sim, mob);
        }
        true
    }

    /// `resetStuckCheck`.
    fn reset_stuck_check(&mut self, sim: &Sim, mob: &PathMob) {
        self.last_stuck_check = self.tick;
        self.last_stuck_check_pos = self.temp_mob_pos(sim, mob);
    }

    /// `advancePath`: the next node, and the stuck check starts over.
    fn advance_path(&mut self, sim: &Sim, mob: &PathMob) {
        if let Some(path) = &mut self.path {
            path.advance();
            self.reset_stuck_check(sim, mob);
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_ref()
    }

    /// The path the `PATH` memory holds, which stays the old one after the navigation takes
    /// another, until `MoveToTargetSink` sets the memory again.
    pub(crate) fn memory_path(&self) -> Option<&Path> {
        self.held.as_ref().or(self.path.as_ref())
    }

    /// Sets what the `PATH` memory holds: `path`, or with none the path being followed.
    pub fn hold_path(&mut self, path: Option<Path>) {
        self.held = path;
    }

    fn replace_path(&mut self, path: Option<Path>) {
        let old = std::mem::replace(&mut self.path, path);
        if self.held.is_none() {
            self.held = old;
        }
    }

    /// `tick`: follows the path a step and says where the move control should head.
    pub fn tick(&mut self, sim: &Sim, mob: &mut PathMob, random: &mut LegacyRandom) -> Option<Wanted> {
        if self.kind == NavKind::WallClimber && self.is_done() {
            // `WallClimberNavigation.tick` with no path: straight at the block until close.
            let p = self.path_to_position?;
            let width = mob.width as f64;
            let near = closer_to_center_than(p, mob.pos, width)
                || mob.pos[1] > p.y as f64
                    && closer_to_center_than(Pos::new(p.x, floor(mob.pos[1]), p.z), mob.pos, width);
            if near {
                self.path_to_position = None;
                return None;
            }
            return Some(Wanted { x: p.x as f64, y: p.y as f64, z: p.z as f64, speed: self.speed_modifier });
        }
        self.tick += 1;
        if self.has_delayed_recomputation {
            self.recompute_path(sim, mob, random);
        }
        if self.is_done() {
            return None;
        }
        if self.can_update_path(mob) {
            self.follow_the_path(sim, mob);
        } else if let Some(path) = &self.path
            && !path.is_done()
        {
            let pos = path.next_entity_pos(mob.width);
            if self.kind == NavKind::Flying {
                // `FlyingPathNavigation.tick` moves the path on without `advancePath`.
                let at = mob.block_pos();
                if at.x == floor(pos[0]) && at.y == floor(pos[1]) && at.z == floor(pos[2]) {
                    self.path.as_mut().expect("the path just read").advance();
                }
            } else {
                let here = self.temp_mob_pos(sim, mob);
                if here[1] > pos[1] && !mob.on_ground && floor(here[0]) == floor(pos[0]) && floor(here[2]) == floor(pos[2]) {
                    self.advance_path(sim, mob);
                }
            }
        }
        let path = self.path.as_ref().filter(|p| !p.is_done())?;
        let target = path.next_entity_pos(mob.width);
        let y = if self.kind == NavKind::Flying { target[1] } else { self.ground_y(sim, target) };
        Some(Wanted { x: target[0], y, z: target[2], speed: self.speed_modifier })
    }

    /// `getGroundY`: the floor under the target, or the target itself in the air and for
    /// swimmers.
    fn ground_y(&self, sim: &Sim, target: [f64; 3]) -> f64 {
        if matches!(self.kind, NavKind::WaterBound { .. } | NavKind::Amphibious) {
            return target[1];
        }
        let at = containing(target[0], target[1], target[2]);
        if sim.p.is_air(sim.get(at.below())) { target[1] } else { floor_level(View::level(sim), at) }
    }

    /// `followThePath`: moves on to the next node once the mob is close to this one, or may
    /// cut the corner to the one after.
    fn follow_the_path(&mut self, sim: &Sim, mob: &PathMob) {
        let here = self.temp_mob_pos(sim, mob);
        self.max_distance_to_waypoint = if mob.width > 0.75 { mob.width / 2.0 } else { 0.75 - mob.width / 2.0 };
        let path = self.path.as_ref().expect("a path to follow");
        let cur = path.next_node_pos();
        let xd = (mob.pos[0] - (cur.x as f64 + 0.5)).abs();
        let yd = (mob.pos[1] - cur.y as f64).abs();
        let zd = (mob.pos[2] - (cur.z as f64 + 0.5)).abs();
        let max = self.max_distance_to_waypoint as f64;
        let close = xd < max && zd < max && yd < self.max_vertical_distance_to_waypoint() as f64;
        if close || self.can_cut_corner(path.next_node().path_type) && self.should_target_next_node(sim, mob, here) {
            self.advance_path(sim, mob);
        }
        self.do_stuck_detection(sim, mob, here);
    }

    /// `shouldTargetNextNodeInDirection`.
    fn should_target_next_node(&self, sim: &Sim, mob: &PathMob, here: [f64; 3]) -> bool {
        let path = self.path.as_ref().expect("a path to follow");
        if path.next_node_index() + 1 >= path.node_count() {
            return false;
        }
        let current = bottom_center(path.next_node_pos());
        if len_sqr(sub(current, here)) >= 2.0 * 2.0 {
            return false;
        }
        if self.can_move_directly(sim, mob, here, path.next_entity_pos(mob.width)) {
            return true;
        }
        let next = bottom_center(path.node_pos(path.next_node_index() + 1));
        let to_current = sub(current, here);
        let to_next = sub(next, here);
        let (current_sqr, next_sqr) = (len_sqr(to_current), len_sqr(to_next));
        if !(next_sqr < current_sqr) && !(current_sqr < 0.5) {
            return false;
        }
        let (a, b) = (normalize(to_current), normalize(to_next));
        b[0] * a[0] + b[1] * a[1] + b[2] * a[2] < 0.0
    }

    /// `doStuckDetection`: every 100 ticks the mob must have moved a quarter of what its speed
    /// would take it, and it must reach each node within three times the time its speed allows.
    fn do_stuck_detection(&mut self, sim: &Sim, mob: &PathMob, here: [f64; 3]) {
        if self.tick - self.last_stuck_check > 100 {
            let speed = if mob.speed >= 1.0 { mob.speed } else { mob.speed * mob.speed };
            let threshold = speed * 100.0 * 0.25;
            if len_sqr(sub(here, self.last_stuck_check_pos)) < (threshold * threshold) as f64 {
                self.is_stuck = true;
                self.stop();
            } else {
                self.is_stuck = false;
            }
            self.last_stuck_check = self.tick;
            self.last_stuck_check_pos = here;
        }
        let Some(path) = self.path.as_ref().filter(|p| !p.is_done()) else { return };
        let pos = path.next_node_pos();
        let time = sim.time as i64;
        if pos == self.timeout_cached_node {
            self.timeout_timer += time - self.last_timeout_check;
        } else {
            self.timeout_cached_node = pos;
            let dist = len_sqr(sub(here, bottom_center(pos))).sqrt();
            self.timeout_limit = if mob.speed > 0.0 { dist / mob.speed as f64 * 20.0 } else { 0.0 };
        }
        if self.timeout_limit > 0.0 && self.timeout_timer as f64 > self.timeout_limit * 3.0 {
            self.reset_timeout();
            self.stop();
        }
        self.last_timeout_check = time;
    }

    fn reset_timeout(&mut self) {
        self.timeout_cached_node = Pos::ZERO;
        self.timeout_timer = 0;
        self.timeout_limit = 0.0;
        self.is_stuck = false;
    }

    pub fn is_done(&self) -> bool {
        self.path.as_ref().is_none_or(Path::is_done)
    }

    pub fn is_in_progress(&self) -> bool {
        !self.is_done()
    }

    pub fn stop(&mut self) {
        self.replace_path(None);
    }

    /// `getTempMobPos`: the mob's place as the navigation measures it.
    fn temp_mob_pos(&self, sim: &Sim, mob: &PathMob) -> [f64; 3] {
        match self.kind {
            NavKind::Ground | NavKind::WallClimber => [mob.pos[0], self.surface_y(sim, mob) as f64, mob.pos[2]],
            NavKind::WaterBound { .. } | NavKind::Amphibious => {
                [mob.pos[0], mob.pos[1] + mob.height as f64 * 0.5, mob.pos[2]]
            }
            NavKind::Flying => mob.pos,
        }
    }

    /// `GroundPathNavigation.getSurfaceY`: the top of the water a floating mob is in, up to 16
    /// blocks.
    fn surface_y(&self, sim: &Sim, mob: &PathMob) -> i32 {
        if !(mob.in_water && self.can_float()) {
            return floor(mob.pos[1] + 0.5);
        }
        let water = |y: i32| {
            sim.fluid_at(containing(mob.pos[0], y as f64, mob.pos[2])).is_some_and(|f| f.kind == FluidKind::Water)
        };
        let mut surface = mob.block_pos().y;
        let mut steps = 0;
        while water(surface) {
            surface += 1;
            steps += 1;
            if steps > 16 {
                return mob.block_pos().y;
            }
        }
        surface
    }

    /// `canUpdatePath`.
    fn can_update_path(&self, mob: &PathMob) -> bool {
        match self.kind {
            NavKind::Ground | NavKind::WallClimber => mob.on_ground || mob.in_liquid() || mob.passenger,
            NavKind::WaterBound { allow_breaching } => allow_breaching || mob.in_liquid(),
            NavKind::Amphibious => true,
            NavKind::Flying => self.can_float() && mob.in_liquid() || !mob.passenger,
        }
    }

    /// `trimPath`: a path through a cauldron goes over it, and a ground mob that avoids the sun
    /// stops before the first node under the open sky.
    fn trim_path(&mut self, sim: &Sim, mob: &PathMob) {
        let sun = self.ground() && self.avoid_sun;
        let Some(path) = &mut self.path else { return };
        let mut i = 0;
        while i < path.node_count() {
            let node = *path.node(i);
            let next = (i + 1 < path.node_count()).then(|| *path.node(i + 1));
            if sim.p.info(sim.get(node.pos())).has_tag("minecraft:cauldrons") {
                path.replace_node(i, node.clone_and_move(node.x, node.y + 1, node.z));
                if let Some(next) = next
                    && node.y >= next.y
                {
                    path.replace_node(i + 1, node.clone_and_move(next.x, node.y + 1, next.z));
                }
            }
            i += 1;
        }
        if !sun {
            return;
        }
        if sim.can_see_sky(containing(mob.pos[0], mob.pos[1] + 0.5, mob.pos[2])) {
            return;
        }
        for i in 0..path.node_count() {
            if sim.can_see_sky(path.node(i).pos()) {
                path.truncate_nodes(i);
                return;
            }
        }
    }

    /// `canMoveDirectly`: whether nothing stands between the two points (never for walkers).
    fn can_move_directly(&self, sim: &Sim, mob: &PathMob, from: [f64; 3], to: [f64; 3]) -> bool {
        match self.kind {
            NavKind::Ground | NavKind::WallClimber => false,
            NavKind::WaterBound { .. } => clear_between(sim, mob, from, to, false),
            NavKind::Amphibious => mob.in_liquid() && clear_between(sim, mob, from, to, false),
            NavKind::Flying => clear_between(sim, mob, from, to, !self.flies_through_fluids),
        }
    }

    /// `canCutCorner`.
    pub fn can_cut_corner(&self, t: PathType) -> bool {
        // `FrogPathNavigation.canCutCorner`: not by water's edge.
        if matches!(self.finder.evaluator.kind, EvaluatorKind::Amphibious { frog: true, .. }) && t == PathType::WaterBorder {
            return false;
        }
        t != PathType::FireInNeighbor && t != PathType::DamagingInNeighbor && t != PathType::WalkableDoor
    }

    /// `isStableDestination`: whether a mob may end a random walk at `pos`.
    pub fn is_stable_destination(&self, sim: &Sim, mob: &PathMob, pos: Pos) -> bool {
        if mob.stable_in_lava && sim.id_is(sim.get(pos), "minecraft:lava") {
            return true;
        }
        if self.stable_over_non_air {
            return !sim.p.is_air(sim.get(pos.below()));
        }
        match self.kind {
            NavKind::Ground | NavKind::WallClimber => sim.p.has_flag(sim.get(pos.below()), flags::SOLID_RENDER),
            NavKind::WaterBound { .. } => !sim.p.has_flag(sim.get(pos), flags::SOLID_RENDER),
            NavKind::Amphibious if mob.stable_in_water => sim.id_is(sim.get(pos), "minecraft:water"),
            NavKind::Amphibious => !sim.p.is_air(sim.get(pos.below())),
            // `BlockState.entityCanStandOn`.
            NavKind::Flying => top_face_full(&mob_boxes(View::level(sim), sim.get(pos), pos, mob)),
        }
    }

    /// `setCanFloat`, which swimming navigations ignore.
    pub fn set_can_float(&mut self, can_float: bool) {
        if !matches!(self.kind, NavKind::WaterBound { .. } | NavKind::Amphibious) {
            self.finder.evaluator.can_float = can_float;
        }
    }

    pub fn can_float(&self) -> bool {
        self.finder.evaluator.can_float
    }

    pub fn set_can_open_doors(&mut self, can_open_doors: bool) {
        self.finder.evaluator.can_open_doors = can_open_doors;
    }

    /// `GroundPathNavigation.setCanWalkOverFences`.
    pub fn set_can_walk_over_fences(&mut self, can_walk_over_fences: bool) {
        self.finder.evaluator.can_walk_over_fences = can_walk_over_fences;
    }

    /// `shouldRecomputePath`: whether a block changing at `pos` is near enough the rest of the
    /// path to search again (`ServerLevel.sendBlockUpdated` asks when a collision shape changes).
    pub fn should_recompute_path(&self, mob: &PathMob, pos: Pos) -> bool {
        if self.has_delayed_recomputation {
            return false;
        }
        let Some(path) = self.path.as_ref().filter(|p| !p.is_done() && p.node_count() != 0) else { return false };
        let end = path.end_node().expect("a path with nodes");
        let mid =
            [(end.x as f64 + mob.pos[0]) / 2.0, (end.y as f64 + mob.pos[1]) / 2.0, (end.z as f64 + mob.pos[2]) / 2.0];
        closer_to_center_than(pos, mid, (path.node_count() - path.next_node_index()) as f64)
    }

    pub fn max_distance_to_waypoint(&self) -> f32 {
        self.max_distance_to_waypoint
    }

    /// `getMaxVerticalDistanceToWaypoint`.
    pub fn max_vertical_distance_to_waypoint(&self) -> f32 {
        if matches!(self.kind, NavKind::WaterBound { .. }) { 0.5 } else { 1.0 }
    }

    pub fn is_stuck(&self) -> bool {
        self.is_stuck
    }

    /// `canNavigateGround`.
    pub fn can_navigate_ground(&self) -> bool {
        matches!(self.kind, NavKind::Ground | NavKind::WallClimber | NavKind::Amphibious)
    }
}

/// `PathNavigation.isClearForMovementBetween`: whether a ray from `from` to half the mob's
/// height above `to` meets no block the mob collides with, nor, with `fluids`, any fluid.
fn clear_between(sim: &Sim, mob: &PathMob, from: [f64; 3], to: [f64; 3], fluids: bool) -> bool {
    let to = [to[0], to[1] + mob.height as f64 * 0.5, to[2]];
    let view = View::level(sim);
    let hit = traverse_blocks(from, to, |p| {
        let s = sim.get(p);
        if shape_clip(&mob_boxes(view, s, p, mob), p, from, to) {
            return true;
        }
        fluids
            && sim.fluid(s).is_some()
            && shape_clip(&[[0.0, 0.0, 0.0, 1.0, sim.fluid_height(p) as f64, 1.0]], p, from, to)
    });
    hit.is_none()
}

/// `GroundPathNavigation.findSurfacePosition`: the first air above the ground in the column,
/// up from a solid block or down through air.
fn find_surface_position(sim: &Sim, mut pos: Pos) -> Pos {
    let air = |p: Pos| sim.p.is_air(sim.get(p));
    let solid = |p: Pos| sim.p.has_flag(sim.get(p), flags::SOLID);
    if air(pos) {
        let mut col = pos.below();
        while col.y >= sim.min_y() && air(col) {
            col = col.below();
        }
        if col.y >= sim.min_y() {
            return col.above();
        }
        col.y = pos.y + 1;
        while col.y <= sim.max_y() && air(col) {
            col = col.above();
        }
        pos = col;
    }
    if !solid(pos) {
        return pos;
    }
    let mut col = pos.above();
    while col.y <= sim.max_y() && solid(col) {
        col = col.above();
    }
    col
}

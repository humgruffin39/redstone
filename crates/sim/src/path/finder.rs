//! `PathFinder`: the A* search over an evaluator's nodes.

use crate::meter::Work;
use super::blocks::{Ctx, View};
use super::eval::{EvaluatorKind, NodeEvaluator, Search};
use super::node::{BinaryHeap, Node, Path, Target};
use super::{PathMob, PathType};
use crate::Sim;
use crate::random::LegacyRandom;
use rdk_core::Pos;

/// `PathFinder`: an evaluator and how many nodes a search may visit.
#[derive(Clone, Debug)]
pub struct PathFinder {
    pub max_visited_nodes: i32,
    pub evaluator: NodeEvaluator,
    /// `distance(from, to)` is `distanceToXZ`, as a warden's path finder has it.
    pub xz_distance: bool,
}

/// `HashMap.hash`: the high bits folded into the low, which pick the bucket.
fn spread(h: i32) -> u32 {
    let h = h as u32;
    h ^ (h >> 16)
}

/// The order a `java.util.HashMap` or `HashSet` that starts with a table of `cap` buckets
/// (`tableSizeFor` of its initial capacity) lists keys of these hashes inserted in this order:
/// by bucket in the final table, then by insertion.
fn hash_order(hashes: &[i32], mut cap: usize) -> Vec<usize> {
    let mut threshold = cap * 3 / 4;
    for size in 1..=hashes.len() {
        if size > threshold {
            cap *= 2;
            threshold = cap * 3 / 4;
        }
    }
    let mut order: Vec<usize> = (0..hashes.len()).collect();
    order.sort_by_key(|&i| spread(hashes[i]) as usize & (cap - 1));
    order
}

/// Guava's `Maps.capacity`, then `HashMap.tableSizeFor`: the table a
/// `Sets.newHashSetWithExpectedSize(n)` starts with.
fn expected_size_table(n: usize) -> usize {
    let c = if n < 3 { n + 1 } else { (n as f64 / 0.75).ceil() as usize };
    c.max(1).next_power_of_two()
}

impl PathFinder {
    pub fn new(evaluator: NodeEvaluator, max_visited_nodes: i32) -> PathFinder {
        PathFinder { max_visited_nodes, evaluator, xz_distance: false }
    }

    /// `PathFinder.findPath`: the best path from where the mob is to the nearest of `targets`,
    /// reading the blocks of the `PathNavigationRegion` from `start` to `end`.
    ///
    /// `targets` is the target set in the caller's iteration order, which decides between
    /// targets only when two give paths of the same length. `random` is the mob's own generator,
    /// which a small flyer that cannot start where it is draws from.
    #[allow(clippy::too_many_arguments)]
    pub fn find_path(
        &mut self,
        sim: &Sim,
        mob: &mut PathMob,
        random: &mut LegacyRandom,
        region: (Pos, Pos),
        targets: &[Pos],
        max_path_length: f32,
        reach_range: i32,
        max_visited_nodes_multiplier: f32,
    ) -> Option<Path> {
        // `AmphibiousNodeEvaluator.prepare` and `done`: water is free while searching, and
        // stays free after.
        let amphibious = matches!(self.evaluator.kind, EvaluatorKind::Amphibious { .. });
        let mut old = (0.0, 0.0);
        if amphibious {
            mob.set_malus(PathType::Water, 0.0);
            old.0 = mob.get_malus(PathType::Walkable);
            mob.set_malus(PathType::Walkable, 6.0);
            old.1 = mob.get_malus(PathType::WaterBorder);
            mob.set_malus(PathType::WaterBorder, 4.0);
        }
        // `Sniffer.onPathfindingStart` from `WalkNodeEvaluator.prepare`, and `onPathfindingDone`.
        let sniffer_water = mob.water_free_while_pathing && matches!(self.evaluator.kind, EvaluatorKind::Walk);
        let water_before = mob.get_malus(PathType::Water);
        if sniffer_water {
            mob.set_malus(PathType::Water, 0.0);
        }
        let ctx = Ctx { view: View::region(sim, region.0, region.1), mob_pos: mob.block_pos() };
        let max = (self.max_visited_nodes as f32 * max_visited_nodes_multiplier) as i32;
        let path = {
            let mut search = Search::new(ctx, mob, &self.evaluator, random);
            run(&mut search, targets, max_path_length, reach_range, max, self.xz_distance)
        };
        if amphibious {
            mob.set_malus(PathType::Walkable, old.0);
            mob.set_malus(PathType::WaterBorder, old.1);
        }
        if sniffer_water {
            mob.set_malus(PathType::Water, water_before);
        }
        path
    }
}

/// `PathFinder.findPath` once the evaluator is ready.
fn run(s: &mut Search, asked: &[Pos], max_path_length: f32, reach_range: i32, max_visited: i32, xz: bool) -> Option<Path> {
    let from = s.get_start()?;
    // `Collectors.toMap` into a `HashMap` keyed on the targets, which iterates in bucket order.
    let mut made: Vec<Target> = Vec::new();
    for &p in asked {
        let n = s.get_target(p);
        let t = Target::new(&s.nodes[n], p);
        // Two targets on one node make the game's `toMap` throw; the first is kept.
        if !made.iter().any(|o| (o.x, o.y, o.z) == (t.x, t.y, t.z)) {
            made.push(t);
        }
    }
    let hashes: Vec<i32> = made.iter().map(Target::hash).collect();
    let mut targets: Vec<Target> = hash_order(&hashes, 16).into_iter().map(|i| made[i].clone()).collect();

    s.nodes[from].g = 0.0;
    let h = best_h(s, from, &mut targets);
    s.nodes[from].h = h;
    s.nodes[from].f = h;
    let mut open = BinaryHeap::default();
    open.insert(&mut s.nodes, from);
    let mut reached: Vec<usize> = Vec::new();
    let mut count = 0;
    let mut visited = 0;
    while !open.is_empty() {
        count += 1;
        if count >= max_visited {
            break;
        }
        let current = open.pop(&mut s.nodes);
        visited += 1;
        s.nodes[current].closed = true;
        for (i, t) in targets.iter_mut().enumerate() {
            if s.nodes[current].distance_manhattan(t.x, t.y, t.z) <= reach_range as f32 {
                t.reached = true;
                if !reached.contains(&i) {
                    reached.push(i);
                }
            }
        }
        if !reached.is_empty() {
            break;
        }
        let (fx, fy, fz) = (s.nodes[from].x, s.nodes[from].y, s.nodes[from].z);
        if s.nodes[current].distance_to(fx, fy, fz) >= max_path_length {
            continue;
        }
        for n in s.get_neighbors(current) {
            let c = s.nodes[current];
            // `distance(current, neighbor)`.
            let distance = if xz {
                c.distance_to_xz(s.nodes[n].x, s.nodes[n].z)
            } else {
                c.distance_to(s.nodes[n].x, s.nodes[n].y, s.nodes[n].z)
            };
            s.nodes[n].walked_distance = c.walked_distance + distance;
            let tentative = c.g + distance + s.nodes[n].cost_malus;
            let node = s.nodes[n];
            if node.walked_distance < max_path_length && (!node.in_open_set() || tentative < node.g) {
                s.nodes[n].came_from = Some(current);
                s.nodes[n].g = tentative;
                let h = best_h(s, n, &mut targets) * 1.5;
                s.nodes[n].h = h;
                let f = tentative + h;
                if node.in_open_set() {
                    open.change_cost(&mut s.nodes, n, f);
                } else {
                    s.nodes[n].f = f;
                    open.insert(&mut s.nodes, n);
                }
            }
        }
    }

    let sim = s.ctx.view.sim;
    sim.count_current(Work::PathSearch, s.ctx.mob_pos, 1);
    sim.count_current(Work::PathNode, s.ctx.mob_pos, visited);

    let reconstruct = |t: &Target, reached: bool| -> Path {
        let mut nodes = Vec::new();
        let mut at = t.best_node.expect("every target has a best node from the start");
        nodes.push(s.nodes[at]);
        while let Some(prev) = s.nodes[at].came_from {
            at = prev;
            nodes.push(s.nodes[at]);
        }
        nodes.reverse();
        Path::new(nodes, t.asked, reached)
    };
    let mut best: Option<Path> = None;
    if !reached.is_empty() {
        // `Sets.newHashSetWithExpectedSize`, filled in the targets' order, iterates in its own
        // bucket order; `Stream.min` keeps the first of equals.
        let hashes: Vec<i32> = reached.iter().map(|&i| targets[i].hash()).collect();
        for k in hash_order(&hashes, expected_size_table(targets.len())) {
            let p = reconstruct(&targets[reached[k]], true);
            if best.as_ref().is_none_or(|b| p.node_count() < b.node_count()) {
                best = Some(p);
            }
        }
    } else {
        for t in &targets {
            let p = reconstruct(t, false);
            let better = best.as_ref().is_none_or(|b| {
                let (d, bd) = (p.dist_to_target() as f64, b.dist_to_target() as f64);
                d < bd || d == bd && p.node_count() < b.node_count()
            });
            if better {
                best = Some(p);
            }
        }
    }
    best
}

/// `PathFinder.getBestH`: the distance to the nearest target, noting the node as each target's
/// closest so far.
fn best_h(s: &Search, n: usize, targets: &mut [Target]) -> f32 {
    let node: Node = s.nodes[n];
    let mut best = f32::MAX;
    for t in targets.iter_mut() {
        let h = node.distance_to(t.x, t.y, t.z);
        t.update_best(h, n);
        best = h.min(best);
    }
    best
}

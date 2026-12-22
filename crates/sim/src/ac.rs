//! Alternate Current's wire handler, ported from `alternate.current.wire` with its default update
//! order, `HORIZONTAL_FIRST_OUTWARD`. Node identity, queue order and the shared node map across
//! re-entrant updates follow the original, since they decide the order of the updates it sends.

use crate::Sim;
use crate::blocks::P;
use crate::causes::Via;
use crate::level::{UPDATE_LIMIT, flag};
use crate::world::FxMap;
use rdk_core::data::{StateId, flags};
use rdk_core::{Dir, Pos};
use std::collections::VecDeque;

/// `WireHandler.Directions.ALL`: west, north, east, south, down, up.
const DIRS: [Dir; 6] = [Dir::West, Dir::North, Dir::East, Dir::South, Dir::Down, Dir::Up];
const DOWN: usize = 4;
const UP: usize = 5;

fn opposite(i: usize) -> usize {
    i ^ (0b10 >> (i >> 2))
}

/// `WireHandler.FLOW_IN_TO_FLOW_OUT`.
const FLOW_OUT: [i8; 16] = [-1, 0, 1, 1, 2, -1, 2, 1, 3, 0, -1, 0, 3, 3, 2, -1];

/// `WireHandler.SHAPE_UPDATE_ORDER`.
const SHAPE_ORDER: [usize; 6] = [0, 2, 1, 3, DOWN, UP];

/// `UpdateOrder.HORIZONTAL_FIRST_OUTWARD`, by forward direction.
const DIRECT: [[usize; 6]; 4] =
    [[0, 2, 1, 3, DOWN, UP], [1, 3, 2, 0, DOWN, UP], [2, 0, 3, 1, DOWN, UP], [3, 1, 0, 2, DOWN, UP]];
const CARDINAL: [[usize; 4]; 4] = [[0, 2, 1, 3], [1, 3, 2, 0], [2, 0, 3, 1], [3, 1, 0, 2]];

#[derive(Clone, Copy)]
struct Conn {
    wire: usize,
    dir: usize,
    offer: bool,
    accept: bool,
}

#[derive(Clone, Default)]
struct Wire {
    current: i32,
    virt: i32,
    external: i32,
    flow_in: u32,
    flow_dir: usize,
    added: bool,
    removed: bool,
    should_break: bool,
    root: bool,
    discovered: bool,
    searched: bool,
    conns: Vec<Conn>,
    conn_flow_dir: i8,
}

#[derive(Clone)]
struct Node {
    pos: Pos,
    state: StateId,
    invalid: bool,
    conductor: bool,
    source: bool,
    neighbors: [Option<usize>; 6],
    /// The priority it was queued with, as `Node.priority`.
    priority: i32,
    queued: bool,
    neighbor_wire: Option<usize>,
    wire: Option<Wire>,
}

/// One handler per level, as `ServerLevelMixin` attaches it.
#[derive(Clone, Default)]
pub(crate) struct Handler {
    arena: Vec<Node>,
    nodes: FxMap<Pos, usize>,
    search: VecDeque<usize>,
    /// `PriorityQueue`: highest priority first, first in first out within one.
    buckets: [VecDeque<usize>; 16],
    updating: bool,
}

impl Sim {
    fn n(&self, i: usize) -> &Node {
        &self.ac.arena[i]
    }

    fn w(&self, i: usize) -> &Wire {
        self.ac.arena[i].wire.as_ref().expect("wire node")
    }

    fn wm(&mut self, i: usize) -> &mut Wire {
        self.ac.arena[i].wire.as_mut().expect("wire node")
    }

    fn is_wire_node(&self, i: usize) -> bool {
        self.ac.arena[i].wire.is_some()
    }

    fn new_node(&mut self, pos: Pos, state: StateId) -> usize {
        let wire = if self.is(state, self.p.t.wire) {
            let power = self.p.index(state, P::Power) as i32;
            Some(Wire { current: power, virt: power, ..Wire::default() })
        } else {
            None
        };
        let mut node = Node {
            pos,
            state,
            invalid: false,
            conductor: false,
            source: false,
            neighbors: [None; 6],
            priority: 0,
            queued: false,
            neighbor_wire: None,
            wire,
        };
        if let Some(w) = &node.wire {
            node.priority = w.virt.clamp(0, 15);
        } else {
            node.conductor = self.conductor_at(pos);
            node.source = self.p.has_flag(state, flags::SIGNAL_SOURCE);
        }
        self.ac.arena.push(node);
        self.ac.arena.len() - 1
    }

    /// `Node.set` with neighbours kept.
    fn reset_node(&mut self, i: usize, state: StateId) {
        let conductor = self.conductor_at(self.ac.arena[i].pos);
        let source = self.p.has_flag(state, flags::SIGNAL_SOURCE);
        let n = &mut self.ac.arena[i];
        n.state = state;
        n.invalid = false;
        n.conductor = conductor;
        n.source = source;
    }

    fn get_or_add_node(&mut self, pos: Pos, state: Option<StateId>) -> usize {
        let i = match self.ac.nodes.get(&pos) {
            None => {
                let s = state.unwrap_or_else(|| self.get(pos));
                self.new_node(pos, s)
            }
            Some(&i) if self.n(i).invalid => self.revalidate(i),
            Some(&i) => i,
        };
        self.ac.nodes.insert(pos, i);
        i
    }

    fn revalidate(&mut self, i: usize) -> usize {
        if !self.n(i).invalid {
            return i;
        }
        let pos = self.n(i).pos;
        let state = self.get(pos);
        let is_wire = self.is(state, self.p.t.wire);
        if self.is_wire_node(i) != is_wire {
            return self.new_node(pos, state);
        }
        if is_wire {
            self.ac.arena[i].invalid = false;
            let w = self.wm(i);
            w.root = false;
            w.discovered = false;
            w.searched = false;
        } else {
            self.reset_node(i, state);
        }
        i
    }

    fn neighbor(&mut self, i: usize, dir: usize) -> usize {
        if let Some(n) = self.n(i).neighbors[dir]
            && !self.n(n).invalid
        {
            return n;
        }
        let old = self.n(i).neighbors[dir];
        let pos = self.n(i).pos.offset(DIRS[dir]);
        let n = self.get_or_add_node(pos, None);
        if Some(n) != old {
            self.ac.arena[i].neighbors[dir] = Some(n);
            self.ac.arena[n].neighbors[opposite(dir)] = Some(i);
        }
        n
    }

    /// `WireHandler.onWireUpdated`: whether it handled the update instead of the game.
    pub(crate) fn ac_wire_updated(&mut self, pos: Pos, state: StateId) -> bool {
        let i = self.get_or_add_node(pos, Some(state));
        if !self.is_wire_node(i) {
            return false;
        }
        self.invalidate();
        self.revalidate(i);
        self.find_root(i, -1);
        if self.w(i).searched {
            let order = DIRECT[self.w(i).flow_dir];
            for d in order {
                self.find_roots_around(i, d);
            }
        }
        self.try_update();
        true
    }

    pub(crate) fn ac_wire_added(&mut self, pos: Pos, state: StateId) {
        let i = self.get_or_add_node(pos, Some(state));
        if !self.is_wire_node(i) {
            return;
        }
        self.wm(i).added = true;
        self.invalidate();
        self.revalidate(i);
        self.find_root(i, -1);
        self.try_update();
    }

    pub(crate) fn ac_wire_removed(&mut self, pos: Pos, state: StateId) {
        let found = self.ac.nodes.remove(&pos);
        let i = match found {
            Some(i) if self.is_wire_node(i) => i,
            _ => self.new_node(pos, state),
        };
        self.ac.arena[i].invalid = true;
        self.wm(i).removed = true;
        if self.ac.updating && self.w(i).should_break {
            return;
        }
        self.invalidate();
        self.revalidate(i);
        self.find_root(i, -1);
        self.try_update();
    }

    fn invalidate(&mut self) {
        if self.ac.updating {
            let idx: Vec<usize> = self.ac.nodes.values().copied().collect();
            for i in idx {
                self.ac.arena[i].invalid = true;
            }
        }
    }

    fn find_roots_around(&mut self, wire: usize, dir: usize) {
        let n = self.neighbor(wire, dir);
        if self.n(n).conductor || self.n(n).source {
            let order = CARDINAL[self.w(wire).flow_dir];
            for side in order {
                let nb = self.neighbor(n, side);
                if self.is_wire_node(nb) {
                    self.find_root(nb, side as i32);
                }
            }
        }
    }

    fn find_root(&mut self, wire: usize, discovery_dir: i32) {
        if self.w(wire).discovered {
            return;
        }
        self.discover(wire);
        self.find_external_power(wire);
        self.find_power(wire, false);
        if self.needs_update(wire) {
            let cf = self.w(wire).conn_flow_dir;
            let backup = if cf >= 0 {
                cf as usize
            } else if discovery_dir < 0 {
                0
            } else {
                discovery_dir as usize
            };
            self.search_wire(wire, true, backup);
        }
    }

    fn discover(&mut self, wire: usize) {
        if self.w(wire).discovered {
            return;
        }
        let pos = self.n(wire).pos;
        let w = self.w(wire);
        let check = !w.removed && !w.should_break;
        let breaks = check && !self.wire_can_survive(pos);
        let w = self.wm(wire);
        w.discovered = true;
        w.searched = false;
        if breaks {
            w.should_break = true;
        }
        w.virt = w.current;
        w.external = -1;
        self.set_connections(wire);
    }

    /// `WireConnectionManager.set`.
    fn set_connections(&mut self, wire: usize) {
        let mut conns = Vec::new();
        let mut flow_total = 0u32;
        let below = self.neighbor(wire, DOWN);
        let below_conductor = self.n(below).conductor;
        let above = self.neighbor(wire, UP);
        let above_conductor = self.n(above).conductor;
        let mut add = |conns: &mut Vec<Conn>, c: Conn| {
            flow_total |= 1 << c.dir;
            conns.push(c);
        };
        for dir in 0..4 {
            let n = self.neighbor(wire, dir);
            if self.is_wire_node(n) {
                add(&mut conns, Conn { wire: n, dir, offer: true, accept: true });
            } else {
                let side_conductor = self.n(n).conductor;
                if !side_conductor {
                    let d = self.neighbor(n, DOWN);
                    if self.is_wire_node(d) {
                        add(&mut conns, Conn { wire: d, dir, offer: below_conductor, accept: true });
                    }
                }
                if !above_conductor {
                    let u = self.neighbor(n, UP);
                    if self.is_wire_node(u) {
                        add(&mut conns, Conn { wire: u, dir, offer: true, accept: side_conductor });
                    }
                }
            }
        }
        let w = self.wm(wire);
        w.conn_flow_dir = if conns.is_empty() { -1 } else { FLOW_OUT[flow_total as usize] };
        w.conns = conns;
    }

    /// The connections in update order around `flow_dir`.
    fn ordered_conns(&self, wire: usize, flow_dir: usize) -> Vec<Conn> {
        let conns = &self.w(wire).conns;
        CARDINAL[flow_dir].iter().flat_map(|&d| conns.iter().filter(move |c| c.dir == d).copied()).collect()
    }

    fn find_power(&mut self, wire: usize, ignore_searched: bool) {
        self.count_at(crate::meter::Work::WireStep, self.n(wire).pos);
        let w = self.wm(wire);
        w.virt = w.external;
        w.flow_in = 0;
        if w.removed || w.should_break {
            return;
        }
        if w.external < 14 {
            let conns = self.w(wire).conns.clone();
            for c in conns {
                if !c.accept {
                    continue;
                }
                let nw = self.w(c.wire);
                if !ignore_searched || !nw.searched {
                    let power = (nw.virt - 1).max(0);
                    self.offer_power(wire, power, opposite(c.dir));
                }
            }
        }
    }

    fn offer_power(&mut self, wire: usize, power: i32, dir: usize) -> bool {
        let w = self.wm(wire);
        if w.removed || w.should_break {
            return false;
        }
        if power == w.virt {
            w.flow_in |= 1 << dir;
            return false;
        }
        if power > w.virt {
            w.virt = power;
            w.flow_in = 1 << dir;
            return true;
        }
        false
    }

    fn find_external_power(&mut self, wire: usize) {
        let w = self.w(wire);
        if w.removed || w.should_break || w.external >= 0 {
            return;
        }
        let ext = self.external_power(wire);
        let w = self.wm(wire);
        w.external = ext;
        if ext > w.virt {
            w.virt = ext;
        }
    }

    fn external_power(&mut self, wire: usize) -> i32 {
        let mut power = 0;
        for (dir, &d) in DIRS.iter().enumerate() {
            let n = self.neighbor(wire, dir);
            if self.is_wire_node(n) {
                continue;
            }
            if self.n(n).conductor {
                power = power.max(self.direct_signal_into(n));
            }
            if self.n(n).source {
                let (s, p) = (self.n(n).state, self.n(n).pos);
                self.count_doing(crate::meter::Work::SignalLook, 1);
                power = power.max(self.state_signal(s, p, d));
            }
            if power >= 15 {
                return 15;
            }
        }
        power
    }

    fn direct_signal_into(&mut self, node: usize) -> i32 {
        let mut power = 0;
        for (dir, &d) in DIRS.iter().enumerate() {
            let n = self.neighbor(node, dir);
            if self.n(n).source {
                let (s, p) = (self.n(n).state, self.n(n).pos);
                self.count_doing(crate::meter::Work::SignalLook, 1);
                power = power.max(self.state_direct_signal(s, p, d));
                if power >= 15 {
                    return 15;
                }
            }
        }
        power
    }

    fn needs_update(&self, wire: usize) -> bool {
        let w = self.w(wire);
        w.removed || w.should_break || w.virt != w.current
    }

    fn search_wire(&mut self, wire: usize, root: bool, flow_dir: usize) {
        self.ac.search.push_back(wire);
        let w = self.wm(wire);
        w.root = root;
        w.searched = true;
        w.flow_dir = flow_dir;
    }

    fn try_update(&mut self) {
        if !self.ac.search.is_empty() {
            self.search_network();
            self.depower_network();
            self.power_network();
        }
        if !self.ac.updating {
            self.ac.nodes.clear();
            self.ac.arena.clear();
        }
    }

    fn search_network(&mut self) {
        let mut k = 0;
        while k < self.ac.search.len() {
            let wire = self.ac.search[k];
            k += 1;
            for c in self.ordered_conns(wire, self.w(wire).flow_dir) {
                if !c.offer {
                    continue;
                }
                let nb = c.wire;
                if self.w(nb).searched {
                    continue;
                }
                self.discover(nb);
                self.find_power(nb, false);
                if self.w(nb).virt < self.w(nb).current {
                    self.find_external_power(nb);
                }
                if self.needs_update(nb) {
                    self.search_wire(nb, false, c.dir);
                }
            }
        }
    }

    fn depower_network(&mut self) {
        while let Some(wire) = self.ac.search.pop_front() {
            self.find_power(wire, true);
            let w = self.w(wire);
            if w.root || w.removed || w.should_break || w.virt > 0 {
                self.queue_wire(wire);
            } else {
                self.wm(wire).virt -= 1;
            }
        }
    }

    fn power_network(&mut self) {
        if self.ac.updating {
            return;
        }
        self.ac.updating = true;
        while let Some(i) = self.poll() {
            if self.is_wire_node(i) {
                if !self.needs_update(i) {
                    continue;
                }
                self.find_power_flow(i);
                self.transmit_power(i);
                if self.set_power(i) {
                    self.queue_neighbors(i);
                    self.wire_shape_updates(i);
                }
            } else if let Some(nw) = self.n(i).neighbor_wire {
                let pos = self.n(i).pos;
                let block = self.block(self.n(nw).state);
                let s = self.get(pos);
                let cause = self.sent_by(self.n(nw).pos);
                let left = self.enter((cause, Via::Neighbor));
                self.neighbor_changed_now(s, pos, block, None, false);
                self.leave(left);
            }
        }
        self.ac.updating = false;
    }

    fn find_power_flow(&mut self, wire: usize) {
        let w = self.wm(wire);
        let flow = FLOW_OUT[w.flow_in as usize];
        if flow >= 0 {
            w.flow_dir = flow as usize;
        } else if w.conn_flow_dir >= 0 {
            w.flow_dir = w.conn_flow_dir as usize;
        }
    }

    fn transmit_power(&mut self, wire: usize) {
        for c in self.ordered_conns(wire, self.w(wire).flow_dir) {
            if !c.offer {
                continue;
            }
            let power = (self.w(wire).virt - 1).max(0);
            if self.offer_power(c.wire, power, c.dir) {
                self.queue_wire(c.wire);
            }
        }
    }

    fn queue_wire(&mut self, wire: usize) {
        if self.needs_update(wire) {
            self.offer(wire);
        } else {
            self.find_power_flow(wire);
            self.transmit_power(wire);
        }
    }

    /// `WireNode.setPower`: writes the new power straight into the chunk, as `LevelHelper.setWireState`.
    fn set_power(&mut self, wire: usize) -> bool {
        if self.w(wire).removed {
            return true;
        }
        let pos = self.n(wire).pos;
        let state = self.get(pos);
        self.ac.arena[wire].state = state;
        if !self.is(state, self.p.t.wire) {
            return false;
        }
        if self.w(wire).should_break {
            self.drop_at(pos, state);
            self.set_block(pos, self.air(), flag::CLIENTS);
            return true;
        }
        let power = self.w(wire).virt.clamp(0, 15);
        self.wm(wire).current = power;
        let new = self.p.with_index(state, P::Power, power as u32);
        self.ac.arena[wire].state = new;
        if pos.y < self.min_y() || pos.y > self.max_y() || new == state {
            return false;
        }
        self.world.set(pos, new);
        self.mark_unsaved(pos);
        self.count_change(pos, state, new, true);
        self.count_send(pos);
        let id = self.change_node(pos, state, new);
        self.record(pos, state, new, id);
        self.made(pos, id);
        if self.w(wire).added {
            self.update_indirect_neighbour_shapes(state, pos, flag::CLIENTS, UPDATE_LIMIT);
            self.update_neighbour_shapes(new, pos, flag::CLIENTS, UPDATE_LIMIT);
            self.update_indirect_neighbour_shapes(new, pos, flag::CLIENTS, UPDATE_LIMIT);
        }
        true
    }

    fn wire_shape_updates(&mut self, wire: usize) {
        let (pos, state) = (self.n(wire).pos, self.n(wire).state);
        for dir in SHAPE_ORDER {
            let n = self.neighbor(wire, dir);
            if !self.is_wire_node(n) && !self.is_air(self.n(n).state) {
                let np = self.n(n).pos;
                let cause = self.sent_by(pos);
                let left = self.enter((cause, Via::Shape));
                self.shape_update_now(DIRS[opposite(dir)], np, pos, state, flag::CLIENTS, UPDATE_LIMIT - 1);
                self.leave(left);
            }
        }
    }

    /// `UpdateOrder.HORIZONTAL_FIRST_OUTWARD.forEachNeighbor`.
    fn queue_neighbors(&mut self, wire: usize) {
        let fwd = self.w(wire).flow_dir;
        let (right, back, left) = ((fwd + 1) & 3, (fwd + 2) & 3, (fwd + 3) & 3);
        let front_n = self.neighbor(wire, fwd);
        let right_n = self.neighbor(wire, right);
        let back_n = self.neighbor(wire, back);
        let left_n = self.neighbor(wire, left);
        let below_n = self.neighbor(wire, DOWN);
        let above_n = self.neighbor(wire, UP);
        for n in [front_n, back_n, right_n, left_n, below_n, above_n] {
            self.queue_neighbor(n, wire);
        }
        let far = [
            (front_n, right),
            (back_n, left),
            (front_n, left),
            (back_n, right),
            (front_n, DOWN),
            (back_n, UP),
            (front_n, UP),
            (back_n, DOWN),
            (right_n, DOWN),
            (left_n, UP),
            (right_n, UP),
            (left_n, DOWN),
            (front_n, fwd),
            (back_n, back),
            (right_n, right),
            (left_n, left),
            (below_n, DOWN),
            (above_n, UP),
        ];
        for (from, dir) in far {
            let n = self.neighbor(from, dir);
            self.queue_neighbor(n, wire);
        }
    }

    fn queue_neighbor(&mut self, n: usize, wire: usize) {
        if !self.is_wire_node(n) && !self.is_air(self.n(n).state) {
            self.ac.arena[n].neighbor_wire = Some(wire);
            self.offer(n);
        }
    }

    /// `Node.priority()`.
    fn priority_of(&self, i: usize) -> i32 {
        match &self.n(i).wire {
            Some(w) => w.virt.clamp(0, 15),
            None => self.n(i).neighbor_wire.map_or(0, |w| self.n(w).priority),
        }
    }

    /// `PriorityQueue.offer`.
    fn offer(&mut self, i: usize) {
        let p = self.priority_of(i);
        let node = &self.ac.arena[i];
        if node.queued {
            if node.priority == p {
                return;
            }
            let old = node.priority as usize;
            self.ac.buckets[old].retain(|&x| x != i);
        }
        let node = &mut self.ac.arena[i];
        node.priority = p;
        node.queued = true;
        self.ac.buckets[p as usize].push_back(i);
    }

    fn poll(&mut self) -> Option<usize> {
        let i = self.ac.buckets.iter_mut().rev().find_map(|b| b.pop_front())?;
        self.ac.arena[i].queued = false;
        Some(i)
    }
}

//! Redstone wire. Mirrors `RedstoneWireBlock` and `DefaultRedstoneWireEvaluator`.

use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::orientation::Orientation;
use crate::{Sim, Wires};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// A wire side's property value: `up`, `side` or `none`, by value index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum Side {
    Up,
    Side,
    None,
}

impl Side {
    fn connected(self) -> bool {
        self != Side::None
    }

    fn text(self) -> &'static str {
        match self {
            Side::Up => "up",
            Side::Side => "side",
            Side::None => "none",
        }
    }
}

fn side_prop(d: Dir) -> P {
    match d {
        Dir::North => P::North,
        Dir::East => P::East,
        Dir::South => P::South,
        _ => P::West,
    }
}

/// The iteration order of a Java `HashSet` (or `HashMap` keys) of positions added in this order:
/// by bucket, then by insertion. The table starts at 16 buckets and doubles past three quarters full.
pub(crate) fn java_hash_order(ps: &[Pos]) -> Vec<Pos> {
    let mut unique: Vec<Pos> = Vec::with_capacity(ps.len());
    for &p in ps {
        if !unique.contains(&p) {
            unique.push(p);
        }
    }
    let mut cap = 16;
    while unique.len() > cap * 3 / 4 {
        cap *= 2;
    }
    let mut v: Vec<(usize, usize, Pos)> = unique
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let h = java_pos_hash(p) as u32;
            ((h ^ (h >> 16)) as usize & (cap - 1), i, p)
        })
        .collect();
    v.sort();
    v.into_iter().map(|e| e.2).collect()
}

/// `Vec3i.hashCode`.
pub(crate) fn java_pos_hash(p: Pos) -> i32 {
    p.y.wrapping_add(p.z.wrapping_mul(31)).wrapping_mul(31).wrapping_add(p.x)
}

impl Sim {
    pub(crate) fn is_wire(&self, s: StateId) -> bool {
        self.p.kind(s) == Kind::Wire
    }

    pub(crate) fn wire_power(&self, s: StateId) -> i32 {
        if self.is(s, self.p.t.wire) { self.p.index(s, P::Power) as i32 } else { 0 }
    }

    /// `ExperimentalRedstoneWireEvaluator.isConnected`: whether the wire sends power that way.
    pub(crate) fn wire_points(&self, s: StateId, d: Dir) -> bool {
        if d.is_horizontal() { self.side(s, d).connected() } else { d == Dir::Down }
    }

    fn side(&self, s: StateId, d: Dir) -> Side {
        match self.p.text(s, side_prop(d)) {
            "up" => Side::Up,
            "side" => Side::Side,
            _ => Side::None,
        }
    }

    fn with_side(&self, s: StateId, d: Dir, v: Side) -> StateId {
        self.p.with_text(s, side_prop(d), v.text())
    }

    fn is_cross(&self, s: StateId) -> bool {
        Dir::HORIZONTAL.iter().all(|&d| self.side(s, d).connected())
    }

    fn is_dot(&self, s: StateId) -> bool {
        Dir::HORIZONTAL.iter().all(|&d| !self.side(s, d).connected())
    }

    fn cross_state(&self) -> StateId {
        let mut s = self.p.default_of(self.p.t.wire);
        for d in Dir::HORIZONTAL {
            s = self.with_side(s, d, Side::Side);
        }
        s
    }

    fn wire_default_with_power(&self, s: StateId) -> StateId {
        self.p.with_index(self.p.default_of(self.p.t.wire), P::Power, self.p.index(s, P::Power))
    }

    /// `getConnectionState`.
    pub(crate) fn connection_state(&self, state: StateId, pos: Pos) -> StateId {
        let was_dot = self.is_dot(state);
        let mut s = self.missing_connections(self.wire_default_with_power(state), pos);
        if was_dot && self.is_dot(s) {
            return s;
        }
        let n = self.side(s, Dir::North).connected();
        let so = self.side(s, Dir::South).connected();
        let e = self.side(s, Dir::East).connected();
        let w = self.side(s, Dir::West).connected();
        let ns_empty = !n && !so;
        let ew_empty = !e && !w;
        if !w && ns_empty {
            s = self.with_side(s, Dir::West, Side::Side);
        }
        if !e && ns_empty {
            s = self.with_side(s, Dir::East, Side::Side);
        }
        if !n && ew_empty {
            s = self.with_side(s, Dir::North, Side::Side);
        }
        if !so && ew_empty {
            s = self.with_side(s, Dir::South, Side::Side);
        }
        s
    }

    /// `getMissingConnections`.
    fn missing_connections(&self, mut s: StateId, pos: Pos) -> StateId {
        // The game asks the state above about the wire's own position, so an open shulker box
        // there still counts.
        let can_up = !self.conductor(self.get(pos.above()));
        for d in Dir::HORIZONTAL {
            if !self.side(s, d).connected() {
                let side = self.connecting_side(pos, d, can_up);
                s = self.with_side(s, d, side);
            }
        }
        s
    }

    /// `getConnectingSide`.
    fn connecting_side(&self, pos: Pos, d: Dir, can_up: bool) -> Side {
        let rel = pos.offset(d);
        let rs = self.get(rel);
        if can_up {
            let placeable_above = self.p.info(rs).is_a("TrapDoorBlock") || self.wire_can_survive_on(rel);
            if placeable_above && self.wire_connects(self.get(rel.above()), None) {
                return if self.sturdy_at(rel, d.opposite()) {
                    Side::Up
                } else {
                    Side::Side
                };
            }
        }
        if !self.wire_connects(rs, Some(d)) && (self.conductor_at(rel) || !self.wire_connects(self.get(rel.below()), None))
        {
            Side::None
        } else {
            Side::Side
        }
    }

    /// `canSurviveOn`: the block below can hold wire.
    pub(crate) fn wire_can_survive_on(&self, below: Pos) -> bool {
        self.sturdy_at(below, Dir::Up) || self.is(self.get(below), self.p.t.hopper)
    }

    pub(crate) fn wire_can_survive(&self, pos: Pos) -> bool {
        self.wire_can_survive_on(pos.below())
    }

    /// `RedstoneWireBlock.getSignal`.
    pub(crate) fn wire_signal(&self, s: StateId, pos: Pos, dir: Dir) -> i32 {
        if !self.should_signal || dir == Dir::Down {
            return 0;
        }
        let power = self.p.index(s, P::Power) as i32;
        if power == 0 {
            return 0;
        }
        if dir != Dir::Up && !self.side(self.connection_state(s, pos), dir.opposite()).connected() { 0 } else { power }
    }

    /// `RedstoneWireBlock.updateShape`.
    pub(crate) fn wire_update_shape(&self, s: StateId, pos: Pos, dir: Dir, _ns: StateId) -> StateId {
        match dir {
            Dir::Down => {
                if self.wire_can_survive_on(pos.below()) {
                    s
                } else {
                    self.air()
                }
            }
            Dir::Up => self.connection_state(s, pos),
            _ => {
                let side = self.connecting_side(pos, dir, !self.conductor(self.get(pos.above())));
                if side.connected() == self.side(s, dir).connected() && !self.is_cross(s) {
                    self.with_side(s, dir, side)
                } else {
                    let cross = self.p.with_index(self.cross_state(), P::Power, self.p.index(s, P::Power));
                    self.connection_state(self.with_side(cross, dir, side), pos)
                }
            }
        }
    }

    /// `RedstoneWireBlock.updateIndirectNeighbourShapes`.
    pub(crate) fn wire_indirect_shapes(&mut self, s: StateId, pos: Pos, fl: u32, limit: i32) {
        for d in Dir::HORIZONTAL {
            if self.side(s, d) != Side::None && !self.is_wire(self.get(pos.offset(d))) {
                for v in [Dir::Down, Dir::Up] {
                    let at = pos.offset(d).offset(v);
                    if self.is_wire(self.get(at)) {
                        let n = at.offset(d.opposite());
                        let ns = self.get(n);
                        self.neighbor_shape_changed(d.opposite(), at, n, ns, fl, limit);
                    }
                }
            }
        }
    }

    /// `RedstoneWireBlock.updatePowerStrength`; Alternate Current replaces it with nothing,
    /// whichever evaluator the world has.
    fn update_power_strength(&mut self, pos: Pos, s: StateId, orientation: Option<Orientation>, shapes: bool) {
        if self.rules.wires == Wires::AlternateCurrent {
            return;
        }
        if self.rules.redstone_experiments {
            self.experimental_power_strength(pos, orientation, shapes);
            return;
        }
        let target = self.wire_target(pos);
        if self.p.index(s, P::Power) as i32 != target {
            if self.get(pos) == s {
                self.set_block(pos, self.p.with_index(s, P::Power, target as u32), flag::CLIENTS);
            }
            let mut around = vec![pos];
            around.extend(Dir::ALL.iter().map(|&d| pos.offset(d)));
            for at in java_hash_order(&around) {
                self.update_neighbors_at(at, self.p.t.wire);
            }
        }
    }

    /// `DefaultRedstoneWireEvaluator.calculateTargetStrength`; Lithium computes the same value.
    fn wire_target(&mut self, pos: Pos) -> i32 {
        let block = self.wire_block_signal(pos);
        if block == 15 { 15 } else { block.max(self.incoming_wire_signal(pos, |_, s| self.wire_power(s))) }
    }

    /// `RedstoneWireBlock.getBlockSignal`: the power from everything but wire.
    pub(crate) fn wire_block_signal(&mut self, pos: Pos) -> i32 {
        self.count_at(crate::meter::Work::WireStep, pos);
        self.should_signal = false;
        let s = self.best_neighbor_signal(pos);
        self.should_signal = true;
        s
    }

    /// `RedstoneWireEvaluator.getIncomingWireSignal`, with the evaluator's `getWireSignal`.
    pub(crate) fn incoming_wire_signal(&self, pos: Pos, power: impl Fn(Pos, StateId) -> i32) -> i32 {
        let mut ws = 0;
        for d in Dir::HORIZONTAL {
            let np = pos.offset(d);
            let ns = self.get(np);
            ws = ws.max(power(np, ns));
            if self.conductor_at(np) && !self.conductor_at(pos.above()) {
                ws = ws.max(power(np.above(), self.get(np.above())));
            } else if !self.conductor_at(np) {
                ws = ws.max(power(np.below(), self.get(np.below())));
            }
        }
        (ws - 1).max(0)
    }

    pub(crate) fn wire_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        if self.is(old, self.p.t.wire) {
            return;
        }
        if self.rules.wires == Wires::AlternateCurrent {
            self.ac_wire_added(pos, s);
        } else {
            self.update_power_strength(pos, s, None, true);
        }
        for d in [Dir::Up, Dir::Down] {
            self.update_neighbors_at(pos.offset(d), self.p.t.wire);
        }
        self.update_neighbors_of_neighboring_wires(pos);
    }

    pub(crate) fn wire_after_removal(&mut self, s: StateId, pos: Pos, moved: bool) {
        if moved {
            return;
        }
        for d in Dir::ALL {
            self.update_neighbors_at(pos.offset(d), self.p.t.wire);
        }
        if self.rules.wires == Wires::AlternateCurrent {
            self.ac_wire_removed(pos, s);
        } else {
            self.update_power_strength(pos, s, None, false);
        }
        self.update_neighbors_of_neighboring_wires(pos);
    }

    fn update_neighbors_of_neighboring_wires(&mut self, pos: Pos) {
        for d in Dir::HORIZONTAL {
            self.check_corner_change_at(pos.offset(d));
        }
        for d in Dir::HORIZONTAL {
            let t = pos.offset(d);
            if self.conductor_at(t) {
                self.check_corner_change_at(t.above());
            } else {
                self.check_corner_change_at(t.below());
            }
        }
    }

    fn check_corner_change_at(&mut self, pos: Pos) {
        if self.is_wire(self.get(pos)) {
            let w = self.p.t.wire;
            self.update_neighbors_at(pos, w);
            for d in Dir::ALL {
                self.update_neighbors_at(pos.offset(d), w);
            }
        }
    }

    pub(crate) fn wire_neighbor_changed(
        &mut self,
        s: StateId,
        pos: Pos,
        block: u32,
        orientation: Option<Orientation>,
    ) {
        if self.rules.wires == Wires::AlternateCurrent && self.ac_wire_updated(pos, s) {
            return;
        }
        // The experimental evaluator has settled the whole run, so wire tells wire nothing.
        if block == self.p.t.wire && self.rules.redstone_experiments {
            return;
        }
        if self.wire_can_survive(pos) {
            self.update_power_strength(pos, s, orientation, false);
        } else {
            self.drop_at(pos, s);
            self.remove_block(pos, false);
        }
    }

    /// `RedstoneWireBlock.useWithoutItem`: toggles a dot or a cross.
    pub(crate) fn wire_use(&mut self, s: StateId, pos: Pos) -> bool {
        if !(self.is_cross(s) || self.is_dot(s)) {
            return false;
        }
        let base = if self.is_cross(s) { self.p.default_of(self.p.t.wire) } else { self.cross_state() };
        let new = self.connection_state(self.p.with_index(base, P::Power, self.p.index(s, P::Power)), pos);
        if new == s {
            return false;
        }
        self.set_block(pos, new, flag::ALL);
        // `updatesOnShapeChange`.
        let orientation = self.initial_orientation(None, Some(Dir::Up));
        for d in Dir::HORIZONTAL {
            let rel = pos.offset(d);
            if self.side(s, d).connected() != self.side(new, d).connected() && self.conductor_at(rel) {
                let toward = orientation.map(|o| o.with_front(d));
                self.update_neighbors_except(rel, self.p.t.wire, d.opposite(), toward);
            }
        }
        true
    }

    /// The wire state a player places here, as `getStateForPlacement`.
    pub(crate) fn wire_placement(&self, pos: Pos) -> StateId {
        self.connection_state(self.cross_state(), pos)
    }
}

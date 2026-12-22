//! Rails. Mirrors `BaseRailBlock`, `RailBlock`, `PoweredRailBlock`, `DetectorRailBlock` and `RailState`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Dir, Pos};

/// The two positions a rail shape points at, as `RailState.updateConnections`.
fn shape_connections(pos: Pos, shape: &str) -> Vec<Pos> {
    let (n, s, w, e) = (pos.offset(Dir::North), pos.offset(Dir::South), pos.offset(Dir::West), pos.offset(Dir::East));
    match shape {
        "north_south" => vec![n, s],
        "east_west" => vec![w, e],
        "ascending_east" => vec![w, e.above()],
        "ascending_west" => vec![w.above(), e],
        "ascending_north" => vec![n.above(), s],
        "ascending_south" => vec![n, s.above()],
        "south_east" => vec![e, s],
        "south_west" => vec![w, s],
        "north_west" => vec![w, n],
        "north_east" => vec![e, n],
        _ => Vec::new(),
    }
}

/// `RailState`: one rail and the positions it connects to.
struct Rail {
    pos: Pos,
    state: StateId,
    straight: bool,
    conns: Vec<Pos>,
}

impl Sim {
    pub(crate) fn rail_shape(&self, s: StateId) -> &str {
        self.p.text(s, P::Shape)
    }

    /// `BaseRailBlock.isRail`.
    pub(crate) fn is_rail(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        info.has_tag("minecraft:rails") && info.is_a("BaseRailBlock")
    }

    fn is_rail_at(&self, pos: Pos) -> bool {
        self.is_rail(self.get(pos))
    }

    fn rigid_below(&self, pos: Pos) -> bool {
        self.sturdy_pos(pos, Dir::Up, Support::Rigid)
    }

    fn rail(&self, pos: Pos, state: StateId) -> Rail {
        let straight = self.p.kind(state) != Kind::Rail;
        Rail { pos, state, straight, conns: shape_connections(pos, self.rail_shape(state)) }
    }

    fn rail_near(&self, pos: Pos) -> Option<Rail> {
        [pos, pos.above(), pos.below()].into_iter().find(|&p| self.is_rail_at(p)).map(|p| self.rail(p, self.get(p)))
    }

    fn remove_soft_connections(&self, r: &mut Rail) {
        let mut i = 0;
        while i < r.conns.len() {
            match self.rail_near(r.conns[i]) {
                Some(o) if has_connection(&o, r.pos) => {
                    r.conns[i] = o.pos;
                    i += 1;
                }
                _ => {
                    r.conns.remove(i);
                }
            }
        }
    }

    fn has_rail(&self, pos: Pos) -> bool {
        self.is_rail_at(pos) || self.is_rail_at(pos.above()) || self.is_rail_at(pos.below())
    }

    fn count_potential_connections(&self, pos: Pos) -> usize {
        Dir::HORIZONTAL.iter().filter(|&&d| self.has_rail(pos.offset(d))).count()
    }

    fn has_neighbor_rail(&self, r: &Rail, at: Pos) -> bool {
        match self.rail_near(at) {
            Some(mut o) => {
                self.remove_soft_connections(&mut o);
                can_connect_to(&o, r.pos)
            }
            None => false,
        }
    }

    fn ascend(&self, pos: Pos, shape: &'static str) -> &'static str {
        let up = |d: Dir| self.is_rail_at(pos.offset(d).above());
        let mut shape = shape;
        if shape == "north_south" {
            if up(Dir::North) {
                shape = "ascending_north";
            }
            if up(Dir::South) {
                shape = "ascending_south";
            }
        }
        if shape == "east_west" {
            if up(Dir::East) {
                shape = "ascending_east";
            }
            if up(Dir::West) {
                shape = "ascending_west";
            }
        }
        shape
    }

    /// `RailState.connectTo`.
    fn connect_to(&mut self, r: &mut Rail, other: Pos) {
        r.conns.push(other);
        let p = r.pos;
        let (n, s, w, e) = (
            has_connection(r, p.offset(Dir::North)),
            has_connection(r, p.offset(Dir::South)),
            has_connection(r, p.offset(Dir::West)),
            has_connection(r, p.offset(Dir::East)),
        );
        let mut shape = None;
        if n || s {
            shape = Some("north_south");
        }
        if w || e {
            shape = Some("east_west");
        }
        if !r.straight {
            if s && e && !n && !w {
                shape = Some("south_east");
            }
            if s && w && !n && !e {
                shape = Some("south_west");
            }
            if n && w && !s && !e {
                shape = Some("north_west");
            }
            if n && e && !s && !w {
                shape = Some("north_east");
            }
        }
        let shape = self.ascend(p, shape.unwrap_or("north_south"));
        r.state = self.p.with_text(r.state, P::Shape, shape);
        self.set_block(p, r.state, flag::ALL);
    }

    /// `RailState.place`.
    fn place_rail(&mut self, mut r: Rail, signal: bool, first: bool, default: &str) -> StateId {
        let p = r.pos;
        let n = self.has_neighbor_rail(&r, p.offset(Dir::North));
        let s = self.has_neighbor_rail(&r, p.offset(Dir::South));
        let w = self.has_neighbor_rail(&r, p.offset(Dir::West));
        let e = self.has_neighbor_rail(&r, p.offset(Dir::East));
        let (ns, we) = (n || s, w || e);
        let mut shape: Option<&str> = None;
        if ns && !we {
            shape = Some("north_south");
        }
        if we && !ns {
            shape = Some("east_west");
        }
        let (se, sw, ne, nw) = (s && e, s && w, n && e, n && w);
        if !r.straight {
            if se && !n && !w {
                shape = Some("south_east");
            }
            if sw && !n && !e {
                shape = Some("south_west");
            }
            if nw && !s && !e {
                shape = Some("north_west");
            }
            if ne && !s && !w {
                shape = Some("north_east");
            }
        }
        if shape.is_none() {
            if ns && we {
                shape = Some(default);
            } else if ns {
                shape = Some("north_south");
            } else if we {
                shape = Some("east_west");
            }
            if !r.straight {
                let order: [(bool, &str); 4] = if signal {
                    [(se, "south_east"), (sw, "south_west"), (ne, "north_east"), (nw, "north_west")]
                } else {
                    [(nw, "north_west"), (ne, "north_east"), (sw, "south_west"), (se, "south_east")]
                };
                for (yes, sh) in order {
                    if yes {
                        shape = Some(sh);
                    }
                }
            }
        }
        let shape = match shape {
            Some("north_south") => self.ascend(p, "north_south"),
            Some("east_west") => self.ascend(p, "east_west"),
            Some(other) => other,
            None => default,
        }
        .to_string();
        r.conns = shape_connections(p, &shape);
        r.state = self.p.with_text(r.state, P::Shape, &shape);
        if first || self.get(p) != r.state {
            self.set_block(p, r.state, flag::ALL);
            for i in 0..r.conns.len() {
                if let Some(mut o) = self.rail_near(r.conns[i]) {
                    self.remove_soft_connections(&mut o);
                    if can_connect_to(&o, r.pos) {
                        self.connect_to(&mut o, r.pos);
                    }
                }
            }
        }
        r.state
    }

    /// `BaseRailBlock.updateDir`.
    fn rail_update_dir(&mut self, s: StateId, pos: Pos, first: bool) -> StateId {
        let current = self.rail_shape(s).to_string();
        let signal = self.has_neighbor_signal(pos);
        let r = self.rail(pos, s);
        self.place_rail(r, signal, first, &current)
    }

    /// `BaseRailBlock.updateState(state, level, pos, movedByPiston)`.
    pub(crate) fn rail_update_state(&mut self, s: StateId, pos: Pos, moved: bool) -> StateId {
        let s = self.rail_update_dir(s, pos, true);
        if self.p.kind(s) != Kind::Rail {
            self.neighbor_changed_full(s, pos, self.block(s), None, moved);
        }
        s
    }

    pub(crate) fn rail_neighbor_changed(&mut self, s: StateId, pos: Pos, block: u32, moved: bool) {
        if !self.is(self.get(pos), self.block(s)) {
            return;
        }
        if self.rail_should_be_removed(s, pos) {
            self.drop_at(pos, s);
            self.remove_block(pos, moved);
            return;
        }
        match self.p.kind(s) {
            Kind::Rail => {
                let source = block == self.p.t.wire || self.p.has_flag(self.p.default_of(block), flags::SIGNAL_SOURCE);
                if source && self.count_potential_connections(pos) == 3 {
                    self.rail_update_dir(s, pos, false);
                }
            }
            Kind::PoweredRail => {
                let on = self.p.flag(s, P::Powered);
                let should = self.has_neighbor_signal(pos)
                    || self.powered_rail_signal(pos, s, true, 0)
                    || self.powered_rail_signal(pos, s, false, 0);
                if should != on {
                    self.set_block(pos, self.p.with_flag(s, P::Powered, should), flag::ALL);
                    let b = self.block(s);
                    self.update_neighbors_at(pos.below(), b);
                    if self.rail_shape(s).starts_with("ascending") {
                        self.update_neighbors_at(pos.above(), b);
                    }
                }
            }
            _ => {}
        }
    }

    fn rail_should_be_removed(&self, s: StateId, pos: Pos) -> bool {
        if !self.rigid_below(pos.below()) {
            return true;
        }
        match self.rail_shape(s) {
            "ascending_east" => !self.rigid_below(pos.offset(Dir::East)),
            "ascending_west" => !self.rigid_below(pos.offset(Dir::West)),
            "ascending_north" => !self.rigid_below(pos.offset(Dir::North)),
            "ascending_south" => !self.rigid_below(pos.offset(Dir::South)),
            _ => false,
        }
    }

    /// `PoweredRailBlock.findPoweredRailSignal`.
    fn powered_rail_signal(&self, pos: Pos, s: StateId, forward: bool, depth: u32) -> bool {
        if depth + 1 >= self.rules.rail_power_limit {
            return false;
        }
        let (mut x, mut y, mut z) = (pos.x, pos.y, pos.z);
        let mut below = true;
        let mut shape = self.rail_shape(s);
        match shape {
            "north_south" => z += if forward { 1 } else { -1 },
            "east_west" => x += if forward { -1 } else { 1 },
            "ascending_east" => {
                if forward {
                    x -= 1;
                } else {
                    x += 1;
                    y += 1;
                    below = false;
                }
                shape = "east_west";
            }
            "ascending_west" => {
                if forward {
                    x -= 1;
                    y += 1;
                    below = false;
                } else {
                    x += 1;
                }
                shape = "east_west";
            }
            "ascending_north" => {
                if forward {
                    z += 1;
                } else {
                    z -= 1;
                    y += 1;
                    below = false;
                }
                shape = "north_south";
            }
            "ascending_south" => {
                if forward {
                    z += 1;
                    y += 1;
                    below = false;
                } else {
                    z -= 1;
                }
                shape = "north_south";
            }
            _ => {}
        }
        let at = Pos::new(x, y, z);
        self.same_rail_with_power(s, at, forward, depth, shape)
            || (below && self.same_rail_with_power(s, at.below(), forward, depth, shape))
    }

    fn same_rail_with_power(&self, from: StateId, pos: Pos, forward: bool, depth: u32, dir: &str) -> bool {
        let s = self.get(pos);
        if !self.is(s, self.block(from)) {
            return false;
        }
        let mine = self.rail_shape(s);
        let cross_ew = dir == "east_west" && matches!(mine, "north_south" | "ascending_north" | "ascending_south");
        let cross_ns = dir == "north_south" && matches!(mine, "east_west" | "ascending_east" | "ascending_west");
        if cross_ew || cross_ns || !self.p.flag(s, P::Powered) {
            return false;
        }
        self.has_neighbor_signal(pos) || self.powered_rail_signal(pos, s, forward, depth + 1)
    }

    /// `DetectorRailBlock.checkPressed`: powered while a minecart is on it, checked again every
    /// 20 ticks while it is.
    pub(crate) fn detector_check(&mut self, s: StateId, pos: Pos) {
        if !self.can_survive(s, pos) || !self.is(self.get(pos), self.block(s)) {
            return;
        }
        let was = self.p.flag(s, P::Powered);
        let should = !self.detector_carts(pos, false).is_empty();
        if should != was {
            let new = self.p.with_flag(s, P::Powered, should);
            self.set_block(pos, new, flag::ALL);
            // `updatePowerToConnected`.
            for c in shape_connections(pos, self.rail_shape(new)) {
                let cs = self.get(c);
                self.neighbor_changed_full(cs, c, self.block(cs), None, false);
            }
            let b = self.block(s);
            self.update_neighbors_at(pos, b);
            self.update_neighbors_at(pos.below(), b);
        }
        if should {
            self.schedule(pos, self.block(s), 20, crate::ticks::priority::NORMAL);
        }
        self.update_neighbour_for_output_signal(pos, self.block(s));
    }
}

/// `RailState.hasConnection`: any connection in the same column.
fn has_connection(r: &Rail, at: Pos) -> bool {
    r.conns.iter().any(|c| c.x == at.x && c.z == at.z)
}

/// `RailState.canConnectTo`.
fn can_connect_to(r: &Rail, other: Pos) -> bool {
    has_connection(r, other) || r.conns.len() != 2
}

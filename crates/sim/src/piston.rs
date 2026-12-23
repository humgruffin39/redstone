//! Pistons. Mirrors `PistonBaseBlock`, `PistonStructureResolver`, `PistonHeadBlock` and
//! `PistonMovingBlockEntity`.

use crate::blocks::{Kind, P};
use crate::level::{UPDATE_LIMIT, flag};
use crate::orientation::Orientation;
use crate::vibration::{Context, GameEvent};
use crate::wire::java_hash_order;
use crate::world::{Data, Moving};
use crate::{Phase, Sim};
use rdk_core::data::{Push, StateId};
use rdk_core::{Dir, Pos};

struct Resolver {
    piston: Pos,
    extending: bool,
    start: Pos,
    push: Dir,
    piston_dir: Dir,
    to_push: Vec<Pos>,
    to_destroy: Vec<Pos>,
}

impl Sim {
    fn is_sticky_piston(&self, s: StateId) -> bool {
        self.is(s, self.p.t.sticky_piston)
    }

    fn is_piston(&self, s: StateId) -> bool {
        self.is(s, self.p.t.piston) || self.is(s, self.p.t.sticky_piston)
    }

    fn push(&self, s: StateId) -> Push {
        self.p.data.state(s).push
    }

    /// `PistonBaseBlock.isPushable`.
    fn is_pushable(&self, s: StateId, pos: Pos, dir: Dir, allow_destroy: bool, connection: Dir) -> bool {
        if pos.y < self.min_y() || pos.y > self.max_y() || !self.in_bounds(pos) || !self.border.contains_block(pos) {
            return false;
        }
        if self.is_air(s) {
            return true;
        }
        if (dir == Dir::Down && pos.y == self.min_y()) || (dir == Dir::Up && pos.y == self.max_y()) {
            return false;
        }
        if !self.is_piston(s) {
            if self.p.info(s).hardness == -1.0 {
                return false;
            }
            match self.push(s) {
                Push::Immoveable => return false,
                Push::Popped => return allow_destroy,
                Push::Push => return dir == connection,
                _ => {}
            }
        } else if self.p.flag(s, P::Extended) {
            return false;
        }
        !self.has_be(s)
    }

    fn is_slimy(&self, s: StateId) -> bool {
        self.is(s, self.p.t.slime) || self.is(s, self.p.t.honey)
    }

    fn can_stick(&self, a: StateId, b: StateId) -> bool {
        let (sl, ho) = (self.p.t.slime, self.p.t.honey);
        if (self.is(a, ho) && self.is(b, sl)) || (self.is(a, sl) && self.is(b, ho)) {
            return false;
        }
        self.is_slimy(a) || self.is_slimy(b)
    }

    fn resolver(&self, piston: Pos, dir: Dir, extending: bool) -> Resolver {
        let (push, start) =
            if extending { (dir, piston.offset(dir)) } else { (dir.opposite(), piston.offset_n(dir, 2)) };
        Resolver { piston, extending, start, push, piston_dir: dir, to_push: Vec::new(), to_destroy: Vec::new() }
    }

    /// `PistonStructureResolver.resolve`.
    fn resolve(&self, r: &mut Resolver) -> bool {
        r.to_push.clear();
        r.to_destroy.clear();
        let next = self.get(r.start);
        if !self.is_pushable(next, r.start, r.push, false, r.piston_dir) {
            if r.extending && self.push(next) == Push::Popped {
                r.to_destroy.push(r.start);
                return true;
            }
            return false;
        }
        if !self.add_block_line(r, r.start, r.push) {
            return false;
        }
        let mut i = 0;
        while i < r.to_push.len() {
            let p = r.to_push[i];
            if self.is_slimy(self.get(p)) && !self.add_branching_blocks(r, p) {
                return false;
            }
            i += 1;
        }
        true
    }

    /// What the piston at `pos` moves when its power changes next, or `None` where that cannot be moved. An
    /// extended piston that is not sticky moves nothing. Mirrors `PistonBaseBlock.moveBlocks`, which
    /// takes the head away before it looks.
    pub fn piston_would_move(&mut self, pos: Pos) -> Option<Vec<Pos>> {
        let s = self.world.get(pos);
        if !self.is_piston(s) {
            return Some(Vec::new());
        }
        let (dir, extended) = (self.p.dir(s, P::Facing), self.p.flag(s, P::Extended));
        if !extended {
            let mut r = self.resolver(pos, dir, true);
            return self.resolve(&mut r).then_some(r.to_push);
        }
        let two = pos.offset_n(dir, 2);
        let pulled = self.world.get(two);
        let holds = (matches!(self.push(pulled), Push::PushPull) || self.is_piston(pulled))
            && self.is_pushable(pulled, two, dir.opposite(), false, dir);
        if !self.is_sticky_piston(s) || self.is_air(pulled) || !holds {
            return Some(Vec::new());
        }
        let arm = pos.offset(dir);
        let head = self.world.set(arm, self.p.t.air);
        let mut r = self.resolver(pos, dir, false);
        let moves = self.resolve(&mut r);
        self.world.set(arm, head);
        moves.then_some(r.to_push)
    }

    fn add_block_line(&self, r: &mut Resolver, start: Pos, dir: Dir) -> bool {
        let mut next = self.get(start);
        if self.is_air(next)
            || !self.is_pushable(next, start, r.push, false, dir)
            || start == r.piston
            || r.to_push.contains(&start)
        {
            return true;
        }
        let mut count = 1;
        if count + r.to_push.len() > self.rules.push_limit {
            return false;
        }
        while self.is_slimy(next) {
            let p = start.offset_n(r.push.opposite(), count as i32);
            let prev = next;
            next = self.get(p);
            if self.is_air(next)
                || !self.can_stick(prev, next)
                || !self.is_pushable(next, p, r.push, false, r.push.opposite())
                || p == r.piston
            {
                break;
            }
            count += 1;
            if count + r.to_push.len() > self.rules.push_limit {
                return false;
            }
        }
        let mut added = 0;
        for i in (0..count).rev() {
            r.to_push.push(start.offset_n(r.push.opposite(), i as i32));
            added += 1;
        }
        let mut i = 1;
        loop {
            let p = start.offset_n(r.push, i);
            if let Some(collision) = r.to_push.iter().position(|&q| q == p) {
                reorder_at_collision(&mut r.to_push, added, collision);
                for j in 0..=collision + added {
                    let bp = r.to_push[j];
                    if self.is_slimy(self.get(bp)) && !self.add_branching_blocks(r, bp) {
                        return false;
                    }
                }
                return true;
            }
            next = self.get(p);
            if self.is_air(next) {
                return true;
            }
            if !self.is_pushable(next, p, r.push, true, r.push) || p == r.piston {
                return false;
            }
            if self.push(next) == Push::Popped {
                r.to_destroy.push(p);
                return true;
            }
            if r.to_push.len() >= self.rules.push_limit {
                return false;
            }
            r.to_push.push(p);
            added += 1;
            i += 1;
        }
    }

    fn add_branching_blocks(&self, r: &mut Resolver, from: Pos) -> bool {
        let fs = self.get(from);
        for d in Dir::ALL {
            if d.axis() != r.push.axis() {
                let n = from.offset(d);
                if self.can_stick(self.get(n), fs) && !self.add_block_line(r, n, d) {
                    return false;
                }
            }
        }
        true
    }

    /// Whether the piston, dispenser or dropper at `pos` stands otherwise than its power asks, as when
    /// the power changed without a block update reaching it; the next update makes it act.
    pub fn out_of_step(&mut self, pos: Pos) -> bool {
        let s = self.world.get(pos);
        if self.is_piston(s) {
            let powered = self.piston_powered(pos, self.p.dir(s, P::Facing));
            let extended = self.p.flag(s, P::Extended);
            return if powered { !extended && self.piston_would_move(pos).is_some() } else { extended };
        }
        self.p.kind(s) == Kind::Dispenser
            && self.p.flag(s, P::Triggered) != (self.has_neighbor_signal(pos) || self.quasi_signal(pos))
    }

    /// `PistonBaseBlock.getNeighborSignal`, including quasi-connectivity from the block above.
    fn piston_powered(&self, pos: Pos, push: Dir) -> bool {
        if Dir::ALL.iter().any(|&d| d != push && self.has_signal(pos.offset(d), d)) {
            return true;
        }
        if self.has_signal(pos, Dir::Down) {
            return true;
        }
        if self.rules.quasi_connectivity != 1 {
            return self.quasi_signal(pos);
        }
        let above = pos.above();
        Dir::ALL.iter().any(|&d| d != Dir::Down && self.has_signal(above.offset(d), d))
    }

    /// Carpet's `QuasiConnectivity.hasQuasiSignal`: power at any of the blocks up to the rule's height above.
    pub(crate) fn quasi_signal(&self, pos: Pos) -> bool {
        (1..=self.rules.quasi_connectivity as i32)
            .map(|i| pos.offset_n(Dir::Up, i))
            .take_while(|p| p.y <= self.max_y())
            .any(|p| self.has_neighbor_signal(p))
    }

    /// `ServerLevel.isHandlingTick`: from the start of a level tick until block events finish.
    fn handling_tick(&self) -> bool {
        matches!(self.phase, Phase::Tick | Phase::BlockTick | Phase::FluidTick | Phase::RandomTick | Phase::BlockEvent)
    }

    /// `PistonBaseBlock.checkIfExtend`.
    pub(crate) fn piston_check(&mut self, s: StateId, pos: Pos) {
        let dir = self.p.dir(s, P::Facing);
        let extend = self.piston_powered(pos, dir);
        let extended = self.p.flag(s, P::Extended);
        let b = self.block(s);
        if extend && !extended {
            let mut r = self.resolver(pos, dir, true);
            if self.resolve(&mut r) {
                self.block_event(pos, b, 0, dir.index() as i32);
            }
        } else if !extend && extended {
            let pushed = pos.offset_n(dir, 2);
            let ps = self.get(pushed);
            let mut ev = 1;
            if self.is(ps, self.p.t.moving_piston)
                && self.p.dir(ps, P::Facing) == dir
                && let Some(m) = self.bes.moving(pushed)
                && m.extending
                && (m.progress_o < 0.5 || self.time == m.last_ticked || self.handling_tick())
            {
                ev = 2;
            }
            self.block_event(pos, b, ev, dir.index() as i32);
        }
    }

    pub(crate) fn piston_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        if self.block(old) != self.block(s) && self.bes.get(pos).is_none() {
            self.piston_check(s, pos);
        }
    }

    fn moving_state(&self, dir: Dir, sticky: bool) -> StateId {
        let m = self.p.with_dir(self.p.default_of(self.p.t.moving_piston), P::Facing, dir);
        self.p.with_text(m, P::Type, if sticky { "sticky" } else { "normal" })
    }

    /// `PistonBaseBlock.triggerEvent`.
    pub(crate) fn piston_event(&mut self, s: StateId, pos: Pos, a: i32, b: i32) -> bool {
        let dir = self.p.dir(s, P::Facing);
        let extended_state = self.p.with_flag(s, P::Extended, true);
        let extend = self.piston_powered(pos, dir);
        if extend && (a == 1 || a == 2) {
            self.set_block(pos, extended_state, flag::CLIENTS);
            return false;
        }
        if !extend && a == 0 {
            return false;
        }
        let sticky = self.is_sticky_piston(s);
        if a == 0 {
            if !self.move_blocks(pos, dir, true, sticky) {
                return false;
            }
            self.set_block(pos, extended_state, flag::ALL | flag::MOVE_BY_PISTON);
            // RANDOM: `random.nextFloat() * 0.25F + 0.6F`, the sound's pitch.
            self.random.next_float();
            self.game_event_at(GameEvent::BlockActivate, pos, Context::state(extended_state));
            return true;
        }
        if self.bes.moving(pos.offset(dir)).is_some() {
            self.final_tick(pos.offset(dir));
        }
        let ms = self.moving_state(dir, sticky);
        self.set_block(pos, ms, 276);
        let moved = self.p.with_dir(self.p.default_of(self.block(s)), P::Facing, Dir::from_index((b & 7) as usize));
        self.add_moving(
            pos,
            Moving { moved, dir, extending: false, source: true, progress: 0.0, progress_o: 0.0, last_ticked: 0 },
        );
        self.update_neighbors_at(pos, self.p.t.moving_piston);
        self.update_neighbour_shapes(ms, pos, flag::CLIENTS, UPDATE_LIMIT);
        if sticky {
            let two = pos.offset_n(dir, 2);
            let ts = self.get(two);
            let mut piece = false;
            if self.is(ts, self.p.t.moving_piston)
                && let Some(m) = self.bes.moving(two)
                && m.dir == dir
                && m.extending
            {
                self.final_tick(two);
                piece = true;
            }
            if !piece {
                let pull = a == 1
                    && !self.is_air(ts)
                    && self.is_pushable(ts, two, dir.opposite(), false, dir)
                    && (self.push(ts) == Push::PushPull || self.is_piston(ts));
                if pull {
                    self.move_blocks(pos, dir, false, sticky);
                } else {
                    self.remove_block(pos.offset(dir), false);
                }
            }
        } else {
            self.remove_block(pos.offset(dir), false);
        }
        // RANDOM: `random.nextFloat() * 0.15F + 0.6F`, the sound's pitch.
        self.random.next_float();
        self.game_event_at(GameEvent::BlockDeactivate, pos, Context::state(ms));
        true
    }

    fn add_moving(&mut self, pos: Pos, m: Moving) {
        self.flush_chunks();
        self.bes.add(pos, Data::Moving(m), None, true);
        let cause = self.cause();
        if let Some(be) = self.bes.get_mut(pos) {
            be.cause = cause;
        }
    }

    /// `PistonBaseBlock.moveBlocks`.
    fn move_blocks(&mut self, piston: Pos, dir: Dir, extending: bool, sticky: bool) -> bool {
        let arm = piston.offset(dir);
        if !extending && self.is(self.get(arm), self.p.t.piston_head) {
            self.set_block(arm, self.air(), 276);
        }
        let mut r = self.resolver(piston, dir, extending);
        if !self.resolve(&mut r) {
            return false;
        }
        let shapes: Vec<StateId> = r.to_push.iter().map(|&p| self.get(p)).collect();
        let mut remaining: Vec<(Pos, StateId)> = r.to_push.iter().copied().zip(shapes.iter().copied()).collect();
        let order = java_hash_order(&r.to_push);
        let mut updated = Vec::with_capacity(r.to_push.len() + r.to_destroy.len());
        let push_dir = if extending { dir } else { dir.opposite() };
        for &p in r.to_destroy.iter().rev() {
            let s = self.get(p);
            // `dropResources`.
            self.drop_at(p, s);
            self.set_block(p, self.air(), flag::CLIENTS | flag::KNOWN_SHAPE);
            self.game_event_at(GameEvent::BlockDestroy, p, Context::state(s));
            updated.push(s);
        }
        let ms_plain = self.moving_state(dir, false);
        for i in (0..r.to_push.len()).rev() {
            let p = r.to_push[i];
            let bs = self.get(p);
            let to = p.offset(push_dir);
            remaining.retain(|(q, _)| *q != to);
            self.set_block(to, ms_plain, 324);
            self.add_moving(
                to,
                Moving {
                    moved: shapes[i],
                    dir,
                    extending,
                    source: false,
                    progress: 0.0,
                    progress_o: 0.0,
                    last_ticked: 0,
                },
            );
            updated.push(bs);
        }
        if extending {
            let head = self.p.with_dir(self.p.default_of(self.p.t.piston_head), P::Facing, dir);
            let head = self.p.with_text(head, P::Type, if sticky { "sticky" } else { "normal" });
            let ms = self.moving_state(dir, sticky);
            remaining.retain(|(q, _)| *q != arm);
            self.set_block(arm, ms, 324);
            self.add_moving(
                arm,
                Moving {
                    moved: head,
                    dir,
                    extending: true,
                    source: true,
                    progress: 0.0,
                    progress_o: 0.0,
                    last_ticked: 0,
                },
            );
        }
        let left: Vec<(Pos, StateId)> =
            order.iter().filter_map(|p| remaining.iter().find(|(q, _)| q == p).copied()).collect();
        let air = self.air();
        for &(p, _) in &left {
            self.set_block(p, air, flag::CLIENTS | flag::KNOWN_SHAPE | flag::MOVE_BY_PISTON);
        }
        for &(p, old) in &left {
            self.update_indirect_neighbour_shapes(old, p, flag::CLIENTS, UPDATE_LIMIT);
            self.update_neighbour_shapes(air, p, flag::CLIENTS, UPDATE_LIMIT);
            self.update_indirect_neighbour_shapes(air, p, flag::CLIENTS, UPDATE_LIMIT);
        }
        let orientation = self.initial_orientation(Some(push_dir), None);
        let mut idx = 0;
        for &p in r.to_destroy.iter().rev() {
            let s = updated[idx];
            idx += 1;
            self.affect_neighbors_after_removal(s, p, false);
            self.update_indirect_neighbour_shapes(s, p, flag::CLIENTS, UPDATE_LIMIT);
            self.update_neighbors_toward(p, self.block(s), orientation);
        }
        for i in (0..r.to_push.len()).rev() {
            let b = self.block(updated[idx]);
            idx += 1;
            self.update_neighbors_toward(r.to_push[i], b, orientation);
        }
        if extending {
            self.update_neighbors_toward(arm, self.p.t.piston_head, orientation);
        }
        true
    }

    /// `PistonMovingBlockEntity.finalTick`: lands a moving block at once.
    pub(crate) fn final_tick(&mut self, pos: Pos) {
        let Some(m) = self.bes.moving(pos).cloned() else { return };
        if m.progress_o >= 1.0 {
            return;
        }
        self.bes.remove(pos);
        if self.is(self.get(pos), self.p.t.moving_piston) {
            let new = if m.source { self.air() } else { self.update_from_neighbour_shapes(m.moved, pos) };
            self.set_block(pos, new, flag::ALL);
            let orientation = self.initial_orientation(Some(m.push_dir()), None);
            self.neighbor_changed(pos, self.block(new), orientation);
        }
    }

    /// `PistonMovingBlockEntity.tick`.
    pub(crate) fn tick_moving(&mut self, pos: Pos) {
        let time = self.time;
        let Some(Data::Moving(m)) = self.bes.get_mut(pos).map(|b| &mut b.data) else { return };
        m.last_ticked = time;
        m.progress_o = m.progress;
        if m.progress_o >= 1.0 {
            let (moved, push) = (m.moved, m.push_dir());
            self.bes.remove(pos);
            if self.is(self.get(pos), self.p.t.moving_piston) {
                let mut new = self.update_from_neighbour_shapes(moved, pos);
                if self.is_air(new) {
                    self.set_block(pos, moved, 340);
                    self.update_or_destroy(moved, new, pos, flag::ALL, UPDATE_LIMIT);
                } else {
                    if self.p.has(new, P::Waterlogged) && self.p.flag(new, P::Waterlogged) {
                        new = self.p.with_flag(new, P::Waterlogged, false);
                    }
                    self.set_block(pos, new, flag::ALL | flag::MOVE_BY_PISTON);
                    let orientation = self.initial_orientation(Some(push), None);
                    self.neighbor_changed(pos, self.block(new), orientation);
                }
            }
        } else {
            let next = m.progress + 0.5;
            self.push_entities(pos, next);
            if let Some(Data::Moving(m)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
                m.progress = next.min(1.0);
            }
        }
    }

    // Piston heads.

    pub(crate) fn head_fits_base(&self, head: StateId, base: StateId) -> bool {
        let sticky = self.p.text(head, P::Type) == "sticky";
        let want = if sticky { self.p.t.sticky_piston } else { self.p.t.piston };
        self.is(base, want)
            && self.p.flag(base, P::Extended)
            && self.p.dir(base, P::Facing) == self.p.dir(head, P::Facing)
    }

    pub(crate) fn head_can_survive(&self, s: StateId, pos: Pos) -> bool {
        let f = self.p.dir(s, P::Facing);
        let base = self.get(pos.offset(f.opposite()));
        self.head_fits_base(s, base) || (self.is(base, self.p.t.moving_piston) && self.p.dir(base, P::Facing) == f)
    }

    pub(crate) fn head_neighbor_changed(
        &mut self,
        s: StateId,
        pos: Pos,
        block: u32,
        orientation: Option<Orientation>,
    ) {
        if self.head_can_survive(s, pos) {
            let back = self.p.dir(s, P::Facing).opposite();
            self.neighbor_changed(pos.offset(back), block, orientation.map(|o| o.with_front(back)));
        }
    }

    pub(crate) fn head_after_removal(&mut self, s: StateId, pos: Pos) {
        let base = pos.offset(self.p.dir(s, P::Facing).opposite());
        if self.head_fits_base(s, self.get(base)) {
            self.destroy_block(base, true, UPDATE_LIMIT);
        }
    }
}

/// `PistonStructureResolver.reorderListAtCollision`.
fn reorder_at_collision(list: &mut Vec<Pos>, added: usize, collision: usize) {
    let head = list[..collision].to_vec();
    let last = list[list.len() - added..].to_vec();
    let middle = list[collision..list.len() - added].to_vec();
    list.clear();
    list.extend(head);
    list.extend(last);
    list.extend(middle);
}

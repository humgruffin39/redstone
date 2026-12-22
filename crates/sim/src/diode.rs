//! Repeaters, comparators, redstone torches and observers. Mirrors `DiodeBlock`, `RepeaterBlock`,
//! `ComparatorBlock`, `RedstoneTorchBlock`, `RedstoneWallTorchBlock` and `ObserverBlock`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::ticks::priority;
use crate::world::Data;
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Dir, Pos};

impl Sim {
    fn facing(&self, s: StateId) -> Dir {
        self.p.dir(s, P::Facing)
    }

    /// `DiodeBlock.canSurviveOn`.
    pub(crate) fn diode_can_survive_on(&self, below: Pos) -> bool {
        self.sturdy_pos(below, Dir::Up, Support::Rigid)
    }

    fn diode_delay(&self, s: StateId) -> i32 {
        if self.p.kind(s) == Kind::Repeater { self.p.int(s, P::Delay) * 2 } else { 2 }
    }

    /// `DiodeBlock.getInputSignal`, with the comparator's analog reading
    /// (`ComparatorBlock.getInputSignal`): through a conductor, the stronger of the block behind
    /// it and the one item frame there facing the same way.
    fn diode_input(&mut self, pos: Pos, s: StateId) -> i32 {
        let dir = self.facing(s);
        let t = pos.offset(dir);
        let mut input = self.signal(t, dir);
        if input < 15 {
            let ts = self.get(t);
            if self.is(ts, self.p.t.wire) {
                input = input.max(self.p.index(ts, P::Power) as i32);
            }
        }
        if self.p.kind(s) != Kind::Comparator {
            return input;
        }
        let ts = self.get(t);
        if self.p.has_flag(ts, flags::ANALOG) {
            self.unpack_for_analog(t);
            input = self.analog(ts, t, dir.opposite());
        } else if input < 15 && self.conductor_at(t) {
            let t2 = t.offset(dir);
            let ts2 = self.get(t2);
            let frame = self.item_frame_signal(dir, t2);
            if self.p.has_flag(ts2, flags::ANALOG) {
                self.unpack_for_analog(t2);
            }
            let block = self.p.has_flag(ts2, flags::ANALOG).then(|| self.analog(ts2, t2, dir.opposite()));
            if let Some(v) = frame.into_iter().chain(block).max() {
                input = v;
            }
        }
        input
    }

    /// `AbstractContainerMenu.getRedstoneSignalFromContainer` asks for each slot, so a comparator
    /// draws the loot table of a container that was never opened (both halves of a chest).
    fn unpack_for_analog(&mut self, pos: Pos) {
        // A detector rail reads the slots of the minecart on it.
        self.detector_unpack_loot(pos);
        // A shelf and a chiseled bookshelf have no table, and `CrafterBlockEntity
        // .getRedstoneSignal` reads its slots through `getItem` as the rest do.
        if self.bes.get(pos).is_none() {
            return;
        }
        if self.p.info(self.get(pos)).is_a("ChestBlock") {
            for half in self.chest_halves(pos, false).unwrap_or_default() {
                self.unpack_container_loot(half, None);
            }
        } else {
            self.unpack_container_loot(pos, None);
        }
    }

    /// `DiodeBlock.getAlternateSignal`: the stronger side input.
    fn diode_side(&self, pos: Pos, s: StateId) -> i32 {
        let dir = self.facing(s);
        let only_diodes = self.p.kind(s) == Kind::Repeater;
        let (cw, ccw) = (dir.clockwise(), dir.counter_clockwise());
        self.control_input_signal(pos.offset(cw), cw, only_diodes).max(self.control_input_signal(
            pos.offset(ccw),
            ccw,
            only_diodes,
        ))
    }

    pub(crate) fn repeater_locked(&self, pos: Pos, s: StateId) -> bool {
        self.p.kind(s) == Kind::Repeater && self.diode_side(pos, s) > 0
    }

    pub(crate) fn diode_should_turn_on(&mut self, pos: Pos, s: StateId) -> bool {
        let input = self.diode_input(pos, s);
        if self.p.kind(s) != Kind::Comparator {
            return input > 0;
        }
        if input == 0 {
            return false;
        }
        let side = self.diode_side(pos, s);
        input > side || (input == side && self.p.text(s, P::Mode) == "compare")
    }

    fn comparator_calculate(&mut self, pos: Pos, s: StateId) -> i32 {
        let input = self.diode_input(pos, s);
        if input == 0 {
            return 0;
        }
        let side = self.diode_side(pos, s);
        if side > input {
            0
        } else if self.p.text(s, P::Mode) == "subtract" {
            input - side
        } else {
            input
        }
    }

    fn should_prioritize(&self, pos: Pos, s: StateId) -> bool {
        let d = self.facing(s).opposite();
        let os = self.get(pos.offset(d));
        self.is_diode(os) && self.facing(os) != d
    }

    /// `DiodeBlock.updateNeighborsInFront`, and `ObserverBlock`'s, which sets no `up`.
    pub(crate) fn update_neighbors_in_front(&mut self, pos: Pos, s: StateId) {
        let dir = self.facing(s);
        let front = pos.offset(dir.opposite());
        let b = self.block(s);
        let up = (self.p.kind(s) != Kind::Observer).then_some(Dir::Up);
        let orientation = self.initial_orientation(Some(dir.opposite()), up);
        self.neighbor_changed(front, b, orientation);
        self.update_neighbors_except(front, b, dir, orientation);
    }

    pub(crate) fn diode_tick(&mut self, s: StateId, pos: Pos) {
        if self.p.kind(s) == Kind::Comparator {
            self.comparator_refresh(pos, s);
            return;
        }
        if self.repeater_locked(pos, s) {
            return;
        }
        let on = self.p.flag(s, P::Powered);
        let should = self.diode_should_turn_on(pos, s);
        if on && !should {
            self.set_block(pos, self.p.with_flag(s, P::Powered, false), flag::CLIENTS);
        } else if !on {
            self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::CLIENTS);
            if !should {
                self.schedule(pos, self.block(s), self.diode_delay(s), priority::VERY_HIGH);
            }
        }
    }

    pub(crate) fn diode_neighbor_changed(&mut self, s: StateId, pos: Pos) {
        if self.block(self.get(pos)) != self.block(s) {
            return;
        }
        if self.diode_can_survive_on(pos.below()) {
            self.diode_check_tick(pos, s);
        } else {
            self.drop_at(pos, s);
            self.remove_block(pos, false);
            for d in Dir::ALL {
                self.update_neighbors_at(pos.offset(d), self.block(s));
            }
        }
    }

    fn diode_check_tick(&mut self, pos: Pos, s: StateId) {
        let b = self.block(s);
        if self.p.kind(s) == Kind::Comparator {
            if !self.ticks.will_tick_this_tick(pos, b) {
                let out = self.comparator_calculate(pos, s);
                let old = self.comparator_output(pos);
                if out != old || self.p.flag(s, P::Powered) != self.diode_should_turn_on(pos, s) {
                    let pr = if self.should_prioritize(pos, s) { priority::HIGH } else { priority::NORMAL };
                    self.schedule(pos, b, 2, pr);
                }
            }
            return;
        }
        if self.repeater_locked(pos, s) {
            return;
        }
        let on = self.p.flag(s, P::Powered);
        let should = self.diode_should_turn_on(pos, s);
        if on != should && !self.ticks.will_tick_this_tick(pos, b) {
            let pr = if self.should_prioritize(pos, s) {
                priority::EXTREMELY_HIGH
            } else if on {
                priority::VERY_HIGH
            } else {
                priority::HIGH
            };
            self.schedule(pos, b, self.diode_delay(s), pr);
        }
    }

    /// `ComparatorBlock.refreshOutputState`.
    pub(crate) fn comparator_refresh(&mut self, pos: Pos, s: StateId) {
        let out = self.comparator_calculate(pos, s);
        let old = self.comparator_output(pos);
        if let Some(Data::Comparator { output }) = self.bes.get_mut(pos).map(|b| &mut b.data) {
            *output = out;
        }
        if old != out || self.p.text(s, P::Mode) == "compare" {
            let source_on = self.diode_should_turn_on(pos, s);
            let on = self.p.flag(s, P::Powered);
            if on && !source_on {
                self.set_block(pos, self.p.with_flag(s, P::Powered, false), flag::CLIENTS);
            } else if !on && source_on {
                self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::CLIENTS);
            }
            self.update_neighbors_in_front(pos, s);
        }
    }

    pub(crate) fn repeater_update_shape(&self, s: StateId, pos: Pos, dir: Dir, _ns: StateId) -> StateId {
        if dir == Dir::Down && !self.diode_can_survive_on(pos.below()) {
            self.air()
        } else if dir.axis() != self.facing(s).axis() {
            self.p.with_flag(s, P::Locked, self.repeater_locked(pos, s))
        } else {
            s
        }
    }

    /// `RepeaterBlock.useWithoutItem` and `ComparatorBlock.useWithoutItem`.
    pub(crate) fn diode_use(&mut self, s: StateId, pos: Pos) {
        if self.p.kind(s) == Kind::Repeater {
            self.set_block(pos, self.p.cycle(s, P::Delay), flag::ALL);
        } else {
            let s = self.p.cycle(s, P::Mode);
            self.set_block(pos, s, flag::CLIENTS);
            if self.block(self.get(pos)) == self.block(s) {
                self.comparator_refresh(pos, s);
            }
        }
    }

    /// `DiodeBlock.setPlacedBy`.
    pub(crate) fn diode_placed(&mut self, s: StateId, pos: Pos) {
        if self.diode_should_turn_on(pos, s) {
            self.schedule(pos, self.block(s), 1, priority::NORMAL);
        }
    }

    // Redstone torches.

    fn torch_powered(&self, s: StateId, pos: Pos) -> bool {
        if self.p.kind(s) == Kind::RedstoneWallTorch {
            let o = self.facing(s).opposite();
            self.has_signal(pos.offset(o), o)
        } else {
            self.has_signal(pos.below(), Dir::Down)
        }
    }

    pub(crate) fn torch_notify(&mut self, s: StateId, pos: Pos) {
        // `randomOrientation`, which `RedstoneWallTorchBlock` overrides.
        let front = (self.p.kind(s) == Kind::RedstoneWallTorch).then(|| self.facing(s).opposite());
        let orientation = self.initial_orientation(front, Some(Dir::Up));
        for d in Dir::ALL {
            self.update_neighbors_toward(pos.offset(d), self.block(s), orientation.map(|o| o.with_front(d)));
        }
    }

    fn toggled_too_often(&mut self, pos: Pos, add: bool) -> bool {
        if add {
            self.torch_toggles.push((pos, self.time));
        }
        self.torch_toggles.iter().filter(|(p, _)| *p == pos).count() >= 8
    }

    pub(crate) fn torch_tick(&mut self, s: StateId, pos: Pos) {
        let powered = self.torch_powered(s, pos);
        while self.torch_toggles.first().is_some_and(|&(_, when)| self.time - when > 60) {
            self.torch_toggles.remove(0);
        }
        if self.p.flag(s, P::Lit) {
            if powered {
                self.set_block(pos, self.p.with_flag(s, P::Lit, false), flag::ALL);
                if self.toggled_too_often(pos, true) {
                    let b = self.block(self.get(pos));
                    self.schedule(pos, b, 160, priority::NORMAL);
                }
            }
        } else if !powered && !self.toggled_too_often(pos, false) {
            self.set_block(pos, self.p.with_flag(s, P::Lit, true), flag::ALL);
        }
    }

    pub(crate) fn torch_neighbor_changed(&mut self, s: StateId, pos: Pos) {
        let b = self.block(s);
        if self.p.flag(s, P::Lit) == self.torch_powered(s, pos) && !self.ticks.will_tick_this_tick(pos, b) {
            self.schedule(pos, b, 2, priority::NORMAL);
        }
    }

    // Observers.

    pub(crate) fn observer_tick(&mut self, s: StateId, pos: Pos) {
        if self.p.flag(s, P::Powered) {
            self.set_block(pos, self.p.with_flag(s, P::Powered, false), flag::CLIENTS);
        } else {
            self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::CLIENTS);
            self.schedule(pos, self.block(s), 2, priority::NORMAL);
        }
        self.update_neighbors_in_front(pos, s);
    }

    pub(crate) fn observer_update_shape(&mut self, s: StateId, pos: Pos, dir: Dir) -> StateId {
        if self.facing(s) == dir && !self.p.flag(s, P::Powered) && !self.ticks.has(pos, self.block(s)) {
            self.schedule(pos, self.block(s), 2, priority::NORMAL);
        }
        s
    }

    pub(crate) fn observer_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        let b = self.block(s);
        if self.block(old) != b && self.p.flag(s, P::Powered) && !self.ticks.has(pos, b) {
            let off = self.p.with_flag(s, P::Powered, false);
            self.set_block(pos, off, flag::CLIENTS | flag::KNOWN_SHAPE);
            self.update_neighbors_in_front(pos, off);
        }
    }

    pub(crate) fn observer_after_removal(&mut self, s: StateId, pos: Pos) {
        if self.p.flag(s, P::Powered) && self.ticks.has(pos, self.block(s)) {
            self.update_neighbors_in_front(pos, self.p.with_flag(s, P::Powered, false));
        }
    }
}

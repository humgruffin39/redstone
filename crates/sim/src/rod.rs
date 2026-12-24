use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::ticks::priority;
use rdk_core::Pos;
use rdk_core::data::StateId;

const ACTIVATION_TICKS: i32 = 8;

impl Sim {
    /// The block the rod stands on is told.
    fn rod_update_neighbours(&mut self, s: StateId, pos: Pos) {
        let front = self.p.dir(s, P::Facing).opposite();
        let orientation = self.initial_orientation(Some(front), None);
        self.update_neighbors_toward(pos.offset(front), self.block(s), orientation);
    }

    pub(crate) fn rod_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        let b = self.block(s);
        if self.block(old) != b && self.p.flag(s, P::Powered) && !self.ticks.has(pos, b) {
            self.schedule(pos, b, ACTIVATION_TICKS, priority::NORMAL);
        }
    }

    pub(crate) fn rod_on_lightning_strike(&mut self, s: StateId, pos: Pos) {
        self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::ALL);
        self.rod_update_neighbours(s, pos);
        self.schedule(pos, self.block(s), ACTIVATION_TICKS, priority::NORMAL);
    }

    pub(crate) fn rod_tick(&mut self, s: StateId, pos: Pos) {
        self.set_block(pos, self.p.with_flag(s, P::Powered, false), flag::ALL);
        self.rod_update_neighbours(s, pos);
    }

    pub(crate) fn rod_after_removal(&mut self, s: StateId, pos: Pos) {
        if self.p.flag(s, P::Powered) {
            self.rod_update_neighbours(s, pos);
        }
    }
}

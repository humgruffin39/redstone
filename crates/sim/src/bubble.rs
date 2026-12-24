use crate::Sim;
use crate::blocks::{Kind, P};
use crate::fluids::{Fluid, FluidKind};
use crate::level::flag;
use crate::ticks::priority;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

const PUSH_UP: &str = "minecraft:enables_bubble_column_push_up";
const DRAG_DOWN: &str = "minecraft:enables_bubble_column_drag_down";
const STILL_WATER: Fluid = Fluid { kind: FluidKind::Water, source: true, amount: 8, falling: false };

impl Sim {
    /// The `bubble_column_can_occupy` tag holds only still water.
    fn bubble_fluid(&self, s: StateId) -> bool {
        self.fluid(s).is_some_and(|f| f.kind == FluidKind::Water && f.source && f.amount >= 8)
    }

    fn holds_bubbles(&self, s: StateId) -> bool {
        self.p.kind(s) == Kind::Liquid && self.bubble_fluid(s)
    }

    fn bubble_can_occupy(&self, s: StateId) -> bool {
        self.p.kind(s) == Kind::BubbleColumn || self.holds_bubbles(s)
    }

    fn makes_bubbles(&self, below: StateId) -> bool {
        let info = self.p.info(below);
        info.has_tag(PUSH_UP) || info.has_tag(DRAG_DOWN)
    }

    fn column_state(&self, below: StateId, occupy: StateId) -> StateId {
        if self.p.kind(below) == Kind::BubbleColumn {
            return below;
        }
        let info = self.p.info(below);
        let column = self.p.default_of(self.p.t.bubble_column);
        if info.has_tag(PUSH_UP) {
            self.p.with_flag(column, P::Drag, false)
        } else if info.has_tag(DRAG_DOWN) {
            self.p.with_flag(column, P::Drag, true)
        } else if self.p.kind(occupy) == Kind::BubbleColumn {
            self.p.default_of(self.p.t.water)
        } else {
            occupy
        }
    }

    pub(crate) fn update_bubble_column(&mut self, pos: Pos) {
        let occupy = self.get(pos);
        if !self.bubble_can_occupy(occupy) {
            return;
        }
        let column = self.column_state(self.get(pos.below()), occupy);
        self.set_block(pos, column, flag::CLIENTS);
        let mut p = pos.above();
        while self.bubble_can_occupy(self.get(p)) {
            if !self.set_block(p, column, flag::CLIENTS) {
                return;
            }
            p = p.above();
        }
    }

    pub(crate) fn liquid_bubbles(&mut self, s: StateId, pos: Pos, below: StateId) {
        if self.holds_bubbles(s) && self.makes_bubbles(below) {
            self.schedule(pos, self.block(s), 20, priority::NORMAL);
        }
    }

    pub(crate) fn bubble_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) {
        self.schedule_fluid(pos, STILL_WATER, 5);
        let below = self.get(pos.below());
        let survives = self.p.kind(below) == Kind::BubbleColumn || self.makes_bubbles(below);
        if !survives
            || dir == Dir::Down
            || dir == Dir::Up && self.p.kind(ns) != Kind::BubbleColumn && self.bubble_can_occupy(ns)
        {
            self.schedule(pos, self.block(s), 5, priority::NORMAL);
        }
    }

    /// Only blocks the entity's final box meets count.
    pub(crate) fn bubble_inside(&mut self, i: usize, s: StateId, pos: Pos, precise: bool) {
        if !precise {
            return;
        }
        // The game asks the block above for its shape at the column's own position, so a moving
        // piston there, whose shape lives in its block entity, counts as empty.
        let above = self.get(pos.above());
        let open = self.p.data.boxes(above).is_empty() && self.fluid(above).is_none();
        let drag = self.p.flag(s, P::Drag);
        if let Some(pushed) = self.projectile_bubble(i, open, drag) {
            if pushed && open {
                self.bubble_column_particles();
            }
            return;
        }
        if open && matches!(self.entities[i].kind, crate::entity::EntityKind::Boat(_)) {
            self.boat_above_bubble(i, drag);
            return;
        }
        if self.is_flying(i) {
            return;
        }
        if self.can_simulate_movement(i) {
            let v = &mut self.entities[i].vel;
            v[1] = match (open, drag) {
                (true, true) => (-0.9f64).max(v[1] - 0.03),
                (true, false) => 1.8f64.min(v[1] + 0.1),
                (false, true) => (-0.3f64).max(v[1] - 0.03),
                (false, false) => 0.7f64.min(v[1] + 0.06),
            };
        }
        if open {
            self.bubble_column_particles();
        } else {
            self.entities[i].fall_distance = 0.0;
        }
    }

    fn bubble_column_particles(&mut self) {
        for _ in 0..2 {
            // Two coordinates of a splash, then two of a bubble.
            self.random.next_double();
            self.random.next_double();
            self.random.next_double();
            self.random.next_double();
        }
    }
}

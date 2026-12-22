//! Tripwire and tripwire hooks: `TripWireBlock` and `TripWireHookBlock`.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent};
use rdk_core::Dir;
use rdk_core::Pos;
use rdk_core::data::StateId;

/// How far a hook looks along its wire.
const REACH: i32 = 42;

impl Sim {
    fn flag_named(&self, s: StateId, name: &str) -> bool {
        self.p.data.get(s, name) == Some("true")
    }

    /// `trySetValue` for a true or false property; a state without it stays as it is.
    fn with_named(&self, s: StateId, name: &str, v: bool) -> StateId {
        self.p.data.with(s, name, if v { "true" } else { "false" })
    }

    pub(crate) fn is_hook(&self, s: StateId) -> bool {
        self.p.info(s).id == "minecraft:tripwire_hook"
    }

    pub(crate) fn is_tripwire(&self, s: StateId) -> bool {
        self.p.info(s).id == "minecraft:tripwire"
    }

    /// `TripWireBlock.shouldConnectTo`.
    pub(crate) fn tripwire_connects(&self, ns: StateId, dir: Dir) -> bool {
        if self.is_hook(ns) { self.p.dir(ns, P::Facing) == dir.opposite() } else { self.is_tripwire(ns) }
    }

    /// `TripWireBlock.updateSource`: the hooks to the south and west recount the wire.
    pub(crate) fn tripwire_update_source(&mut self, pos: Pos, s: StateId) {
        for d in [Dir::South, Dir::West] {
            for i in 1..REACH {
                let at = pos.offset_n(d, i);
                let b = self.get(at);
                if self.is_hook(b) {
                    if self.p.dir(b, P::Facing) == d.opposite() {
                        self.hook_calculate(at, b, false, true, i, Some(s));
                    }
                    break;
                }
                if !self.is_tripwire(b) {
                    break;
                }
            }
        }
    }

    /// `TripWireBlock.checkPressed`, with whether anything that sets it off is in it.
    pub(crate) fn tripwire_check(&mut self, pos: Pos, pressed: bool) {
        let s = self.get(pos);
        let was = self.p.flag(s, P::Powered);
        if pressed != was {
            let s = self.p.with_flag(s, P::Powered, pressed);
            self.set_block(pos, s, flag::ALL);
            self.tripwire_update_source(pos, s);
        }
        let b = self.block(s);
        if pressed {
            self.schedule(pos, b, 10, priority::NORMAL);
        } else if was {
            self.schedule(pos, b, 1, priority::NORMAL);
        }
    }

    /// The wire's shape, where it feels entities.
    pub(crate) fn tripwire_box(&self, s: StateId, pos: Pos) -> [f64; 6] {
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let (lo, hi) = if self.flag_named(s, "attached") { (1.0, 2.5) } else { (0.0, 8.0) };
        [x, y + lo / 16.0, z, x + 1.0, y + hi / 16.0, z + 1.0]
    }

    /// `TripWireBlock.tick`.
    pub(crate) fn tripwire_tick(&mut self, pos: Pos) {
        let s = self.get(pos);
        if self.p.flag(s, P::Powered) {
            let area = self.tripwire_box(s, pos);
            // `Level.getEntities(null, box)` passes spectators by.
            let found = self.entities_in(&area, |e| !crate::entity::ignores_block_triggers(e));
            let pressed = found.into_iter().any(|i| !self.is_spectator(i));
            self.tripwire_check(pos, pressed);
        }
    }

    /// `TripWireHookBlock.calculateState`.
    pub(crate) fn hook_calculate(
        &mut self,
        pos: Pos,
        s: StateId,
        destroyed: bool,
        can_update: bool,
        wire_source: i32,
        wire_source_state: Option<StateId>,
    ) {
        let facing = self.p.dir(s, P::Facing);
        let was_attached = self.flag_named(s, "attached");
        let was_powered = self.p.flag(s, P::Powered);
        let block = self.block(s);
        let mut attached = !destroyed;
        let mut powered = false;
        let mut receiver = 0;
        let mut wires: [Option<StateId>; REACH as usize] = [None; REACH as usize];
        for i in 1..REACH {
            let at = pos.offset_n(facing, i);
            let mut w = self.get(at);
            if self.is_hook(w) {
                if self.p.dir(w, P::Facing) == facing.opposite() {
                    receiver = i;
                }
                break;
            }
            if !self.is_tripwire(w) && i != wire_source {
                attached = false;
            } else {
                if i == wire_source {
                    w = wire_source_state.unwrap_or(w);
                }
                let armed = !self.flag_named(w, "disarmed");
                powered |= armed && self.p.flag(w, P::Powered);
                wires[i as usize] = Some(w);
                if i == wire_source {
                    self.schedule(pos, block, 10, priority::NORMAL);
                    attached &= armed;
                }
            }
        }
        attached &= receiver > 1;
        powered &= attached;
        let default = self.p.data.blocks[block as usize].default_state;
        let new = self.p.with_flag(self.with_named(default, "attached", attached), P::Powered, powered);
        if receiver > 0 {
            let at = pos.offset_n(facing, receiver);
            let opposite = facing.opposite();
            self.set_block(at, self.p.with_dir(new, P::Facing, opposite), flag::ALL);
            self.hook_notify(block, at, opposite);
            if !self.is_hook(self.get(pos)) {
                self.hook_on_removed(new, pos);
                return;
            }
            self.hook_emit_state(at, attached, powered, was_attached, was_powered);
        }
        self.hook_emit_state(pos, attached, powered, was_attached, was_powered);
        if !destroyed {
            self.set_block(pos, self.p.with_dir(new, P::Facing, facing), flag::ALL);
            if can_update {
                self.hook_notify(block, pos, facing);
            }
        }
        if was_attached != attached {
            for i in 1..receiver {
                let at = pos.offset_n(facing, i);
                if let Some(w) = wires[i as usize] {
                    let now = self.get(at);
                    if self.is_tripwire(now) || self.is_hook(now) {
                        let w = self.with_named(w, "attached", attached);
                        self.set_block(at, w, flag::ALL);
                    }
                }
            }
        }
    }

    /// `TripWireHookBlock.emitState`: a sound and a game event for what changed.
    fn hook_emit_state(&mut self, pos: Pos, attached: bool, powered: bool, was_attached: bool, was_powered: bool) {
        let event = if powered && !was_powered {
            GameEvent::BlockActivate
        } else if !powered && was_powered {
            GameEvent::BlockDeactivate
        } else if attached && !was_attached {
            GameEvent::BlockAttach
        } else if !attached && was_attached {
            // RANDOM: `1.2F / (level.getRandom().nextFloat() * 0.2F + 0.9F)`, the sound's pitch.
            self.random.next_float();
            GameEvent::BlockDetach
        } else {
            return;
        };
        self.game_event_at(event, pos, Context::default());
    }

    /// `TripWireHookBlock.notifyNeighbors`: around the hook, then around the block it hangs on.
    pub(crate) fn hook_notify(&mut self, block: u32, pos: Pos, facing: Dir) {
        let front = facing.opposite();
        let orientation = self.initial_orientation(Some(front), Some(Dir::Up));
        self.update_neighbors_toward(pos, block, orientation);
        self.update_neighbors_toward(pos.offset(front), block, orientation);
    }

    /// `TripWireHookBlock.onRemoved`.
    pub(crate) fn hook_on_removed(&mut self, s: StateId, pos: Pos) {
        let attached = self.flag_named(s, "attached");
        let powered = self.p.flag(s, P::Powered);
        if attached || powered {
            self.hook_calculate(pos, s, true, false, -1, None);
        }
        if powered {
            self.hook_notify(self.block(s), pos, self.p.dir(s, P::Facing));
        }
    }
}

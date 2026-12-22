//! Shelves, which link up with powered shelves beside them facing the same way, up to three in a
//! row, as `SideChainPartBlock` does.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::vibration::{Context, GameEvent};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::collections::HashMap;

/// `ShelfBlock.getMaxChainLength`.
const MAX_CHAIN: usize = 3;

/// `SideChainPart`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Unconnected,
    Right,
    Center,
    Left,
}

impl Part {
    fn of(name: &str) -> Part {
        match name {
            "right" => Part::Right,
            "center" => Part::Center,
            "left" => Part::Left,
            _ => Part::Unconnected,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Part::Unconnected => "unconnected",
            Part::Right => "right",
            Part::Center => "center",
            Part::Left => "left",
        }
    }

    fn connected(self) -> bool {
        self != Part::Unconnected
    }

    fn towards(self, end: Part) -> bool {
        self == Part::Center || self == end
    }

    fn chain_end(self) -> bool {
        self != Part::Center
    }

    fn to_right(self) -> Part {
        match self {
            Part::Unconnected | Part::Left => Part::Left,
            _ => Part::Center,
        }
    }

    fn to_left(self) -> Part {
        match self {
            Part::Unconnected | Part::Right => Part::Right,
            _ => Part::Center,
        }
    }

    fn off_right(self) -> Part {
        match self {
            Part::Unconnected | Part::Left => Part::Unconnected,
            _ => Part::Right,
        }
    }

    fn off_left(self) -> Part {
        match self {
            Part::Unconnected | Part::Right => Part::Unconnected,
            _ => Part::Left,
        }
    }
}

/// `SideChainPartBlock.Neighbors`: the shelves to each side, each read once and remembered.
struct Neighbors {
    facing: Dir,
    center: Pos,
    cache: HashMap<Pos, Option<Part>>,
}

impl Neighbors {
    fn new(facing: Dir, center: Pos) -> Self {
        Neighbors { facing, center, cache: HashMap::new() }
    }

    fn at(&mut self, sim: &Sim, d: Dir, steps: i32) -> (Pos, Option<Part>) {
        let mut p = self.center;
        for _ in 0..steps {
            p = p.offset(d);
        }
        let facing = self.facing;
        let part = *self.cache.entry(p).or_insert_with(|| {
            let s = sim.get(p);
            (sim.shelf_connectable(s) && sim.p.dir(s, P::Facing) == facing).then(|| sim.chain_part(s))
        });
        (p, part)
    }

    fn left(&mut self, sim: &Sim, steps: i32) -> (Pos, Option<Part>) {
        self.at(sim, self.facing.clockwise(), steps)
    }

    fn right(&mut self, sim: &Sim, steps: i32) -> (Pos, Option<Part>) {
        self.at(sim, self.facing.counter_clockwise(), steps)
    }
}

impl Sim {
    /// `ShelfBlock.isConnectable`: a powered wooden shelf.
    fn shelf_connectable(&self, s: StateId) -> bool {
        self.p.kind(s) == Kind::Shelf
            && self.p.info(s).has_tag("minecraft:wooden_shelves")
            && self.p.has(s, P::Powered)
            && self.p.flag(s, P::Powered)
    }

    fn chain_part(&self, s: StateId) -> Part {
        Part::of(self.p.text(s, P::SideChain))
    }

    /// `SideChainPartBlock.setPart`.
    fn set_part(&mut self, pos: Pos, part: Part) {
        let s = self.get(pos);
        if self.p.has(s, P::SideChain) && self.chain_part(s) != part {
            self.set_block(pos, self.p.with_text(s, P::SideChain, part.name()), flag::ALL);
        }
    }

    /// `SideChainPartBlock.getAllBlocksConnectedTo`, counted.
    fn chain_length(&self, pos: Pos) -> usize {
        self.shelf_chain(pos).len()
    }

    /// `SideChainPartBlock.getAllBlocksConnectedTo`, from the left end to the right.
    fn shelf_chain(&self, pos: Pos) -> Vec<Pos> {
        let s = self.get(pos);
        if !self.shelf_connectable(s) {
            return Vec::new();
        }
        let mut n = Neighbors::new(self.p.dir(s, P::Facing), pos);
        let mut chain = vec![pos];
        for (left, end) in [(true, Part::Left), (false, Part::Right)] {
            for steps in 1..MAX_CHAIN as i32 {
                let (at, part) = if left { n.left(self, steps) } else { n.right(self, steps) };
                if part.is_some_and(|p| p.towards(end)) {
                    chain.insert(if left { 0 } else { chain.len() }, at);
                }
                if part.is_none_or(|p| p.chain_end()) {
                    break;
                }
            }
        }
        chain
    }

    /// `ShelfBlock.swapHotbar`: the row of shelves swaps its slots with the right end of player
    /// `i`'s hotbar. Returns whether anything moved.
    pub(crate) fn shelf_swap_hotbar(&mut self, pos: Pos, i: usize) -> bool {
        let chain = self.shelf_chain(pos);
        let mut any = false;
        for (part, &at) in chain.iter().enumerate() {
            if self.bes.get(at).is_none() {
                continue;
            }
            for slot in 0..3 {
                let inv = 9 - (chain.len() - part) * 3 + slot;
                let placed = self.inv_get(i, inv).filter(|s| s.count > 0);
                let there = self.slot_item(at, slot as i32).and_then(|t| self.stack_from_nbt(&t));
                self.put_in_slot(at, slot as i32, placed.as_ref());
                self.inv_set(i, inv, there.clone());
                any |= placed.is_some() || there.is_some();
            }
            self.block_entity_changed(at);
            self.game_event_at(GameEvent::EntityInteract, at, Context::state(self.get(at)));
        }
        any
    }

    /// `ShelfBlock.neighborChanged`.
    pub(crate) fn shelf_neighbor_changed(&mut self, s: StateId, pos: Pos) {
        let signal = self.has_neighbor_signal(pos);
        if self.p.flag(s, P::Powered) != signal {
            let mut n = self.p.with_flag(s, P::Powered, signal);
            if !signal {
                n = self.p.with_text(n, P::SideChain, Part::Unconnected.name());
            }
            self.set_block(pos, n, flag::ALL);
            let event = if signal { GameEvent::BlockActivate } else { GameEvent::BlockDeactivate };
            self.game_event_at(event, pos, Context::state(n));
        }
    }

    /// `ShelfBlock.onPlace`.
    pub(crate) fn shelf_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        if self.p.flag(s, P::Powered) {
            self.shelf_powering_up(s, pos, old);
        } else {
            self.shelf_powering_down(s, pos);
        }
    }

    /// `SideChainPartBlock.updateNeighborsAfterPoweringDown`.
    pub(crate) fn shelf_powering_down(&mut self, s: StateId, pos: Pos) {
        let mut n = Neighbors::new(self.p.dir(s, P::Facing), pos);
        let (lp, left) = n.left(self, 1);
        let (rp, right) = n.right(self, 1);
        if let Some(part) = left {
            self.set_part(lp, part.off_right());
        }
        if let Some(part) = right {
            self.set_part(rp, part.off_left());
        }
    }

    /// `SideChainPartBlock.updateSelfAndNeighborsOnPoweringUp`.
    fn shelf_powering_up(&mut self, s: StateId, pos: Pos, old: StateId) {
        if !self.shelf_connectable(s) {
            return;
        }
        let updated_by_neighbor =
            self.chain_part(s).connected() || (self.shelf_connectable(old) && self.chain_part(old).connected());
        if updated_by_neighbor {
            return;
        }
        let mut n = Neighbors::new(self.p.dir(s, P::Facing), pos);
        let (lp, left) = n.left(self, 1);
        let (rp, right) = n.right(self, 1);
        let on_left = if left.is_some() { self.chain_length(lp) } else { 0 };
        let on_right = if right.is_some() { self.chain_length(rp) } else { 0 };
        let can = |more: usize, len: usize| more > 0 && len + more <= MAX_CHAIN;
        let mut me = Part::Unconnected;
        let mut len = 1;
        if can(on_left, len) {
            me = me.to_left();
            if let Some(part) = left {
                self.set_part(lp, part.to_right());
            }
            len += on_left;
        }
        if can(on_right, len) {
            me = me.to_right();
            if let Some(part) = right {
                self.set_part(rp, part.to_left());
            }
        }
        self.set_part(pos, me);
    }
}

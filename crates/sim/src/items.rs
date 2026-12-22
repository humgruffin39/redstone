//! Items moving between containers: hoppers pushing and pulling, droppers dropping into
//! containers and crafters keeping their crafting state. Mirrors `HopperBlockEntity`,
//! `DropperBlock.dispenseFrom` and the container classes' slot rules.

use crate::Sim;
use crate::blocks::P;
use crate::kept::Kept;
use crate::level::flag;
use crate::loot::{component, set_component};
use crate::meter::Work;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{Data, Inventory, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::recipes::RecipeKind;
use rdk_core::{Dir, Pos};
use std::borrow::Cow;
use std::collections::HashMap;

/// The slot rules of a container block entity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Rules {
    Plain,
    Hopper,
    Shulker,
    Furnace,
    Crafter,
    Brewing,
}

/// A container as `HopperBlockEntity.getContainerAt` finds it: one block entity, or the two
/// halves of a double chest, first then second.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cont {
    One(Pos, Rules),
    Two(Pos, Pos),
    /// `ComposterBlock.getContainer`, which has no block entity: what it takes depends on its level.
    Composter(Pos, Compost),
    /// A chest or hopper minecart (`AbstractMinecartContainer`), by its index among the entities.
    /// Its `setChanged` does nothing.
    Cart(usize),
    /// A bookshelf, jukebox, decorated pot or shelf.
    Kept(Pos, Kept),
}

/// The three containers a composter gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Compost {
    /// Below level 7: takes one compostable item from above.
    Input,
    /// Level 7, waiting to turn into bone meal: takes and gives nothing.
    Full,
    /// Level 8: gives one bone meal downward.
    Output,
}

/// The bone meal a full composter gives.
fn bone_meal() -> &'static Stack {
    static B: std::sync::OnceLock<Stack> = std::sync::OnceLock::new();
    B.get_or_init(|| Stack { item: "minecraft:bone_meal".into(), count: 1, max: 64, components: None })
}

/// The cells of a three by three crafting grid.
pub(crate) type Grid = [Option<rdk_core::recipes::Cell>; 9];

pub(crate) fn grid_cells(items: &[Option<Stack>]) -> Grid {
    std::array::from_fn(|i| {
        let st = items.get(i).cloned().flatten()?;
        Some(rdk_core::recipes::Cell { item: st.item, components: st.components })
    })
}

fn slot_rules(c: Cont) -> Rules {
    match c {
        Cont::One(_, r) => r,
        Cont::Two(..) | Cont::Composter(..) | Cont::Cart(_) | Cont::Kept(..) => Rules::Plain,
    }
}

const HOPPER_SIZE: usize = 5;
const MOVE_ITEM_SPEED: i32 = 8;

impl Sim {
    fn inv(&self, pos: Pos) -> Option<&Inventory> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Container(inv)) => Some(inv),
            _ => None,
        }
    }

    fn inv_mut(&mut self, pos: Pos) -> Option<&mut Inventory> {
        match self.bes.get_mut(pos).map(|b| &mut b.data) {
            Some(Data::Container(inv)) => Some(inv),
            _ => None,
        }
    }

    /// `HopperBlockEntity.getContainerAt(level, pos)`: the block's container, or else a container
    /// minecart in the block.
    fn container_at(&mut self, pos: Pos) -> Option<Cont> {
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        self.container_at_point(pos, c)
    }

    /// `HopperBlockEntity.getContainerAt(level, pos, state, x, y, z)`: the block's container, or
    /// else a container minecart in the block-sized box around the point.
    pub(crate) fn container_at_point(&mut self, pos: Pos, at: [f64; 3]) -> Option<Cont> {
        let s = self.get(pos);
        let info = self.p.info(s);
        if info.is_a("ComposterBlock") {
            let mode = match self.p.index(s, P::Level) {
                8 => Compost::Output,
                7 => Compost::Full,
                _ => Compost::Input,
            };
            return Some(Cont::Composter(pos, mode));
        }
        let rules = if info.is_a("HopperBlock") {
            Rules::Hopper
        } else if info.is_a("ShulkerBoxBlock") {
            Rules::Shulker
        } else if info.is_a("AbstractFurnaceBlock") {
            Rules::Furnace
        } else if info.is_a("CrafterBlock") {
            Rules::Crafter
        } else if info.is_a("BrewingStandBlock") {
            Rules::Brewing
        } else if ["ChestBlock", "BarrelBlock", "DispenserBlock"].iter().any(|c| info.is_a(c)) {
            Rules::Plain
        } else {
            if let Some(k) = Kept::of(info)
                && self.bes.get(pos).is_some()
            {
                return Some(Cont::Kept(pos, k));
            }
            return self.entity_container_at(pos, at).map(Cont::Cart);
        };
        self.inv(pos)?;
        if info.is_a("ChestBlock") && self.p.has(s, P::Type) {
            let ty = self.p.text(s, P::Type);
            if ty != "single" {
                let f = self.p.dir(s, P::Facing);
                let other = pos.offset(if ty == "left" { f.clockwise() } else { f.counter_clockwise() });
                let os = self.get(other);
                if self.block(os) == self.block(s)
                    && self.p.text(os, P::Type) != "single"
                    && self.p.text(os, P::Type) != ty
                    && self.p.dir(os, P::Facing) == f
                    && self.inv(other).is_some()
                {
                    return Some(if ty == "right" { Cont::Two(pos, other) } else { Cont::Two(other, pos) });
                }
            }
        }
        Some(Cont::One(pos, rules))
    }

    pub(crate) fn size(&self, c: Cont) -> usize {
        match c {
            Cont::Cart(i) => self.cart_inv(i).map_or(0, |inv| inv.items.len()),
            Cont::One(p, _) => self.inv(p).map_or(0, |i| i.items.len()),
            Cont::Two(a, b) => self.size(Cont::One(a, Rules::Plain)) + self.size(Cont::One(b, Rules::Plain)),
            Cont::Composter(_, m) => (m != Compost::Full) as usize,
            Cont::Kept(_, k) => k.size(),
        }
    }

    /// The position of the block entity behind a container slot.
    pub(crate) fn container_part(&self, c: Cont, slot: usize) -> Pos {
        self.locate(c, slot).0
    }

    /// `CrafterBlockEntity.isSlotDisabled`.
    pub(crate) fn crafter_slot_disabled(&self, pos: Pos, slot: usize) -> bool {
        self.inv(pos).is_some_and(|inv| inv.disabled & (1 << slot) != 0)
    }

    /// The block entity and slot behind a container slot.
    fn locate(&self, c: Cont, slot: usize) -> (Pos, usize) {
        match c {
            Cont::One(p, _) | Cont::Composter(p, _) | Cont::Kept(p, _) => (p, slot),
            Cont::Cart(_) => unreachable!("a minecart's slots are not in a block entity"),
            Cont::Two(a, b) => {
                let n = self.inv(a).map_or(0, |i| i.items.len());
                if slot < n { (a, slot) } else { (b, slot - n) }
            }
        }
    }

    pub(crate) fn item(&self, c: Cont, slot: usize) -> Option<Cow<'_, Stack>> {
        if let Cont::Composter(_, m) = c {
            return (m == Compost::Output && slot == 0).then(|| Cow::Borrowed(bone_meal()));
        }
        if let Cont::Cart(i) = c {
            return self.cart_inv(i)?.items.get(slot)?.as_ref().map(Cow::Borrowed);
        }
        if let Cont::Kept(p, k) = c {
            return self.kept_item(p, k, slot).map(Cow::Owned);
        }
        let (p, i) = self.locate(c, slot);
        self.inv(p)?.items.get(i)?.as_ref().map(Cow::Borrowed)
    }

    pub(crate) fn put_stack(&mut self, c: Cont, slot: usize, st: Option<Stack>) {
        if let Cont::Cart(i) = c {
            if let Some(inv) = self.cart_inv_mut(i) {
                inv.items[slot] = st.filter(|s| s.count > 0);
            }
            return;
        }
        if let Cont::Kept(p, k) = c {
            self.kept_put(p, k, slot, st.filter(|s| s.count > 0).as_ref());
            return;
        }
        let (p, i) = self.locate(c, slot);
        if let Some(inv) = self.inv_mut(p) {
            inv.items[i] = st.filter(|s| s.count > 0);
        }
    }

    fn is_empty(&self, c: Cont) -> bool {
        (0..self.size(c)).all(|i| self.item(c, i).is_none())
    }

    /// `WorldlyContainer.getSlotsForFace`, or every slot for other containers.
    fn slots_for(&self, c: Cont, face: Dir) -> Vec<usize> {
        if let Cont::Composter(_, m) = c {
            let open = matches!((m, face), (Compost::Input, Dir::Up) | (Compost::Output, Dir::Down));
            return if open { vec![0] } else { Vec::new() };
        }
        match slot_rules(c) {
            Rules::Furnace => match face {
                Dir::Down => vec![2, 1],
                Dir::Up => vec![0],
                _ => vec![1],
            },
            Rules::Brewing => match face {
                Dir::Up => vec![3],
                Dir::Down => vec![0, 1, 2, 3],
                _ => vec![0, 1, 2, 4],
            },
            _ => (0..self.size(c)).collect(),
        }
    }

    fn worldly(c: Cont) -> bool {
        matches!(c, Cont::Composter(..)) || matches!(slot_rules(c), Rules::Furnace | Rules::Shulker | Rules::Brewing)
    }

    /// The loot tables `RandomizableContainerBlockEntity.getItem` draws as
    /// `HopperBlockEntity.isFullContainer` reads slot after slot, up to one with room.
    fn unpack_until_room(&mut self, c: Cont, face: Dir) {
        let halves = match c {
            Cont::One(p, _) => vec![p],
            Cont::Two(a, b) => vec![a, b],
            Cont::Kept(p, _) => return self.unpack_container_loot(p, None),
            _ => return,
        };
        for (n, p) in halves.into_iter().enumerate() {
            self.unpack_container_loot(p, None);
            let one = Cont::One(p, if n == 0 { slot_rules(c) } else { Rules::Plain });
            if !self.is_full(one, face) {
                return;
            }
        }
    }

    /// `HopperBlockEntity.isFullContainer`.
    fn is_full(&self, c: Cont, face: Dir) -> bool {
        self.slots_for(c, face).into_iter().all(|i| self.item(c, i).is_some_and(|st| st.count >= st.max))
    }

    /// `Container.canPlaceItem`, then `canPlaceItemThroughFace` for sided containers.
    pub(crate) fn can_place(&self, c: Cont, st: &Stack, slot: usize) -> bool {
        if let Cont::Composter(_, m) = c {
            return m == Compost::Input && self.p.data.item(&st.item).is_some_and(|i| i.compost.is_some());
        }
        if let Cont::Kept(p, k) = c {
            return self.kept_can_place(p, k, slot, st);
        }
        match slot_rules(c) {
            Rules::Furnace => match slot {
                2 => false,
                1 => {
                    let info = self.p.data.item(&st.item);
                    info.is_some_and(|i| i.fuel)
                        || (st.item == "minecraft:bucket"
                            && self.item(c, 1).is_none_or(|f| f.item != "minecraft:bucket"))
                }
                _ => true,
            },
            Rules::Shulker => {
                let block = self.p.data.item(&st.item).and_then(|i| i.block.clone());
                !block.and_then(|b| self.p.data.block(&b)).is_some_and(|b| b.is_a("ShulkerBoxBlock"))
            }
            Rules::Crafter => {
                let Cont::One(p, _) = c else { return true };
                let Some(inv) = self.inv(p) else { return false };
                if inv.disabled & (1 << slot) != 0 {
                    return false;
                }
                match &inv.items[slot] {
                    None => true,
                    Some(cur) if cur.count >= cur.max => false,
                    Some(cur) => !(slot + 1..9).any(|i| {
                        inv.disabled & (1 << i) == 0
                            && inv.items[i].as_ref().is_none_or(|o| o.count < cur.count && o.same_kind(cur))
                    }),
                }
            }
            Rules::Brewing => match slot {
                4 => self.p.data.item(&st.item).is_some_and(|i| i.brewing_fuel.is_some()),
                3 => self.p.data.brewing_reagent(&st.item),
                _ => self.p.data.brewing_input(&st.item) && self.item(c, slot).is_none(),
            },
            Rules::Plain | Rules::Hopper => true,
        }
    }

    /// `Container.canTakeItem`: a bookshelf gives a book only to a container with room for it, and
    /// a jukebox its record only to one with an empty slot.
    fn gives_to(&self, from: Cont, into: Cont, st: &Stack) -> bool {
        let Cont::Kept(_, k @ (Kept::Books | Kept::Record)) = from else { return true };
        (0..self.size(into)).any(|i| match self.item(into, i) {
            None => true,
            Some(to) => k == Kept::Books && st.same_kind(&to) && to.count + st.count <= to.max.min(99),
        })
    }

    /// `canTakeItemThroughFace` for sided containers.
    fn can_take(&self, c: Cont, st: &Stack, slot: usize, face: Dir) -> bool {
        if let Cont::Composter(_, m) = c {
            return m == Compost::Output && face == Dir::Down && st.item == "minecraft:bone_meal";
        }
        match slot_rules(c) {
            Rules::Furnace if face == Dir::Down && slot == 1 => {
                self.p.data.item(&st.item).is_some_and(|i| i.has_tag("minecraft:furnace_fuel_bottom_takeable"))
            }
            Rules::Brewing if slot == 3 => st.item == "minecraft:glass_bottle",
            _ => true,
        }
    }

    /// `BlockEntity.setChanged`: comparators reading the block are told.
    pub fn block_entity_changed(&mut self, pos: Pos) {
        self.be_changed(pos);
    }

    fn be_changed(&mut self, pos: Pos) {
        // `BeehiveBlockEntity.setChanged`: with fire about, the bees all come out.
        if self.beehive_at(pos) && self.fire_near_beehive(pos) {
            let s = self.get(pos);
            self.beehive_empty(pos, s, None, crate::mob::kinds::BeeRelease::Emergency);
        }
        self.block_entity_super_changed(pos);
    }

    /// `BlockEntity.setChanged` itself, past a beehive's own.
    pub(crate) fn block_entity_super_changed(&mut self, pos: Pos) {
        self.mark_unsaved(pos);
        let s = self.get(pos);
        if !self.is_air(s) {
            self.update_neighbour_for_output_signal(pos, self.block(s));
        }
    }

    /// `Container.setChanged`; a double chest marks both halves, first then second.
    pub(crate) fn changed(&mut self, c: Cont) {
        match c {
            Cont::Composter(p, Compost::Output) => {
                // `ComposterBlock.empty`.
                let emptied = self.p.with_index(self.get(p), P::Level, 0);
                self.set_block(p, emptied, flag::ALL);
                self.game_event_at(GameEvent::BlockChange, p, Context::state(emptied));
            }
            Cont::Composter(..) | Cont::Cart(_) => {}
            Cont::Kept(p, k) => self.kept_changed(p, k),
            Cont::One(p, _) => self.be_changed(p),
            Cont::Two(a, b) => {
                self.be_changed(a);
                self.be_changed(b);
            }
        }
    }

    /// The `setChanged` inside `Container.setItem`: hoppers skip it and furnaces only mark a new
    /// item in their input slot.
    pub(crate) fn set_item(&mut self, c: Cont, slot: usize, st: Option<Stack>) {
        if let Cont::Composter(..) = c {
            return self.changed(c);
        }
        if let Cont::Cart(_) = c {
            self.put_stack(c, slot, st);
            return;
        }
        if let Cont::Kept(p, k) = c {
            self.kept_set(p, k, slot, st.filter(|s| s.count > 0));
            return;
        }
        let was = self.item(c, slot).map(Cow::into_owned);
        let rules = slot_rules(c);
        let changed = match rules {
            Rules::Hopper => false,
            Rules::Furnace => slot == 0 && !matches!((&st, &was), (Some(a), Some(b)) if a.same_kind(b)),
            _ => true,
        };
        if rules == Rules::Crafter
            && let Cont::One(p, _) = c
            && let Some(inv) = self.inv_mut(p)
        {
            inv.disabled &= !(1 << slot);
        }
        self.put_stack(c, slot, st);
        if changed {
            let (p, _) = self.locate(c, slot);
            if rules == Rules::Furnace {
                self.furnace_input_set(p);
            }
            self.be_changed(p);
        }
    }

    /// `Container.removeItem(slot, 1)`: every container but a hopper marks itself changed.
    fn remove_one(&mut self, c: Cont, slot: usize) {
        if let Cont::Composter(..) = c {
            // `SimpleContainer.removeItem` marks it changed, which empties the composter.
            return self.changed(c);
        }
        if let Cont::Kept(p, k) = c {
            self.kept_remove_one(p, k, slot);
            return;
        }
        let Some(mut st) = self.item(c, slot).map(Cow::into_owned) else { return };
        st.count -= 1;
        self.put_stack(c, slot, Some(st));
        if slot_rules(c) != Rules::Hopper && !matches!(c, Cont::Cart(_)) {
            let (p, _) = self.locate(c, slot);
            self.be_changed(p);
        }
    }

    /// `HopperBlockEntity.addItem(from, container, stack, direction)`: what is left over.
    pub(crate) fn add_item(&mut self, from: Option<Cont>, to: Cont, mut st: Stack, face: Option<Dir>) -> Option<Stack> {
        if let Cont::Cart(i) = to {
            self.unpack_vehicle_loot(i, None);
        }
        let slots = match face {
            Some(f) if Self::worldly(to) => self.slots_for(to, f),
            _ => (0..self.size(to)).collect(),
        };
        self.count_doing(Work::ItemOffer, 1);
        for slot in slots {
            if st.count == 0 {
                break;
            }
            self.count_doing(Work::ContainerSlot, 1);
            // `tryMoveInItem`: `getItem` of the slot draws a loot table not yet drawn.
            match to {
                Cont::Two(a, b) => {
                    let half = if slot < self.size(Cont::One(a, Rules::Plain)) { a } else { b };
                    self.unpack_container_loot(half, None);
                }
                Cont::One(p, _) | Cont::Kept(p, _) => self.unpack_container_loot(p, None),
                _ => {}
            }
            st = self.move_in(from, to, st, slot);
        }
        (st.count > 0).then_some(st)
    }

    /// `HopperBlockEntity.tryMoveInItem`.
    fn move_in(&mut self, from: Option<Cont>, to: Cont, mut st: Stack, slot: usize) -> Stack {
        if !self.can_place(to, &st, slot) {
            return st;
        }
        if let Cont::Composter(p, _) = to {
            // `InputContainer.setChanged` composts the item as soon as it is set.
            let item = st.item.clone();
            st.count -= 1;
            self.composter_add_layer(p, &item, None);
            return st;
        }
        let was_empty = self.is_empty(to);
        let mut success = false;
        match self.item(to, slot).map(Cow::into_owned) {
            None => {
                let placed = Stack { count: st.count.min(st.max.min(99)), ..st.clone() };
                st.count = 0;
                self.set_item(to, slot, Some(placed));
                success = true;
            }
            Some(mut cur) if cur.count <= cur.max && cur.same_kind(&st) => {
                let n = st.count.min(st.max.saturating_sub(cur.count));
                st.count -= n;
                cur.count += n;
                self.put_stack(to, slot, Some(cur));
                success = n > 0;
            }
            _ => {}
        }
        if success {
            if was_empty && let Cont::One(tp, Rules::Hopper) = to {
                let from_ticked = match from {
                    Some(Cont::One(fp, Rules::Hopper)) => self.inv(fp).map(|i| i.ticked),
                    _ => None,
                };
                if let Some(inv) = self.inv_mut(tp)
                    && inv.cooldown <= MOVE_ITEM_SPEED
                {
                    let skip = from_ticked.is_some_and(|t| inv.ticked >= t) as i32;
                    inv.cooldown = MOVE_ITEM_SPEED - skip;
                }
            }
            self.changed(to);
        }
        st
    }

    /// `HopperBlockEntity.pushItemsTick`.
    pub(crate) fn hopper_tick(&mut self, pos: Pos) {
        let now = self.time;
        let Some(inv) = self.inv_mut(pos) else { return };
        inv.cooldown -= 1;
        inv.ticked = now;
        if inv.cooldown <= 0 {
            inv.cooldown = 0;
            let locked = self.meter.is_some() && !self.p.flag(self.get(pos), P::Enabled);
            self.count_refused(false);
            let moved = self.hopper_try_move(pos);
            let full = self.meter.is_some() && self.hopper_full(pos);
            self.count_hopper(pos, Some(moved), locked, full);
        } else {
            self.count_hopper(pos, None, false, false);
        }
    }

    /// `HopperBlockEntity.tryMoveItems`, pulling from the container above.
    fn hopper_try_move(&mut self, pos: Pos) -> bool {
        self.hopper_try_move_with(pos, None)
    }

    /// `HopperBlockEntity.tryMoveItems`, pulling from above or, from `entityInside`, taking the
    /// given item entity.
    pub(crate) fn hopper_try_move_with(&mut self, pos: Pos, entity: Option<usize>) -> bool {
        let s = self.get(pos);
        let Some(inv) = self.inv(pos) else { return false };
        if inv.cooldown > 0 || !self.p.flag(s, P::Enabled) {
            return false;
        }
        // `RandomizableContainerBlockEntity.isEmpty` draws the hopper's own loot table.
        self.unpack_container_loot(pos, None);
        let empty = self.inv(pos).is_none_or(|inv| inv.is_empty());
        let mut changed = false;
        if !empty {
            changed = self.hopper_eject(pos, s);
        }
        if !self.hopper_full(pos) {
            changed |= match entity {
                None => self.hopper_suck(pos),
                Some(i) => self.hopper_take_entity(pos, i),
            };
        }
        if changed {
            if let Some(inv) = self.inv_mut(pos) {
                inv.cooldown = MOVE_ITEM_SPEED;
            }
            self.be_changed(pos);
        }
        changed
    }

    /// `HopperBlockEntity.inventoryFull`.
    fn hopper_full(&self, pos: Pos) -> bool {
        self.inv(pos).is_none_or(|i| i.items.iter().all(|x| x.as_ref().is_some_and(|st| st.count == st.max)))
    }

    /// `HopperBlockEntity.ejectItems`.
    fn hopper_eject(&mut self, pos: Pos, s: StateId) -> bool {
        let facing = self.p.dir(s, P::Facing);
        let Some(to) = self.container_at(pos.offset(facing)) else { return false };
        let face = facing.opposite();
        self.unpack_until_room(to, face);
        if let Cont::Cart(i) = to {
            self.unpack_vehicle_loot(i, None);
        }
        if self.meter.is_some() {
            // `isFullContainer` stops at the first slot with room.
            let slots = self.slots_for(to, face);
            let room = slots.iter().position(|&i| self.item(to, i).is_none_or(|st| st.count < st.max));
            self.count_doing(Work::ContainerSlot, room.map_or(slots.len(), |n| n + 1) as u64);
        }
        if self.is_full(to, face) {
            self.count_refused(true);
            return false;
        }
        let me = Cont::One(pos, Rules::Hopper);
        for slot in 0..HOPPER_SIZE {
            let Some(st) = self.item(me, slot).map(Cow::into_owned) else { continue };
            self.put_stack(me, slot, Some(Stack { count: st.count - 1, ..st.clone() }));
            if self.add_item(Some(me), to, Stack { count: 1, ..st.clone() }, Some(face)).is_none() {
                self.changed(to);
                return true;
            }
            self.put_stack(me, slot, Some(st));
        }
        self.count_refused(true);
        false
    }

    fn hopper_take_entity(&mut self, pos: Pos, i: usize) -> bool {
        self.take_entity_into(Cont::One(pos, Rules::Hopper), i)
    }

    /// `HopperBlockEntity.addItem(container, itemEntity)`: true only when it takes all of it.
    pub(crate) fn take_entity_into(&mut self, me: Cont, i: usize) -> bool {
        let Some(st) = self.take_item_entity(i) else { return false };
        let left = self.add_item(None, me, st, None);
        let all = left.is_none();
        self.set_item_entity(i, left);
        all
    }

    /// `HopperBlockEntity.suckInItems`: from the container above, or else the items lying there
    /// unless a full block covers it.
    fn hopper_suck(&mut self, pos: Pos) -> bool {
        let Some(from) = self.container_at(pos.above()) else {
            let above = self.get(pos.above());
            let blocked = matches!(self.p.data.state(above).collision, rdk_core::data::Collision::Block)
                && !self.p.info(above).has_tag("minecraft:does_not_block_hoppers");
            if blocked {
                return false;
            }
            self.count_at(Work::HopperSearch, pos);
            for i in self.items_above_hopper(pos) {
                if self.hopper_take_entity(pos, i) {
                    return true;
                }
            }
            return false;
        };
        self.count_at(Work::HopperPull, pos);
        self.take_from(Cont::One(pos, Rules::Hopper), from)
    }

    /// The pulling half of `HopperBlockEntity.suckInItems`: one item from the first slot of
    /// `from` that gives one (`tryTakeInItemFromSlot`).
    pub(crate) fn take_from(&mut self, me: Cont, from: Cont) -> bool {
        let (first, second) = match from {
            Cont::One(p, Rules::Plain) | Cont::Kept(p, _) => (Some(p), None),
            Cont::Two(a, b) => (Some(a), Some((self.size(Cont::One(a, Rules::Plain)), b))),
            _ => (None, None),
        };
        if let Cont::Cart(i) = from {
            self.unpack_vehicle_loot(i, None);
        }
        // `RandomizableContainerBlockEntity.getItem` unpacks only the half whose slot is read.
        for (n, slot) in self.slots_for(from, Dir::Down).into_iter().enumerate() {
            self.count_doing(Work::ContainerSlot, 1);
            if let Some((split, p)) = second
                && slot == split
            {
                self.unpack_container_loot(p, None);
            } else if n == 0
                && let Some(p) = first
            {
                self.unpack_container_loot(p, None);
            }
            let Some(st) = self.item(from, slot).map(Cow::into_owned) else { continue };
            // `canTakeItem` of a bookshelf or a jukebox looks through the taker's slots, which draws
            // a hopper minecart's own loot table.
            if let (Cont::Kept(_, Kept::Books | Kept::Record), Cont::Cart(i)) = (from, me) {
                self.unpack_vehicle_loot(i, None);
            }
            if !self.gives_to(from, me, &st) || !self.can_take(from, &st, slot, Dir::Down) {
                continue;
            }
            self.remove_one(from, slot);
            // `removeItem` of a bookshelf or a jukebox gives all the slot holds.
            let whole = matches!(from, Cont::Kept(_, Kept::Books | Kept::Record));
            let taken = Stack { count: if whole { st.count } else { 1 }, ..st.clone() };
            if self.add_item(Some(from), me, taken, None).is_none() {
                self.changed(from);
                return true;
            }
            if st.count == 1 {
                self.set_item(from, slot, Some(st));
            } else {
                self.put_stack(from, slot, Some(st));
            }
        }
        false
    }

    /// `DropperBlock.dispenseFrom`: into a container in front, or out as an item.
    pub(crate) fn dropper_fire(&mut self, s: StateId, pos: Pos) {
        // `DispenserBlockEntity.getRandomSlot` draws its loot table first.
        self.unpack_container_loot(pos, None);
        let Some(inv) = self.inv(pos) else { return };
        let full: Vec<bool> = inv.items.iter().map(Option::is_some).collect();
        let Some(slot) = self.random_slot(pos, &full) else { return };
        let me = Cont::One(pos, Rules::Plain);
        let Some(st) = self.item(me, slot).map(Cow::into_owned) else { return };
        let facing = self.p.dir(s, P::Facing);
        let left = match self.container_at(pos.offset(facing)) {
            Some(to) => {
                if self.add_item(Some(me), to, Stack { count: 1, ..st.clone() }, Some(facing.opposite())).is_none() {
                    Stack { count: st.count - 1, ..st }
                } else {
                    st
                }
            }
            None => {
                let at = Self::dispense_position(pos, facing);
                self.throw_item(at, facing, Stack { count: 1, ..st.clone() });
                Stack { count: st.count - 1, ..st }
            }
        };
        self.set_item(me, slot, Some(left));
    }

    /// `CrafterBlock.dispenseFrom`: crafts what the grid makes, sends the result and the grid's
    /// remainders out of the front, and uses up one of each item.
    pub(crate) fn crafter_fire(&mut self, s: StateId, pos: Pos) {
        let Some(inv) = self.inv(pos) else { return };
        let grid = grid_cells(&inv.items);
        let result = match self.craft_result(&grid) {
            Ok(Some(mut st)) => {
                // `ItemStack.onCraftedBySystem`.
                self.map_crafted(&mut st);
                st
            }
            Ok(None) => return,
            Err(why) => {
                self.note(pos, why);
                return;
            }
        };
        if let Some(inv) = self.inv_mut(pos) {
            inv.crafting_ticks = 6;
        }
        self.set_block(pos, self.p.with_flag(s, P::Crafting, true), flag::CLIENTS);
        let front = rdk_core::Dir::parse(self.p.text(s, P::Orientation).split('_').next().unwrap_or("north"))
            .unwrap_or(Dir::North);
        self.crafter_dispense(pos, front, result);
        for cell in grid.iter().flatten() {
            let Some(rem) = self.p.data.item(&cell.item).and_then(|i| i.remainder.clone()) else { continue };
            let max = self.p.data.item(&rem).map_or(64, |i| i.max_stack);
            self.crafter_dispense(pos, front, Stack { item: rem, count: 1, max, components: None });
        }
        if let Some(inv) = self.inv_mut(pos) {
            for slot in inv.items.iter_mut() {
                if let Some(st) = slot {
                    st.count -= 1;
                    if st.count == 0 {
                        *slot = None;
                    }
                }
            }
        }
        self.be_changed(pos);
    }

    /// What the nine cells of a grid make, or why the simulator cannot tell.
    pub(crate) fn craft_result(&self, grid: &Grid) -> Result<Option<Stack>, String> {
        if let Some(map) = self.map_extending(grid) {
            return Ok(map);
        }
        let crafted = match self.p.data.craft(grid) {
            Ok(Some(crafted)) => crafted,
            Ok(None) => return Ok(None),
            Err(why) => return self.firework_rocket(grid).map(Some).ok_or(why),
        };
        let max = self.p.data.item(&crafted.item).map_or(64, |i| i.max_stack);
        let components = crafted.keep_components_of.and_then(|i| grid[i].as_ref().and_then(|c| c.components.clone()));
        Ok(Some(self.settle_stack(Stack { item: crafted.item, count: crafted.count, max, components })))
    }

    /// `FireworkRocketRecipe`: rockets that fly for as long as there is fuel and carry the
    /// explosions of the stars, in the order of the grid. `None` when the grid is none of it. No
    /// other recipe with code of its own takes a grid that this one takes.
    fn firework_rocket(&self, grid: &Grid) -> Option<Stack> {
        let (fields, item, count) = self.p.data.recipes.iter().find_map(|r| match &r.kind {
            RecipeKind::Special(ty, v) if ty == "crafting_special_firework_rocket" && !r.result_components => {
                Some((v, r.result.as_ref()?, r.count))
            }
            _ => None,
        })?;
        let (mut shells, mut fuel, mut explosions) = (0, 0i8, Vec::new());
        for cell in grid.iter().flatten() {
            let mut st = self.stack_of(&cell.item);
            let is = |field: &str| fields.get(field).is_some_and(|wanted| self.stack_is(&st, wanted));
            if is("shell") {
                shells += 1;
            } else if is("fuel") {
                fuel += 1;
            } else if is("star") {
                st.components = cell.components.clone();
                explosions.extend(component(&st, "minecraft:firework_explosion"));
            } else {
                return None;
            }
        }
        if shells != 1 || !(1..=3).contains(&fuel) {
            return None;
        }
        let mut st = Stack { count, ..self.stack_of(item) };
        // One flight without explosions is what a rocket has by itself.
        if fuel != 1 || !explosions.is_empty() {
            let mut fireworks = HashMap::from([("flight_duration".to_string(), Nbt::Byte(fuel))]);
            if !explosions.is_empty() {
                fireworks.insert("explosions".into(), Nbt::List(explosions));
            }
            set_component(&mut st, "minecraft:fireworks", Nbt::Compound(fireworks));
        }
        Some(st)
    }

    /// `CrafterMenu.refreshRecipeResult`: what the crafter at `pos` would make now.
    pub(crate) fn crafter_result(&self, pos: Pos) -> Option<Stack> {
        self.craft_result(&grid_cells(&self.inv(pos)?.items)).ok().flatten()
    }

    /// `CrafterBlock.dispenseItem`: into the container in front, one at a time into a crafter, or
    /// else thrown out.
    fn crafter_dispense(&mut self, pos: Pos, front: Dir, st: Stack) {
        let me = Cont::One(pos, Rules::Crafter);
        let mut left = Some(st.clone());
        if let Some(to) = self.container_at(pos.offset(front)) {
            let limit = match to {
                Cont::Composter(..) => 1,
                Cont::Kept(_, k) => st.max.min(k.max_stack()),
                _ => st.max.min(99),
            };
            let one_by_one = matches!(to, Cont::One(_, Rules::Crafter)) || st.count > limit;
            if one_by_one {
                let mut rest = st.count;
                while rest > 0 {
                    if self.add_item(Some(me), to, Stack { count: 1, ..st.clone() }, Some(front.opposite())).is_some() {
                        break;
                    }
                    rest -= 1;
                    // `InputContainer.changed`: a composter takes no second item.
                    if matches!(to, Cont::Composter(..)) {
                        break;
                    }
                }
                left = (rest > 0).then_some(Stack { count: rest, ..st });
            } else {
                let mut cur = st;
                loop {
                    let before = cur.count;
                    match self.add_item(Some(me), to, cur, Some(front.opposite())) {
                        None => {
                            left = None;
                            break;
                        }
                        Some(r) if r.count == before => {
                            left = Some(r);
                            break;
                        }
                        Some(r) => cur = r,
                    }
                }
            }
        }
        if let Some(rest) = left {
            let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
            let s = Pos::new(0, 0, 0).offset(front);
            let at = [c[0] + 0.7 * s.x as f64, c[1] + 0.7 * s.y as f64, c[2] + 0.7 * s.z as f64];
            self.throw_item(at, front, rest);
        }
    }

    /// `ComposterBlock.addLayer`: the item's `layers` provider decides how many layers it adds.
    pub(crate) fn composter_add_layer(&mut self, pos: Pos, item: &str, by: Option<Source>) {
        let s = self.get(pos);
        let Some(provider) = self.p.data.item(item).and_then(|i| i.compost.clone()) else { return };
        // `compostable.layers().get(lootContext, 0)` with the block state and the middle of the
        // block, drawing from the level's generator.
        let params = crate::loot::LootParams::block(pos, s);
        let mut cx = Sim::loot_context(&params, None);
        let layers = self.context_int(&provider, &mut cx);
        self.loot_context_done(cx, pos, "how many layers it adds");
        if layers > 0 {
            let level = (self.p.index(s, P::Level) as i32 + layers).clamp(0, 7) as u32;
            let filled = self.p.with_index(s, P::Level, level);
            self.set_block(pos, filled, flag::ALL);
            self.game_event_at(GameEvent::BlockChange, pos, Context::of(by, Some(filled)));
            if level == 7 {
                self.schedule(pos, self.block(s), 20, crate::ticks::priority::NORMAL);
            }
        }
    }

    /// `CrafterBlockEntity.serverTick`.
    pub(crate) fn crafter_tick(&mut self, pos: Pos, s: StateId) {
        let Some(inv) = self.inv_mut(pos) else { return };
        let left = inv.crafting_ticks - 1;
        if left >= 0 {
            inv.crafting_ticks = left;
            if left == 0 && self.p.has(s, P::Crafting) {
                self.set_block(pos, self.p.with_flag(s, P::Crafting, false), flag::ALL);
            }
        }
    }

    /// A ticking block entity the simulator does not copy: noted when its ticking can matter.
    pub(crate) fn idle_ticker(&mut self, pos: Pos, s: StateId) {
        let info = self.p.info(s);
        if ![
            "ChestBlock",
            "AbstractSkullBlock",
            "EnderChestBlock",
            "EnchantingTableBlock",
        ]
        .iter()
        .any(|c| info.is_a(c))
        {
            self.note(pos, "its block entity ticks in a way the simulator does not copy");
        }
    }
}

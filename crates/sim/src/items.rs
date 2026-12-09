//! Items moving between containers: hoppers pushing and pulling, droppers dropping into
//! containers and crafters keeping their crafting state. Mirrors `HopperBlockEntity`,
//! `DropperBlock.dispenseFrom` and the container classes' slot rules.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::world::{Data, Inventory, Stack};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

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

fn slot_rules(c: Cont) -> Rules {
    match c {
        Cont::One(_, r) => r,
        Cont::Two(..) | Cont::Composter(..) | Cont::Cart(_) => Rules::Plain,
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
    /// else a container minecart in the block-sized box around the point; containers whose rules
    /// the simulator does not copy are noted and treated as absent.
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
            if self.p.has_flag(s, rdk_core::data::flags::BLOCK_ENTITY)
                && ["ChiseledBookShelfBlock", "JukeboxBlock", "DecoratedPotBlock", "ShelfBlock"]
                    .iter()
                    .any(|c| info.is_a(c))
            {
                self.note(pos, "items moving in or out of this block are not simulated");
                return None;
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

    fn size(&self, c: Cont) -> usize {
        match c {
            Cont::Cart(i) => self.cart_inv(i).map_or(0, |inv| inv.items.len()),
            Cont::One(p, _) => self.inv(p).map_or(0, |i| i.items.len()),
            Cont::Two(a, b) => self.size(Cont::One(a, Rules::Plain)) + self.size(Cont::One(b, Rules::Plain)),
            Cont::Composter(_, m) => (m != Compost::Full) as usize,
        }
    }

    /// The block entity and slot behind a container slot.
    fn locate(&self, c: Cont, slot: usize) -> (Pos, usize) {
        match c {
            Cont::One(p, _) | Cont::Composter(p, _) => (p, slot),
            Cont::Cart(_) => unreachable!("a minecart's slots are not in a block entity"),
            Cont::Two(a, b) => {
                let n = self.inv(a).map_or(0, |i| i.items.len());
                if slot < n { (a, slot) } else { (b, slot - n) }
            }
        }
    }

    fn item(&self, c: Cont, slot: usize) -> Option<&Stack> {
        if let Cont::Composter(_, m) = c {
            return (m == Compost::Output && slot == 0).then(bone_meal);
        }
        if let Cont::Cart(i) = c {
            return self.cart_inv(i)?.items.get(slot)?.as_ref();
        }
        let (p, i) = self.locate(c, slot);
        self.inv(p)?.items.get(i)?.as_ref()
    }

    fn put_stack(&mut self, c: Cont, slot: usize, st: Option<Stack>) {
        if let Cont::Cart(i) = c {
            if let Some(inv) = self.cart_inv_mut(i) {
                inv.items[slot] = st.filter(|s| s.count > 0);
            }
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

    /// `HopperBlockEntity.isFullContainer`.
    fn is_full(&self, c: Cont, face: Dir) -> bool {
        self.slots_for(c, face).into_iter().all(|i| self.item(c, i).is_some_and(|st| st.count >= st.max))
    }

    /// `Container.canPlaceItem`, then `canPlaceItemThroughFace` for sided containers.
    fn can_place(&self, c: Cont, st: &Stack, slot: usize) -> bool {
        if let Cont::Composter(_, m) = c {
            return m == Compost::Input && self.p.data.item(&st.item).is_some_and(|i| i.compost.is_some());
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
        let s = self.get(pos);
        if !self.is_air(s) {
            self.update_neighbour_for_output_signal(pos, self.block(s));
        }
    }

    /// `Container.setChanged`; a double chest marks both halves, first then second.
    fn changed(&mut self, c: Cont) {
        match c {
            Cont::Composter(p, Compost::Output) => {
                let s = self.get(p);
                self.set_block(p, self.p.with_index(s, P::Level, 0), flag::ALL);
            }
            Cont::Composter(..) | Cont::Cart(_) => {}
            Cont::One(p, _) => self.be_changed(p),
            Cont::Two(a, b) => {
                self.be_changed(a);
                self.be_changed(b);
            }
        }
    }

    /// The `setChanged` inside `Container.setItem`: hoppers skip it and furnaces only mark a new
    /// item in their input slot.
    fn set_item(&mut self, c: Cont, slot: usize, st: Option<Stack>) {
        if let Cont::Composter(..) = c {
            return;
        }
        if let Cont::Cart(_) = c {
            self.put_stack(c, slot, st);
            return;
        }
        let was = self.item(c, slot).cloned();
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
            return;
        }
        let Some(mut st) = self.item(c, slot).cloned() else { return };
        st.count -= 1;
        self.put_stack(c, slot, Some(st));
        if slot_rules(c) != Rules::Hopper && !matches!(c, Cont::Cart(_)) {
            let (p, _) = self.locate(c, slot);
            self.be_changed(p);
        }
    }

    /// `HopperBlockEntity.addItem(from, container, stack, direction)`: what is left over.
    pub(crate) fn add_item(&mut self, from: Option<Cont>, to: Cont, mut st: Stack, face: Option<Dir>) -> Option<Stack> {
        let slots = match face {
            Some(f) if Self::worldly(to) => self.slots_for(to, f),
            _ => (0..self.size(to)).collect(),
        };
        for slot in slots {
            if st.count == 0 {
                break;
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
            self.composter_add_layer(p, &item);
            return st;
        }
        let was_empty = self.is_empty(to);
        let mut success = false;
        match self.item(to, slot).cloned() {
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
            self.hopper_try_move(pos);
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
        let empty = inv.is_empty();
        let mut changed = false;
        if !empty {
            changed = self.hopper_eject(pos, s);
        }
        let full =
            self.inv(pos).is_none_or(|i| i.items.iter().all(|x| x.as_ref().is_some_and(|st| st.count == st.max)));
        if !full {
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

    /// `HopperBlockEntity.ejectItems`.
    fn hopper_eject(&mut self, pos: Pos, s: StateId) -> bool {
        let facing = self.p.dir(s, P::Facing);
        let Some(to) = self.container_at(pos.offset(facing)) else { return false };
        let face = facing.opposite();
        if self.is_full(to, face) {
            return false;
        }
        let me = Cont::One(pos, Rules::Hopper);
        for slot in 0..HOPPER_SIZE {
            let Some(st) = self.item(me, slot).cloned() else { continue };
            self.put_stack(me, slot, Some(Stack { count: st.count - 1, ..st.clone() }));
            if self.add_item(Some(me), to, Stack { count: 1, ..st.clone() }, Some(face)).is_none() {
                self.changed(to);
                return true;
            }
            self.put_stack(me, slot, Some(st));
        }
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
            for i in self.items_above_hopper(pos) {
                if self.hopper_take_entity(pos, i) {
                    return true;
                }
            }
            return false;
        };
        self.take_from(Cont::One(pos, Rules::Hopper), from)
    }

    /// The pulling half of `HopperBlockEntity.suckInItems`: one item from the first slot of
    /// `from` that gives one (`tryTakeInItemFromSlot`).
    pub(crate) fn take_from(&mut self, me: Cont, from: Cont) -> bool {
        for slot in self.slots_for(from, Dir::Down) {
            let Some(st) = self.item(from, slot).cloned() else { continue };
            if !self.can_take(from, &st, slot, Dir::Down) {
                continue;
            }
            self.remove_one(from, slot);
            if self.add_item(Some(from), me, Stack { count: 1, ..st.clone() }, None).is_none() {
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
        let Some(inv) = self.inv(pos) else { return };
        let full: Vec<usize> = (0..inv.items.len()).filter(|&i| inv.items[i].is_some()).collect();
        let Some(&slot) = full.first() else { return };
        if full.len() > 1 {
            self.note(pos, "picks a random slot to drop from");
        }
        let me = Cont::One(pos, Rules::Plain);
        let Some(st) = self.item(me, slot).cloned() else { return };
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
        let grid: [Option<rdk_core::recipes::Cell>; 9] = std::array::from_fn(|i| {
            inv.items
                .get(i)
                .cloned()
                .flatten()
                .map(|st| rdk_core::recipes::Cell { item: st.item, components: st.components })
        });
        let crafted = match self.p.data.craft(&grid) {
            Ok(Some(c)) => c,
            Ok(None) => return,
            Err(why) => {
                self.note(pos, why);
                return;
            }
        };
        let max = self.p.data.item(&crafted.item).map_or(64, |i| i.max_stack);
        let components = crafted.keep_components_of.and_then(|i| grid[i].as_ref().and_then(|c| c.components.clone()));
        let result = Stack { item: crafted.item, count: crafted.count, max, components };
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

    /// `CrafterBlock.dispenseItem`: into the container in front, one at a time into a crafter, or
    /// else thrown out.
    fn crafter_dispense(&mut self, pos: Pos, front: Dir, st: Stack) {
        let me = Cont::One(pos, Rules::Crafter);
        let mut left = Some(st.clone());
        if let Some(to) = self.container_at(pos.offset(front)) {
            let limit = if matches!(to, Cont::Composter(..)) { 1 } else { st.max.min(99) };
            let one_by_one = matches!(to, Cont::One(_, Rules::Crafter)) || st.count > limit;
            if one_by_one {
                let mut rest = st.count;
                while rest > 0 {
                    if self.add_item(Some(me), to, Stack { count: 1, ..st.clone() }, Some(front.opposite())).is_some() {
                        break;
                    }
                    rest -= 1;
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
    fn composter_add_layer(&mut self, pos: Pos, item: &str) {
        let s = self.get(pos);
        let Some(provider) = self.p.data.item(item).and_then(|i| i.compost.clone()) else { return };
        let layers = self.int_provider(&provider, s, pos);
        if layers > 0 {
            let level = (self.p.index(s, P::Level) as i64 + layers).clamp(0, 7) as u32;
            self.set_block(pos, self.p.with_index(s, P::Level, level), flag::ALL);
            if level == 7 {
                self.schedule(pos, self.block(s), 20, crate::ticks::priority::NORMAL);
            }
        }
    }

    /// Evaluates a `ContextIntProvider` as the game writes it, for the kinds composting uses:
    /// numbers, `constant`, `weighted_list` and `number_dispatcher` over `match_block` cases.
    /// Chance draws come from the level's randomness and are noted.
    fn int_provider(&mut self, v: &serde_json::Value, s: StateId, pos: Pos) -> i64 {
        use serde_json::Value;
        if let Some(n) = v.as_i64() {
            return n;
        }
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
        match ty {
            "constant" => v.get("value").and_then(Value::as_f64).unwrap_or(0.0) as i64,
            "weighted_list" => {
                let entries: Vec<(&Value, u64)> = v
                    .get("distribution")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|e| Some((e.get("data")?, e.get("weight")?.as_u64()?))).collect())
                    .unwrap_or_default();
                let total: u64 = entries.iter().map(|e| e.1).sum();
                if entries.len() > 1 {
                    self.chance(pos, "how many layers it adds is drawn by chance");
                }
                // `WeightedList.getRandom`.
                let mut roll = if total > 0 { self.random.next_int(total as i32) as u64 } else { 0 };
                for (data, w) in entries {
                    if roll < w {
                        return self.int_provider(&data.clone(), s, pos);
                    }
                    roll -= w;
                }
                0
            }
            "number_dispatcher" => {
                let cases = v.get("cases").and_then(Value::as_array).cloned().unwrap_or_default();
                for c in cases {
                    if c.get("condition").is_some_and(|cond| self.block_matches(cond, s))
                        && let Some(val) = c.get("value")
                    {
                        return self.int_provider(val, s, pos);
                    }
                }
                match v.get("default") {
                    Some(d) => self.int_provider(&d.clone(), s, pos),
                    None => 0,
                }
            }
            _ => {
                self.note(pos, format!("uses a number provider of type {ty}, which the simulator does not copy"));
                0
            }
        }
    }

    /// A `match_block` loot condition on the block itself.
    fn block_matches(&self, cond: &serde_json::Value, s: StateId) -> bool {
        use serde_json::Value;
        if cond.get("type").and_then(Value::as_str) != Some("minecraft:match_block") {
            return false;
        }
        let id = &self.p.info(s).id;
        let block_ok = match cond.get("blocks") {
            Some(Value::String(b)) => b == id,
            Some(Value::Array(a)) => a.iter().any(|b| b.as_str() == Some(id)),
            _ => true,
        };
        let name = self.p.data.name(s);
        let props: Vec<&str> = name.split_once('[').map_or("", |(_, r)| r.trim_end_matches(']')).split(',').collect();
        let props_ok = cond.get("state").and_then(Value::as_object).is_none_or(|m| {
            m.iter().all(|(k, want)| want.as_str().is_some_and(|w| props.contains(&format!("{k}={w}").as_str())))
        });
        block_ok && props_ok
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
        if info.is_a("CampfireBlock") {
            if self.inv(pos).is_some_and(|i| !i.is_empty()) {
                self.note(pos, "cooks; cooking is not simulated");
            }
        } else if info.is_a("CreakingHeartBlock") {
            // `getTicker` gives no ticker to an uprooted heart.
            if self.p.data.get(s, "creaking_heart_state") != Some("uprooted") {
                self.note(pos, "wakes and sleeps by night and day on its block entity's ticker, whose cadence is drawn by chance; not simulated");
            }
        } else if ![
            "ShulkerBoxBlock",
            "ChestBlock",
            "SignBlock",
            "AbstractSkullBlock",
            "EnderChestBlock",
            "EnchantingTableBlock",
            // These tick only for sounds, animation, beams and effects on players and mobs.
            "BellBlock",
            "BeaconBlock",
            "ConduitBlock",
        ]
        .iter()
        .any(|c| info.is_a(c))
        {
            self.note(pos, "its block entity ticks in a way the simulator does not copy");
        }
    }
}

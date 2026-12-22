//! The screens a player entity clicks in, as `AbstractContainerMenu` and its subclasses: their
//! slots, what each slot takes and gives, and every way of clicking them. Which block opens which
//! menu, and when it closes, is in [`crate::container`].

use crate::Sim;
use crate::items::{Cont, Rules};
use crate::mob::inventory::same_item_same_components;
use crate::world::{Data, Stack};
use rdk_core::Pos;

/// `ContainerInput`: how a slot is clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerInput {
    /// A plain click: button 0 takes or puts all, button 1 half or one.
    Pickup,
    /// A shift-click.
    QuickMove,
    /// A number key (button 0 to 8) or the off hand key (button 40).
    Swap,
    /// The middle button in creative.
    Clone,
    /// The drop key: button 0 throws one, button 1 all.
    Throw,
    /// Dragging: the button holds the header in its low two bits (0 starts, 1 adds a slot, 2
    /// ends) and the type in the next two (0 shares out, 1 puts one each, 2 fills in creative).
    QuickCraft,
    /// A double click, which gathers the carried item.
    PickupAll,
}

/// `AbstractContainerMenu.SLOT_CLICKED_OUTSIDE`.
pub const SLOT_CLICKED_OUTSIDE: i32 = -999;

/// The menu classes copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `ChestMenu`, for a chest, barrel or ender chest.
    Chest,
    EnderChest,
    ShulkerBox,
    Hopper,
    /// `DispenserMenu`, for a dropper too.
    Dispenser,
    Crafter,
    /// `AbstractFurnaceMenu` of a furnace, blast furnace or smoker.
    Furnace,
    BrewingStand,
}

/// A player's open menu: the block entities behind it, in `CompoundContainer` order, the stack on
/// the cursor and the drag under way. A replacement at the same position is not the container the
/// player opened.
#[derive(Clone, Debug)]
pub struct Menu {
    pub(crate) kind: Kind,
    pub(crate) halves: Vec<(Pos, u64)>,
    carried: Option<Stack>,
    drag: Drag,
}

/// `quickcraftStatus`, `quickcraftType` and `quickcraftSlots`. The game keeps the slots in a hash
/// set whose order is not the same from one run to the next; here they stay in the order dragged.
#[derive(Clone, Debug, Default)]
struct Drag {
    status: i32,
    kind: i32,
    slots: Vec<usize>,
}

/// Where a slot keeps its item.
#[derive(Clone, Copy, Debug)]
enum Place {
    Block(Cont, usize),
    Ender(usize),
    Player(usize),
    /// `CrafterMenu`'s `NonInteractiveResultSlot`.
    CrafterResult(Pos),
}

fn full(st: Option<Stack>) -> Option<Stack> {
    st.filter(|s| s.count > 0 && s.item != "minecraft:air")
}

impl Menu {
    pub(crate) fn new(kind: Kind, halves: Vec<(Pos, u64)>) -> Menu {
        Menu { kind, halves, carried: None, drag: Drag::default() }
    }

    /// How many slots come before the player's own 36.
    fn size(&self) -> usize {
        match self.kind {
            Kind::Chest | Kind::EnderChest | Kind::ShulkerBox => 27 * self.halves.len(),
            Kind::Hopper | Kind::BrewingStand => 5,
            Kind::Dispenser | Kind::Crafter => 9,
            Kind::Furnace => 3,
        }
    }

    /// `slots.size()`.
    fn slots(&self) -> usize {
        self.size() + 36 + (self.kind == Kind::Crafter) as usize
    }

    /// The container's slots first, then the player's three rows, then the hotbar
    /// (`addStandardInventorySlots`).
    fn place(&self, n: usize) -> Place {
        let first = self.halves[0].0;
        if n >= self.size() + 36 {
            return Place::CrafterResult(first);
        }
        if n >= self.size() {
            return Place::Player((n - self.size() + 9) % 36);
        }
        let one = |rules| Place::Block(Cont::One(first, rules), n);
        match self.kind {
            Kind::EnderChest => Place::Ender(n),
            Kind::Chest => match self.halves.get(1) {
                Some(&(second, _)) => Place::Block(Cont::Two(first, second), n),
                None => one(Rules::Plain),
            },
            Kind::Dispenser => one(Rules::Plain),
            Kind::ShulkerBox => one(Rules::Shulker),
            Kind::Hopper => one(Rules::Hopper),
            Kind::Crafter => one(Rules::Crafter),
            Kind::Furnace => one(Rules::Furnace),
            Kind::BrewingStand => one(Rules::Brewing),
        }
    }
}

impl Sim {
    /// `Player.containerMenu`.
    pub(crate) fn menu(&self, i: usize) -> Option<&Menu> {
        self.player_state(i)?.container_menu.as_ref()
    }

    fn menu_mut(&mut self, i: usize) -> Option<&mut Menu> {
        self.living_mut(i).player.as_mut()?.container_menu.as_mut()
    }

    /// `stillValid`: each block entity must still be there and within the interaction range plus
    /// four. A new obstruction does not close an open menu.
    pub(crate) fn menu_still_valid(&self, i: usize) -> bool {
        self.menu(i).is_some_and(|m| {
            m.halves
                .iter()
                .all(|&(p, uid)| self.bes.get(p).is_some_and(|b| b.uid == uid) && self.in_container_range(i, p, 4.0))
        })
    }

    pub(crate) fn menu_len(&self, i: usize) -> usize {
        self.menu(i).map_or(0, Menu::slots)
    }

    fn carried(&self, i: usize) -> Option<Stack> {
        self.menu(i)?.carried.clone()
    }

    fn set_carried(&mut self, i: usize, st: Option<Stack>) {
        if let Some(m) = self.menu_mut(i) {
            m.carried = full(st);
        }
    }

    // Slots.

    fn place_of(&self, i: usize, n: usize) -> Option<Place> {
        self.menu(i).filter(|m| n < m.slots()).map(|m| m.place(n))
    }

    /// `Slot.getItem`.
    pub(crate) fn menu_item(&self, i: usize, n: usize) -> Option<Stack> {
        full(match self.place_of(i, n)? {
            Place::Block(c, s) => self.item(c, s).cloned(),
            Place::Ender(s) => self.player_state(i)?.ender_chest[s].clone(),
            Place::Player(s) => self.inv_get(i, s),
            Place::CrafterResult(p) => self.crafter_result(p),
        })
    }

    /// Changes the stack in a slot in place, which tells its container nothing.
    fn slot_put(&mut self, i: usize, n: usize, st: Option<Stack>) {
        match self.place_of(i, n) {
            Some(Place::Block(c, s)) => self.put_stack(c, s, st),
            Some(Place::Ender(s)) => {
                if let Some(p) = self.living_mut(i).player.as_mut() {
                    p.ender_chest[s] = full(st);
                }
            }
            Some(Place::Player(s)) => self.inv_set(i, s, st),
            Some(Place::CrafterResult(_)) | None => {}
        }
    }

    /// `Slot.set`: `Container.setItem`, then `setChanged`.
    fn slot_set(&mut self, i: usize, n: usize, st: Option<Stack>) {
        match self.place_of(i, n) {
            Some(Place::Block(c, s)) => self.set_item(c, s, full(st)),
            _ => self.slot_put(i, n, st),
        }
        self.slot_changed(i, n);
    }

    /// `Slot.setChanged`.
    fn slot_changed(&mut self, i: usize, n: usize) {
        if let Some(Place::Block(c, _)) = self.place_of(i, n) {
            self.changed(c);
        }
    }

    /// `Slot.mayPlace` and its overrides.
    fn slot_may_place(&self, i: usize, n: usize, st: &Stack) -> bool {
        let info = self.p.data.item(&st.item);
        match self.place_of(i, n) {
            Some(Place::Block(Cont::One(p, rules), s)) => match rules {
                Rules::Shulker => info.is_none_or(|i| i.fits_in_containers),
                Rules::Crafter => !self.crafter_slot_disabled(p, s),
                Rules::Furnace => match s {
                    0 => true,
                    1 => info.is_some_and(|i| i.fuel) || st.item == "minecraft:bucket",
                    _ => false,
                },
                Rules::Brewing => match s {
                    4 => info.is_some_and(|i| i.brewing_fuel.is_some()),
                    3 => self.p.data.brewing_reagent(&st.item),
                    _ => self.p.data.brewing_input(&st.item),
                },
                Rules::Plain | Rules::Hopper => true,
            },
            Some(Place::CrafterResult(_)) | None => false,
            _ => true,
        }
    }

    /// `Slot.mayPickup` and its overrides.
    fn slot_may_pickup(&self, i: usize, n: usize) -> bool {
        !matches!(self.place_of(i, n), Some(Place::CrafterResult(_)) | None)
    }

    /// `Slot.getMaxStackSize(stack)`: a container's limit is 99.
    fn slot_max(&self, i: usize, n: usize, st: &Stack) -> u32 {
        let limit = match self.place_of(i, n) {
            Some(Place::Block(Cont::One(_, Rules::Furnace), 1)) if st.item == "minecraft:bucket" => 1,
            Some(Place::Block(Cont::One(_, Rules::Brewing), 0..=2)) => 1,
            _ => 99,
        };
        st.max.min(limit)
    }

    /// `Slot.allowModification`.
    fn slot_allow_modification(&self, i: usize, n: usize) -> bool {
        self.slot_may_pickup(i, n) && self.menu_item(i, n).is_none_or(|st| self.slot_may_place(i, n, &st))
    }

    /// `Slot.onTake`: a furnace's result gives the experience of what it cooked.
    fn slot_on_take(&mut self, i: usize, n: usize) {
        if let Some(Place::Block(Cont::One(p, Rules::Furnace), 2)) = self.place_of(i, n) {
            self.furnace_give_experience(i, p);
        }
        self.slot_changed(i, n);
    }

    /// `Slot.onQuickCraft(picked, original)`, once something of the slot was moved.
    fn slot_on_quick_craft(&mut self, i: usize, n: usize) {
        if let Some(Place::Block(Cont::One(p, Rules::Furnace), 2)) = self.place_of(i, n) {
            self.furnace_give_experience(i, p);
        }
    }

    /// `AbstractFurnaceBlockEntity.awardUsedRecipesAndPopExperience`, where the player stands.
    fn furnace_give_experience(&mut self, i: usize, pos: Pos) {
        let Some(Data::Container(inv)) = self.bes.get_mut(pos).map(|b| &mut b.data) else { return };
        let used = std::mem::take(&mut inv.cook.used);
        let at = self.entities[i].pos;
        self.furnace_pop_experience(pos, at, &used);
    }

    /// `Slot.remove`, which is `Container.removeItem`.
    fn slot_remove(&mut self, i: usize, n: usize, amount: u32) -> Option<Stack> {
        let mut there = self.menu_item(i, n)?;
        let out = Stack { count: amount.min(there.count), ..there.clone() };
        if out.count == 0 {
            return None;
        }
        there.count -= out.count;
        self.slot_put(i, n, Some(there));
        // Every container but a hopper marks itself changed.
        if !matches!(self.place_of(i, n), Some(Place::Block(Cont::One(_, Rules::Hopper), _))) {
            self.slot_removed_from(i, n);
        }
        Some(out)
    }

    /// The `setChanged` inside `Container.removeItem`: of the half that held the item.
    fn slot_removed_from(&mut self, i: usize, n: usize) {
        if let Some(Place::Block(c, s)) = self.place_of(i, n) {
            let at = self.container_part(c, s);
            self.block_entity_changed(at);
        }
    }

    /// `Slot.tryRemove`.
    fn slot_try_remove(&mut self, i: usize, n: usize, amount: u32, max: u32) -> Option<Stack> {
        if !self.slot_may_pickup(i, n) {
            return None;
        }
        let there = self.menu_item(i, n).map_or(0, |s| s.count);
        if !self.slot_allow_modification(i, n) && max < there {
            return None;
        }
        let out = self.slot_remove(i, n, amount.min(max))?;
        if self.menu_item(i, n).is_none() {
            self.slot_set(i, n, None);
        }
        Some(out)
    }

    /// `Slot.safeTake`.
    fn slot_safe_take(&mut self, i: usize, n: usize, amount: u32, max: u32) -> Option<Stack> {
        let out = self.slot_try_remove(i, n, amount, max)?;
        self.slot_on_take(i, n);
        Some(out)
    }

    /// `Slot.safeInsert(stack, amount)`: what is left of the stack.
    fn slot_safe_insert(&mut self, i: usize, n: usize, mut st: Stack, amount: u32) -> Option<Stack> {
        if st.count == 0 || !self.slot_may_place(i, n, &st) {
            return full(Some(st));
        }
        let there = self.menu_item(i, n);
        let room = self.slot_max(i, n, &st).saturating_sub(there.as_ref().map_or(0, |s| s.count));
        let moved = amount.min(st.count).min(room);
        if moved == 0 {
            return Some(st);
        }
        match there {
            None => {
                st.count -= moved;
                self.slot_set(i, n, Some(Stack { count: moved, ..st.clone() }));
            }
            Some(mut there) if same_item_same_components(&there, &st) => {
                st.count -= moved;
                there.count += moved;
                self.slot_put(i, n, Some(there.clone()));
                self.slot_set(i, n, Some(there));
            }
            Some(_) => {}
        }
        full(Some(st))
    }

    // Shift-clicks.

    /// `moveItemStackTo` of the stack in slot `from` into the slots `start..end`: onto like
    /// stacks first, then into the first empty slot that takes it. Whether any moved.
    fn move_item_stack_to(&mut self, i: usize, from: usize, start: usize, end: usize, backwards: bool) -> bool {
        let Some(mut st) = self.menu_item(i, from) else { return false };
        let order = |k: usize| if backwards { end - 1 - k } else { start + k };
        let mut any = false;
        if self.stackable(&st) {
            for n in (0..end - start).map(order) {
                if st.count == 0 {
                    break;
                }
                let Some(mut there) = self.menu_item(i, n) else { continue };
                if !same_item_same_components(&st, &there) {
                    continue;
                }
                let add = st.count.min(self.slot_max(i, n, &there).saturating_sub(there.count));
                if add == 0 {
                    continue;
                }
                st.count -= add;
                there.count += add;
                self.slot_put(i, from, Some(st.clone()));
                self.slot_put(i, n, Some(there));
                self.slot_changed(i, n);
                any = true;
            }
        }
        if st.count > 0 {
            for n in (0..end - start).map(order) {
                if self.menu_item(i, n).is_some() || !self.slot_may_place(i, n, &st) {
                    continue;
                }
                let part = Stack { count: st.count.min(self.slot_max(i, n, &st)), ..st.clone() };
                st.count -= part.count;
                self.slot_put(i, from, Some(st));
                self.slot_set(i, n, Some(part));
                self.slot_changed(i, n);
                any = true;
                break;
            }
        }
        any
    }

    /// `quickMoveStack`: the stack that was there, or `None` for `ItemStack.EMPTY`.
    fn quick_move_stack(&mut self, i: usize, n: usize) -> Option<Stack> {
        let clicked = self.menu_item(i, n)?;
        let (kind, size) = self.menu(i).map(|m| (m.kind, m.size()))?;
        let end = size + 36;
        let own = n < size;
        let moved = match kind {
            Kind::Chest | Kind::EnderChest | Kind::ShulkerBox | Kind::Hopper | Kind::Dispenser | Kind::Crafter => {
                if own {
                    self.move_item_stack_to(i, n, size, end, true)
                } else {
                    self.move_item_stack_to(i, n, 0, size, false)
                }
            }
            Kind::Furnace if n == 2 => self.move_item_stack_to(i, n, 3, 39, true),
            Kind::Furnace if own => self.move_item_stack_to(i, n, 3, 39, false),
            Kind::Furnace => {
                let pos = self.menu(i)?.halves[0].0;
                if self.p.data.cook(self.cooking_kind(self.get(pos)), &clicked.item).is_some() {
                    self.move_item_stack_to(i, n, 0, 1, false)
                } else if self.p.data.item(&clicked.item).is_some_and(|i| i.fuel) {
                    self.move_item_stack_to(i, n, 1, 2, false)
                } else {
                    self.move_between_rows(i, n, size)
                }
            }
            Kind::BrewingStand if own => self.move_item_stack_to(i, n, 5, 41, true),
            Kind::BrewingStand => {
                let reagent = self.p.data.brewing_reagent(&clicked.item);
                if self.p.data.item(&clicked.item).is_some_and(|i| i.brewing_fuel.is_some()) {
                    // Moving fuel ends the click there, before the slot is told.
                    if self.move_item_stack_to(i, n, 4, 5, false) {
                        return None;
                    }
                    !reagent || self.move_item_stack_to(i, n, 3, 4, false)
                } else if reagent {
                    self.move_item_stack_to(i, n, 3, 4, false)
                } else if self.p.data.brewing_input(&clicked.item) {
                    self.move_item_stack_to(i, n, 0, 3, false)
                } else {
                    self.move_between_rows(i, n, size)
                }
            }
        };
        if !moved {
            return None;
        }
        let left = self.menu_item(i, n);
        let count = left.as_ref().map_or(0, |s| s.count);
        if kind == Kind::Furnace && n == 2 && count < clicked.count {
            self.slot_on_quick_craft(i, n);
        }
        if left.is_none() {
            self.slot_set(i, n, None);
        } else {
            self.slot_changed(i, n);
        }
        if matches!(kind, Kind::Dispenser | Kind::Crafter | Kind::Furnace | Kind::BrewingStand) {
            if count == clicked.count {
                return None;
            }
            self.slot_on_take(i, n);
        }
        Some(clicked)
    }

    /// Between the player's three rows and its hotbar, for an item the block has no use for.
    fn move_between_rows(&mut self, i: usize, n: usize, size: usize) -> bool {
        if n < size + 27 {
            self.move_item_stack_to(i, n, size + 27, size + 36, false)
        } else {
            self.move_item_stack_to(i, n, size, size + 27, false)
        }
    }

    // Clicks.

    /// `AbstractContainerMenu.doClick`.
    fn menu_click(&mut self, i: usize, slot: i32, button: i32, input: ContainerInput) {
        let n = slot as usize;
        let status = self.menu(i).map_or(0, |m| m.drag.status);
        match input {
            ContainerInput::QuickCraft => self.menu_drag(i, slot, button),
            _ if status != 0 => self.reset_drag(i),
            ContainerInput::Pickup | ContainerInput::QuickMove if button == 0 || button == 1 => {
                let primary = button == 0;
                if slot == SLOT_CLICKED_OUTSIDE {
                    if let Some(mut st) = self.carried(i) {
                        let out = Stack { count: if primary { st.count } else { 1 }, ..st.clone() };
                        st.count -= out.count;
                        self.player_drop(i, out, true);
                        self.set_carried(i, Some(st));
                    }
                } else if slot >= 0 && input == ContainerInput::QuickMove {
                    if self.slot_may_pickup(i, n) {
                        while let Some(st) = self.quick_move_stack(i, n) {
                            if self.menu_item(i, n).is_none_or(|s| s.item != st.item) {
                                break;
                            }
                        }
                    }
                } else if slot >= 0 {
                    self.menu_pickup(i, n, primary);
                    self.slot_changed(i, n);
                }
            }
            ContainerInput::Swap if slot >= 0 && ((0..9).contains(&button) || button == 40) => {
                self.menu_swap(i, n, button as usize);
            }
            ContainerInput::Clone if slot >= 0 && self.is_creative(i) && self.carried(i).is_none() => {
                if let Some(st) = self.menu_item(i, n) {
                    self.set_carried(i, Some(Stack { count: st.max, ..st }));
                }
            }
            ContainerInput::Throw if slot >= 0 && self.carried(i).is_none() => {
                let amount = if button == 0 { 1 } else { self.menu_item(i, n).map_or(0, |s| s.count) };
                while let Some(st) = self.slot_safe_take(i, n, amount, u32::MAX) {
                    let item = st.item.clone();
                    self.player_drop(i, st, true);
                    if button != 1 || self.menu_item(i, n).is_none_or(|s| s.item != item) {
                        break;
                    }
                }
            }
            ContainerInput::PickupAll if slot >= 0 => self.menu_pickup_all(i, n, button),
            _ => {}
        }
    }

    fn reset_drag(&mut self, i: usize) {
        if let Some(m) = self.menu_mut(i) {
            m.drag.status = 0;
            m.drag.slots.clear();
        }
    }

    /// `canItemQuickReplace(slot, carried, true)`.
    fn can_quick_replace(&self, i: usize, n: usize, carried: &Stack) -> bool {
        self.menu_item(i, n)
            .is_none_or(|there| same_item_same_components(carried, &there) && there.count <= carried.max)
    }

    /// The `QUICK_CRAFT` branch of `doClick`.
    fn menu_drag(&mut self, i: usize, slot: i32, button: i32) {
        let carried = self.carried(i);
        let creative = self.is_creative(i);
        let Some(m) = self.menu_mut(i) else { return };
        let expected = std::mem::replace(&mut m.drag.status, button & 3);
        let (status, kind, slots) = (m.drag.status, m.drag.kind, m.drag.slots.clone());
        let Some(carried) = carried.filter(|_| (expected, status) == (1, 2) || expected == status) else {
            return self.reset_drag(i);
        };
        match status {
            0 => {
                m.drag.kind = button >> 2 & 3;
                if m.drag.kind <= 1 || m.drag.kind == 2 && creative {
                    m.drag.status = 1;
                    m.drag.slots.clear();
                } else {
                    self.reset_drag(i);
                }
            }
            1 => {
                let n = slot as usize;
                if self.can_quick_replace(i, n, &carried)
                    && self.slot_may_place(i, n, &carried)
                    && (kind == 2 || carried.count as usize > slots.len())
                    && !slots.contains(&n)
                    && let Some(m) = self.menu_mut(i)
                {
                    m.drag.slots.push(n);
                }
            }
            2 => {
                self.reset_drag(i);
                if let [n] = slots[..] {
                    self.menu_click(i, n as i32, kind, ContainerInput::Pickup);
                    return;
                }
                if slots.is_empty() {
                    return;
                }
                // `getQuickCraftPlaceCount`.
                let each = match kind {
                    0 => carried.count / slots.len() as u32,
                    1 => 1,
                    _ => carried.max,
                };
                let mut left = carried.count as i64;
                for &n in &slots {
                    if !self.can_quick_replace(i, n, &carried)
                        || !self.slot_may_place(i, n, &carried)
                        || kind != 2 && (carried.count as usize) < slots.len()
                    {
                        continue;
                    }
                    let had = self.menu_item(i, n).map_or(0, |s| s.count);
                    let count = (each + had).min(self.slot_max(i, n, &carried));
                    left -= count as i64 - had as i64;
                    self.slot_set(i, n, Some(Stack { count, ..carried.clone() }));
                }
                self.set_carried(i, Some(Stack { count: left.max(0) as u32, ..carried }));
            }
            _ => self.reset_drag(i),
        }
    }

    /// A plain click on slot `n`.
    fn menu_pickup(&mut self, i: usize, n: usize, primary: bool) {
        let (clicked, carried) = (self.menu_item(i, n), self.carried(i));
        let Some(clicked) = clicked else {
            if let Some(st) = carried {
                let amount = if primary { st.count } else { 1 };
                let left = self.slot_safe_insert(i, n, st, amount);
                self.set_carried(i, left);
            }
            return;
        };
        if !self.slot_may_pickup(i, n) {
            return;
        }
        let Some(mut carried) = carried else {
            let amount = if primary { clicked.count } else { clicked.count.div_ceil(2) };
            if let Some(out) = self.slot_try_remove(i, n, amount, u32::MAX) {
                self.set_carried(i, Some(out));
                self.slot_on_take(i, n);
            }
            return;
        };
        let same = same_item_same_components(&clicked, &carried);
        if self.slot_may_place(i, n, &carried) {
            if same {
                let amount = if primary { carried.count } else { 1 };
                let left = self.slot_safe_insert(i, n, carried, amount);
                self.set_carried(i, left);
            } else if carried.count <= self.slot_max(i, n, &carried) {
                self.set_carried(i, Some(clicked));
                self.slot_set(i, n, Some(carried));
            }
        } else if same
            && let Some(out) = self.slot_try_remove(i, n, clicked.count, carried.max.saturating_sub(carried.count))
        {
            carried.count += out.count;
            self.set_carried(i, Some(carried));
            self.slot_on_take(i, n);
        }
    }

    /// The `SWAP` branch of `doClick`: slot `n` and the inventory's slot `key` trade items.
    fn menu_swap(&mut self, i: usize, n: usize, key: usize) {
        match (self.inv_get(i, key), self.menu_item(i, n)) {
            (None, None) => {}
            (None, Some(there)) => {
                if self.slot_may_pickup(i, n) {
                    self.inv_set(i, key, Some(there));
                    self.slot_set(i, n, None);
                    self.slot_on_take(i, n);
                }
            }
            (Some(mut st), there) => {
                if !self.slot_may_place(i, n, &st) || there.is_some() && !self.slot_may_pickup(i, n) {
                    return;
                }
                let max = self.slot_max(i, n, &st);
                if st.count > max {
                    let part = Stack { count: max, ..st.clone() };
                    st.count -= max;
                    self.inv_set(i, key, Some(st));
                    self.slot_set(i, n, Some(part));
                    if let Some(mut there) = there {
                        self.slot_on_take(i, n);
                        if !self.inventory_add(i, &mut there) {
                            self.player_drop(i, there, true);
                        }
                    }
                } else {
                    let took = there.is_some();
                    self.inv_set(i, key, there);
                    self.slot_set(i, n, Some(st));
                    if took {
                        self.slot_on_take(i, n);
                    }
                }
            }
        }
    }

    /// The `PICKUP_ALL` branch of `doClick`: the partly filled slots first, then the full ones.
    fn menu_pickup_all(&mut self, i: usize, n: usize, button: i32) {
        let Some(mut carried) = self.carried(i) else { return };
        if self.menu_item(i, n).is_some() && self.slot_may_pickup(i, n) {
            return;
        }
        let len = self.menu_len(i);
        for pass in 0..2 {
            for k in 0..len {
                if carried.count >= carried.max {
                    break;
                }
                let t = if button == 0 { k } else { len - 1 - k };
                let Some(there) = self.menu_item(i, t) else { continue };
                if !self.can_quick_replace(i, t, &carried)
                    || !self.slot_may_pickup(i, t)
                    || pass == 0 && there.count == there.max
                {
                    continue;
                }
                if let Some(out) = self.slot_safe_take(i, t, there.count, carried.max - carried.count) {
                    carried.count += out.count;
                    self.set_carried(i, Some(carried.clone()));
                }
            }
        }
    }

    // What a player's client asks for.

    /// Clicks slot `slot` of player `player`'s open menu, numbered as in
    /// [`Sim::player_menu_slots`], or [`SLOT_CLICKED_OUTSIDE`]. Whether the server took the click.
    /// Mirrors `ServerGamePacketListenerImpl.handleContainerClick`.
    pub fn player_click(&mut self, player: u64, slot: i32, button: i32, input: ContainerInput) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        if self.is_spectator(i) || !self.is_alive(i) || !self.menu_still_valid(i) {
            return false;
        }
        if slot >= self.menu_len(i) as i32 || slot < 0 && slot != -1 && slot != SLOT_CLICKED_OUTSIDE {
            return false;
        }
        // The game throws on a drag that adds no slot.
        if slot < 0 && input == ContainerInput::QuickCraft && button & 3 == 1 {
            return false;
        }
        self.menu_click(i, slot, button, input);
        true
    }

    /// Drags the carried stack over `slots` and lets go: `kind` 0 shares it out, 1 puts one in
    /// each and 2, in creative, fills them.
    pub fn player_drag(&mut self, player: u64, kind: i32, slots: &[i32]) -> bool {
        let mut ok = self.player_click(player, SLOT_CLICKED_OUTSIDE, kind << 2, ContainerInput::QuickCraft);
        for &s in slots {
            ok &= self.player_click(player, s, kind << 2 | 1, ContainerInput::QuickCraft);
        }
        ok & self.player_click(player, SLOT_CLICKED_OUTSIDE, kind << 2 | 2, ContainerInput::QuickCraft)
    }

    /// The stack on player `player`'s cursor.
    pub fn player_carried(&self, player: u64) -> Option<Stack> {
        self.index_of(player).and_then(|i| self.carried(i))
    }

    /// Turns slot `slot` of the crafter player `player` looks into on or off; only an empty slot
    /// can be turned off. Mirrors `ServerGamePacketListenerImpl.handleContainerSlotStateChanged`
    /// and `CrafterBlockEntity.setSlotState`.
    pub fn player_set_crafter_slot(&mut self, player: u64, slot: usize, enabled: bool) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && !self.is_spectator(i)) else { return false };
        let Some(&(pos, uid)) = self.menu(i).filter(|m| m.kind == Kind::Crafter).and_then(|m| m.halves.first()) else {
            return false;
        };
        let Some(be) = self.bes.get_mut(pos).filter(|b| b.uid == uid) else { return false };
        let Data::Container(inv) = &mut be.data else { return false };
        if slot >= 9 || inv.items[slot].is_some() {
            return false;
        }
        inv.disabled = inv.disabled & !(1 << slot) | (!enabled as u16) << slot;
        self.block_entity_changed(pos);
        true
    }

    /// `AbstractContainerMenu.removed`: what is on the cursor goes back into the inventory.
    pub(crate) fn menu_removed(&mut self, i: usize, menu: &mut Menu) {
        if let Some(st) = menu.carried.take() {
            self.player_place_back(i, st);
        }
    }
}

//! The screens a player entity clicks in, as `AbstractContainerMenu` and its subclasses: their
//! slots, what each slot takes and gives, and every way of clicking them. Which block opens which
//! menu, and when it closes, is in [`crate::container`].

use crate::Sim;
use crate::items::{Cont, Grid, Rules, grid_cells};
use crate::living::Slot;
use crate::mob::equipment::equippable_slot;
use crate::mob::kinds::HorseExt;
use crate::mob::inventory::same_item_same_components;
use crate::world::{Data, Stack};
use rdk_core::Pos;
use std::borrow::Cow;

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
    Lectern,
    /// `CraftingMenu`.
    Crafting,
    Anvil,
    Grindstone,
    Smithing,
    Stonecutter,
    Enchanting,
    Loom,
    Cartography,
    Beacon,
    /// `MerchantMenu`, with the merchant as its `entity`.
    Merchant,
    /// `HorseInventoryMenu` or `NautilusInventoryMenu`: the saddle, the body armor, and what the
    /// chests on it hold.
    Mount,
    /// `InventoryMenu`, which is there whenever no other menu is.
    #[default]
    Inventory,
}

impl Kind {
    /// The block, or `#tag`, that a menu with a `ContainerLevelAccess` needs to stay open.
    pub(crate) fn block(self) -> Option<&'static str> {
        Some(match self {
            Kind::Crafting => "minecraft:crafting_table",
            Kind::Anvil => "#minecraft:anvil",
            Kind::Grindstone => "minecraft:grindstone",
            Kind::Smithing => "minecraft:smithing_table",
            Kind::Stonecutter => "minecraft:stonecutter",
            Kind::Enchanting => "minecraft:enchanting_table",
            Kind::Loom => "minecraft:loom",
            Kind::Cartography => "minecraft:cartography_table",
            Kind::Beacon => "minecraft:beacon",
            _ => return None,
        })
    }

    /// The slot the menu gives its result from.
    pub(crate) fn result_slot(self) -> Option<usize> {
        match self {
            Kind::Crafting | Kind::Inventory => Some(0),
            Kind::Stonecutter => Some(1),
            Kind::Anvil | Kind::Grindstone | Kind::Cartography | Kind::Merchant => Some(2),
            Kind::Smithing | Kind::Loom => Some(3),
            _ => None,
        }
    }

    /// Whether it is one of the menus of `workstation` or `merchant`.
    fn is_bench(self) -> bool {
        self == Kind::Merchant || self.block().is_some() && self != Kind::Crafting
    }
}

/// A player's open menu: what is behind it, the stack on the cursor and the drag under way.
#[derive(Clone, Debug, Default)]
pub struct Menu {
    pub(crate) kind: Kind,
    /// The block entities, in `CompoundContainer` order. A replacement at the same position is
    /// not the container the player opened.
    pub(crate) halves: Vec<(Pos, u64)>,
    /// The minecart or boat whose slots these are.
    pub(crate) entity: Option<u64>,
    /// Where that entity was when it left the world.
    pub(crate) gone_at: Option<[f64; 3]>,
    /// How many slots the chests on a mount had when it was opened.
    pub(crate) chests: usize,
    /// `ContainerLevelAccess`: the block of a menu that keeps its own items.
    pub(crate) block: Option<Pos>,
    /// The menu's own container, such as a crafting grid, and its `ResultContainer`.
    own: Vec<Option<Stack>>,
    result: Option<Stack>,
    pub(crate) bench: crate::workstation::Bench,
    carried: Option<Stack>,
    drag: Drag,
    /// The slot of a bundle and `BundleContents.selectedItem` in it.
    pub(crate) bundle_selected: Option<(usize, usize)>,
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
    /// A slot of the minecart, boat or mount.
    Entity(usize),
    /// The mount's saddle or body armor (`ArmorSlot`), and a slot of its chests, by its index.
    Tack(usize, Slot),
    Pack(usize, usize),
    /// `LecternBlockEntity.bookAccess`.
    Book(Pos),
    /// A slot of the menu's own container.
    Own(usize),
    /// The menu's result slot.
    Result,
    /// The inventory's armor slots 36 to 39 (`ArmorSlot`) and the off hand, 40.
    Worn(usize),
}

fn full(st: Option<Stack>) -> Option<Stack> {
    st.filter(|s| s.count > 0 && s.item != "minecraft:air")
}

impl Menu {
    pub(crate) fn new(kind: Kind, halves: Vec<(Pos, u64)>) -> Menu {
        Menu { kind, halves, ..Menu::default() }
    }

    pub(crate) fn at_block(kind: Kind, pos: Pos) -> Menu {
        Menu { kind, block: Some(pos), ..Menu::default() }
    }

    pub(crate) fn of_entity(kind: Kind, uid: u64) -> Menu {
        Menu { kind, entity: Some(uid), ..Menu::default() }
    }

    /// The width of its crafting grid.
    fn grid_width(&self) -> usize {
        if self.kind == Kind::Crafting { 3 } else { 2 }
    }

    /// How many slots come before the player's own 36.
    fn size(&self) -> usize {
        match self.kind {
            Kind::Chest | Kind::EnderChest | Kind::ShulkerBox => 27 * self.halves.len().max(1),
            Kind::Hopper | Kind::BrewingStand => 5,
            Kind::Dispenser | Kind::Crafter | Kind::Inventory => 9,
            Kind::Furnace | Kind::Anvil | Kind::Grindstone | Kind::Cartography | Kind::Merchant => 3,
            Kind::Smithing | Kind::Loom => 4,
            Kind::Stonecutter | Kind::Enchanting => 2,
            Kind::Mount => 2 + self.chests,
            Kind::Lectern | Kind::Beacon => 1,
            Kind::Crafting => 10,
        }
    }

    /// `slots.size()`.
    fn slots(&self) -> usize {
        match self.kind {
            Kind::Lectern => 1,
            Kind::Crafter | Kind::Inventory => self.size() + 37,
            _ => self.size() + 36,
        }
    }

    /// The container's slots first, then the player's three rows, then the hotbar
    /// (`addStandardInventorySlots`).
    fn place(&self, n: usize) -> Place {
        if n >= self.size() && n < self.size() + 36 {
            return Place::Player((n - self.size() + 9) % 36);
        }
        if self.entity.is_some() && self.kind != Kind::Merchant {
            return Place::Entity(n);
        }
        match (self.kind, n) {
            (kind, n) if kind.result_slot() == Some(n) => return Place::Result,
            (Kind::Inventory, 5..=8) => return Place::Worn(39 - (n - 5)),
            (Kind::Inventory, 45) => return Place::Worn(40),
            (Kind::Crafting | Kind::Inventory, _) => return Place::Own(n - 1),
            (kind, n) if kind.is_bench() => return Place::Own(n),
            _ => {}
        }
        let first = self.halves[0].0;
        if n >= self.size() {
            return Place::CrafterResult(first);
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
            Kind::Lectern => Place::Book(first),
            _ => Place::Own(n),
        }
    }
}

impl Sim {
    /// `Player.containerMenu`.
    pub(crate) fn menu(&self, i: usize) -> Option<&Menu> {
        let p = self.player_state(i)?;
        Some(p.container_menu.as_ref().unwrap_or(&p.inventory_menu))
    }

    pub(crate) fn menu_mut(&mut self, i: usize) -> Option<&mut Menu> {
        let p = self.living_mut(i).player.as_mut()?;
        Some(p.container_menu.as_mut().unwrap_or(&mut p.inventory_menu))
    }

    /// `stillValid`: each block entity must still be there and within the interaction range plus
    /// four. A new obstruction does not close an open menu.
    pub(crate) fn menu_still_valid(&self, i: usize) -> bool {
        let Some(m) = self.menu(i) else { return false };
        let block = |p: Pos| {
            let info = self.p.info(self.get(p));
            m.kind.block().is_none_or(|b| b.strip_prefix('#').map_or(info.id == b, |tag| info.has_tag(tag)))
        };
        m.halves
            .iter()
            .all(|&(p, uid)| self.bes.get(p).is_some_and(|b| b.uid == uid) && self.in_container_range(i, p, 4.0))
            && m.block.is_none_or(|p| block(p) && self.in_container_range(i, p, 4.0))
            && m.entity.is_none_or(|v| {
                self.index_of(v).is_some_and(|v| self.entities[v].alive && self.in_entity_range(i, v, 4.0))
            })
            // `hasInventoryChanged`: putting chests on makes the mount a new container.
            && (m.kind != Kind::Mount
                || m.entity.and_then(|v| self.index_of(v)).is_some_and(|v| self.mount_chests(v).len() == m.chests))
            && (m.kind != Kind::Merchant || self.merchant_trades_with(i))
            // `LecternBlockEntity.hasBook`.
            && (m.kind != Kind::Lectern
                || self.lectern_book(m.halves[0].0).is_some_and(|b| {
                    self.item_component(&b, "minecraft:written_book_content").is_some()
                        || self.writable_book(&b)
                }))
    }

    pub(crate) fn menu_len(&self, i: usize) -> usize {
        self.menu(i).map_or(0, Menu::slots)
    }

    pub(crate) fn carried(&self, i: usize) -> Option<Stack> {
        self.menu(i)?.carried.clone()
    }

    pub(crate) fn set_carried(&mut self, i: usize, st: Option<Stack>) {
        if let Some(m) = self.menu_mut(i) {
            m.carried = full(st);
        }
    }

    /// `inventoryMenu.getCraftSlots().getItem(slot)`.
    pub(crate) fn inventory_craft_slot(&self, i: usize, slot: usize) -> Option<Stack> {
        self.player_state(i)?.inventory_menu.own.get(slot)?.clone()
    }

    /// `inventoryMenu.getCraftSlots().setItem`, and `slotsChanged` after it.
    pub(crate) fn set_inventory_craft_slot(&mut self, i: usize, slot: usize, st: Option<Stack>) {
        if let Some(p) = self.living_mut(i).player.as_mut() {
            let own = &mut p.inventory_menu.own;
            own.resize(own.len().max(4), None);
            own[slot] = full(st);
        }
        self.inventory_menu_changed(i);
    }

    /// `inventoryMenu.slotsChanged(inventory)`, whatever menu is open.
    pub(crate) fn inventory_menu_changed(&mut self, i: usize) {
        let Some(open) = self.living_mut(i).player.as_mut().map(|p| p.container_menu.take()) else { return };
        self.crafting_grid_changed(i);
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.container_menu = open;
        }
    }

    // Slots.

    fn place_of(&self, i: usize, n: usize) -> Option<Place> {
        let m = self.menu(i).filter(|m| n < m.slots())?;
        Some(match m.place(n) {
            Place::Entity(n) => {
                let v = self.index_of(m.entity?)?;
                match n {
                    _ if m.kind != Kind::Mount => Place::Block(Cont::Cart(v), n),
                    0 => Place::Tack(v, Slot::Saddle),
                    1 => Place::Tack(v, Slot::Body),
                    _ => Place::Pack(v, n - 2),
                }
            }
            place => place,
        })
    }

    /// `Slot.getItem`.
    pub(crate) fn menu_item(&self, i: usize, n: usize) -> Option<Stack> {
        full(match self.place_of(i, n)? {
            Place::Block(c, s) => self.item(c, s).map(Cow::into_owned),
            Place::Ender(s) => self.player_state(i)?.ender_chest[s].clone(),
            Place::Player(s) => self.inv_get(i, s),
            Place::CrafterResult(p) => self.crafter_result(p),
            Place::Entity(_) => None,
            Place::Book(p) => self.lectern_book(p),
            Place::Own(s) => self.menu(i)?.own.get(s).cloned().flatten(),
            Place::Result => self.menu(i)?.result.clone(),
            Place::Worn(s) => self.inv_get(i, s),
            Place::Tack(v, slot) => self.living(v).item(slot).cloned(),
            Place::Pack(v, s) => self.mount_chests(v).get(s).cloned().flatten(),
        })
    }

    /// Changes the stack in a slot in place, which tells its container nothing.
    pub(crate) fn slot_put(&mut self, i: usize, n: usize, st: Option<Stack>) {
        match self.place_of(i, n) {
            Some(Place::Block(c, s)) => self.put_stack(c, s, st),
            Some(Place::Ender(s)) => {
                if let Some(p) = self.living_mut(i).player.as_mut() {
                    p.ender_chest[s] = full(st);
                }
            }
            Some(Place::Player(s) | Place::Worn(s)) => self.inv_set(i, s, st),
            Some(Place::Own(s)) => {
                if let Some(m) = self.menu_mut(i) {
                    if m.own.len() <= s {
                        m.own.resize(s + 1, None);
                    }
                    m.own[s] = full(st);
                }
            }
            Some(Place::Tack(v, slot)) => self.living_mut(v).equipment[slot as usize] = full(st),
            Some(Place::Pack(v, s)) => {
                if let Some(there) = self.mob_ext_mut::<HorseExt>(v).and_then(|h| h.inventory.get_mut(s)) {
                    *there = full(st);
                }
            }
            Some(Place::Result) => {
                if let Some(m) = self.menu_mut(i) {
                    m.result = full(st);
                }
            }
            Some(Place::CrafterResult(_) | Place::Entity(_) | Place::Book(_)) | None => {}
        }
    }

    /// `Slot.setByPlayer(stack, previous)`: what is worn makes its sound and vibration first.
    pub(crate) fn slot_set_by_player(&mut self, i: usize, n: usize, st: Option<Stack>, previous: Option<&Stack>) {
        if let Some(Place::Worn(s)) = self.place_of(i, n) {
            let worn = [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::OffHand][s - 36];
            self.living_on_equip_item(i, worn, previous, st.as_ref());
        }
        if let Some(Place::Tack(v, slot)) = self.place_of(i, n) {
            self.living_on_equip_item(v, slot, previous, st.as_ref());
        }
        self.slot_set(i, n, st);
    }

    /// `Slot.set`: `Container.setItem`, then `setChanged`.
    pub(crate) fn slot_set(&mut self, i: usize, n: usize, st: Option<Stack>) {
        match self.place_of(i, n) {
            Some(Place::Block(c, s)) => self.set_item(c, s, full(st)),
            Some(Place::Own(_)) => {
                self.slot_put(i, n, st);
                self.menu_slots_changed(i);
            }
            // `Mob.createEquipmentSlotContainer`: `setTheItem`.
            Some(Place::Tack(v, slot)) => {
                let st = full(st);
                let there = st.is_some();
                self.mob_set_item_slot(v, slot, st);
                if there {
                    self.mob_set_guaranteed_drop(v, slot);
                    self.mob_mut(v).persistent = true;
                }
            }
            _ => self.slot_put(i, n, st),
        }
        self.slot_changed(i, n);
    }

    /// `Slot.setChanged`.
    fn slot_changed(&mut self, i: usize, n: usize) {
        match self.place_of(i, n) {
            Some(Place::Block(c, _)) => self.changed(c),
            Some(Place::Book(p)) => self.block_entity_changed(p),
            Some(Place::Own(_)) if self.menu(i).is_some_and(|m| m.kind.is_bench()) => self.bench_changed(i),
            _ => {}
        }
    }

    /// `Slot.mayPlace` and its overrides.
    pub(crate) fn slot_may_place(&self, i: usize, n: usize, st: &Stack) -> bool {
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
            Some(Place::CrafterResult(_) | Place::Result) | None => false,
            Some(Place::Own(s)) => self.menu(i).is_some_and(|m| self.bench_may_place(m.kind, s, st)),
            Some(Place::Tack(v, slot)) => {
                equippable_slot(&st.item) == Some(slot)
                    && self.living_can_use_slot(v, slot)
                    && self.equippable_allows(st, v)
            }
            // `LivingEntity.isEquippableInSlot`.
            Some(Place::Worn(s)) if s < 40 => {
                let worn = [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head][s - 36];
                equippable_slot(&st.item) == Some(worn) && self.equippable_allows(st, i)
            }
            _ => true,
        }
    }

    /// `Slot.mayPickup` and its overrides.
    pub(crate) fn slot_may_pickup(&self, i: usize, n: usize) -> bool {
        match self.place_of(i, n) {
            Some(Place::CrafterResult(_)) | None => false,
            Some(Place::Result) => self.bench_may_take_result(i),
            // `ArmorSlot`: a binding curse holds, but not in creative.
            Some(Place::Worn(36..=39) | Place::Tack(..)) => {
                self.is_creative(i)
                    || self.menu_item(i, n).is_none_or(|st| !self.ench_has(&st, "minecraft:prevent_armor_change"))
            }
            _ => true,
        }
    }

    /// `Slot.getMaxStackSize(stack)`: a container's limit is 99.
    fn slot_max(&self, i: usize, n: usize, st: &Stack) -> u32 {
        let limit = match self.place_of(i, n) {
            Some(Place::Block(Cont::One(_, Rules::Furnace), 1)) if st.item == "minecraft:bucket" => 1,
            Some(Place::Block(Cont::One(_, Rules::Brewing), 0..=2) | Place::Worn(36..=39) | Place::Book(_) | Place::Tack(..)) => 1,
            Some(Place::Own(s)) => self.menu(i).map_or(99, |m| Sim::bench_slot_max(m.kind, s)),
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
        if let Some(Place::Result) = self.place_of(i, n) {
            return self.menu_result_taken(i);
        }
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
        let recipes: Vec<String> = used.into_iter().map(|(id, _)| id).collect();
        let uid = self.entities[i].uid;
        self.change_recipes(uid, &recipes, true);
    }

    /// `Slot.remove`, which is `Container.removeItem`.
    pub(crate) fn slot_remove(&mut self, i: usize, n: usize, amount: u32) -> Option<Stack> {
        let mut there = self.menu_item(i, n)?;
        let out = Stack { count: amount.min(there.count), ..there.clone() };
        match self.place_of(i, n)? {
            // `ResultContainer.removeItem` gives all of it, however little is asked for.
            Place::Result => {
                self.slot_put(i, n, None);
                return Some(there);
            }
            Place::Book(p) if out.count > 0 => return self.lectern_take_book(p),
            _ => {}
        }
        if out.count == 0 {
            return None;
        }
        there.count -= out.count;
        self.slot_put(i, n, Some(there));
        // The `setChanged` inside `Container.removeItem`, of the half that held the item; a hopper
        // has none, and a minecart's does nothing.
        match self.place_of(i, n) {
            Some(Place::Block(Cont::One(_, Rules::Hopper) | Cont::Cart(_), _)) => {}
            Some(Place::Block(c, s)) => {
                let at = self.container_part(c, s);
                self.block_entity_changed(at);
            }
            Some(Place::Own(_)) => self.menu_slots_changed(i),
            _ => {}
        }
        Some(out)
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
        let mut out = self.slot_remove(i, n, amount.min(max))?;
        self.map_post_process(i, n, &mut out);
        if self.menu_item(i, n).is_none() {
            self.slot_set_by_player(i, n, None, Some(&out));
        }
        Some(out)
    }

    /// `Slot.safeTake`.
    pub(crate) fn slot_safe_take(&mut self, i: usize, n: usize, amount: u32, max: u32) -> Option<Stack> {
        let out = self.slot_try_remove(i, n, amount, max)?;
        self.slot_on_take(i, n);
        Some(out)
    }

    /// `Slot.safeInsert(stack, amount)`: what is left of the stack.
    pub(crate) fn slot_safe_insert(&mut self, i: usize, n: usize, mut st: Stack, amount: u32) -> Option<Stack> {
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
                self.slot_set_by_player(i, n, Some(Stack { count: moved, ..st.clone() }), None);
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
    pub(crate) fn move_item_stack_to(&mut self, i: usize, from: usize, start: usize, end: usize, backwards: bool) -> bool {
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
                self.slot_set_by_player(i, n, Some(part), None);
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
        // `Item.onCraftedBy`, before the stack is moved: a map is made even without room for it.
        let mut made = clicked.clone();
        self.map_post_process(i, n, &mut made);
        if made != clicked {
            self.set_menu_result(i, Some(made));
        }
        let moved = match kind {
            Kind::Chest | Kind::EnderChest | Kind::ShulkerBox | Kind::Hopper | Kind::Dispenser | Kind::Crafter => {
                if own {
                    self.move_item_stack_to(i, n, size, end, true)
                } else {
                    self.move_item_stack_to(i, n, 0, size, false)
                }
            }
            Kind::Lectern => return None,
            Kind::Mount if own => self.move_item_stack_to(i, n, size, end, true),
            Kind::Mount => match [1, 0].into_iter().find(|&t| {
                self.slot_may_place(i, t, &clicked) && self.menu_item(i, t).is_none()
            }) {
                Some(t) => self.move_item_stack_to(i, n, t, t + 1, false),
                None if size > 2 && self.move_item_stack_to(i, n, 2, size, false) => true,
                None => {
                    // The game ends the click here even when the item has moved.
                    self.move_between_rows(i, n, size);
                    return None;
                }
            },
            Kind::Crafting | Kind::Inventory if n == 0 => self.move_item_stack_to(i, n, size, end, true),
            Kind::Crafting if own => self.move_item_stack_to(i, n, size, end, false),
            Kind::Crafting => {
                self.move_item_stack_to(i, n, 1, 10, false) || self.move_between_rows(i, n, size)
            }
            Kind::Inventory => {
                let worn = self.equipment_slot_for_item(i, &clicked);
                let armor = [Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet].iter().position(|&s| s == worn);
                match armor.map(|a| 5 + a).or((worn == Slot::OffHand).then_some(45)) {
                    _ if own => self.move_item_stack_to(i, n, size, end, false),
                    Some(to) if self.menu_item(i, to).is_none() => self.move_item_stack_to(i, n, to, to + 1, false),
                    _ if n == 45 => self.move_item_stack_to(i, n, size, end, false),
                    _ => self.move_between_rows(i, n, size),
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
            Kind::Enchanting | Kind::Beacon if own => self.move_item_stack_to(i, n, size, end, true),
            _ if own => {
                self.move_item_stack_to(i, n, size, end, kind.result_slot() == Some(n))
            }
            Kind::Enchanting if clicked.item == "minecraft:lapis_lazuli" => self.move_item_stack_to(i, n, 1, 2, true),
            Kind::Enchanting => {
                if self.menu_item(i, 0).is_some() {
                    return None;
                }
                self.slot_put(i, n, Some(Stack { count: clicked.count - 1, ..clicked.clone() }));
                self.slot_set(i, 0, Some(Stack { count: 1, ..clicked.clone() }));
                true
            }
            _ => match self.bench_quick_move(i, kind, &clicked) {
                Some((start, end)) => self.move_item_stack_to(i, n, start, end, false),
                None => self.move_between_rows(i, n, size),
            },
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
            // `InventoryMenu` alone tells `setByPlayer` what was there.
            let previous = (kind == Kind::Inventory).then_some(&clicked);
            self.slot_set_by_player(i, n, None, previous);
        } else {
            self.slot_changed(i, n);
        }
        if !matches!(kind, Kind::Chest | Kind::EnderChest | Kind::ShulkerBox | Kind::Hopper | Kind::Mount) {
            if count == clicked.count {
                return None;
            }
            self.slot_on_take(i, n);
            // What of a crafted stack did not fit is thrown.
            if let Some(left) = left
                && matches!(kind, Kind::Crafting | Kind::Inventory | Kind::Stonecutter)
                && kind.result_slot() == Some(n)
            {
                self.player_drop(i, left, false);
            }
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
                    if !self.bundle_click(i, n, primary) {
                        self.menu_pickup(i, n, primary);
                    }
                    self.slot_changed(i, n);
                }
            }
            ContainerInput::Swap if slot >= 0 && ((0..9).contains(&button) || button == 40) => {
                self.menu_swap(i, n, button as usize);
            }
            ContainerInput::Clone if slot >= 0 && self.is_creative(i) && self.carried(i).is_none() => {
                if let Some(st) = self.menu_item(i, n) {
                    let mut copy = Stack { count: st.max, ..st };
                    // `safeClone` of a result slot crafts the copy.
                    self.map_post_process(i, n, &mut copy);
                    self.set_carried(i, Some(copy));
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
                    let previous = self.menu_item(i, n);
                    self.slot_set_by_player(i, n, Some(Stack { count, ..carried.clone() }), previous.as_ref());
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
                self.slot_set_by_player(i, n, Some(carried), Some(&clicked));
                self.set_carried(i, Some(clicked));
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
            (None, Some(mut there)) => {
                if self.slot_may_pickup(i, n) {
                    self.map_post_process(i, n, &mut there);
                    self.inv_set(i, key, Some(there));
                    let previous = self.menu_item(i, n);
                    self.slot_set_by_player(i, n, None, previous.as_ref());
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
                    self.slot_set_by_player(i, n, Some(part), there.as_ref());
                    if let Some(mut there) = there {
                        self.slot_on_take(i, n);
                        if !self.inventory_add(i, &mut there) {
                            self.player_drop(i, there, true);
                        }
                    }
                } else {
                    self.inv_set(i, key, there.clone());
                    let previous = self.menu_item(i, n);
                    self.slot_set_by_player(i, n, Some(st), previous.as_ref());
                    if there.is_some() {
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
        let gives = self.menu(i).is_some_and(|m| matches!(m.kind, Kind::Anvil | Kind::Grindstone | Kind::Loom));
        let trades = self.menu(i).is_some_and(|m| m.kind == Kind::Merchant);
        for pass in 0..2 {
            for k in 0..len {
                if carried.count >= carried.max {
                    break;
                }
                let t = if button == 0 { k } else { len - 1 - k };
                let Some(there) = self.menu_item(i, t) else { continue };
                if !self.can_quick_replace(i, t, &carried)
                    || !self.slot_may_pickup(i, t)
                    // `canTakeItemForPickAll`.
                    || trades
                    || !gives && matches!(self.place_of(i, t), Some(Place::Result))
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

    /// `removed`: what is on the cursor goes back into the inventory, then what the menu's own
    /// slots hold (`clearContainer`). A player that is gone drops it.
    pub(crate) fn menu_removed(&mut self, i: usize, menu: Menu) {
        if menu.kind == Kind::Merchant {
            self.merchant_closed(&menu);
        }
        let gone = !self.entities[i].alive;
        if let Some(st) = menu.carried {
            if gone {
                self.player_drop(i, st, false);
            } else {
                self.player_place_back(i, st);
            }
        }
        for st in menu.own.into_iter().flatten() {
            if gone || menu.kind == Kind::Beacon {
                // `BeaconMenu.removed` throws its payment.
                self.player_drop(i, st, false);
            } else {
                self.player_place_back(i, st);
            }
        }
    }

    // Menus that keep their own items.

    /// `slotsChanged` of the menu's own container.
    fn menu_slots_changed(&mut self, i: usize) {
        match self.menu(i).map(|m| m.kind) {
            Some(Kind::Crafting | Kind::Inventory) => self.crafting_grid_changed(i),
            Some(kind) if kind.is_bench() => self.bench_changed(i),
            _ => {}
        }
    }

    /// `slotsChanged(player.getInventory())`: only the menus that do not ask which container
    /// changed look at theirs again.
    pub(crate) fn menu_grid_changed(&mut self, i: usize) {
        match self.menu(i).map(|m| m.kind) {
            Some(Kind::Crafting | Kind::Inventory) => self.crafting_grid_changed(i),
            Some(Kind::Merchant | Kind::Loom | Kind::Stonecutter | Kind::Cartography) => self.bench_changed(i),
            _ => {}
        }
    }

    /// `onTake` of the menu's result slot.
    fn menu_result_taken(&mut self, i: usize) {
        if self.menu(i).is_some_and(|m| m.kind.is_bench()) {
            self.bench_result_taken(i);
        } else {
            self.crafting_result_taken(i);
        }
    }

    /// `ResultContainer.setItem`.
    pub(crate) fn set_menu_result(&mut self, i: usize, st: Option<Stack>) {
        if let Some(m) = self.menu_mut(i) {
            m.result = full(st);
        }
    }

    /// The menu's crafting grid as the three by three cells recipes are matched on.
    pub(crate) fn menu_grid(&self, i: usize) -> Option<Grid> {
        let m = self.menu(i)?;
        let w = m.grid_width();
        let mut items = vec![None; 9];
        for (k, st) in m.own.iter().enumerate() {
            items[k / w * 3 + k % w] = st.clone();
        }
        Some(grid_cells(&items))
    }

    fn crafting_grid_changed(&mut self, i: usize) {
        self.show_crafted(i, None);
    }

    /// `CraftingMenu.slotChangedCraftingGrid`, with the recipe just placed as a hint.
    pub(crate) fn show_crafted(&mut self, i: usize, hint: Option<&str>) {
        let Some(grid) = self.menu_grid(i) else { return };
        // `RecipeManager.getRecipeFor`: the recipe hinted at comes before the first that matches.
        let hinted = hint.and_then(|id| self.p.data.recipes.iter().position(|r| r.id == id));
        let hinted = hinted.filter(|&k| self.recipe_matches(&self.p.data.recipes[k], &grid) == Ok(true));
        let made = match hinted {
            Some(k) => Ok(self.assemble(k, &grid).map(|st| (k, st))),
            None => self.craft(&grid),
        };
        let mut made = made.unwrap_or_else(|why| {
            self.note(self.entities[i].block_pos(), why);
            None
        });
        if let Some((k, _)) = made
            && let recipe = self.p.data.recipes[k].id.clone()
            && self.recipe_withheld(i, &recipe)
        {
            made = None;
        }
        self.set_menu_result(i, made.map(|m| m.1));
    }

    /// `ResultSlot.onTake`: the recipe used is learnt (`awardUsedRecipes`), one of each ingredient
    /// is used, and what it leaves behind stays in its slot, joins the inventory or is thrown.
    fn crafting_result_taken(&mut self, i: usize) {
        let Some(grid) = self.menu_grid(i) else { return };
        let mut remaining = Grid::default();
        if let Ok(Some(k)) = self.crafting_recipe(&grid) {
            remaining = self.remaining_items(k, &grid);
            let (uid, recipe) = (self.entities[i].uid, self.p.data.recipes[k].id.clone());
            self.change_recipes(uid, &[recipe], true);
        }
        let w = self.menu(i).map_or(3, Menu::grid_width);
        for (k, cell) in grid.iter().enumerate() {
            if cell.is_none() {
                continue;
            }
            let n = 1 + k / 3 * w + k % 3;
            self.slot_remove(i, n, 1);
            let Some(mut left) = remaining[k].take() else { continue };
            match self.menu_item(i, n) {
                None => self.slot_set(i, n, Some(left)),
                Some(there) if same_item_same_components(&there, &left) => {
                    left.count += there.count;
                    self.slot_set(i, n, Some(left));
                }
                Some(_) => self.player_add_or_drop(i, left),
            }
        }
    }

    /// Presses button `id` of player `player`'s open menu. A lectern's are 1 and 2 to turn a page
    /// back and forward, 3 to take the book, and 100 and up to open it at a page; an enchanting
    /// table's are its offers, and a stonecutter's or loom's what it can make. Whether the menu
    /// took it. Mirrors `ServerGamePacketListenerImpl.handleContainerButtonClick`.
    pub fn player_menu_button(&mut self, player: u64, id: i32) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && !self.is_spectator(i)) else { return false };
        if !self.menu_still_valid(i) {
            return false;
        }
        let Some(m) = self.menu(i) else { return false };
        match m.kind {
            Kind::Lectern => {
                let pos = m.halves[0].0;
                self.lectern_button(i, pos, id)
            }
            _ => self.bench_button(i, id),
        }
    }

    /// `LecternMenu.clickMenuButton`.
    fn lectern_button(&mut self, i: usize, pos: Pos, id: i32) -> bool {
        let page = self.lectern_page(pos);
        match id {
            100.. => self.lectern_set_page(pos, id - 100),
            1 => self.lectern_set_page(pos, page - 1),
            2 => self.lectern_set_page(pos, page + 1),
            3 if !self.may_build(i) => return false,
            3 => {
                let book = self.lectern_take_book(pos);
                self.block_entity_changed(pos);
                if let Some(book) = book {
                    self.player_add_or_drop(i, book);
                }
            }
            _ => return false,
        }
        true
    }
}

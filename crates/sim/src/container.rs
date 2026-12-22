//! A player entity looking into a chest, barrel, ender chest or shulker box. The bench player has no
//! client and opens no menus. The lid, signal and vibrations go through the same opener
//! counters as a copper golem's, in [`crate::beblock`].

use crate::enchant::{Rng, intern};
use crate::items::{Cont, Rules};
use crate::loot::LootParams;
use crate::mob::inventory::same_item_same_components;
use crate::world::{Data, Stack};
use crate::{Sim, Slot};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// The block entities behind a player's `ChestMenu`, in `CompoundContainer` order.
/// A replacement at the same position is not the container the player opened.
#[derive(Clone, Debug)]
pub struct Menu {
    halves: Vec<(Pos, u64)>,
    ender: bool,
    shulker: bool,
}

/// `ChestMenu.addChestGrid` and `AbstractContainerMenu.addStandardInventorySlots`.
#[derive(Clone, Copy)]
enum MenuSlot {
    Block(Cont, usize),
    Ender(usize),
    Player(usize),
}

impl Menu {
    fn size(&self) -> usize {
        27 * self.halves.len()
    }

    /// The chest first, then the player's three rows, then the hotbar.
    fn slot(&self, index: usize) -> MenuSlot {
        if index >= self.size() {
            return MenuSlot::Player((index - self.size() + 9) % 36);
        }
        if self.ender {
            return MenuSlot::Ender(index);
        }
        let first = self.halves[0].0;
        let block = match self.halves.get(1) {
            Some(&(second, _)) => Cont::Two(first, second),
            None => Cont::One(first, if self.shulker { Rules::Shulker } else { Rules::Plain }),
        };
        MenuSlot::Block(block, index)
    }

    /// `CompoundContainer.stillValid`: both block entities must be in reach.
    fn still_valid(&self, sim: &Sim, i: usize) -> bool {
        self.halves
            .iter()
            .all(|&(p, uid)| sim.bes.get(p).is_some_and(|b| b.uid == uid) && sim.in_container_range(i, p, 4.0))
    }
}

impl MenuSlot {
    fn get(self, sim: &Sim, i: usize) -> Option<Stack> {
        match self {
            Self::Block(c, slot) => sim.item(c, slot).cloned(),
            Self::Ender(slot) => sim.player_state(i)?.ender_chest[slot].clone(),
            Self::Player(slot) => sim.inv_get(i, slot),
        }
        .filter(|s| s.count > 0 && s.item != "minecraft:air")
    }

    /// `Slot.setByPlayer` replaces a stack and calls `setChanged`; merging into an existing
    /// stack only changes its count. A double chest notifies comparators on both halves.
    fn put(self, sim: &mut Sim, i: usize, stack: Option<Stack>, replace: bool) {
        match self {
            Self::Block(c, slot) => {
                if replace {
                    sim.set_item(c, slot, stack);
                    sim.changed(c);
                } else {
                    sim.put_stack(c, slot, stack);
                }
            }
            Self::Ender(slot) => {
                if let Some(p) = sim.living_mut(i).player.as_mut() {
                    p.ender_chest[slot] = stack;
                }
            }
            Self::Player(slot) => sim.inv_set(i, slot, stack),
        }
    }

    /// `Slot.mayPlace`: a shulker box takes no shulker box.
    fn may_place(self, sim: &Sim, stack: &Stack) -> bool {
        match self {
            Self::Block(c, slot) => sim.can_place(c, stack, slot),
            Self::Ender(_) | Self::Player(_) => true,
        }
    }

    fn changed(self, sim: &mut Sim) {
        if let Self::Block(c, _) = self {
            sim.changed(c);
        }
    }
}

impl Sim {
    /// `ChestBlock.getMenuProvider`, `BarrelBlock.useWithoutItem` and
    /// `EnderChestBlock.useWithoutItem`. Only an ordinary chest checks for a sitting cat.
    pub(crate) fn container_menu_at(&self, pos: Pos) -> Option<Menu> {
        let info = self.p.info(self.get(pos));
        let positions = if info.is_a("ChestBlock") {
            self.chest_halves(pos, false)?
        } else if info.is_a("BarrelBlock")
            || info.is_a("ShulkerBoxBlock") && self.shulker_box_can_open(pos)
            || info.is_a("EnderChestBlock") && !self.conductor_at(pos.above()) {
            vec![pos]
        } else {
            return None;
        };
        self.container_menu_of(&positions)
    }

    fn container_menu_of(&self, positions: &[Pos]) -> Option<Menu> {
        let info = self.p.info(self.get(*positions.first()?));
        let mut halves = Vec::with_capacity(positions.len());
        for &p in positions {
            halves.push((p, self.bes.get(p)?.uid));
        }
        Some(Menu { halves, ender: info.is_a("EnderChestBlock"), shulker: info.is_a("ShulkerBoxBlock") })
    }

    /// `ContainerUser.getContainerInteractionRange`: a copper golem reaches three blocks;
    /// a player's reach is its block interaction attribute, with half a block more in creative.
    pub(crate) fn container_interaction_range(&self, i: usize) -> f64 {
        let Some(p) = self.player_state(i) else { return 3.0 };
        let range = self.living(i).attributes.value("minecraft:block_interaction_range");
        if p.creative { (range + 0.5).min(64.0) } else { range }
    }

    /// `Player.isWithinBlockInteractionRange`: from the eyes to the nearest point of the block.
    fn in_container_range(&self, i: usize, pos: Pos, extra: f64) -> bool {
        let range = self.container_interaction_range(i) + extra;
        let [x, _, z] = self.entities[i].pos;
        let d = |v: f64, lo: i32| (lo as f64 - v).max(0.0).max(v - (lo as f64 + 1.0));
        let (dx, dy, dz) = (d(x, pos.x), d(self.eye_y(i), pos.y), d(z, pos.z));
        dx * dx + dy * dy + dz * dz < range * range
    }

    /// `RandomizableContainerBlockEntity.canOpen` and `LockCode.canUnlock`: a spectator
    /// bypasses the lock but cannot roll loot. A lock tests the main hand, even when empty.
    fn container_can_open(&mut self, i: usize, pos: Pos) -> bool {
        if self.is_spectator(i) {
            return self.be_tag(pos, "LootTable").is_none();
        }
        let Some(lock @ Nbt::Compound(_)) = self.be_tag(pos, "lock") else { return true };
        let Ok(predicate) = serde_json::to_value(lock) else { return false };
        let mut unknown = Vec::new();
        let ok = self.item_check(&predicate, self.living(i).item(Slot::MainHand), &mut unknown);
        for condition in unknown {
            self.note(pos, format!("the lock uses {condition}, which the simulator does not copy"));
        }
        ok
    }

    /// A player added by [`Sim::add_player`] tries to open a chest, barrel, ender chest
    /// or shulker box.
    /// Returns whether it got a menu, not whether the block consumed the click. Unlike
    /// [`Sim::use_block`], this holds the container open until the player closes it, opens
    /// another, moves out of range or loses the block entity.
    pub fn player_open_container(&mut self, player: u64, pos: Pos) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        // `ServerGamePacketListenerImpl.handleUseItemOn` allows one block beyond reach.
        if !self.in_container_range(i, pos, 1.0) {
            return false;
        }
        let spectator = self.is_spectator(i);
        let ender = self.p.info(self.get(pos)).is_a("EnderChestBlock");
        // `ServerPlayerGameMode.useItemOn`: a spectator uses only the block's menu provider.
        // An ender chest makes its provider in `useWithoutItem`, not `getMenuProvider`.
        if spectator {
            if ender {
                return false;
            }
        } else if self.player_state(i).is_some_and(|p| p.crouching)
            && [Slot::MainHand, Slot::OffHand].iter().any(|&h| self.living(i).item(h).is_some_and(|s| s.count > 0))
        {
            return false;
        }
        // `ShulkerBoxBlock` checks its lid's room in `useWithoutItem`, which a spectator skips.
        let menu = if spectator && self.p.info(self.get(pos)).is_a("ShulkerBoxBlock") {
            self.container_menu_of(&[pos])
        } else {
            self.container_menu_at(pos)
        };
        let Some(menu) = menu else { return false };
        // `ServerPlayer.openMenu` closes the previous menu before `createMenu` checks the
        // lock. A blocked chest has no provider, so it never gets this far.
        self.player_close_container(player);
        let opened = ender || menu.halves.iter().all(|&(p, _)| self.container_can_open(i, p));
        if opened {
            if !ender {
                for &(p, _) in &menu.halves {
                    self.unpack_container_loot(p, Some(i));
                }
            }
            // `ChestMenu` calls `startOpen` on each half, right before left.
            let range = self.container_interaction_range(i);
            for &(p, uid) in &menu.halves {
                if self.bes.get(p).is_some_and(|b| b.uid == uid) {
                    if menu.shulker {
                        self.shulker_box_start_open(p, i);
                    } else {
                        self.chest_start_open(p, i, range);
                    }
                }
            }
            if let Some(p) = self.player_by_id_mut(player) {
                p.container_menu = Some(menu);
            }
        }
        // The block angers piglins even when the lock refuses the player.
        if !spectator {
            self.piglins_anger_nearby(player, true);
        }
        opened
    }

    /// `ChestMenu.removed`: closes this player's menu, leaving any other users in place.
    pub fn player_close_container(&mut self, player: u64) -> bool {
        let Some(i) = self.index_of(player) else { return false };
        let Some(menu) = self.player_by_id_mut(player).and_then(|p| p.container_menu.take()) else { return false };
        for (pos, uid) in menu.halves {
            if self.bes.get(pos).is_some_and(|b| b.uid == uid) {
                if menu.shulker {
                    self.shulker_box_stop_open(pos, i);
                } else {
                    self.chest_stop_open(pos, i);
                }
            }
        }
        true
    }

    /// Whether the player's menu includes the block entity now at `pos`.
    pub fn player_has_container_open(&self, player: u64, pos: Pos) -> bool {
        self.index_of(player).is_some_and(|i| self.player_menu_contains(i, pos))
    }

    /// `ContainerOpenersCounter.isOwnContainer`, including either half of a double chest.
    pub(crate) fn player_menu_contains(&self, i: usize, pos: Pos) -> bool {
        let Some(menu) = self.player_state(i).and_then(|p| p.container_menu.as_ref()) else { return false };
        self.bes.get(pos).is_some_and(|be| menu.halves.contains(&(pos, be.uid)))
    }

    /// `CompoundContainer.stillValid`: each half must still be there and within the
    /// interaction range plus four. A new obstruction does not close an open menu.
    pub(crate) fn check_container_menu(&mut self, i: usize) {
        let Some(menu) = self.player_state(i).and_then(|p| p.container_menu.as_ref()) else { return };
        if !self.is_alive(i) || !menu.still_valid(self, i) {
            self.player_close_container(self.entities[i].uid);
        }
    }

    /// The slots of the player's open menu, or none if it has no valid menu. The container
    /// has 27 slots (54 for a double chest, right before left), then come inventory slots
    /// 9 to 35 and finally hotbar slots 0 to 8, as numbered by [`Sim::player_inventory`].
    pub fn player_menu_slots(&self, player: u64) -> Vec<Option<Stack>> {
        let Some(i) = self.index_of(player) else { return Vec::new() };
        let Some(menu) = self.player_state(i).and_then(|p| p.container_menu.as_ref()) else { return Vec::new() };
        if !self.is_alive(i) || !menu.still_valid(self, i) {
            return Vec::new();
        }
        (0..menu.size() + 36).map(|s| menu.slot(s).get(self, i)).collect()
    }

    /// Shift-click a slot of [`Sim::player_menu_slots`]. Returns how many items moved.
    /// Mirrors `ChestMenu.quickMoveStack` and `AbstractContainerMenu.moveItemStackTo`.
    pub fn player_quick_move(&mut self, player: u64, slot: usize) -> u32 {
        let Some(i) = self.index_of(player) else { return 0 };
        let Some(menu) = self.player_state(i).and_then(|p| p.container_menu.clone()) else { return 0 };
        let n = menu.size();
        // `ServerGamePacketListenerImpl.handleContainerClick`.
        if slot >= n + 36 || self.is_spectator(i) || !self.is_alive(i) || !menu.still_valid(self, i) {
            return 0;
        }
        let source = menu.slot(slot);
        let Some(mut stack) = source.get(self, i) else { return 0 };
        let count = stack.count;
        // Into the container in order, into the player's inventory in reverse order.
        let targets = (0..if slot < n { 36 } else { n }).map(|k| menu.slot(if slot < n { n + 35 - k } else { k }));
        if self.stackable(&stack) {
            for target in targets.clone() {
                let Some(mut there) = target.get(self, i) else { continue };
                let add = stack.count.min(there.max.min(99).saturating_sub(there.count));
                if add == 0 || !same_item_same_components(&there, &stack) {
                    continue;
                }
                there.count += add;
                stack.count -= add;
                target.put(self, i, Some(there), false);
                target.changed(self);
                if stack.count == 0 {
                    break;
                }
            }
        }
        // `doClick` repeats while the same item remains in the source slot.
        for target in targets {
            if stack.count == 0 || stack.max == 0 {
                break;
            }
            if target.get(self, i).is_none() && target.may_place(self, &stack) {
                let add = stack.count.min(stack.max.min(99));
                stack.count -= add;
                target.put(self, i, Some(Stack { count: add, ..stack.clone() }), true);
                target.changed(self);
            }
        }
        let moved = count - stack.count;
        if moved != 0 {
            if stack.count == 0 {
                source.put(self, i, None, true);
            } else {
                source.put(self, i, Some(stack), false);
                source.changed(self);
            }
        }
        moved
    }

    /// `RandomizableContainer.unpackLootTable`: clear the table before filling so the next
    /// access sees the same items. Automation provides no player or luck.
    pub(crate) fn unpack_container_loot(&mut self, pos: Pos, player: Option<usize>) {
        let Some(Nbt::String(id)) = self.be_tag(pos, "LootTable") else { return };
        let id = if id.contains(':') { id } else { format!("minecraft:{id}") };
        let seed = match self.be_tag(pos, "LootTableSeed") {
            Some(Nbt::Long(n)) => n,
            Some(Nbt::Int(n)) => n as i64,
            Some(Nbt::Short(n)) => n as i64,
            Some(Nbt::Byte(n)) => n as i64,
            _ => 0,
        };
        self.set_be_tag(pos, "LootTable", None);
        self.set_be_tag(pos, "LootTableSeed", None);
        let mut params = LootParams::origin(pos);
        if let Some(i) = player {
            params.luck = self.living(i).attributes.value("minecraft:luck") as f32;
            params.entity = true;
            params.this = Some(i);
        }
        let items = self.loot_table_seeded(&id, &params, seed);
        // `LootTable.fill` keeps the same generator after the table has drawn its items.
        let rng = if seed != 0 {
            Rng::Seeded
        } else {
            self.data()
                .loot_tables
                .get(&id)
                .and_then(|t| t.get("random_sequence")?.as_str())
                .map_or(Rng::Level, |key| Rng::Sequence(intern(key)))
        };
        let Some(Data::Container(inv)) = self.bes.get(pos).map(|b| &b.data) else { return };
        let mut slots: Vec<_> = (0..inv.items.len()).filter(|&s| inv.items[s].is_none()).collect();
        self.shuffle_container(&mut slots, rng);
        let stacks = self.split_container_loot(items, slots.len(), rng);
        if !stacks.is_empty() && seed == 0 {
            self.chance(pos, "the loot is split and placed in slots drawn by chance");
        }
        for (slot, stack) in slots.into_iter().rev().zip(stacks) {
            if let Some(Data::Container(inv)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
                inv.items[slot] = Some(stack);
                self.block_entity_changed(pos);
            }
        }
    }

    /// `LootTable.shuffleAndSplitItems`: set singles aside, then split a random stack while
    /// another fits. A larger piece gets a coin toss to go back in the draw.
    fn split_container_loot(&mut self, items: Vec<Stack>, slots: usize, rng: Rng) -> Vec<Stack> {
        let (mut done, mut pending): (Vec<_>, Vec<_>) =
            items.into_iter().filter(|s| s.count > 0 && s.item != "minecraft:air").partition(|s| s.count == 1);
        while !pending.is_empty() && done.len() + pending.len() < slots {
            // `Mth.nextInt` draws nothing for a one-value range.
            let mut draw = |n: usize| if n > 1 { self.rng_int_pub(rng, n as i32) as usize } else { 0 };
            let mut rest = pending.remove(draw(pending.len()));
            let count = draw(rest.count as usize / 2) as u32 + 1;
            rest.count -= count;
            let part = Stack { count, ..rest.clone() };
            for stack in [rest, part] {
                let split = stack.count > 1
                    && match rng {
                        Rng::Seeded => self.loot_seeded.next_bool(),
                        Rng::Sequence(k) => self.loot_random(k).next_bool(),
                        Rng::Level => self.random.next_bool(),
                        Rng::Entity(i) => self.entities[i].random.next_bool(),
                    };
                if split {
                    pending.push(stack);
                } else {
                    done.push(stack);
                }
            }
        }
        done.extend(pending);
        self.shuffle_container(&mut done, rng);
        done
    }

    /// `Util.shuffle` for both the free slots and the stacks.
    fn shuffle_container<T>(&mut self, list: &mut [T], rng: Rng) {
        for n in (2..=list.len()).rev() {
            list.swap(n - 1, self.rng_int_pub(rng, n as i32) as usize);
        }
    }
}

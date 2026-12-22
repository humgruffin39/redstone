//! A player entity opening and closing the menu of a block: a chest, barrel, ender chest, shulker
//! box, hopper, dispenser, dropper, crafter, furnace, brewing stand, lectern, crafting table or
//! one of the blocks of `workstation`, or of a chest minecart, hopper minecart, chest boat or
//! mount. The bench player has no client and opens no menus. A chest's lid, signal and vibrations
//! go through the same opener counters as a copper golem's, in [`crate::beblock`]; the clicks are
//! in [`crate::menu`].

use crate::blocks::P;
use crate::enchant::{Rng, intern};
use crate::loot::LootParams;
use crate::menu::{ContainerInput, Kind, Menu};
use crate::entity::EntityKind;
use crate::mob::kinds::{HorseExt, NautilusExt};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{Data, Stack};
use crate::{Sim, Slot};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

impl Sim {
    /// The menu class of the block at `pos`, if a player entity can open it.
    fn menu_kind(&self, pos: Pos) -> Option<Kind> {
        let info = self.p.info(self.get(pos));
        const KINDS: [(&str, Kind); 17] = [
            ("ChestBlock", Kind::Chest),
            ("BarrelBlock", Kind::Chest),
            ("EnderChestBlock", Kind::EnderChest),
            ("ShulkerBoxBlock", Kind::ShulkerBox),
            ("HopperBlock", Kind::Hopper),
            ("DispenserBlock", Kind::Dispenser),
            ("CrafterBlock", Kind::Crafter),
            ("AbstractFurnaceBlock", Kind::Furnace),
            ("BrewingStandBlock", Kind::BrewingStand),
            ("LecternBlock", Kind::Lectern),
            ("AnvilBlock", Kind::Anvil),
            ("GrindstoneBlock", Kind::Grindstone),
            ("StonecutterBlock", Kind::Stonecutter),
            ("EnchantingTableBlock", Kind::Enchanting),
            ("LoomBlock", Kind::Loom),
            ("CartographyTableBlock", Kind::Cartography),
            ("BeaconBlock", Kind::Beacon),
        ];
        if info.is_a("SmithingTableBlock") {
            return Some(Kind::Smithing);
        }
        if info.is_a("CraftingTableBlock") {
            return Some(Kind::Crafting);
        }
        KINDS.into_iter().find(|(class, _)| info.is_a(class)).map(|(_, kind)| kind)
    }

    /// The menu the block's `useWithoutItem` opens for a player that is no spectator. Only an
    /// ordinary chest checks for a sitting cat.
    pub(crate) fn container_menu_at(&self, pos: Pos) -> Option<Menu> {
        let free = match self.menu_kind(pos)? {
            Kind::EnderChest => !self.conductor_at(pos.above()),
            Kind::ShulkerBox => self.shulker_box_can_open(pos),
            _ => true,
        };
        if free { self.menu_provider(pos) } else { None }
    }

    /// `BlockState.getMenuProvider`, and what an ender chest makes in its place.
    pub(crate) fn menu_provider(&self, pos: Pos) -> Option<Menu> {
        let kind = self.menu_kind(pos)?;
        if kind.block().is_some() {
            return Some(Menu::at_block(kind, pos));
        }
        if kind == Kind::Lectern && !self.p.flag(self.get(pos), P::HasBook) {
            return None;
        }
        let positions =
            if self.p.info(self.get(pos)).is_a("ChestBlock") { self.chest_halves(pos, false)? } else { vec![pos] };
        let mut halves = Vec::with_capacity(positions.len());
        for p in positions {
            halves.push((p, self.bes.get(p)?.uid));
        }
        Some(Menu::new(kind, halves))
    }

    /// `ContainerUser.getContainerInteractionRange`: a copper golem reaches three blocks;
    /// a player's reach is its block interaction attribute, with half a block more in creative.
    pub(crate) fn container_interaction_range(&self, i: usize) -> f64 {
        let Some(p) = self.player_state(i) else { return 3.0 };
        let range = self.living(i).attributes.value("minecraft:block_interaction_range");
        if p.creative { (range + 0.5).min(64.0) } else { range }
    }

    /// `Player.isWithinBlockInteractionRange`: from the eyes to the nearest point of the block.
    pub(crate) fn in_container_range(&self, i: usize, pos: Pos, extra: f64) -> bool {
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

    /// A player added by [`Sim::add_player`] tries to open the menu of the block at `pos`.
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
        let ender = self.menu_kind(pos) == Some(Kind::EnderChest);
        // `ServerPlayerGameMode.useItemOn`: a spectator uses only the block's menu provider.
        // An ender chest makes its provider in `useWithoutItem`, not `getMenuProvider`, and a
        // shulker box looks for room for its lid there.
        if !spectator
            && self.player_state(i).is_some_and(|p| p.crouching)
            && [Slot::MainHand, Slot::OffHand].iter().any(|&h| self.living(i).item(h).is_some_and(|s| s.count > 0))
        {
            return false;
        }
        let menu = match (spectator, ender) {
            (true, true) => None,
            (true, false) => self.menu_provider(pos),
            (false, _) => self.container_menu_at(pos),
        };
        let Some(menu) = menu else { return false };
        let kind = menu.kind;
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
            // `ChestMenu` calls `startOpen` on each half, right before left. The containers with
            // no lid do nothing then.
            let range = self.container_interaction_range(i);
            for &(p, uid) in &menu.halves {
                if self.bes.get(p).is_some_and(|b| b.uid == uid) {
                    match kind {
                        Kind::Chest | Kind::EnderChest => self.chest_start_open(p, i, range),
                        Kind::ShulkerBox => self.shulker_box_start_open(p, i),
                        _ => {}
                    }
                }
            }
            if let Some(p) = self.player_by_id_mut(player) {
                p.container_menu = Some(menu);
                self.bench_opened(i);
            }
        }
        // The block angers piglins even when the lock refuses the player.
        if !spectator && matches!(kind, Kind::Chest | Kind::EnderChest | Kind::ShulkerBox) {
            self.piglins_anger_nearby(player, true);
        }
        opened
    }

    /// `ServerPlayer.doCloseContainer`: the menu's `removed` gives back what is on the cursor and
    /// closes the lid, leaving any other users in place. Whether a menu other than the inventory
    /// screen was open.
    pub fn player_close_container(&mut self, player: u64) -> bool {
        self.index_of(player).filter(|&i| self.is_player(i)).is_some_and(|i| self.close_container(i))
    }

    /// [`Sim::player_close_container`] for player `i`, who may just have been removed.
    pub(crate) fn close_container(&mut self, i: usize) -> bool {
        let player = self.entities[i].uid;
        let Some(p) = self.living_mut(i).player.as_mut() else { return false };
        let Some(menu) = p.container_menu.take() else {
            // Only its inventory screen is open: `InventoryMenu.removed`.
            let menu = std::mem::take(&mut p.inventory_menu);
            self.menu_removed(i, menu);
            return false;
        };
        self.menu_removed(i, menu.clone());
        // `MinecartChest.stopOpen` and `AbstractChestBoat.stopOpen`.
        if let Some(v) = menu.entity
            && menu.kind == Kind::Chest
            && let Some(at) = self.entities.iter().find(|e| e.uid == v).map(|e| e.pos).or(menu.gone_at)
        {
            self.game_event(GameEvent::ContainerClose, at, Context::of(Some(Source::Entity(player)), None));
        }
        for &(pos, uid) in &menu.halves {
            if self.bes.get(pos).is_some_and(|b| b.uid == uid) {
                match menu.kind {
                    Kind::Chest | Kind::EnderChest => self.chest_stop_open(pos, i),
                    Kind::ShulkerBox => self.shulker_box_stop_open(pos, i),
                    _ => {}
                }
            }
        }
        true
    }

    /// Player `player` opens the inventory of a chest or hopper minecart or a chest boat by using
    /// it. A chest boat with room for the player takes a passenger instead unless it crouches.
    /// Mirrors `ContainerEntity.interactWithContainerVehicle` and what calls it.
    pub fn player_open_vehicle(&mut self, player: u64, vehicle: u64) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        let Some(v) = self.index_of(vehicle).filter(|&v| self.entities[v].alive) else { return false };
        // `ServerGamePacketListenerImpl.handleInteract`.
        if !self.border.contains_block(self.entities[v].block_pos()) || !self.in_entity_range(i, v, 3.0) {
            return false;
        }
        let kind = match (&self.entities[v].kind, self.cart_inv(v).map(|inv| inv.items.len())) {
            (EntityKind::Minecart(_) | EntityKind::Boat(_), Some(27)) => Kind::Chest,
            (EntityKind::Minecart(_), Some(5)) => Kind::Hopper,
            _ => return false,
        };
        let boat = matches!(self.entities[v].kind, EntityKind::Boat(_));
        // `Player.interactOn`: a spectator only opens the menu. It takes no seat, makes no game event
        // and angers no piglin.
        if boat && !self.is_spectator(i) && !self.player_state(i).is_some_and(|p| p.crouching) && self.can_add_passenger(v, i) {
            return false;
        }
        self.vehicle_open(i, v, kind)
    }

    /// `ContainerEntity.interactWithContainerVehicle`, or
    /// `AbstractChestBoat.openCustomInventoryScreen`.
    fn vehicle_open(&mut self, i: usize, v: usize, kind: Kind) -> bool {
        let (player, vehicle) = (self.entities[i].uid, self.entities[v].uid);
        self.player_close_container(player);
        // `createMenu`: a spectator does not roll the loot, and sees nothing before it is.
        let unrolled = match &self.entities[v].kind {
            EntityKind::Minecart(c) => c.loot.is_some(),
            EntityKind::Boat(b) => b.loot.is_some(),
            _ => false,
        };
        let spectator = self.is_spectator(i);
        if unrolled && spectator {
            return false;
        }
        self.unpack_vehicle_loot(v, Some(i));
        if let Some(p) = self.player_by_id_mut(player) {
            p.container_menu = Some(Menu::of_entity(kind, vehicle));
        }
        if kind == Kind::Chest && !spectator {
            let at = self.entities[v].pos;
            self.game_event(GameEvent::ContainerOpen, at, Context::of(Some(Source::Entity(player)), None));
            self.piglins_anger_nearby(player, true);
        }
        true
    }

    /// Player `player` opens the inventory of what it rides, a mount or a chest boat, as its
    /// inventory key does. Mirrors `ServerGamePacketListenerImpl.handlePlayerCommand` for
    /// `OPEN_INVENTORY`.
    pub fn player_open_ridden_inventory(&mut self, player: u64) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        let Some(v) = self.entities[i].vehicle.and_then(|v| self.index_of(v)) else { return false };
        if matches!(self.entities[v].kind, EntityKind::Boat(_)) {
            return self.cart_inv(v).is_some() && self.vehicle_open(i, v, Kind::Chest);
        }
        self.is_mob(v) && self.mount_open_inventory(v, i)
    }

    /// The `inventory` of the mount at index `v`: what its chests hold.
    pub(crate) fn mount_chests(&self, v: usize) -> &[Option<Stack>] {
        self.mob_ext::<HorseExt>(v).map_or(&[], |h| &h.inventory)
    }

    /// `openCustomInventoryScreen` of the horse, camel, llama or nautilus `v` for player `i`: a
    /// tame one opens unless someone else rides it, a camel for anyone.
    pub(crate) fn mount_open_inventory(&mut self, v: usize, i: usize) -> bool {
        let uid = self.entities[i].uid;
        let e = &self.entities[v];
        let free = e.passengers.is_empty() || e.passengers.contains(&uid);
        let opens = match self.mob_ext::<HorseExt>(v) {
            Some(_) if matches!(self.living(v).id.as_str(), "minecraft:camel" | "minecraft:camel_husk") => true,
            Some(h) => free && h.tamed,
            None => self.mob_ext::<NautilusExt>(v).is_some() && free && self.is_tame(v),
        };
        if !opens {
            return false;
        }
        self.player_close_container(uid);
        let mount = self.entities[v].uid;
        let chests = self.mount_chests(v).len();
        if let Some(p) = self.player_by_id_mut(uid) {
            let mut menu = Menu::of_entity(Kind::Mount, mount);
            menu.chests = chests;
            p.container_menu = Some(menu);
        }
        true
    }

    /// `Player.isWithinEntityInteractionRange` of entity `v`'s box, with `buffer` to spare.
    pub(crate) fn in_entity_range(&self, i: usize, v: usize, buffer: f64) -> bool {
        let creative = self.player_state(i).is_some_and(|p| p.creative);
        let range = self.living(i).attributes.value("minecraft:entity_interaction_range")
            + if creative { 2.0 } else { 0.0 }
            + buffer;
        let (b, [x, _, z]) = (self.entities[v].aabb(), self.entities[i].pos);
        let eye = [x, self.eye_y(i), z];
        let d = |k: usize| (b[k] - eye[k]).max(0.0).max(eye[k] - b[k + 3]);
        d(0) * d(0) + d(1) * d(1) + d(2) * d(2) < range * range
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

    /// Closes a player's open menu once it is no longer valid. A dead player's stays open until
    /// the player is gone.
    pub(crate) fn check_container_menu(&mut self, i: usize) {
        if self.player_state(i).is_some_and(|p| p.container_menu.is_some()) && !self.menu_still_valid(i) {
            self.player_close_container(self.entities[i].uid);
        }
    }

    /// Keeps the last place of each entity about to leave the list in the menus open on it, for
    /// the game event of closing them.
    pub(crate) fn menus_keep_gone_entities(&mut self) {
        let gone: Vec<(u64, [f64; 3])> = self.entities.iter().filter(|e| !e.alive).map(|e| (e.uid, e.pos)).collect();
        if gone.is_empty() {
            return;
        }
        for i in 0..self.entities.len() {
            if self.is_player(i)
                && let Some(menu) = self.living_mut(i).player.as_mut().and_then(|p| p.container_menu.as_mut())
                && let Some(&(_, at)) = gone.iter().find(|g| Some(g.0) == menu.entity)
            {
                menu.gone_at = Some(at);
            }
        }
    }

    /// The slots of the player's open menu, or none if it is no longer valid. The container's
    /// come first (54 for a double chest, right before left), then inventory slots 9 to 35, then
    /// hotbar slots 0 to 8, as numbered by [`Sim::player_inventory`]; a crafter's result is last.
    /// A crafting table has its result, then its grid. With no menu open these are the inventory
    /// screen's: the result, the grid of four, head to feet, the inventory and the off hand.
    pub fn player_menu_slots(&self, player: u64) -> Vec<Option<Stack>> {
        let Some(i) = self.index_of(player) else { return Vec::new() };
        if !self.is_alive(i) || !self.menu_still_valid(i) {
            return Vec::new();
        }
        (0..self.menu_len(i)).map(|n| self.menu_item(i, n)).collect()
    }

    /// Shift-click a slot of [`Sim::player_menu_slots`]. Returns how many items moved.
    pub fn player_quick_move(&mut self, player: u64, slot: usize) -> u32 {
        let Some(i) = self.index_of(player) else { return 0 };
        let count = |sim: &Sim| sim.menu_item(i, slot).map_or(0, |s| s.count);
        let before = count(self);
        if !self.player_click(player, slot as i32, 0, ContainerInput::QuickMove) {
            return 0;
        }
        before.saturating_sub(count(self))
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
        // `DecoratedPotBlockEntity` is a container of one slot, kept in its tag.
        let pot = self.p.info(self.get(pos)).is_a("DecoratedPotBlock");
        let free: Vec<usize> = match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Container(inv)) => (0..inv.items.len()).filter(|&s| inv.items[s].is_none()).collect(),
            Some(_) if pot => vec![0],
            _ => return,
        };
        for (slot, stack) in self.fill_from_loot(&id, seed, &params, pos, free) {
            if pot {
                self.set_be_tag(pos, "item", Some(crate::held::stack_to_nbt(&stack)));
                self.block_entity_changed(pos);
                continue;
            }
            if let Some(Data::Container(inv)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
                inv.items[slot] = Some(stack);
                self.block_entity_changed(pos);
            }
        }
    }

    /// `ContainerEntity.unpackChestVehicleLootTable` of the minecart or boat `i`, which has slots.
    pub(crate) fn unpack_vehicle_loot(&mut self, i: usize, player: Option<usize>) {
        let loot = match &mut self.entities[i].kind {
            EntityKind::Minecart(c) => c.loot.take(),
            EntityKind::Boat(b) => b.loot.take(),
            _ => None,
        };
        let Some((id, seed)) = loot else { return };
        let id = if id.contains(':') { id } else { format!("minecraft:{id}") };
        let pos = self.entities[i].block_pos();
        let mut params = LootParams::origin(pos);
        if let Some(p) = player {
            params.luck = self.living(p).attributes.value("minecraft:luck") as f32;
            params.entity = true;
            params.this = Some(p);
        }
        let Some(inv) = self.cart_inv(i) else { return };
        let free: Vec<_> = (0..inv.items.len()).filter(|&s| inv.items[s].is_none()).collect();
        for (slot, stack) in self.fill_from_loot(&id, seed, &params, pos, free) {
            if let Some(inv) = self.cart_inv_mut(i) {
                inv.items[slot] = Some(stack);
            }
        }
    }

    /// `LootTable.fill`: what goes in which of the container's `free` slots, in order.
    fn fill_from_loot(
        &mut self,
        id: &str,
        seed: i64,
        params: &LootParams,
        pos: Pos,
        mut slots: Vec<usize>,
    ) -> Vec<(usize, Stack)> {
        let items = self.loot_table_seeded(id, params, seed);
        // `LootTable.fill` keeps the same generator after the table has drawn its items.
        let rng = if seed != 0 {
            Rng::Seeded
        } else {
            self.data()
                .loot_tables
                .get(id)
                .and_then(|t| t.get("random_sequence")?.as_str())
                .map_or(Rng::Level, |key| Rng::Sequence(intern(key)))
        };
        self.shuffle_container(&mut slots, rng);
        let stacks = self.split_container_loot(items, slots.len(), rng);
        if !stacks.is_empty() && seed == 0 {
            self.chance(pos, "the loot is split and placed in slots drawn by chance");
        }
        slots.into_iter().rev().zip(stacks).collect()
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

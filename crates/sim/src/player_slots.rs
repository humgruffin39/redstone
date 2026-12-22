//! What a client does to its player's inventory outside a menu's clicks: the slots a creative
//! player sets, the item it picks with the middle button, and the book it writes. Mirrors the
//! handlers of `ServerGamePacketListenerImpl`.

use crate::Sim;
use crate::loot::{component, remove_component, set_component};
use crate::world::Stack;
use rdk_core::nbt::Nbt;
use std::collections::HashMap;

const WRITABLE: &str = "minecraft:writable_book_content";

/// `Filterable.from` of text that no filter changed.
fn unfiltered(text: &str) -> Nbt {
    Nbt::Compound(HashMap::from([("raw".to_string(), Nbt::String(text.to_string()))]))
}

impl Sim {
    /// Whether the stack has `WRITABLE_BOOK_CONTENT`, which a book and quill has of itself.
    pub(crate) fn writable_book(&self, st: &Stack) -> bool {
        self.item_component(st, WRITABLE).is_some()
            || st.item == "minecraft:writable_book" && component(st, "!minecraft:writable_book_content").is_none()
    }

    /// Creative player `player` puts `stack` in slot `slot` (1 to 45) of its inventory screen, or
    /// throws it when `slot` is below 0. Mirrors `handleSetCreativeModeSlot`, but for the limit
    /// on how fast it may throw.
    pub fn player_set_creative_slot(&mut self, player: u64, slot: i32, stack: Option<Stack>) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_creative(i)) else {
            return false;
        };
        let stack = stack.filter(|s| s.count > 0);
        if stack.as_ref().is_some_and(|s| s.count > s.max) {
            return false;
        }
        if slot < 0 {
            if let Some(st) = stack {
                self.player_drop(i, st, true);
            }
            return true;
        }
        if !(1..=45).contains(&slot) {
            return false;
        }
        // It is always the slot of the `inventoryMenu`, whatever else is open.
        let open = self.living_mut(i).player.as_mut().and_then(|p| p.container_menu.take());
        let previous = self.menu_item(i, slot as usize);
        self.slot_set_by_player(i, slot as usize, stack, previous.as_ref());
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.container_menu = open;
        }
        true
    }

    /// Player `player` picks `stack`, a block or entity as an item, with the middle button: the
    /// hotbar slot with it is selected, or it comes from the rest of the inventory, or in
    /// creative from nowhere. Mirrors `tryPickItem`.
    pub fn player_pick_item(&mut self, player: u64, stack: Stack) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        if stack.count == 0 {
            return false;
        }
        match (0..36).find(|&s| self.inv_get(i, s).is_some_and(|there| there.same_kind(&stack))) {
            Some(slot) if slot < 9 => self.set_player_selected_slot(player, slot),
            // `Inventory.pickSlot`.
            Some(slot) => {
                let hand = self.inv_suitable_hotbar_slot(i);
                self.set_player_selected_slot(player, hand);
                let (before, picked) = (self.inv_get(i, hand), self.inv_get(i, slot));
                self.inv_set(i, hand, picked);
                self.inv_set(i, slot, before);
                true
            }
            // `Inventory.addAndPickItem`: what was in the slot is lost when no slot is free.
            None if self.is_creative(i) => {
                let hand = self.inv_suitable_hotbar_slot(i);
                self.set_player_selected_slot(player, hand);
                if let Some(before) = self.inv_get(i, hand)
                    && let Some(free) = self.inv_free_slot(i)
                {
                    self.inv_set(i, free, Some(before));
                }
                self.inv_set(i, hand, Some(stack));
                true
            }
            None => false,
        }
    }

    /// `Inventory.getSuitableHotbarSlot`: from the selected slot on, the first empty one, else
    /// the first whose item is not enchanted, else the selected one.
    fn inv_suitable_hotbar_slot(&self, i: usize) -> usize {
        let selected = self.player_state(i).map_or(0, |p| p.inventory.selected);
        let from = |n: usize| (selected + n) % 9;
        let empty = (0..9).map(from).find(|&s| self.inv_get(i, s).is_none());
        let plain = || (0..9).map(from).find(|&s| self.inv_get(i, s).is_none_or(|st| !crate::recipe_book::enchanted(&st)));
        empty.or_else(plain).unwrap_or(selected)
    }

    /// Player `player` writes `pages` in the book and quill in slot `slot` (the hotbar's or 40,
    /// the off hand), and with a `title` signs it. Mirrors `handleEditBook`.
    pub fn player_edit_book(&mut self, player: u64, slot: usize, pages: &[&str], title: Option<&str>) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        // The packet carries no more than this.
        let long = |s: &str, most: usize| s.encode_utf16().count() > most;
        if pages.len() > 100 || pages.iter().any(|p| long(p, 1024)) || title.is_some_and(|t| long(t, 32)) {
            return false;
        }
        let Some(mut st) = self.inv_get(i, slot).filter(|_| slot < 9 || slot == 40) else { return false };
        if !self.writable_book(&st) {
            return false;
        }
        // `Component.literal` is saved as a string too.
        let pages = Nbt::List(pages.iter().map(|p| unfiltered(p)).collect());
        remove_component(&mut st, WRITABLE);
        if let Some(title) = title {
            let content = HashMap::from([
                ("title".to_string(), unfiltered(title)),
                ("author".to_string(), Nbt::String(format!("Player{player}"))),
                ("pages".to_string(), pages),
                ("resolved".to_string(), Nbt::Byte(1)),
            ]);
            // `transmuteCopy`: the other components stay.
            let written = self.held("minecraft:written_book");
            st = Stack { count: st.count, components: st.components, ..written };
            set_component(&mut st, "minecraft:written_book_content", Nbt::Compound(content));
        } else if pages != Nbt::List(Vec::new()) {
            set_component(&mut st, WRITABLE, Nbt::Compound(HashMap::from([("pages".to_string(), pages)])));
        }
        self.inv_set(i, slot, Some(st));
        true
    }
}

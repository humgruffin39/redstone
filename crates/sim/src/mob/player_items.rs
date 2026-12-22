//! Taking items from a player's `Inventory` and giving them back: what a use costs
//! (`ItemStack.consume`), what it gives (`ItemUtils.createFilledResult`), and what no longer
//! fits and is thrown (`LivingEntity.drop`).

use crate::Sim;
use crate::living::Slot;
use crate::placing::{cos, sin};
use crate::world::Stack;

const DEG_TO_RAD: f32 = (std::f64::consts::PI / 180.0) as f32;
const TWO_PI: f32 = (std::f64::consts::PI * 2.0) as f32;

impl Sim {
    /// `Inventory.removeItem(slot, count)` of player `i`: what came out.
    pub(crate) fn inv_remove(&mut self, i: usize, slot: usize, count: u32) -> Option<Stack> {
        let mut there = self.inv_get(i, slot)?;
        let out = Stack { count: count.min(there.count), ..there.clone() };
        if out.count == 0 {
            return None;
        }
        there.count -= out.count;
        self.inv_set(i, slot, Some(there));
        Some(out)
    }

    /// `ItemStack.consume(count, player)` of the item in `hand`: a creative player keeps it.
    pub(crate) fn player_consume(&mut self, i: usize, hand: Slot, count: u32) {
        if self.is_creative(i) {
            return;
        }
        if let Some(st) = self.living(i).item(hand).cloned() {
            let left = st.count.saturating_sub(count);
            self.living_mut(i).equipment[hand as usize] = (left > 0).then_some(Stack { count: left, ..st });
        }
    }

    /// `ItemUtils.createFilledResult(stack, player, result, limitCreativeStackSize)` and putting
    /// what it returns in `hand`: one of the hand's items becomes `result`, in the hand if it
    /// was the last. A limited creative player gets one only when it has none.
    pub(crate) fn player_filled_result(&mut self, i: usize, hand: Slot, mut result: Stack, limit_creative: bool) {
        if limit_creative && self.is_creative(i) {
            let has = (0..43).any(|s| {
                self.inv_get(i, s).is_some_and(|there| super::inventory::same_item_same_components(&there, &result))
            });
            if !has {
                self.inventory_add(i, &mut result);
            }
            return;
        }
        self.player_consume(i, hand, 1);
        if self.living(i).item(hand).is_none_or(|s| s.count == 0) {
            self.living_mut(i).equipment[hand as usize] = Some(result);
        } else {
            self.player_add_or_drop(i, result);
        }
    }

    /// `ServerPlayer.handleExtraItemsCreatedOnUse`: into the inventory, and what does not fit is
    /// dropped.
    pub(crate) fn player_add_or_drop(&mut self, i: usize, mut stack: Stack) {
        if !self.inventory_add(i, &mut stack) {
            self.player_drop(i, stack, false);
        }
    }

    /// `Inventory.placeItemBackInInventory`: slot by slot while one has room, then dropped.
    pub(crate) fn player_place_back(&mut self, i: usize, mut stack: Stack) {
        while stack.count > 0 {
            let Some(slot) = self.inv_slot_with_room(i, &stack).or_else(|| self.inv_free_slot(i)) else {
                self.player_drop(i, stack, false);
                return;
            };
            let there = self.inv_get(i, slot).map_or(0, |s| s.count);
            let part = Stack { count: stack.count.min(stack.max.saturating_sub(there)), ..stack.clone() };
            if part.count == 0 {
                return;
            }
            stack.count -= part.count;
            // `Inventory.add(slot, part)`; the slot takes all of it.
            if there == 0 {
                self.inv_set(i, slot, Some(part));
            } else {
                self.inv_add_resource_at(i, slot, &part);
            }
        }
    }

    /// `LivingEntity.drop(stack, thrownFromHand, prediction)`: the player swings its arm. The
    /// thrown item's index.
    pub(crate) fn player_drop(&mut self, i: usize, stack: Stack, from_hand: bool) -> Option<usize> {
        if stack.count == 0 {
            return None;
        }
        self.player_swing(i);
        let (id, count) = (stack.item.clone(), stack.count);
        let item = self.create_item_to_drop(i, stack, false)?;
        // `ItemEntity.setThrower`.
        if from_hand {
            self.award_stat(i, "dropped", &id, count as i32);
            self.award_custom(i, "drop", 1);
            self.entities[item].owner = Some(self.entities[i].uid);
        }
        Some(item)
    }

    /// `LivingEntity.createItemStackToDrop` and adding it to the level: thrown the way the
    /// entity looks or, `randomly`, any way. The draws are the entity's own.
    pub(crate) fn create_item_to_drop(&mut self, i: usize, stack: Stack, randomly: bool) -> Option<usize> {
        if stack.count == 0 || stack.item == "minecraft:air" {
            return None;
        }
        let [x, _, z] = self.entities[i].pos;
        let at = [x, self.eye_y(i) - 0.3f32 as f64, z];
        let item = self.spawn_item(at, stack, 40);
        let (x_rot, y_rot) = (self.living(i).x_rot, self.living(i).y_rot);
        let r = &mut self.entities[i].random;
        let vel = if randomly {
            let pow = r.next_float() * 0.5;
            let dir = r.next_float() * TWO_PI;
            [(-sin(dir as f64) * pow) as f64, 0.2f32 as f64, (cos(dir as f64) * pow) as f64]
        } else {
            let (sin_x, cos_x) = (sin((x_rot * DEG_TO_RAD) as f64), cos((x_rot * DEG_TO_RAD) as f64));
            let (sin_y, cos_y) = (sin((y_rot * DEG_TO_RAD) as f64), cos((y_rot * DEG_TO_RAD) as f64));
            let dir = r.next_float() * TWO_PI;
            let pow = 0.02 * r.next_float();
            let up = r.next_float() - r.next_float();
            [
                (-sin_y * cos_x * 0.3) as f64 + (dir as f64).cos() * pow as f64,
                (-sin_x * 0.3 + 0.1 + up * 0.1) as f64,
                (cos_y * cos_x * 0.3) as f64 + (dir as f64).sin() * pow as f64,
            ]
        };
        self.entities[item].vel = vel;
        Some(item)
    }

    /// `Player.dropEquipment` at death: unless the inventory is kept, items cursed to vanish go
    /// and the rest is thrown about, the 36 slots first and then what is worn.
    pub(crate) fn player_drop_equipment(&mut self, i: usize) {
        if self.is_spectator(i) || self.rule_on("keep_inventory", false) {
            return;
        }
        for slot in (0..36).chain([40, 36, 37, 38, 39, 41, 42]) {
            let Some(st) = self.inv_get(i, slot) else { continue };
            self.inv_set(i, slot, None);
            if !self.ench_has(&st, "minecraft:prevent_equipment_drop") {
                self.create_item_to_drop(i, st, true);
            }
        }
    }

    /// `ServerPlayer.drop(all)`, the drop key: throws one of the selected item, or all of it.
    pub fn player_drop_selected(&mut self, uid: u64, all: bool) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && self.is_alive(i)) else { return false };
        if self.is_spectator(i) {
            return false;
        }
        let selected = self.player_state(i).map_or(0, |p| p.inventory.selected);
        let removed = self.inv_remove(i, selected, if all { u32::MAX } else { 1 });
        // An emptied hand ends the use of the item that was in it.
        if self.living(i).using.as_ref().is_some_and(|u| u.hand == Slot::MainHand)
            && self.inv_get(i, selected).is_none()
        {
            self.mob_stop_using_item(i);
        }
        let dropped = removed.and_then(|st| self.player_drop(i, st, true)).is_some();
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.attack_strength_ticker = 0;
        }
        dropped
    }

    /// `ServerGamePacketListenerImpl.handleSetCarriedItem`: selects hotbar slot `slot`.
    pub fn set_player_selected_slot(&mut self, uid: u64, slot: usize) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i)) else { return false };
        if slot >= 9 {
            return false;
        }
        let selected = self.player_state(i).map_or(0, |p| p.inventory.selected);
        if selected == slot {
            return true;
        }
        if self.living(i).using.as_ref().is_some_and(|u| u.hand == Slot::MainHand) {
            self.mob_stop_using_item(i);
        }
        let l = self.living_mut(i);
        let Some(p) = l.player.as_mut() else { return false };
        // The selected slot's item lives in the main hand.
        p.inventory.items[selected] = l.equipment[Slot::MainHand as usize].take();
        l.equipment[Slot::MainHand as usize] = p.inventory.items[slot].take();
        p.inventory.selected = slot;
        true
    }

    /// `ServerboundPlayerActionPacket.SWAP_ITEM_WITH_OFFHAND`: the hands swap their items.
    pub fn player_swap_hands(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && !self.is_spectator(i)) else { return false };
        self.living_mut(i).equipment.swap(Slot::MainHand as usize, Slot::OffHand as usize);
        self.mob_stop_using_item(i);
        true
    }
}

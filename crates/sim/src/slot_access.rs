//! `SlotAccess`: the numbered slots of an entity or a block that commands and loot tables read
//! and set (`SlotProvider.getSlot`).

use crate::attached::AttachedKind;
use crate::entity::EntityKind;
use crate::items::{Cont, Rules};
use crate::living::Slot;
use crate::loot_items::equipment_slot;
use crate::still::Shown;
use crate::world::Stack;
use crate::{Sim, mob::kinds};
use rdk_core::Pos;

/// `ItemStack.EMPTY`.
pub(crate) fn empty() -> Stack {
    Stack { item: "minecraft:air".into(), count: 0, max: 64, components: None }
}

fn full(st: Option<Stack>) -> Option<Stack> {
    st.filter(|s| s.count > 0 && s.item != "minecraft:air")
}

impl Sim {
    /// `Entity.getSlot(slot).get()`: `Ok(None)` for a slot the entity does not have, an air stack
    /// for an empty one, and an error for one the simulator does not answer for.
    pub(crate) fn entity_slot(&self, j: usize, slot: i32) -> Result<Option<Stack>, ()> {
        let some = |st: Option<Stack>| Ok(Some(full(st).unwrap_or_else(empty)));
        let single = |st: Option<Stack>| if slot == 0 { some(st) } else { Ok(None) };
        let inside = |first: i32, items: &[Option<Stack>]| {
            usize::try_from(slot - first).ok().and_then(|k| items.get(k).cloned())
        };
        let l = match &self.entities[j].kind {
            EntityKind::Item { stack, .. } | EntityKind::Arrow { stack, .. } | EntityKind::SmallFireball { stack, .. } => {
                return single(Some(stack.clone()));
            }
            EntityKind::LargeFireball { .. } if slot == 0 => return Err(()),
            EntityKind::Display(Shown::Item(st)) => return single(st.clone()),
            EntityKind::Attached(a) => {
                return match &a.kind {
                    AttachedKind::ItemFrame { item, .. } => single(item.clone()),
                    _ => Ok(None),
                };
            }
            EntityKind::Minecart(_) | EntityKind::Boat(_) => {
                return match self.cart_inv(j).and_then(|inv| inside(0, &inv.items)) {
                    Some(st) => some(st),
                    None => Ok(None),
                };
            }
            EntityKind::Living(l) => l,
            _ => return Ok(None),
        };
        if let Some(p) = &l.player {
            match slot {
                0..36 => return some(self.inv_get(j, slot as usize)),
                200..227 => return some(p.ender_chest[(slot - 200) as usize].clone()),
                499 => return some(self.carried(j)),
                500..504 => return some(self.inventory_craft_slot(j, (slot - 500) as usize)),
                _ => {}
            }
        } else if self.is_mob(j) {
            if let Some((chest, _)) = self.chested_horse(j).filter(|_| slot == 499) {
                return some(chest.then(|| self.loot_stack("minecraft:chest", 1)));
            }
            if let Some(st) = inside(500, self.mount_chests(j)) {
                return some(st);
            }
            // These two have an inventory that is not kept.
            let size = match l.id.as_str() {
                "minecraft:pillager" => 5,
                "minecraft:wandering_trader" => 8,
                _ => 0,
            };
            if (300..300 + size).contains(&slot) {
                return Err(());
            }
            if let Some(st) = self.mob_inventory(j).and_then(|items| inside(300, items)) {
                return some(st);
            }
        }
        match equipment_slot(slot) {
            Some(s) => some(l.item(s).cloned()),
            None => Ok(None),
        }
    }

    /// `Entity.getSlot(slot).set(stack)`, whether the slot takes it; it has to be there.
    pub(crate) fn set_entity_slot(&mut self, j: usize, slot: i32, st: Option<Stack>) -> bool {
        let st = full(st);
        let k = slot as usize;
        match &mut self.entities[j].kind {
            EntityKind::Item { stack, .. } | EntityKind::Arrow { stack, .. } | EntityKind::SmallFireball { stack, .. } => {
                *stack = st.unwrap_or_else(empty);
                return true;
            }
            EntityKind::Display(Shown::Item(item)) => {
                *item = st;
                return true;
            }
            EntityKind::Attached(_) => {
                self.set_frame_item(j, st, true);
                return true;
            }
            EntityKind::Minecart(_) | EntityKind::Boat(_) => {
                self.put_stack(Cont::Cart(j), k, st);
                return true;
            }
            _ => {}
        }
        if self.is_player(j) {
            match slot {
                0..36 => {
                    self.inv_set(j, k, st);
                    return true;
                }
                200..227 => {
                    if let Some(p) = self.living_mut(j).player.as_mut() {
                        p.ender_chest[k - 200] = st;
                    }
                    return true;
                }
                499 => {
                    self.set_carried(j, st);
                    return true;
                }
                500..504 => {
                    self.set_inventory_craft_slot(j, k - 500, st);
                    return true;
                }
                _ => {}
            }
        } else {
            if let Some((chest, _)) = self.chested_horse(j).filter(|_| slot == 499) {
                let wants = st.is_some();
                if st.is_some_and(|s| s.item != "minecraft:chest") {
                    return false;
                }
                if chest != wants {
                    self.horse_set_chest(self.entities[j].uid, wants);
                }
                return true;
            }
            if slot >= 500 && k - 500 < self.mount_chests(j).len() {
                if let Some(h) = self.mob_ext_mut::<kinds::HorseExt>(j) {
                    h.inventory[k - 500] = st;
                }
                return true;
            }
            if slot >= 300
                && let Some(there) = self.mob_inventory_mut(j).and_then(|items| items.get_mut(k - 300))
            {
                *there = st;
                return true;
            }
        }
        // `createEquipmentSlotAccess`: armor goes only where it belongs.
        let Some(at) = equipment_slot(slot) else { return false };
        let free = matches!(at, Slot::Head | Slot::MainHand | Slot::OffHand);
        if !free && st.as_ref().is_some_and(|s| self.equipment_slot_for_item(j, s) != at) {
            return false;
        }
        self.living_set_item_slot(j, at, st);
        true
    }

    /// `AbstractVillager.inventory` and `Piglin.inventory`.
    fn mob_inventory(&self, i: usize) -> Option<&[Option<Stack>]> {
        let piglin = || self.mob_ext::<kinds::PiglinExt>(i).map(|e| &e.inventory);
        self.villager_ext(i).map(|e| &e.inventory).or_else(piglin).map(|inv| &inv.items[..])
    }

    fn mob_inventory_mut(&mut self, i: usize) -> Option<&mut Vec<Option<Stack>>> {
        if self.villager_ext(i).is_some() {
            return Some(&mut self.villager_ext_mut(i).inventory.items);
        }
        self.mob_ext_mut::<kinds::PiglinExt>(i).map(|e| &mut e.inventory.items)
    }

    /// The container that the block entity at `pos` is itself, the other half of a double chest
    /// left out.
    pub(crate) fn block_container(&mut self, pos: Pos) -> Option<Cont> {
        self.bes.get(pos)?;
        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        match self.container_at_point(pos, centre)? {
            Cont::Two(..) => Some(Cont::One(pos, Rules::Plain)),
            c @ (Cont::One(..) | Cont::Kept(..)) => Some(c),
            Cont::Composter(..) | Cont::Cart(_) => None,
        }
    }
}

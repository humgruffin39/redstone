//! `BundleItem` clicked in a menu: `overrideStackedOnOther` and `overrideOtherStackedOnMe`, and the
//! item picked inside a bundle with the mouse wheel.

use crate::Sim;
use crate::held::template_to_nbt;
use crate::loot::{component, remove_component, set_component};
use crate::world::Stack;
use rdk_core::nbt::Nbt;

const CONTENTS: &str = "minecraft:bundle_contents";

/// Whether the stack is a `BundleItem` that still has its contents component.
fn is_bundle(st: &Stack) -> bool {
    st.item.ends_with("bundle") && component(st, "!minecraft:bundle_contents").is_none()
}

/// An empty bundle has the item's own component, so it stacks with a new one.
pub(crate) fn set_saved_contents(st: &mut Stack, items: Vec<Nbt>) {
    if items.is_empty() {
        remove_component(st, CONTENTS);
    } else {
        set_component(st, CONTENTS, Nbt::List(items));
    }
}

fn set_contents(st: &mut Stack, items: &[Stack]) {
    set_saved_contents(st, items.iter().map(template_to_nbt).collect());
}

impl Sim {
    /// `BundleContents.asMutable`: contents too heavy to count are lost.
    fn bundle_items(&self, st: &Stack) -> Vec<Stack> {
        let items: Vec<Stack> = self.contents_of(st, CONTENTS).into_iter().flatten().collect();
        if self.bundle_weight(&items).is_some() { items } else { Vec::new() }
    }

    /// `AbstractContainerMenu.tryItemClickBehaviourOverride`: whether a bundle took the click on
    /// slot `n`.
    pub(crate) fn bundle_click(&mut self, i: usize, n: usize, primary: bool) -> bool {
        let (clicked, carried) = (self.menu_item(i, n), self.carried(i));
        if let Some(bundle) = carried.clone().filter(is_bundle)
            && primary == clicked.is_some()
        {
            self.bundle_stacked_on(i, n, bundle, clicked);
            self.menu_grid_changed(i);
            return true;
        }
        let Some(mut bundle) = clicked.filter(is_bundle) else { return false };
        if primary != carried.is_some() {
            // `toggleSelectedItem(self, -1)`.
            self.bundle_unselect(i, n);
            return false;
        }
        let mut items = self.bundle_items(&bundle);
        // `Slot.allowModification`.
        let allowed = self.slot_may_pickup(i, n) && self.slot_may_place(i, n, &bundle);
        match carried {
            Some(mut st) => {
                if allowed && self.bundle_insert(&mut items, &mut st) > 0 {
                    self.bundle_sound();
                    self.set_carried(i, Some(st));
                }
            }
            None if allowed && !items.is_empty() => {
                let selected = self.bundle_unselect(i, n).filter(|&s| s < items.len());
                let out = items.remove(selected.unwrap_or(0));
                self.bundle_sound();
                self.set_carried(i, Some(out));
            }
            None => {}
        }
        set_contents(&mut bundle, &items);
        self.slot_put(i, n, Some(bundle));
        self.menu_grid_changed(i);
        true
    }

    /// `BundleItem.overrideStackedOnOther`: the carried bundle takes what is in slot `n`, or puts
    /// its first item there.
    fn bundle_stacked_on(&mut self, i: usize, n: usize, mut bundle: Stack, clicked: Option<Stack>) {
        let mut items = self.bundle_items(&bundle);
        if let Some(there) = clicked {
            // `tryTransfer`.
            let room = self.bundle_room(&items, &there);
            if self.fits_in_bundle(&there)
                && let Some(mut st) = self.slot_safe_take(i, n, there.count, room)
                && self.bundle_insert(&mut items, &mut st) > 0
            {
                self.bundle_sound();
            }
        } else if !items.is_empty() {
            let out = items.remove(0);
            let amount = out.count;
            if let Some(mut left) = self.slot_safe_insert(i, n, out, amount) {
                self.bundle_insert(&mut items, &mut left);
            } else {
                self.bundle_sound();
            }
        }
        set_contents(&mut bundle, &items);
        self.set_carried(i, Some(bundle));
    }

    /// `playInsertSound`, `playRemoveOneSound` and `playDropContentsSound`; a failed insert's
    /// sound has a fixed pitch.
    pub(crate) fn bundle_sound(&mut self) {
        // RANDOM: the sound's pitch.
        self.random.next_float();
    }

    /// Forgets the item picked in the bundle in slot `n`, and returns its place.
    fn bundle_unselect(&mut self, i: usize, n: usize) -> Option<usize> {
        let m = self.menu_mut(i)?;
        m.bundle_selected.take_if(|s| s.0 == n).map(|s| s.1)
    }

    /// Player `player` picks the item at `index` in the bundle in slot `slot`, or none for one it
    /// has picked or that is not there. Mirrors `setSelectedBundleItemIndex`.
    pub fn player_select_bundle_item(&mut self, player: u64, slot: usize, index: i32) {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return };
        let Some(bundle) = self.menu_item(i, slot).filter(is_bundle) else { return };
        let there = usize::try_from(index).ok().filter(|&n| n < self.bundle_items(&bundle).len());
        let before = self.bundle_unselect(i, slot);
        if let Some(m) = self.menu_mut(i) {
            m.bundle_selected = there.filter(|&n| before != Some(n)).map(|n| (slot, n));
        }
    }
}

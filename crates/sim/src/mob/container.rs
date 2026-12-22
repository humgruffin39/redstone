//! `SimpleContainer`: the few slots a villager, a piglin, a pillager or an allay carries.

use crate::world::Stack;

/// `SimpleContainer(size)`.
#[derive(Clone, Debug, Default)]
pub struct SimpleContainer {
    pub items: Vec<Option<Stack>>,
}

impl SimpleContainer {
    pub fn new(size: usize) -> SimpleContainer {
        SimpleContainer { items: vec![None; size] }
    }

    pub fn slot(&self, k: usize) -> Option<&Stack> {
        self.items.get(k)?.as_ref()
    }

    /// Takes `n` from slot `k`, emptying it at zero.
    pub fn shrink(&mut self, k: usize, n: i32) {
        let Some(slot) = self.items.get_mut(k) else { return };
        if let Some(s) = slot {
            s.count = s.count.saturating_sub(n.max(0) as u32);
            if s.count == 0 {
                *slot = None;
            }
        }
    }

    /// `countItem`.
    pub fn count_item(&self, id: &str) -> i32 {
        self.items.iter().flatten().filter(|s| s.item == id).map(|s| s.count as i32).sum()
    }

    /// `removeItemType(item, count)`: from the first slots on.
    pub fn remove_item_type(&mut self, id: &str, mut count: i32) {
        for k in 0..self.items.len() {
            if count <= 0 {
                break;
            }
            let Some(s) = self.slot(k) else { continue };
            if s.item != id {
                continue;
            }
            let take = count.min(s.count as i32);
            self.shrink(k, take);
            count -= take;
        }
    }

    /// `canAddItem`: a slot that is empty, or of the same kind and not full.
    pub fn can_add_item(&self, st: &Stack) -> bool {
        self.items.iter().any(|s| match s {
            None => true,
            Some(s) => s.same_kind(st) && s.count < s.max,
        })
    }

    /// `addItem`: tops up stacks of the same kind (to `min(99, max stack)`), then fills the
    /// first empty slot; returns what did not fit.
    pub fn add_item(&mut self, mut st: Stack) -> Option<Stack> {
        if st.count == 0 {
            return None;
        }
        for s in self.items.iter_mut().flatten() {
            if st.count == 0 {
                break;
            }
            if s.same_kind(&st) {
                let diff = st.count.min(s.max.min(99).saturating_sub(s.count));
                s.count += diff;
                st.count -= diff;
            }
        }
        if st.count == 0 {
            return None;
        }
        if let Some(slot) = self.items.iter_mut().find(|s| s.is_none()) {
            *slot = Some(st);
            return None;
        }
        Some(st)
    }

    /// `removeAllItems`: every stack, in slot order, leaving it empty.
    pub fn remove_all_items(&mut self) -> Vec<Stack> {
        self.items.iter_mut().filter_map(Option::take).filter(|s| s.count > 0).collect()
    }
}

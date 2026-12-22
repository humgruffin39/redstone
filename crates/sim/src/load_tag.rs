//! What a block entity keeps of a saved tag: the parts of the `loadAdditional` methods that leave
//! a value out. An old schematic, brought up to date by the game's data fixers, can hold items no
//! codec takes (none of them left, `minecraft:air`, an id that is gone), a slot twice, or a time
//! without what it times. The tag is settled once as it loads, so its later readers need not ask.

use crate::Sim;
use crate::load::{Input, Map, int};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;

/// `Identifier.CODEC` takes it.
fn identifier(id: &str) -> bool {
    let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.');
    space.chars().all(plain) && path.chars().all(|c| plain(c) || c == '/')
}

/// `ItemStackWithSlot`'s slot: an unsigned byte, 0 when left out.
pub(crate) fn slot(item: &Map) -> Option<usize> {
    match item.get("Slot") {
        None => Some(0),
        Some(v) => int(v).map(|n| n as u8 as usize),
    }
}

impl Sim {
    /// The class's `loadAdditional` for what the simulator keeps in the tag itself.
    pub(crate) fn settle_block_entity_tag(&self, s: StateId, tag: &mut Nbt) {
        let Nbt::Compound(m) = tag else { return };
        let info = self.p.info(s);
        // `tryLoadLootTable`: with a table the items stay unread. `LootTable.KEY_CODEC` takes any id.
        if self.randomizable_container(s) || info.is_a("BrushableBlock") {
            if matches!(m.get("LootTable"), Some(Nbt::String(id)) if identifier(id)) {
                m.remove("Items");
                m.remove("item");
            } else {
                m.remove("LootTable");
            }
        }
        if info.is_a("JigsawBlock")
            && !matches!(m.get("joint"), Some(Nbt::String(j)) if j == "rollable" || j == "aligned")
        {
            // `getDefaultJointType`.
            let front = self.p.data.get(s, "orientation").unwrap_or("north_up");
            let upright = front.starts_with("up") || front.starts_with("down");
            m.insert("joint".into(), Nbt::String(if upright { "rollable" } else { "aligned" }.into()));
        }
        if info.is_a("JukeboxBlock") {
            self.settle_stack(m, "RecordItem");
            let ticks = Input(m).long("ticks_since_song_started");
            match ticks.filter(|&n| self.song_goes_on(m.get("RecordItem"), n)) {
                Some(n) => _ = m.insert("ticks_since_song_started".into(), Nbt::Long(n)),
                None => _ = m.remove("ticks_since_song_started"),
            }
        }
        if info.is_a("DecoratedPotBlock") || info.is_a("BrushableBlock") {
            self.settle_stack(m, "item");
        }
        if info.is_a("LecternBlock") {
            self.settle_stack(m, "Book");
            // The page is one of the book's.
            if m.contains_key("Book") {
                settle_int(m, "Page");
            } else {
                m.remove("Page");
            }
        }
        if info.is_a("ChiseledBookShelfBlock") {
            self.settle_items(m, 6);
            settle_int(m, "last_interacted_slot");
        }
        if info.is_a("ShelfBlock") {
            self.settle_items(m, 3);
        }
        if info.is_a("CampfireBlock") {
            self.settle_items(m, 4);
        }
        if info.is_a("BeehiveBlock") {
            // `Occupant.LIST_CODEC`: one bee it cannot read loses them all.
            let whole = |bee: &Nbt| {
                let Nbt::Compound(b) = bee else { return false };
                let known = matches!(b.get("entity_data"), Some(Nbt::Compound(e)) if matches!(e.get("id"), Some(Nbt::String(_))));
                known && ["ticks_in_hive", "min_ticks_in_hive"].iter().all(|k| b.get(*k).and_then(int).is_some())
            };
            if !matches!(m.get("bees"), Some(Nbt::List(l)) if l.iter().all(whole)) {
                m.remove("bees");
            }
        }
    }

    /// `ItemStack.CODEC` under one key.
    fn settle_stack(&self, m: &mut Map, key: &str) {
        if m.get(key).is_some_and(|t| self.stack_from_nbt(t).is_none()) {
            m.remove(key);
        }
    }

    /// `ContainerHelper.loadAllItems` into `size` slots: the last of two items in a slot stays.
    fn settle_items(&self, m: &mut Map, size: usize) {
        let mut slots: Vec<Option<Nbt>> = vec![None; size];
        if let Some(Nbt::List(items)) = m.remove("Items") {
            for mut it in items {
                let Nbt::Compound(item) = &mut it else { continue };
                let Some(i) = slot(item).filter(|&i| i < size) else { continue };
                item.insert("Slot".into(), Nbt::Byte(i as i8));
                if self.stack_from_nbt(&it).is_some() {
                    slots[i] = Some(it);
                }
            }
        }
        m.insert("Items".into(), Nbt::List(slots.into_iter().flatten().collect()));
    }
}

/// `getIntOr` of any number.
fn settle_int(m: &mut Map, key: &str) {
    match Input(m).int(key) {
        Some(n) => _ = m.insert(key.into(), Nbt::Int(n)),
        None => _ = m.remove(key),
    }
}

//! Settles a block entity's tag once as it loads, so that later readers need not check it. As in
//! `DataResult.partialValue`, a bad optional field counts as missing, and a bad list element is
//! dropped alone.

use crate::Sim;
use crate::load::{Input, Map, int};
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;

fn identifier(id: &str) -> bool {
    let (space, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.');
    space.chars().all(plain) && path.chars().all(|c| plain(c) || c == '/')
}

/// An unsigned byte, 0 when missing or not a number.
pub(crate) fn slot(item: &Map) -> usize {
    item.get("Slot").and_then(int).map_or(0, |n| n as u8 as usize)
}

impl Sim {
    pub(crate) fn settle_block_entity_tag(&self, s: StateId, tag: &mut Nbt) {
        let Nbt::Compound(m) = tag else { return };
        let info = self.p.info(s);
        // With a loot table the items stay unread, as in `tryLoadLootTable`.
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
            let front = self.p.data.get(s, "orientation").unwrap_or("north_up");
            let upright = front.starts_with("up") || front.starts_with("down");
            m.insert("joint".into(), Nbt::String(if upright { "rollable" } else { "aligned" }.into()));
        }
        if info.is_a("JukeboxBlock") {
            self.settle_stack_tag(m, "RecordItem");
            let ticks = Input(m).long("ticks_since_song_started");
            match ticks.filter(|&n| self.song_goes_on(m.get("RecordItem"), n)) {
                Some(n) => _ = m.insert("ticks_since_song_started".into(), Nbt::Long(n)),
                None => _ = m.remove("ticks_since_song_started"),
            }
            settle_int(m, "playlist_position");
        }
        if info.is_a("DecoratedPotBlock") || info.is_a("BrushableBlock") {
            self.settle_stack_tag(m, "item");
        }
        if info.is_a("LecternBlock") {
            self.settle_stack_tag(m, "Book");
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
            // The game drops a bee that it cannot read.
            let whole = |bee: &Nbt| {
                let Nbt::Compound(b) = bee else { return false };
                let known = matches!(b.get("entity_data"), Some(Nbt::Compound(e)) if matches!(e.get("id"), Some(Nbt::String(_))));
                known && ["ticks_in_hive", "min_ticks_in_hive"].iter().all(|k| b.get(*k).and_then(int).is_some())
            };
            match m.get_mut("bees") {
                Some(Nbt::List(bees)) => bees.retain(whole),
                _ => _ = m.remove("bees"),
            }
        }
    }

    fn settle_stack_tag(&self, m: &mut Map, key: &str) {
        let Some(tag) = m.remove(key) else { return };
        if let Some(st) = self.stack_from_nbt(&tag) {
            m.insert(key.into(), crate::held::stack_to_nbt(&st));
        }
    }

    /// The last of two items in the same slot stays.
    fn settle_items(&self, m: &mut Map, size: usize) {
        let mut slots: Vec<Option<Nbt>> = vec![None; size];
        if let Some(Nbt::List(items)) = m.remove("Items") {
            for it in items {
                let Nbt::Compound(item) = &it else { continue };
                let i = slot(item);
                if i < size
                    && let Some(st) = self.stack_from_nbt(&it)
                {
                    slots[i] = Some(crate::cook::stack_nbt(&st, Some(i as i8)));
                }
            }
        }
        m.insert("Items".into(), Nbt::List(slots.into_iter().flatten().collect()));
    }
}

fn settle_int(m: &mut Map, key: &str) {
    match Input(m).int(key) {
        Some(n) => _ = m.insert(key.into(), Nbt::Int(n)),
        None => _ = m.remove(key),
    }
}

//! Bookshelves, jukeboxes, decorated pots and shelves as containers: blocks a hopper, dropper or
//! crafter fills and empties whose items the simulator keeps in the block entity's saved tag.

use crate::Sim;
use crate::held::{slot_of, stack_to_nbt};
use crate::level::flag;
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// Which of the four a container is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kept {
    /// `ChiseledBookShelfBlockEntity`.
    Books,
    /// `JukeboxBlockEntity`.
    Record,
    /// `DecoratedPotBlockEntity`.
    Pot,
    /// `ShelfBlockEntity`.
    Shelf,
}

impl Kept {
    /// The kind of container the block's class makes.
    pub(crate) fn of(info: &rdk_core::data::BlockInfo) -> Option<Kept> {
        [
            ("ChiseledBookShelfBlock", Kept::Books),
            ("JukeboxBlock", Kept::Record),
            ("DecoratedPotBlock", Kept::Pot),
            ("ShelfBlock", Kept::Shelf),
        ]
        .into_iter()
        .find_map(|(class, k)| info.is_a(class).then_some(k))
    }

    /// `Container.getContainerSize`.
    pub(crate) fn size(self) -> usize {
        match self {
            Kept::Books => 6,
            Kept::Shelf => 3,
            Kept::Record | Kept::Pot => 1,
        }
    }

    /// `Container.getMaxStackSize()`.
    pub(crate) fn max_stack(self) -> u32 {
        match self {
            Kept::Books | Kept::Record => 1,
            Kept::Pot | Kept::Shelf => 99,
        }
    }
}

impl Sim {
    /// `Container.getItem`.
    pub(crate) fn kept_item(&self, pos: Pos, k: Kept, slot: usize) -> Option<Stack> {
        let Some(Nbt::Compound(tag)) = self.bes.get(pos)?.nbt.as_ref() else { return None };
        let item = match k {
            Kept::Record => tag.get("RecordItem")?,
            Kept::Pot => tag.get("item")?,
            Kept::Books | Kept::Shelf => {
                let Nbt::List(items) = tag.get("Items")? else { return None };
                items
                    .iter()
                    .find(|it| matches!(it, Nbt::Compound(m) if slot_of(m.get("Slot")) == Some(slot as i32)))?
            }
        };
        self.stack_from_nbt(item)
    }

    /// Stores a stack, or nothing, and tells nobody.
    pub(crate) fn kept_put(&mut self, pos: Pos, k: Kept, slot: usize, st: Option<&Stack>) {
        match k {
            Kept::Record => self.set_be_tag(pos, "RecordItem", st.map(stack_to_nbt)),
            Kept::Pot => self.set_be_tag(pos, "item", st.map(stack_to_nbt)),
            Kept::Books | Kept::Shelf => _ = self.put_in_slot(pos, slot as i32, st),
        }
    }

    /// `Container.setItem`. Only a shelf's marks the block entity changed by itself.
    pub(crate) fn kept_set(&mut self, pos: Pos, k: Kept, slot: usize, st: Option<Stack>) {
        match k {
            Kept::Books => {
                let had = self.kept_item(pos, k, slot).is_some();
                match &st {
                    // `acceptsItemType`: anything else is lost.
                    Some(b) if !self.is_shelf_book(b) => return,
                    None if !had => return,
                    _ => {}
                }
                self.kept_put(pos, k, slot, st.as_ref());
                self.bookshelf_changed(pos, slot);
            }
            Kept::Record => self.jukebox_set_item(pos, st.as_ref()),
            Kept::Pot => self.kept_put(pos, k, slot, st.as_ref()),
            Kept::Shelf => {
                self.kept_put(pos, k, slot, st.as_ref());
                self.kept_changed(pos, k);
            }
        }
    }

    /// `Container.removeItem(slot, 1)`: a bookshelf and a jukebox give the whole stack.
    pub(crate) fn kept_remove_one(&mut self, pos: Pos, k: Kept, slot: usize) {
        let Some(st) = self.kept_item(pos, k, slot) else { return };
        match k {
            Kept::Books | Kept::Record => self.kept_set(pos, k, slot, None),
            Kept::Pot | Kept::Shelf => {
                let rest = (st.count > 1).then(|| Stack { count: st.count - 1, ..st });
                self.kept_set(pos, k, slot, rest);
            }
        }
    }

    /// `Container.setChanged`: a shelf's is a `BLOCK_ACTIVATE` as well.
    pub(crate) fn kept_changed(&mut self, pos: Pos, k: Kept) {
        self.block_entity_changed(pos);
        if k == Kept::Shelf {
            self.game_event_at(GameEvent::BlockActivate, pos, Context::state(self.get(pos)));
        }
    }

    /// `Container.canPlaceItem`.
    pub(crate) fn kept_can_place(&self, pos: Pos, k: Kept, slot: usize, st: &Stack) -> bool {
        let room = |max: u32| self.kept_item(pos, k, slot).is_none_or(|cur| cur.count < max.min(st.max));
        match k {
            Kept::Books => self.is_shelf_book(st) && room(k.max_stack()),
            Kept::Shelf => room(k.max_stack()),
            Kept::Record => {
                self.p.data.jukebox_songs.iter().any(|(i, ..)| *i == st.item) && self.kept_item(pos, k, slot).is_none()
            }
            Kept::Pot => true,
        }
    }

    /// `ItemTags.BOOKSHELF_BOOKS`.
    fn is_shelf_book(&self, st: &Stack) -> bool {
        self.p.data.item(&st.item).is_some_and(|i| i.has_tag("minecraft:bookshelf_books"))
    }

    /// `ChiseledBookShelfBlockEntity.updateState`: the block shows which slots hold a book, and the
    /// comparator reads the slot last touched.
    fn bookshelf_changed(&mut self, pos: Pos, slot: usize) {
        self.set_be_tag(pos, "last_interacted_slot", Some(Nbt::Int(slot as i32)));
        let mut s = self.get(pos);
        for i in 0..Kept::Books.size() {
            let full = self.kept_item(pos, Kept::Books, i).is_some();
            s = self.p.data.with(s, &format!("slot_{i}_occupied"), if full { "true" } else { "false" });
        }
        self.set_block(pos, s, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(s));
    }

    /// `JukeboxBlockEntity.setTheItem`: a record starts its song, and anything else stops the one
    /// that plays.
    pub(crate) fn jukebox_set_item(&mut self, pos: Pos, st: Option<&Stack>) {
        self.kept_put(pos, Kept::Record, 0, st);
        // `notifyItemChangedInJukebox`.
        let has = if st.is_some() { "true" } else { "false" };
        let s = self.p.data.with(self.get(pos), "has_record", has);
        self.set_block(pos, s, flag::CLIENTS);
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(s));
        if st.is_some_and(|r| self.p.data.jukebox_songs.iter().any(|(i, ..)| *i == r.item)) {
            // `JukeboxSongPlayer.play`.
            self.set_be_tag(pos, "ticks_since_song_started", Some(Nbt::Long(0)));
        } else if self.be_tag(pos, "ticks_since_song_started").is_some() {
            // `JukeboxSongPlayer.stop`.
            self.set_be_tag(pos, "ticks_since_song_started", None);
            self.game_event_at(GameEvent::JukeboxStopPlay, pos, Context::state(s));
        } else {
            return;
        }
        // `onSongChanged`.
        self.update_neighbors_at(pos, self.block(s));
        self.block_entity_changed(pos);
    }
}

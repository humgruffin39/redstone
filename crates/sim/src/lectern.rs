use crate::Sim;
use crate::blocks::P;
use crate::held::stack_to_nbt;
use crate::level::flag;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;

fn field(tag: Option<&Nbt>, key: &str) -> Option<Nbt> {
    match tag {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

impl Sim {
    pub(crate) fn lectern_book(&self, pos: Pos) -> Option<Stack> {
        self.be_tag(pos, "Book").and_then(|t| self.stack_from_nbt(&t)).filter(|s| s.count > 0)
    }

    pub(crate) fn lectern_page_count(&self, pos: Pos) -> i32 {
        let components = field(self.be_tag(pos, "Book").as_ref(), "components");
        let pages = |k: &str| match field(field(components.as_ref(), k).as_ref(), "pages") {
            Some(Nbt::List(l)) => Some(l.len() as i32),
            _ => None,
        };
        pages("minecraft:written_book_content").or_else(|| pages("minecraft:writable_book_content")).unwrap_or(0)
    }

    pub(crate) fn lectern_page(&self, pos: Pos) -> i32 {
        match self.be_tag(pos, "Page") {
            Some(Nbt::Int(n)) => self.lectern_page_in_range(pos, n),
            _ => 0,
        }
    }

    /// The nearest page the book has; 0 without pages.
    fn lectern_page_in_range(&self, pos: Pos, page: i32) -> i32 {
        page.clamp(0, (self.lectern_page_count(pos) - 1).max(0))
    }

    /// The saved page may lie past the book's last.
    pub(crate) fn lectern_loaded(&mut self, pos: Pos) {
        if self.lectern_book(pos).is_some() {
            self.set_be_tag(pos, "Page", Some(Nbt::Int(self.lectern_page(pos))));
        }
    }

    pub(crate) fn lectern_place_book(&mut self, pos: Pos, s: StateId, book: &Stack, by: Option<Source>) {
        self.set_be_tag(pos, "Book", Some(stack_to_nbt(&Stack { count: 1, ..book.clone() })));
        self.set_be_tag(pos, "Page", Some(Nbt::Int(0)));
        self.block_entity_changed(pos);
        self.lectern_reset(pos, s, true, by);
    }

    fn lectern_reset(&mut self, pos: Pos, s: StateId, has_book: bool, by: Option<Source>) {
        let new = self.p.with_flag(self.p.with_flag(s, P::Powered, false), P::HasBook, has_book);
        self.set_block(pos, new, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::of(by, Some(new)));
        self.lectern_update_below(s, pos);
    }

    /// `bookAccess.removeItemNoUpdate`, then `onBookItemRemove`.
    pub(crate) fn lectern_take_book(&mut self, pos: Pos) -> Option<Stack> {
        let book = self.lectern_book(pos);
        self.set_be_tag(pos, "Book", None);
        self.set_be_tag(pos, "Page", None);
        self.lectern_reset(pos, self.get(pos), false, None);
        book
    }

    /// Another page gives a pulse of two ticks (`LecternBlock.signalPageChange`).
    pub(crate) fn lectern_set_page(&mut self, pos: Pos, page: i32) {
        let page = self.lectern_page_in_range(pos, page);
        if page == self.lectern_page(pos) {
            return;
        }
        self.set_be_tag(pos, "Page", Some(Nbt::Int(page)));
        self.block_entity_changed(pos);
        let s = self.get(pos);
        self.lectern_change_powered(s, pos, true);
        self.schedule(pos, self.block(s), 2, priority::NORMAL);
    }
}

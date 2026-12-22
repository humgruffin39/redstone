//! The fixers' tables of names, extracted from the game's code.

use super::tag::{Map, Tag, s, short};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Lines of `table key value`; names of the game's own namespace are without it.
static TABLES: LazyLock<HashMap<&'static str, HashMap<&'static str, &'static str>>> = LazyLock::new(|| {
    let mut out: HashMap<_, HashMap<_, _>> = HashMap::new();
    for line in include_str!("items.txt").lines() {
        let mut words = line.split(' ');
        let (Some(table), Some(key)) = (words.next(), words.next()) else { continue };
        let second = words.next().unwrap_or("");
        match words.next() {
            // `ItemStackTheFlatteningFix` keys by name and damage.
            Some(new) => out.entry(table).or_default().insert(&line[table.len() + 1..line.len() - new.len() - 1], new),
            None => out.entry(table).or_default().insert(key, second),
        };
    }
    out
});

pub(super) fn find(table: &str, key: &str) -> Option<&'static str> {
    TABLES.get(table)?.get(key).copied()
}

pub(super) fn find_number(table: &str, key: i32) -> Option<&'static str> {
    find(table, &key.to_string())
}

/// `ItemStackTheFlatteningFix.updateItem`; `None` leaves the item as it is.
pub(super) fn flat_item(name: &str, damage: i32) -> Option<&'static str> {
    let first = find("flat", &format!("{name} 0"));
    find("flat", &format!("{name} {damage}")).or(first)
}

/// `V99.addNames` with the names of `V704` and `V705`: the block entity in an item's tag is of the
/// kind the item places, and an entity without an id is what the item spawns.
pub(super) fn name_tags(item: &mut Map) {
    let Some(id) = item.text("id").map(|id| short(id).to_string()) else { return };
    let Some(tag) = item.compound_mut("tag") else { return };
    if let (Some(e), Some(known)) = (tag.compound_mut("BlockEntityTag"), find("be_item", &id)) {
        e.put("id", s(format!("minecraft:{known}")));
    }
    if let (Some(e), Some(known)) = (tag.compound_mut("EntityTag"), find("entity_item", &id))
        && !e.contains_key("id")
    {
        e.put("id", s(format!("minecraft:{known}")));
    }
}

/// `V99.addNames` with its own names, from before ids had namespaces.
pub(super) fn name_tags_old(item: &mut Map) {
    let Some(id) = item.text("id").map(|id| short(id).to_string()) else { return };
    let Some(tag) = item.compound_mut("tag") else { return };
    if let (Some(e), Some(known)) = (tag.compound_mut("BlockEntityTag"), find("be_old", &id)) {
        e.put("id", s(known));
    }
    let known = match id.as_str() {
        "armor_stand" => "ArmorStand",
        "painting" => "Painting",
        _ => return,
    };
    if let Some(e) = tag.compound_mut("EntityTag")
        && !e.contains_key("id")
    {
        e.put("id", s(known));
    }
}

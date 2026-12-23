//! Upgrades what older game versions saved, as the game's data fixers (`DataFixers`) do.
//!
//! The fixers that touch block states, block entities, entities and items are here, in the game's
//! order and under its version numbers. Those for worlds, players, options and statistics are not:
//! a schematic holds none of them. The game finds what a fixer applies to through typed schemas; here
//! [`entity`], [`block_entity`] and [`item`] know the fields that hold others.

mod components;
mod flatten;
mod json;
mod later;
mod old;
mod steps;
mod tables;
mod tag;

use crate::{DATA_VERSION, Schematic, state_from_compound, state_to_compound};
use anyhow::Result;
use rdk_core::nbt::Nbt;
use rdk_core::{BlockState, Pos, Volume};
use std::collections::BTreeMap;
use tag::{Map, Tag, short};

pub(crate) use flatten::{numeric_id, numeric_state};

/// The version a structure file without `DataVersion` counts as (`StructureTemplateManager`).
const UNVERSIONED: i32 = 500;

/// One change a fixer makes, and to what.
enum Fix {
    /// Block states, as `{Name, Properties}`.
    State(fn(&mut Map)),
    /// Block names, in states and alone. Names come and go without the game's namespace.
    Blocks(fn(&str) -> Option<&'static str>),
    /// Block names that stand alone, outside states.
    BlockNames(fn(&str) -> Option<&'static str>),
    ItemNames(fn(&str) -> Option<&'static str>),
    EntityNames(fn(&str) -> Option<&'static str>),
    Item(fn(&mut Map)),
    /// An item's `tag`, when it has one.
    ItemTag(fn(&mut Map)),
    Components(fn(&mut Map)),
    /// Block entities with one of these ids, or all of them when none is given.
    BlockEntity(&'static [&'static str], fn(&mut Map)),
    Entity(&'static [&'static str], fn(&mut Map)),
    Trade(fn(&mut Map)),
    Spawner(fn(&mut Map)),
    Text(fn(&mut Nbt)),
    /// A text as a field holds it, without the texts inside it.
    TextRoot(fn(&mut Nbt)),
    /// Everything before this has to be done throughout before what follows starts, because what
    /// follows looks at or replaces what is inside.
    Cut,
}

/// A fixer under its key: the version times ten and the sub-version.
type Step = (i32, &'static Fix);

/// Applies fixers to something in a saved tree and to what is inside it.
type Walk<T> = fn(&mut T, &[&'static Fix]);

/// What an upgrade has to say about a schematic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Upgraded {
    pub notes: Vec<String>,
    /// Blocks from before 1.13 whose states also hang on their neighbours, which the game settles
    /// once the blocks are in a world: the simulator's `settle_flattened`.
    pub flattened: Vec<Pos>,
}

/// Upgrades a schematic to the version RDK plays.
///
/// A file from a newer version stays as it is, as `DataFixerUpper.update` leaves it, with a note.
pub fn upgrade(s: &mut Schematic) -> Result<Upgraded> {
    let mut out = Upgraded::default();
    let mut from = s.data_version;
    if from > DATA_VERSION {
        out.notes.push(format!(
            "a newer game saved the file (data version {from}); what it means in version {DATA_VERSION} may differ"
        ));
        return Ok(out);
    }
    if from <= 0 {
        from = undated(&s.volume);
        out.notes.push(format!("the file does not say which version saved it; it was read as data version {from}"));
    }
    if from == DATA_VERSION {
        return Ok(out);
    }
    if from * 10 < REPAIR {
        out.flattened = flatten::neighbourly(&s.volume);
    }
    upgrade_volume(&mut s.volume, from);
    s.data_version = DATA_VERSION;
    Ok(out)
}

/// The version of a file that does not say: `StructureTemplateManager` takes such files for 1.8
/// ones, but a state no 1.12 block had can only come from a tool that left the version out.
fn undated(v: &Volume) -> i32 {
    let is_new = |s: &BlockState| !flatten::is_old_state(s);
    if v.palette.iter().any(is_new) { DATA_VERSION } else { UNVERSIONED }
}

/// Gives the block entities that do not say what they are the id their block has. The game's data
/// fixers go by the id, and would leave what such a block entity holds in its old form.
pub fn name_block_entities(v: &mut Volume) {
    let nameless: BTreeMap<Pos, String> = v
        .block_entities
        .iter()
        .filter(|(_, tag)| crate::text(crate::get(tag, "id")).is_none_or(str::is_empty))
        .filter_map(|(p, _)| Some((*p, block_entity_of(&v.try_get(*p)?.name))))
        .collect();
    for (pos, id) in nameless {
        if let Some(Nbt::Compound(m)) = v.block_entities.get_mut(&pos) {
            m.put("id", tag::s(id));
        }
    }
}

fn upgrade_volume(v: &mut Volume, from: i32) {
    name_block_entities(v);
    let steps = pending(from);
    // `ChunkPalettedStorageFix` reads the block entities and neighbours of flattened blocks.
    if from * 10 < REPAIR {
        let (before, after): (Vec<_>, Vec<_>) = steps.into_iter().partition(|(key, _)| *key < REPAIR);
        blocks(v, &before, false);
        flatten::repair(v);
        blocks(v, &after, false);
    } else {
        blocks(v, &steps, from >= crate::LOWERCASE_STATE_KEYS);
    }
    if from < 1496 {
        flatten::leaves(v);
    }
    if from < 1624 {
        later::trapped_chests(v);
    }
    let steps = pending(from);
    for e in &mut v.entities {
        let Some(Nbt::Compound(m)) = &mut e.nbt else { continue };
        m.entry("id".into()).or_insert_with(|| tag::s(tag::namespaced(&e.id)));
        run(&mut |fixes| entity(m, fixes), &steps);
        // `Riding` turns the tree inside out, so the outermost entity may be another one.
        if let Some(id) = m.text("id") {
            e.id = short(id).to_string();
        }
    }
}

/// The key of `ChunkPalettedStorageFix`.
const REPAIR: i32 = 14511;

/// Applies the steps to the palette and the block entities.
fn blocks(v: &mut Volume, steps: &[Step], lowercase: bool) {
    let palette = v.palette.iter().map(|old| {
        let Nbt::Compound(mut m) = state_to_compound(old, lowercase) else { return old.clone() };
        run(&mut |fixes| state(&mut m, fixes), steps);
        state_from_compound(&Nbt::Compound(m)).unwrap_or_else(|_| old.clone())
    });
    let palette = palette.collect();
    set_palette(v, palette);
    // `RemoveBlockEntityTagFix`: these blocks no longer have a block entity.
    let due = |key: i32| steps.iter().any(|(k, _)| *k == key);
    let (notes, beds) = (due(14515), due(48850));
    v.block_entities.retain(|_, tag| {
        let Nbt::Compound(m) = tag else { return true };
        run(&mut |fixes| block_entity(m, fixes), steps);
        match m.text("id").map(short).unwrap_or_default() {
            "bed" => !beds,
            "noteblock" | "flower_pot" => !notes,
            _ => true,
        }
    });
}

/// Replaces the palette entry by entry, merging those that became the same.
fn set_palette(v: &mut Volume, palette: Vec<BlockState>) {
    let blocks = std::mem::take(&mut v.blocks);
    let mut new = Volume::from_parts(v.area, palette, blocks);
    new.block_entities = std::mem::take(&mut v.block_entities);
    new.entities = std::mem::take(&mut v.entities);
    *v = new;
}

/// Upgrades one saved entity or block entity, for callers that hold no whole schematic.
#[cfg(test)]
fn upgrade_tag(node: Walk<Map>, snbt: &str, from: i32) -> String {
    let Nbt::Compound(mut m) = rdk_core::nbt::from_snbt(snbt).unwrap() else { panic!("not a compound") };
    run(&mut |fixes| node(&mut m, fixes), &pending(from));
    rdk_core::nbt::to_snbt(&Nbt::Compound(m))
}

/// The steps a file of this version still needs.
fn pending(from: i32) -> Vec<Step> {
    let mut out = Vec::new();
    // Ids are written with their namespace since the versions that gave them one.
    if from >= 102 {
        out.push((from * 10, &Fix::Item(steps::namespaced_id)));
    }
    if from >= 705 {
        out.push((from * 10, &Fix::Entity(&[], steps::namespaced_id)));
        out.push((from * 10, &Fix::BlockEntity(&[], steps::namespaced_id)));
        out.push((from * 10, &Fix::Cut));
    }
    // `V704` and `V705` hang a hook on item stacks that names the entities in their tags.
    if (705..3819).contains(&from) {
        out.push((from * 10, &Fix::Item(tables::name_tags)));
        out.push((from * 10, &Fix::Cut));
    }
    // A fixer's version carries a sub-version in its last digit, as `DataFixUtils.makeKey` packs it.
    out.extend(steps::STEPS.iter().filter(|(key, _)| *key > from * 10).map(|(key, fix)| (*key, fix)));
    out
}

fn run(root: &mut dyn FnMut(&[&'static Fix]), steps: &[Step]) {
    for batch in steps.split(|(_, f)| matches!(f, Fix::Cut)) {
        if !batch.is_empty() {
            root(&batch.iter().map(|(_, fix)| *fix).collect::<Vec<_>>());
        }
    }
}

/// The block entity a block of this name has, for tags saved without their id.
fn block_entity_of(block: &str) -> String {
    let b = short(block);
    let ends = |e: &str| b.ends_with(e);
    let id = match b {
        "piston_extension" | "moving_piston" => "piston",
        "spawner" => "mob_spawner",
        "comparator" | "unpowered_comparator" | "powered_comparator" => "comparator",
        "chain_command_block" | "repeating_command_block" => "command_block",
        "bee_nest" => "beehive",
        "suspicious_sand" | "suspicious_gravel" => "brushable_block",
        "lit_furnace" => "furnace",
        "ender_chest" | "trapped_chest" => b,
        "soul_campfire" => "campfire",
        "daylight_detector_inverted" => "daylight_detector",
        _ if ends("_hanging_sign") => "hanging_sign",
        _ if ends("sign") => "sign",
        _ if ends("shulker_box") => "shulker_box",
        _ if ends("banner") => "banner",
        _ if ends("_bed") => "bed",
        _ if ends("_head") || ends("_skull") => "skull",
        _ if ends("_chest") => "chest",
        _ if ends("_shelf") => "shelf",
        _ => b,
    };
    format!("minecraft:{id}")
}

fn state(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        match fix {
            Fix::State(f) => f(m),
            Fix::Blocks(f) => {
                if let Some(Nbt::String(name)) = m.get_mut("Name") {
                    rename(name, *f);
                }
            }
            _ => {}
        }
    }
}

fn block_name(name: &mut String, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::Blocks(f) | Fix::BlockNames(f) = fix {
            // `CanDestroy` also takes properties and block entity data after the name.
            let end = name.find(['[', '{']).unwrap_or(name.len());
            let mut bare = name[..end].to_string();
            rename(&mut bare, *f);
            name.replace_range(..end, &bare);
        }
    }
}

fn item_name(name: &mut String, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::ItemNames(f) = fix {
            rename(name, *f);
        }
    }
}

fn trade(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::Trade(f) = fix {
            f(m);
        }
    }
    for key in ["buy", "buyB", "sell"] {
        child(m, key, item, fixes);
    }
}

/// `UNTAGGED_SPAWNER`: the spawner fields of a block entity or a minecart.
fn spawner(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::Spawner(f) = fix {
            f(m);
        }
    }
    // `SpawnerDataFix` puts the entity one level down.
    match m.compound_mut("SpawnData") {
        Some(data) if data.compound("entity").is_some() => child(data, "entity", entity, fixes),
        Some(data) => entity(data, fixes),
        None => {}
    }
    m.each("SpawnPotentials", |p| {
        child(p, "Entity", entity, fixes);
        if let Some(data) = p.compound_mut("data") {
            child(data, "entity", entity, fixes);
        }
    });
}

fn rename(name: &mut String, f: fn(&str) -> Option<&'static str>) {
    if let Some(new) = f(short(name)) {
        *name = format!("minecraft:{new}");
    }
}

fn child(m: &mut Map, key: &str, node: Walk<Map>, fixes: &[&'static Fix]) {
    if let Some(c) = m.compound_mut(key) {
        node(c, fixes);
    }
}

fn children(m: &mut Map, key: &str, node: Walk<Map>, fixes: &[&'static Fix]) {
    m.each(key, |c| node(c, fixes));
}

/// A field that holds text, or a list of texts.
fn texts(m: &mut Map, key: &str, fixes: &[&'static Fix]) {
    let text = |v: &mut Nbt| {
        for fix in fixes {
            if let Fix::TextRoot(f) = fix {
                f(v);
            }
        }
        written(v, fixes);
    };
    match m.get_mut(key) {
        Some(Nbt::List(l)) => l.iter_mut().for_each(text),
        Some(v) => text(v),
        None => {}
    }
}

/// `TEXT_COMPONENT`: from version 4290 on a component is a tree of others.
fn written(v: &mut Nbt, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::Text(f) = fix {
            f(v);
        }
    }
    match v {
        Nbt::List(l) => l.iter_mut().for_each(|v| written(v, fixes)),
        Nbt::Compound(m) => {
            for key in ["", "extra", "separator"] {
                if let Some(inner) = m.get_mut(key) {
                    written(inner, fixes);
                }
            }
            for key in ["hoverEvent", "hover_event"] {
                let Some(hover) = m.compound_mut(key) else { continue };
                match hover.text("action").unwrap_or_default() {
                    "show_text" => {
                        for key in ["contents", "value"] {
                            if let Some(inner) = hover.get_mut(key) {
                                written(inner, fixes);
                            }
                        }
                    }
                    "show_item" => child(hover, "contents", item, fixes),
                    "show_entity" => {
                        if let Some(name) = hover.get_mut("name") {
                            written(name, fixes);
                        }
                        if let Some(name) = hover.compound_mut("contents").and_then(|c| c.get_mut("name")) {
                            written(name, fixes);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn names(v: Option<&mut Nbt>, node: Walk<String>, fixes: &[&'static Fix]) {
    match v {
        Some(Nbt::String(name)) => node(name, fixes),
        Some(Nbt::List(l)) => l.iter_mut().for_each(|v| names(Some(v), node, fixes)),
        _ => {}
    }
}

fn item(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        match fix {
            Fix::Item(f) => f(m),
            Fix::ItemNames(f) => {
                if let Some(Nbt::String(id)) = m.get_mut("id") {
                    rename(id, *f);
                }
            }
            Fix::ItemTag(f) => {
                if let Some(t) = m.compound_mut("tag") {
                    f(t);
                }
            }
            _ => {}
        }
    }
    if let Some(t) = m.compound_mut("tag") {
        child(t, "EntityTag", entity, fixes);
        child(t, "BlockEntityTag", block_entity, fixes);
        names(t.get_mut("CanDestroy"), block_name, fixes);
        names(t.get_mut("CanPlaceOn"), block_name, fixes);
        children(t, "Items", item, fixes);
        children(t, "ChargedProjectiles", item, fixes);
    }
    child(m, "components", components, fixes);
}

fn components(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::Components(f) = fix {
            f(m);
        }
    }
    m.each("minecraft:bees", |b| child(b, "entity_data", entity, fixes));
    child(m, "minecraft:block_entity_data", block_entity, fixes);
    child(m, "minecraft:entity_data", entity, fixes);
    children(m, "minecraft:bundle_contents", item, fixes);
    children(m, "minecraft:charged_projectiles", item, fixes);
    m.each("minecraft:container", |slot| child(slot, "item", item, fixes));
    child(m, "minecraft:use_remainder", item, fixes);
    child(m, "minecraft:sulfur_cube_content", item, fixes);
    if let Some(food) = m.compound_mut("minecraft:food") {
        child(food, "using_converts_to", item, fixes);
    }
    for key in ["minecraft:can_break", "minecraft:can_place_on"] {
        m.each(key, |p| names(p.get_mut("blocks"), block_name, fixes));
        if let Some(c) = m.compound_mut(key) {
            c.each("predicates", |p| names(p.get_mut("blocks"), block_name, fixes));
        }
    }
    match m.get_mut("minecraft:pot_decorations") {
        Some(Nbt::Compound(sides)) => {
            for side in ["back", "left", "right", "front"] {
                child(sides, side, item, fixes);
            }
        }
        list => names(list, item_name, fixes),
    }
    for key in ["minecraft:custom_name", "minecraft:item_name", "minecraft:lore"] {
        texts(m, key, fixes);
    }
    if let Some(book) = m.compound_mut("minecraft:written_book_content") {
        book.each("pages", |page| {
            texts(page, "raw", fixes);
            texts(page, "filtered", fixes);
        });
    }
}

fn applies(ids: &[&str], m: &Map) -> bool {
    ids.is_empty() || m.text("id").is_some_and(|id| ids.contains(&short(id)))
}

fn block_entity(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        if let Fix::BlockEntity(ids, f) = fix
            && applies(ids, m)
        {
            f(m);
        }
    }
    if m.text("id").is_some_and(|id| matches!(short(id), "mob_spawner" | "MobSpawner")) {
        spawner(m, fixes);
    }
    children(m, "Items", item, fixes);
    for key in ["RecordItem", "Book", "item"] {
        child(m, key, item, fixes);
    }
    child(m, "components", components, fixes);
    child(m, "blockState", state, fixes);
    m.each("Bees", |b| child(b, "EntityData", entity, fixes));
    m.each("bees", |b| child(b, "entity_data", entity, fixes));
    // Trial spawners.
    let trial = |m: &mut Map| {
        m.each("spawn_potentials", |p| {
            if let Some(data) = p.compound_mut("data") {
                child(data, "entity", entity, fixes);
            }
        });
        children(m, "items_to_drop_when_ominous", item, fixes);
    };
    trial(m);
    for key in ["normal_config", "ominous_config"] {
        if let Some(c) = m.compound_mut(key) {
            trial(c);
        }
    }
    if let Some(data) = m.compound_mut("spawn_data") {
        child(data, "entity", entity, fixes);
    }
    // Vaults.
    if let Some(c) = m.compound_mut("config") {
        child(c, "key_item", item, fixes);
    }
    if let Some(c) = m.compound_mut("server_data") {
        children(c, "items_to_eject", item, fixes);
    }
    if let Some(c) = m.compound_mut("shared_data") {
        child(c, "display_item", item, fixes);
    }
    match m.get_mut("sherds") {
        Some(Nbt::Compound(sides)) => {
            for side in ["back", "left", "right", "front"] {
                child(sides, side, item, fixes);
            }
        }
        list => names(list, item_name, fixes),
    }
    for key in ["CustomName", "custom_name", "LastOutput"] {
        texts(m, key, fixes);
    }
    for key in ["front_text", "back_text"] {
        if let Some(side) = m.compound_mut(key) {
            texts(side, "messages", fixes);
            texts(side, "filtered_messages", fixes);
        }
    }
}

fn entity(m: &mut Map, fixes: &[&'static Fix]) {
    for fix in fixes {
        match fix {
            Fix::Entity(ids, f) if applies(ids, m) => f(m),
            Fix::EntityNames(f) => {
                if let Some(Nbt::String(id)) = m.get_mut("id") {
                    rename(id, *f);
                }
            }
            _ => {}
        }
    }
    if m.text("id").is_some_and(|id| matches!(short(id), "spawner_minecart" | "MinecartSpawner")) {
        spawner(m, fixes);
    }
    for key in ["Equipment", "ArmorItems", "HandItems", "Items", "Inventory"] {
        children(m, key, item, fixes);
    }
    // `Potion` holds the thrown item of a potion entity and the potion's name of an arrow.
    for key in [
        "body_armor_item",
        "saddle",
        "SaddleItem",
        "ArmorItem",
        "DecorItem",
        "Item",
        "item",
        "FireworksItem",
        "Potion",
        "weapon",
    ] {
        child(m, key, item, fixes);
    }
    if let Some(slots) = m.compound_mut("equipment") {
        for slot in ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"] {
            child(slots, slot, item, fixes);
        }
    }
    if let Some(offers) = m.compound_mut("Offers") {
        children(offers, "Recipes", trade, fixes);
    }
    for key in ["BlockState", "carriedBlockState", "inBlockState", "DisplayState", "block_state"] {
        child(m, key, state, fixes);
    }
    child(m, "TileEntityData", block_entity, fixes);
    children(m, "Passengers", entity, fixes);
    child(m, "Riding", entity, fixes);
    for key in ["CustomName", "LastOutput", "text"] {
        texts(m, key, fixes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::Area;
    use rdk_core::nbt::from_snbt;

    fn volume(states: &[&str]) -> Volume {
        let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), Pos::new(0, states.len() as i32 - 1, 0)));
        for (y, s) in states.iter().enumerate() {
            v.set(Pos::new(0, y as i32, 0), BlockState::parse(s).unwrap());
        }
        v
    }

    fn upgraded(states: &[&str], from: i32) -> Vec<String> {
        let mut v = volume(states);
        upgrade_volume(&mut v, from);
        v.area.iter().map(|p| v.get(p).full()).collect()
    }

    fn same(actual: &str, expected: &str) {
        assert_eq!(from_snbt(actual).unwrap(), from_snbt(expected).unwrap(), "{actual}");
    }

    fn entity(snbt: &str, from: i32) -> String {
        upgrade_tag(super::entity, snbt, from)
    }

    fn block_entity(snbt: &str, from: i32) -> String {
        upgrade_tag(super::block_entity, snbt, from)
    }

    #[test]
    fn steps_are_in_the_games_order() {
        assert!(steps::STEPS.is_sorted_by_key(|(key, _)| *key));
    }

    #[test]
    fn states_of_1_12_are_flattened() {
        let old = ["minecraft:unpowered_repeater[delay=3,facing=north,locked=false]", "minecraft:lit_redstone_lamp"];
        let new = [
            "minecraft:repeater[delay=3,facing=north,locked=false,powered=false]",
            "minecraft:redstone_lamp[lit=true]",
        ];
        assert_eq!(upgraded(&old, 1343), new);
    }

    #[test]
    fn a_block_entity_without_an_id_is_that_of_its_block() {
        let mut v = volume(&["minecraft:hopper"]);
        let tag = from_snbt("{id:\"\",Items:[{Slot:0b,id:\"minecraft:diamond\",Count:41b}]}").unwrap();
        v.block_entities.insert(Pos::new(0, 0, 0), tag);
        upgrade_volume(&mut v, 2584);
        let expected = from_snbt("{id:\"minecraft:hopper\",Items:[{Slot:0b,id:\"minecraft:diamond\",count:41}]}").unwrap();
        assert_eq!(v.block_entities[&Pos::new(0, 0, 0)], expected);
    }

    #[test]
    fn a_note_block_and_a_bed_take_what_their_block_entities_knew() {
        let mut v = volume(&["minecraft:noteblock", "minecraft:bed[facing=east,occupied=false,part=head]"]);
        v.block_entities
            .insert(Pos::new(0, 0, 0), from_snbt("{id:\"minecraft:noteblock\",note:7b,powered:1b}").unwrap());
        v.block_entities.insert(Pos::new(0, 1, 0), from_snbt("{id:\"minecraft:bed\",color:3}").unwrap());
        upgrade_volume(&mut v, 1343);
        assert_eq!(v.get(Pos::new(0, 0, 0)).get("note"), Some("7"));
        assert_eq!(v.get(Pos::new(0, 0, 0)).get("powered"), Some("true"));
        assert_eq!(v.get(Pos::new(0, 1, 0)).short_name(), "light_blue_bed");
        assert!(v.block_entities.is_empty());
    }

    #[test]
    fn a_door_gets_both_halves_of_its_state() {
        let old = [
            "minecraft:iron_door[facing=west,half=lower,hinge=left,open=true,powered=false]",
            "minecraft:iron_door[facing=east,half=upper,hinge=right,open=false,powered=true]",
        ];
        let new = [
            "minecraft:iron_door[facing=west,half=lower,hinge=right,open=true,powered=true]",
            "minecraft:iron_door[facing=west,half=upper,hinge=right,open=true,powered=true]",
        ];
        assert_eq!(upgraded(&old, 1343), new);
    }

    #[test]
    fn blocks_renamed_since_get_their_new_names() {
        assert_eq!(
            upgraded(&["minecraft:grass_path", "minecraft:chain[axis=y,waterlogged=false]"], 2586),
            ["minecraft:dirt_path", "minecraft:iron_chain[axis=y,waterlogged=false]",]
        );
        assert_eq!(
            upgraded(&["minecraft:cauldron[level=2]", "minecraft:cauldron[level=0]"], 2586),
            ["minecraft:water_cauldron[level=2]", "minecraft:cauldron",]
        );
    }

    #[test]
    fn wire_without_a_side_becomes_a_cross_and_with_one_a_line() {
        let wire = |e, n, s, w| format!("minecraft:redstone_wire[east={e},north={n},power=0,south={s},west={w}]");
        let old = [wire("none", "none", "none", "none"), wire("up", "none", "none", "none")];
        let new = [wire("side", "side", "side", "side"), wire("up", "none", "none", "side")];
        assert_eq!(upgraded(&[&old[0], &old[1]], 2230), new);
    }

    #[test]
    fn a_hopper_of_1_12_keeps_its_items() {
        let old = "{id:\"minecraft:hopper\",Items:[{Slot:1b,id:\"minecraft:wool\",Count:3b,Damage:14s}]}";
        same(&block_entity(old, 1343), "{id:\"minecraft:hopper\",Items:[{Slot:1b,id:\"minecraft:red_wool\",count:3}]}");
    }

    #[test]
    fn a_filled_shulker_box_item_becomes_a_container() {
        let old = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:shulker_box\",Count:1b,tag:{BlockEntityTag:{Items:[{Slot:4b,id:\"minecraft:grass\",Count:64b}]}}}]}";
        let new = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:shulker_box\",count:1,components:{\"minecraft:container\":[{slot:4,item:{id:\"minecraft:short_grass\",count:64}}]}}]}";
        same(&block_entity(old, 3465), new);
    }

    #[test]
    fn a_name_becomes_text_and_an_enchantment_a_component() {
        let old = "{id:\"minecraft:dropper\",Items:[{Slot:0b,id:\"minecraft:iron_sword\",Count:1b,tag:{Damage:5,display:{Name:'{\"text\":\"Key\"}'},Enchantments:[{id:\"minecraft:sweeping\",lvl:2s}]}}]}";
        let new = "{id:\"minecraft:dropper\",Items:[{Slot:0b,id:\"minecraft:iron_sword\",count:1,components:{\"minecraft:damage\":5,\"minecraft:custom_name\":{text:\"Key\"},\"minecraft:enchantments\":{\"minecraft:sweeping_edge\":2}}}]}";
        same(&block_entity(old, 3465), new);
    }

    #[test]
    fn a_consumable_and_an_equippable_say_the_sounds_that_were_taken_for_granted() {
        let old = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:stone\",count:1,components:{\"minecraft:equippable\":{slot:\"head\",equip_sound:\"minecraft:a\"},\"minecraft:consumable\":{}}}]}";
        let new = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:stone\",count:1,components:{\"minecraft:equippable\":{slot:\"head\",equip_sound:\"minecraft:a\",shearing_sound:\"minecraft:item.shears.snip\"},\"minecraft:consumable\":{sound:\"minecraft:entity.generic.eat\"}}}]}";
        same(&block_entity(old, 5023), new);
    }

    #[test]
    fn a_component_an_item_lacks_or_hides_is_renamed_too() {
        let old = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:stone\",count:1,components:{\"!minecraft:swing_animation\":{},\"minecraft:tooltip_display\":{hidden_components:[\"swing_animation\",\"minecraft:map_color\",\"minecraft:lore\"]}}}]}";
        let new = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:stone\",count:1,components:{\"!minecraft:attack_animation\":{},\"!minecraft:interact_animation\":{},\"minecraft:tooltip_display\":{hidden_components:[\"minecraft:attack_animation\",\"minecraft:interact_animation\",\"minecraft:lore\"]}}}]}";
        same(&block_entity(old, 4900), new);
    }

    #[test]
    fn a_shulker_box_item_without_a_colour_keeps_its_name() {
        let old = "{id:\"minecraft:chest\",Items:[{Slot:0b,id:\"minecraft:shulker_box\",Count:1b,Damage:0s,tag:{BlockEntityTag:{CustomName:\"Tools\"}}},{Slot:1b,id:\"minecraft:shulker_box\",Count:1b,Damage:0s,tag:{BlockEntityTag:{Color:14}}}]}";
        let new = block_entity(old, 812);
        assert!(new.contains("\"minecraft:shulker_box\"") && new.contains("\"minecraft:red_shulker_box\""), "{new}");
        assert!(!new.contains("Color"), "{new}");
    }

    #[test]
    fn a_zombie_keeps_a_valid_profession_only() {
        let zombie = |p: &str| entity(&format!("{{id:\"Zombie\",IsVillager:1b,VillagerProfession:{p}}}"), 501);
        assert!(zombie("0").contains("minecraft:zombie_villager") && zombie("0").contains("minecraft:farmer"));
        assert!(zombie("5").contains("\"minecraft:zombie\""), "{}", zombie("5"));
    }

    #[test]
    fn a_sign_gets_two_sides() {
        let old = "{id:\"minecraft:sign\",Text1:'\"in\"',Text2:'\"\"',Text3:'\"\"',Text4:'\"\"',Color:\"red\",GlowingText:1b}";
        let new = "{id:\"minecraft:sign\",is_waxed:0b,allow_op_features:1b,front_text:{messages:[\"in\",\"\",\"\",\"\"],color:\"red\",has_glowing_text:1b},back_text:{messages:[{text:\"\"},{text:\"\"},{text:\"\"},{text:\"\"}],color:\"black\",has_glowing_text:0b}}";
        same(&block_entity(old, 3337), new);
    }

    #[test]
    fn what_an_entity_rode_carries_it() {
        let old = "{id:\"Zombie\",HealF:12.0f,Riding:{id:\"Minecart\",Type:1}}";
        let new = "{id:\"minecraft:chest_minecart\",Passengers:[{id:\"minecraft:zombie\",Health:12.0f}]}";
        same(&entity(old, 99), new);
    }

    #[test]
    fn a_falling_block_and_a_hanging_frame_take_their_new_fields() {
        same(
            &entity("{id:\"minecraft:falling_block\",Block:\"minecraft:sand\",Data:1b,Time:1}", 1343),
            "{id:\"minecraft:falling_block\",BlockState:{id:\"minecraft:red_sand\"},Time:1}",
        );
        same(
            &entity("{id:\"minecraft:item_frame\",Facing:1b,TileX:1,TileY:2,TileZ:3}", 1343),
            "{id:\"minecraft:item_frame\",Facing:4b,block_pos:[I;1,2,3]}",
        );
    }

    #[test]
    fn leaves_measure_their_way_to_a_log() {
        let leaves = "minecraft:leaves[check_decay=true,decayable=true,variant=oak]";
        let kept = "minecraft:leaves[check_decay=false,decayable=false,variant=oak]";
        assert_eq!(
            upgraded(&["minecraft:log[axis=y,variant=oak]", leaves, kept, "stone", leaves], 1343)[1..],
            [
                "minecraft:oak_leaves[distance=1,persistent=false]",
                "minecraft:oak_leaves[distance=2,persistent=true]",
                "minecraft:stone",
                "minecraft:oak_leaves[distance=7,persistent=false]",
            ]
        );
    }

    #[test]
    fn blocks_that_join_their_neighbours_are_left_to_the_world() {
        let state = "minecraft:fence[east=false,north=false,south=false,west=false]";
        let mut s = Schematic {
            volume: volume(&["minecraft:dirt", state]),
            name: String::new(),
            author: String::new(),
            data_version: 1343,
        };
        assert_eq!(upgrade(&mut s).unwrap().flattened, [Pos::new(0, 1, 0)]);
    }

    #[test]
    fn a_newer_file_stays_as_it_is() {
        let mut s = Schematic {
            volume: volume(&["stone"]),
            name: String::new(),
            author: String::new(),
            data_version: DATA_VERSION + 1,
        };
        let out = upgrade(&mut s).unwrap();
        assert!(out.notes[0].contains("newer game"), "{:?}", out.notes);
        assert_eq!(s.volume.get(Pos::new(0, 0, 0)).full(), "minecraft:stone");
        assert_eq!(s.data_version, DATA_VERSION + 1);
    }
}

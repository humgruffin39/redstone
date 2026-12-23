//! The fixers from 1.8 to 1.12, before the flattening.

use super::flatten::tag_mut;
use super::json::rewrite_lenient;
use super::tables::{find, find_number};
use super::tag::{Map, Tag, elements, map, number, s, text};
use rdk_core::nbt::Nbt;

/// `EntityEquipmentToArmorAndHandFix`.
pub(super) fn equipment(m: &mut Map) {
    if let Some(chances) = m.remove("DropChances").and_then(|v| elements(Some(&v))) {
        let chance = |i: usize| Nbt::Float(number(chances.get(i)).unwrap_or(0.0) as f32);
        if !m.contains_key("HandDropChances") {
            m.put("HandDropChances", Nbt::List(vec![chance(0), Nbt::Float(0.0)]));
        }
        if !m.contains_key("ArmorDropChances") {
            m.put("ArmorDropChances", Nbt::List((1..5).map(chance).collect()));
        }
    }
    let Some(Nbt::List(items)) = m.remove("Equipment") else { return };
    if let Some(first) = items.first() {
        m.put("HandItems", Nbt::List(vec![first.clone(), map([])]));
    }
    if items.len() > 1 {
        let armor = (1..5).map(|i| items.get(i).cloned().unwrap_or_else(|| map([])));
        m.put("ArmorItems", Nbt::List(armor.collect()));
    }
}

/// `VillagerSetCanPickUpLootFix`.
pub(super) fn villager_loot(m: &mut Map) {
    m.put("CanPickUpLoot", Nbt::Byte(1));
}

/// `ItemIdFix`: numeric ids to names.
pub(super) fn item_id(m: &mut Map) {
    match m.get("id") {
        Some(Nbt::String(id)) => {
            let id = super::tag::namespaced(id);
            m.put("id", s(id));
        }
        Some(_) => {
            // `ItemIdFix.getItem` answers air for ids it has no name for.
            let id = find_number("id", m.int("id", 0)).unwrap_or("air");
            m.put("id", s(format!("minecraft:{id}")));
        }
        None => {}
    }
}

/// `ItemPotionFix`.
pub(super) fn potion(m: &mut Map) {
    if m.text("id") != Some("minecraft:potion") {
        return;
    }
    let damage = m.int("Damage", 0) as i16 as i32;
    if let Some(tag) = m.compound_mut("tag")
        && tag.text("Potion").is_none()
    {
        let name = find_number("potion", damage & 127).unwrap_or("water");
        tag.put("Potion", s(format!("minecraft:{name}")));
        if damage & 16384 != 0 {
            m.put("id", s("minecraft:splash_potion"));
        }
    }
    if damage != 0 {
        m.put("Damage", Nbt::Short(0));
    }
}

/// `ItemSpawnEggFix`.
pub(super) fn spawn_egg(m: &mut Map) {
    if m.text("id") != Some("minecraft:spawn_egg") {
        return;
    }
    let damage = m.int("Damage", 0) as i16 as i32;
    if let Some(name) = find_number("egg_id", damage & 255) {
        let tag = tag_mut(m);
        if tag.compound("EntityTag").is_none() {
            tag.put("EntityTag", map([]));
        }
        tag.compound_mut("EntityTag").expect("just made").put("id", s(name));
    }
    if damage != 0 {
        m.put("Damage", Nbt::Short(0));
    }
}

/// `MobSpawnerEntityIdentifiersFix`.
pub(super) fn spawner_ids(m: &mut Map) {
    if let Some(Nbt::String(id)) = m.get("EntityId").cloned() {
        let mut data = m.remove("SpawnData").unwrap_or_else(|| map([]));
        if let Nbt::Compound(d) = &mut data {
            d.put("id", s(if id.is_empty() { "Pig".into() } else { id }));
        }
        m.put("SpawnData", data);
        m.remove("EntityId");
    }
    m.each("SpawnPotentials", |p| {
        if let Some(kind) = p.text("Type").map(str::to_string) {
            let mut data = p.remove("Properties").unwrap_or_else(|| map([]));
            if let Nbt::Compound(d) = &mut data {
                d.put("id", s(kind));
            }
            p.put("Entity", data);
            p.remove("Type");
        }
    });
}

/// `EntityMinecartIdentifiersFix`.
pub(super) fn minecart(m: &mut Map) {
    let id = match m.int("Type", 0) {
        1 => "MinecartChest",
        2 => "MinecartFurnace",
        _ => "MinecartRideable",
    };
    m.remove("Type");
    m.put("id", s(id));
}

/// `EntityStringUuidFix`.
pub(super) fn uuid(m: &mut Map) {
    if let Some(id) = m.text("UUID").and_then(super::later::parse_uuid) {
        m.remove("UUID");
        m.put("UUIDMost", Nbt::Long((id >> 64) as i64));
        m.put("UUIDLeast", Nbt::Long(id as i64));
    }
}

/// `EntityHealthFix`.
pub(super) fn health(m: &mut Map) {
    let old = number(m.get("HealF")).or(number(m.get("Health")));
    if let Some(health) = old {
        m.remove("HealF");
        m.put("Health", Nbt::Float(health as f32));
    }
}

/// `EntityHorseSaddleFix`.
pub(super) fn horse_saddle(m: &mut Map) {
    if !m.contains_key("SaddleItem") && m.yes("Saddle") {
        let saddle = map([("id", s("minecraft:saddle")), ("Count", Nbt::Byte(1)), ("Damage", Nbt::Short(0))]);
        m.put("SaddleItem", saddle);
        m.remove("Saddle");
    }
}

/// `EntityPaintingItemFrameDirectionFix`.
pub(super) fn hanging_direction(m: &mut Map) {
    if m.has_number("Facing") {
        return;
    }
    let direction;
    if m.has_number("Direction") {
        direction = m.int("Direction", 0) as i8 % 4;
        let (x, z) = [(0, 1), (-1, 0), (0, -1), (1, 0)][direction.max(0) as usize];
        m.put("TileX", Nbt::Int(m.int("TileX", 0) + x));
        m.put("TileY", Nbt::Int(m.int("TileY", 0)));
        m.put("TileZ", Nbt::Int(m.int("TileZ", 0) + z));
        m.remove("Direction");
        if m.text("id") == Some("ItemFrame") && m.has_number("ItemRotation") {
            m.put("ItemRotation", Nbt::Byte((m.int("ItemRotation", 0) as i8).wrapping_mul(2)));
        }
    } else {
        direction = m.int("Dir", 0) as i8 % 4;
        m.remove("Dir");
    }
    m.put("Facing", Nbt::Byte(direction));
}

/// `EntityRedundantChanceTagsFix`.
pub(super) fn zero_chances(m: &mut Map) {
    for (key, count) in [("HandDropChances", 2), ("ArmorDropChances", 4)] {
        let zero = |l: Vec<Nbt>| l.len() == count && l.iter().all(|v| number(Some(v)) == Some(0.0));
        if elements(m.get(key)).is_some_and(zero) {
            m.remove(key);
        }
    }
}

/// `EntityRidingToPassengersFix`: what an entity rides becomes the outer one of the tree.
pub(super) fn riding(m: &mut Map) {
    let Some(Nbt::Compound(mut root)) = m.remove("Riding") else { return };
    riding(&mut root);
    let rider = std::mem::take(m);
    let mut seat = &mut root;
    while seat.list_mut("Passengers").is_some_and(|l| matches!(l.first(), Some(Nbt::Compound(_)))) {
        let Some(Nbt::Compound(next)) = seat.list_mut("Passengers").and_then(|l| l.first_mut()) else { unreachable!() };
        seat = next;
    }
    seat.put("Passengers", Nbt::List(vec![Nbt::Compound(rider)]));
    *m = root;
}

pub(super) fn tipped_arrow(m: &mut Map) {
    m.put("id", s("Arrow"));
}

/// `EntityArmorStandSilentFix`.
pub(super) fn silent_stand(m: &mut Map) {
    if m.yes("Silent") && !m.yes("Marker") {
        m.remove("Silent");
    }
}

/// `SignTextStrictJsonFix`.
pub(super) fn sign_json(m: &mut Map) {
    for key in ["Text1", "Text2", "Text3", "Text4"] {
        if let Some(line) = m.text(key).map(rewrite_lenient) {
            m.put(key, s(line));
        }
    }
}

/// `WrittenBookPagesStrictJsonFix`.
pub(super) fn book_json(tag: &mut Map) {
    for page in tag.list_mut("pages").into_iter().flatten() {
        if let Some(new) = text(Some(page)).map(rewrite_lenient) {
            *page = s(new);
        }
    }
}

/// `EntityZombieVillagerTypeFix`: one with no valid profession becomes a plain zombie.
pub(super) fn zombie_type(m: &mut Map) {
    if m.yes("IsVillager") {
        if !m.contains_key("ZombieType") {
            let profession = m.int("VillagerProfession", 0);
            m.put("ZombieType", Nbt::Int(if (0..=4).contains(&profession) { profession + 1 } else { 0 }));
        }
        m.remove("IsVillager");
    }
}

pub(super) fn elder_guardian(m: &mut Map) {
    if m.yes("Elder") {
        m.put("id", s("ElderGuardian"));
    }
}

/// `EntitySkeletonSplitFix`.
pub(super) fn skeleton(m: &mut Map) {
    match m.int("SkeletonType", 0) {
        1 => m.put("id", s("WitherSkeleton")),
        2 => m.put("id", s("Stray")),
        _ => {}
    }
}

/// `EntityZombieSplitFix`.
pub(super) fn zombie(m: &mut Map) {
    match m.int("ZombieType", 0) {
        kind @ 1..=5 => {
            m.put("id", s("ZombieVillager"));
            m.put("Profession", Nbt::Int(kind - 1));
        }
        6 => m.put("id", s("Husk")),
        _ => {}
    }
    m.remove("ZombieType");
}

/// `EntityHorseSplitFix`.
pub(super) fn horse(m: &mut Map) {
    let id = match m.int("Type", 0) {
        1 => "Donkey",
        2 => "Mule",
        3 => "ZombieHorse",
        4 => "SkeletonHorse",
        _ => "Horse",
    };
    m.remove("Type");
    m.put("id", s(id));
}

fn new_id(m: &mut Map, table: &str) {
    if let Some(id) = m.text("id") {
        let new = find(table, id).map_or_else(|| super::tag::namespaced(id), |n| format!("minecraft:{n}"));
        m.put("id", s(new));
    }
}

/// `BlockEntityIdFix`.
pub(super) fn block_entity_id(m: &mut Map) {
    new_id(m, "be_id");
}

/// `EntityIdFix`.
pub(super) fn entity_id(m: &mut Map) {
    new_id(m, "entity_id");
}

/// `ItemBannerColorFix`. A banner picked with its data, which only its lore marks, keeps `Base`.
pub(super) fn banner_colour(m: &mut Map) {
    if m.text("id") != Some("minecraft:banner") {
        return;
    }
    let Some(tag) = m.compound_mut("tag") else { return };
    let picked = tag.get("display") == Some(&map([("Lore", Nbt::List(vec![s("(+NBT")]))]));
    let Some(block) = tag.compound_mut("BlockEntityTag").filter(|b| b.has_number("Base")) else { return };
    let base = block.int("Base", 0);
    if !picked {
        block.remove("Base");
    }
    m.put("Damage", Nbt::Short((base & 15) as i16));
}

/// `ItemWaterPotionFix`.
pub(super) fn water_potion(m: &mut Map) {
    if is_potion(m) {
        let tag = tag_mut(m);
        if tag.text("Potion").is_none() {
            tag.put("Potion", s("minecraft:water"));
        }
    }
}

pub(super) fn is_potion(m: &Map) -> bool {
    m.text("id").is_some_and(|id| {
        matches!(super::tag::short(id), "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow")
    })
}

/// `EntityShulkerColorFix`.
pub(super) fn shulker_colour(m: &mut Map) {
    if !m.has_number("Color") {
        m.put("Color", Nbt::Byte(10));
    }
}

/// `ItemShulkerBoxColorFix`.
pub(super) fn shulker_box_item(m: &mut Map) {
    if m.text("id") != Some("minecraft:shulker_box") {
        return;
    }
    let block = m.compound_mut("tag").and_then(|t| t.compound_mut("BlockEntityTag"));
    if let Some(block) = block.filter(|b| b.contains_key("Color")) {
        let colour = block.int("Color", 0);
        block.remove("Color");
        let name = match super::tag::dye(colour.rem_euclid(16)) {
            "light_gray" => "silver",
            name => name,
        };
        m.put("id", s(format!("minecraft:{name}_shulker_box")));
    }
}

pub(super) fn shulker_box(m: &mut Map) {
    m.remove("Color");
}

/// `BedItemColorFix`.
pub(super) fn bed_item(m: &mut Map) {
    if m.text("id") == Some("minecraft:bed") && m.int("Damage", 0) == 0 {
        m.put("Damage", Nbt::Short(14));
    }
}

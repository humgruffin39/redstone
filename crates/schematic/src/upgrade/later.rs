//! The fixers from 1.13 to 1.20.4, before items had components.

use super::json::{self, plain};
use super::old::is_potion;
use super::tables::{find, find_number};
use super::tag::{
    EMPTY_TEXT, Map, Tag, block_pos, dye, elements, flag, ints, map, namespaced, number, s, short, text, whole,
};
use rdk_core::BlockState;
use rdk_core::nbt::Nbt;

/// `UUID.fromString`, which takes groups shorter than usual.
pub(super) fn parse_uuid(text: &str) -> Option<u128> {
    let parts: Vec<&str> = text.split('-').collect();
    let [a, b, c, d, e] = parts[..] else { return None };
    let part = |t: &str, bits: u32| Some(u64::from_str_radix(t, 16).ok()? as u128 & ((1u128 << bits) - 1));
    Some(part(a, 32)? << 96 | part(b, 16)? << 80 | part(c, 16)? << 64 | part(d, 16)? << 48 | part(e, 48)?)
}

/// `AbstractUUIDFix.createUUIDFromLongs`: a half that is zero makes no id.
fn uuid_tag(most: i64, least: i64) -> Option<Nbt> {
    (most != 0 && least != 0).then(|| ints(&[(most >> 32) as i32, most as i32, (least >> 32) as i32, least as i32]))
}

fn uuid_longs(m: &mut Map, from: &str, to: &str) {
    let (most, least) = (format!("{from}Most"), format!("{from}Least"));
    if let Some(id) = uuid_tag(m.long(&most), m.long(&least)) {
        m.drop_all(&[&most, &least]);
        m.put(to, id);
    }
}

fn uuid_ml(m: &mut Map, from: &str, to: &str) {
    if let Some(id) = m.compound(from).and_then(|o| uuid_tag(o.long("M"), o.long("L"))) {
        m.remove(from);
        m.put(to, id);
    }
}

fn uuid_text(m: &mut Map, from: &str, to: &str) {
    if let Some(id) = m.text(from).and_then(parse_uuid).and_then(|id| uuid_tag((id >> 64) as i64, id as i64)) {
        m.remove(from);
        m.put(to, id);
    }
}

/// `EntityItemFrameDirectionFix`.
pub(super) fn frame_direction(m: &mut Map) {
    let facing = match m.int("Facing", 0) as i8 {
        0 => 3,
        1 => 4,
        3 => 5,
        _ => 2,
    };
    m.put("Facing", Nbt::Byte(facing));
}

/// `EntityCustomNameToComponentFix`.
pub(super) fn entity_name(m: &mut Map) {
    match m.text("CustomName") {
        Some("") => _ = m.remove("CustomName"),
        Some(name) if m.text("id") != Some("minecraft:commandblock_minecart") => {
            let name = plain(name);
            m.put("CustomName", s(name));
        }
        _ => {}
    }
}

/// `ItemCustomNameToComponentFix`.
pub(super) fn item_name(tag: &mut Map) {
    if let Some(display) = tag.compound_mut("display")
        && let Some(name) = display.text("Name").map(plain)
    {
        display.put("Name", s(name));
    }
}

/// `BlockEntityCustomNameToComponentFix`.
pub(super) fn block_entity_name(m: &mut Map) {
    match m.text("CustomName").unwrap_or_default() {
        "" => _ = m.remove("CustomName"),
        name => {
            let name = plain(name);
            m.put("CustomName", s(name));
        }
    }
}

/// `EntityPaintingMotiveFix`.
pub(super) fn painting_motive(m: &mut Map) {
    if let Some(motive) = m.text("Motive").map(str::to_lowercase) {
        let motive = match motive.as_str() {
            "donkeykong" => "donkey_kong",
            "burningskull" => "burning_skull",
            "skullandroses" => "skull_and_roses",
            other => other,
        };
        let motive = namespaced(motive);
        m.put("Motive", s(motive));
    }
}

/// `ColorlessShulkerEntityFix`.
pub(super) fn colourless_shulker(m: &mut Map) {
    if m.int("Color", 0) == 10 {
        m.put("Color", Nbt::Byte(16));
    }
}

/// `EntityWolfColorFix`.
pub(super) fn wolf_collar(m: &mut Map) {
    if m.contains_key("CollarColor") {
        m.put("CollarColor", Nbt::Byte((15 - m.int("CollarColor", 0)) as i8));
    }
}

/// `BlockEntityBannerColorFix`.
pub(super) fn banner_colours(m: &mut Map) {
    if m.contains_key("Base") {
        m.put("Base", Nbt::Int(15 - m.int("Base", 0)));
    }
    m.each("Patterns", |p| {
        if p.contains_key("Color") {
            p.put("Color", Nbt::Int(15 - p.int("Color", 0)));
        }
    });
}

/// `VillagerTradeFix`.
pub(super) fn trade_pumpkin(m: &mut Map) {
    for key in ["buy", "buyB", "sell"] {
        if let Some(item) = m.compound_mut(key)
            && item.text("id") == Some("minecraft:carved_pumpkin")
        {
            item.put("id", s("minecraft:pumpkin"));
        }
    }
}

/// `ItemStackSpawnEggFix` for `spawn_egg`.
pub(super) fn flat_spawn_egg(m: &mut Map) {
    egg(m, "spawn_egg");
}

/// `ItemStackSpawnEggFix` for `pig_spawn_egg`, which 1.13 gave out for kinds without an egg.
pub(super) fn pig_spawn_egg(m: &mut Map) {
    egg(m, "pig_spawn_egg");
}

fn egg(m: &mut Map, item: &str) {
    if m.text("id").map(short) != Some(item) {
        return;
    }
    let entity = m.compound("tag").and_then(|t| t.compound("EntityTag")).and_then(|e| e.text("id"));
    if let Some(entity) = entity {
        let new = find("egg", short(entity)).unwrap_or("pig_spawn_egg");
        m.put("id", s(format!("minecraft:{new}")));
    }
}

/// `RemoveBlockEntityTagFix` for note blocks and flower pots; whole block entities go in
/// [`super::upgrade_volume`].
pub(super) fn lost_block_entity_item(tag: &mut Map) {
    drop_block_entity(tag, "BlockEntityTag", &["noteblock", "flower_pot"]);
}

pub(super) fn lost_block_entity_falling(m: &mut Map) {
    drop_block_entity(m, "TileEntityData", &["noteblock", "flower_pot"]);
}

pub(super) fn drop_block_entity(m: &mut Map, key: &str, ids: &[&str]) {
    if m.compound(key).and_then(|b| b.text("id")).is_some_and(|id| ids.contains(&short(id))) {
        m.remove(key);
    }
}

pub(super) fn command_minecart_name(m: &mut Map) {
    if let Some(name) = m.text("CustomName").map(plain) {
        m.put("CustomName", s(name));
    }
}

/// `ItemStackEnchantmentNamesFix`.
pub(super) fn enchantment_names(tag: &mut Map) {
    let named = |e: &mut Map| {
        let name = find_number("ench", e.int("id", 0)).map_or("null".into(), |n| format!("minecraft:{n}"));
        e.put("id", s(name));
    };
    if tag.list_mut("ench").is_some() {
        tag.each("ench", named);
        tag.rename("ench", "Enchantments");
    }
    tag.each("StoredEnchantments", named);
}

/// `TrappedChestBlockEntityFix`: a trapped chest had the block entity of a chest.
pub(super) fn trapped_chests(v: &mut rdk_core::Volume) {
    let trapped: Vec<_> =
        v.block_entities.keys().copied().filter(|p| v.try_get(*p).is_some_and(|s| s.is("trapped_chest"))).collect();
    for p in trapped {
        if let Some(Nbt::Compound(m)) = v.block_entities.get_mut(&p)
            && m.text("id") == Some("minecraft:chest")
        {
            m.put("id", s("minecraft:trapped_chest"));
        }
    }
}

/// `ItemLoreFix`.
pub(super) fn lore(tag: &mut Map) {
    let Some(display) = tag.compound_mut("display") else { return };
    for line in display.list_mut("Lore").into_iter().flatten() {
        if let Some(new) = text(Some(line)).map(plain) {
            *line = s(new);
        }
    }
}

/// `EntityCatSplitFix`.
pub(super) fn cat_split(m: &mut Map) {
    let kind = m.int("CatType", 0);
    if kind == 0 {
        if ["Owner", "OwnerUUID"].iter().any(|k| m.text(k).is_some_and(|o| !o.is_empty())) {
            m.put("Trusting", Nbt::Byte(1));
        }
    } else if (1..4).contains(&kind) {
        m.put("CatType", Nbt::Int(kind));
        let owner = m.text("OwnerUUID").unwrap_or_default().to_string();
        m.put("OwnerUUID", s(owner));
        m.put("id", s("minecraft:cat"));
    }
}

/// `CatTypeFix`.
pub(super) fn cat_type(m: &mut Map) {
    if m.int("CatType", 0) == 9 {
        m.put("CatType", Nbt::Int(10));
    }
}

/// `VillagerDataFix`.
pub(super) fn villager_data(m: &mut Map) {
    let profession = match (m.int("Profession", 0), m.int("Career", 0)) {
        (0, 2) => "fisherman",
        (0, 3) => "shepherd",
        (0, 4) => "fletcher",
        (0, _) => "farmer",
        (1, 2) => "cartographer",
        (1, _) => "librarian",
        (2, _) => "cleric",
        (3, 2) => "weaponsmith",
        (3, 3) => "toolsmith",
        (3, _) => "armorer",
        (4, 2) => "leatherworker",
        (4, _) => "butcher",
        (5, _) => "nitwit",
        _ => "none",
    };
    let level = m.remove("CareerLevel").unwrap_or(Nbt::Int(1));
    m.drop_all(&["Profession", "Career"]);
    let data =
        [("type", s("minecraft:plains")), ("profession", s(format!("minecraft:{profession}"))), ("level", level)];
    m.put("VillagerData", map(data));
}

/// `OminousBannerRenameFix`.
pub(super) fn ominous_item(m: &mut Map) {
    if m.text("id") == Some("minecraft:white_banner")
        && let Some(display) = m.compound_mut("tag").and_then(|t| t.compound_mut("display"))
    {
        ominous(display, "Name");
    }
}

/// `OminousBannerBlockEntityRenameFix`.
pub(super) fn ominous_banner(m: &mut Map) {
    ominous(m, "CustomName");
}

fn ominous(m: &mut Map, key: &str) {
    if let Some(name) = m.text(key) {
        let new = name.replace(
            "\"translate\":\"block.minecraft.illager_banner\"",
            "\"translate\":\"block.minecraft.ominous_banner\"",
        );
        m.put(key, s(new));
    }
}

/// `VillagerRebuildLevelAndXpFix.getMinXpPerLevel`.
fn level_xp(level: i32) -> Nbt {
    Nbt::Int([0, 10, 50, 100, 150][(level - 1).clamp(0, 4) as usize])
}

/// `VillagerRebuildLevelAndXpFix`.
pub(super) fn villager_level(m: &mut Map) {
    let mut level = m.compound("VillagerData").map_or(0, |d| d.int("level", 0));
    if level == 0 || level == 1 {
        let offers = m.compound("Offers").and_then(|o| elements(o.get("Recipes"))).map_or(0, |l| l.len());
        level = (offers as i32 / 2).clamp(1, 5);
        if level > 1
            && let Some(data) = m.compound_mut("VillagerData")
        {
            data.put("level", Nbt::Int(level));
        }
    }
    if !m.has_number("Xp") {
        m.put("Xp", level_xp(level));
    }
}

/// `ZombieVillagerRebuildXpFix`.
pub(super) fn zombie_villager_xp(m: &mut Map) {
    if !m.has_number("Xp") {
        let level = m.compound("VillagerData").map_or(1, |d| d.int("level", 1));
        m.put("Xp", level_xp(level));
    }
}

/// `RemoveGolemGossipFix`.
pub(super) fn golem_gossip(m: &mut Map) {
    if let Some(l) = m.list_mut("Gossips") {
        l.retain(|g| !matches!(g, Nbt::Compound(g) if g.text("Type") == Some("golem")));
    }
}

/// `FurnaceRecipeFix`.
pub(super) fn furnace_recipes(m: &mut Map) {
    let mut used = Map::new();
    for i in 0..m.int("RecipesUsedSize", 0).clamp(0, 1 << 16) {
        let (location, amount) = (format!("RecipeLocation{i}"), format!("RecipeAmount{i}"));
        let count = m.int(&amount, 0);
        if let Some(id) = m.text(&location)
            && count > 0
        {
            used.insert(namespaced(id), Nbt::Int(count));
        }
        m.drop_all(&[&location, &amount]);
    }
    m.remove("RecipesUsedSize");
    m.put("RecipesUsed", Nbt::Compound(used));
}

fn properties(m: &mut Map) -> Option<&mut Map> {
    m.compound_mut("Properties")
}

/// `WallPropertyFix`.
pub(super) fn walls(m: &mut Map) {
    let walls = [
        "andesite_wall",
        "brick_wall",
        "cobblestone_wall",
        "diorite_wall",
        "end_stone_brick_wall",
        "granite_wall",
        "mossy_cobblestone_wall",
        "mossy_stone_brick_wall",
        "nether_brick_wall",
        "prismarine_wall",
        "red_nether_brick_wall",
        "red_sandstone_wall",
        "sandstone_wall",
        "stone_brick_wall",
    ];
    if !m.text("Name").is_some_and(|n| walls.contains(&short(n))) {
        return;
    }
    let Some(p) = properties(m) else { return };
    for side in ["east", "west", "north", "south"] {
        if let Some(v) = p.text(side) {
            let new = if v == "true" { "low" } else { "none" };
            p.put(side, s(new));
        }
    }
}

/// `MemoryExpiryDataFix`.
pub(super) fn memories(m: &mut Map) {
    if let Some(memories) = m.compound_mut("Brain").and_then(|b| b.compound_mut("memories")) {
        for v in memories.values_mut() {
            *v = map([("value", v.clone())]);
        }
    }
}

/// `EntityProjectileOwnerFix`.
pub(super) fn arrow_owner(m: &mut Map) {
    let owner = uuid_tag(m.long("OwnerUUIDMost"), m.long("OwnerUUIDLeast"));
    m.drop_all(&["OwnerUUIDMost", "OwnerUUIDLeast"]);
    if let Some(owner) = owner {
        m.put("OwnerUUID", owner);
    }
}

pub(super) fn thrown_owner(m: &mut Map) {
    if let Some(owner) = m.compound("owner").and_then(|o| uuid_tag(o.long("M"), o.long("L"))) {
        m.put("OwnerUUID", owner);
    }
    m.remove("owner");
}

pub(super) fn spit_owner(m: &mut Map) {
    let owner = m.compound("Owner").and_then(|o| uuid_tag(o.long("OwnerUUIDMost"), o.long("OwnerUUIDLeast")));
    if let Some(owner) = owner {
        m.put("OwnerUUID", owner);
    }
    m.remove("Owner");
}

/// The thrown potion's item, called `Potion` before `V2511_1`.
pub(super) fn potion_item(m: &mut Map) {
    m.rename("Potion", "Item");
}

/// `EntityUUIDFix`.
pub(super) fn entity_uuids(m: &mut Map) {
    uuid_longs(m, "UUID", "UUID");
    let id = m.text("id").map(short).unwrap_or_default().to_string();
    let owned = matches!(
        id.as_str(),
        "donkey"
            | "horse"
            | "llama"
            | "mule"
            | "skeleton_horse"
            | "trader_llama"
            | "zombie_horse"
            | "cat"
            | "parrot"
            | "wolf"
    );
    let animal = owned
        || matches!(
            id.as_str(),
            "bee"
                | "chicken"
                | "cow"
                | "fox"
                | "mooshroom"
                | "ocelot"
                | "panda"
                | "pig"
                | "polar_bear"
                | "rabbit"
                | "sheep"
                | "turtle"
                | "hoglin"
        );
    let mob = animal
        || matches!(
            id.as_str(),
            "bat"
                | "blaze"
                | "cave_spider"
                | "cod"
                | "creeper"
                | "dolphin"
                | "drowned"
                | "elder_guardian"
                | "ender_dragon"
                | "enderman"
                | "endermite"
                | "evoker"
                | "ghast"
                | "giant"
                | "guardian"
                | "husk"
                | "illusioner"
                | "magma_cube"
                | "pufferfish"
                | "zombified_piglin"
                | "salmon"
                | "shulker"
                | "silverfish"
                | "skeleton"
                | "slime"
                | "snow_golem"
                | "spider"
                | "squid"
                | "stray"
                | "tropical_fish"
                | "vex"
                | "villager"
                | "iron_golem"
                | "vindicator"
                | "pillager"
                | "wandering_trader"
                | "witch"
                | "wither"
                | "wither_skeleton"
                | "zombie"
                | "zombie_villager"
                | "phantom"
                | "ravager"
                | "piglin"
        );
    if mob || id == "armor_stand" {
        m.each("Attributes", |a| a.each("Modifiers", |x| uuid_longs(x, "UUID", "UUID")));
    }
    if mob && let Some(leash) = m.compound_mut("Leash") {
        uuid_longs(leash, "UUID", "UUID");
    }
    if animal {
        uuid_longs(m, "LoveCause", "LoveCause");
    }
    if owned {
        uuid_text(m, "OwnerUUID", "Owner");
    }
    match id.as_str() {
        "arrow" | "dragon_fireball" | "firework_rocket" | "fireball" | "llama_spit" | "small_fireball" | "snowball"
        | "spectral_arrow" | "egg" | "ender_pearl" | "experience_bottle" | "potion" | "trident" | "wither_skull" => {
            m.rename("OwnerUUID", "Owner");
        }
        "bee" | "zombified_piglin" => uuid_text(m, "HurtBy", "HurtBy"),
        "fox" => {
            if let Some(Nbt::List(mut trusted)) = m.remove("TrustedUUIDs") {
                for t in &mut trusted {
                    if let Nbt::Compound(id) = t
                        && let Some(id) = uuid_tag(id.long("M"), id.long("L"))
                    {
                        *t = id;
                    }
                }
                m.put("Trusted", Nbt::List(trusted));
            }
        }
        "item" => {
            uuid_ml(m, "Owner", "Owner");
            uuid_ml(m, "Thrower", "Thrower");
        }
        "shulker_bullet" => {
            uuid_ml(m, "Owner", "Owner");
            uuid_ml(m, "Target", "Target");
        }
        "area_effect_cloud" | "evoker_fangs" => uuid_longs(m, "OwnerUUID", "Owner"),
        "zombie_villager" => uuid_longs(m, "ConversionPlayer", "ConversionPlayer"),
        "piglin" => {
            let angry = m
                .compound_mut("Brain")
                .and_then(|b| b.compound_mut("memories"))
                .and_then(|m| m.compound_mut("minecraft:angry_at"));
            if let Some(angry) = angry {
                uuid_text(angry, "value", "value");
            }
        }
        _ => {}
    }
}

/// `BlockEntityUUIDFix`.
pub(super) fn conduit_uuid(m: &mut Map) {
    uuid_ml(m, "target_uuid", "Target");
}

pub(super) fn skull_uuid(m: &mut Map) {
    if let Some(mut owner) = m.remove("Owner") {
        if let Nbt::Compound(o) = &mut owner {
            uuid_text(o, "Id", "Id");
        }
        m.put("SkullOwner", owner);
    }
}

/// `ItemStackUUIDFix`.
pub(super) fn item_uuids(m: &mut Map) {
    let head = m.text("id") == Some("minecraft:player_head");
    let Some(tag) = m.compound_mut("tag") else { return };
    tag.each("AttributeModifiers", |a| uuid_longs(a, "UUID", "UUID"));
    if head && let Some(owner) = tag.compound_mut("SkullOwner") {
        uuid_text(owner, "Id", "Id");
    }
}

/// `GossipUUIDFix`.
pub(super) fn gossip_uuids(m: &mut Map) {
    m.each("Gossips", |g| uuid_longs(g, "Target", "Target"));
}

/// `JigsawPropertiesFix`.
pub(super) fn jigsaw(m: &mut Map) {
    let name = m.text("attachement_type").unwrap_or("minecraft:empty").to_string();
    let pool = m.text("target_pool").unwrap_or("minecraft:empty").to_string();
    m.drop_all(&["attachement_type", "target_pool"]);
    m.put("name", s(name.clone()));
    m.put("target", s(name));
    m.put("pool", s(pool));
}

/// `LegacyJigsawRotationFix`.
pub(super) fn jigsaw_rotation(m: &mut Map) {
    if m.text("Name") != Some("minecraft:jigsaw") {
        return;
    }
    let Some(p) = properties(m) else { return };
    let orientation = match p.text("facing").unwrap_or("north") {
        "down" => "down_south",
        "up" => "up_north",
        "north" => "north_up",
        "south" => "south_up",
        "west" => "west_up",
        "east" => "east_up",
        other => other,
    }
    .to_string();
    p.remove("facing");
    p.put("orientation", s(orientation));
}

/// `AttributesRenameLegacy` on the names of 1.16.
fn attribute_1_16(name: &str) -> Option<&'static str> {
    Some(match name {
        "generic.maxHealth" | "Max Health" => "generic.max_health",
        "zombie.spawnReinforcements" | "Spawn Reinforcements Chance" => "zombie.spawn_reinforcements",
        "horse.jumpStrength" | "Jump Strength" => "horse.jump_strength",
        "generic.followRange" | "Follow Range" => "generic.follow_range",
        "generic.knockbackResistance" | "Knockback Resistance" => "generic.knockback_resistance",
        "generic.movementSpeed" | "Movement Speed" => "generic.movement_speed",
        "generic.flyingSpeed" | "Flying Speed" => "generic.flying_speed",
        "generic.attackDamage" => "generic.attack_damage",
        "generic.attackKnockback" => "generic.attack_knockback",
        "generic.attackSpeed" => "generic.attack_speed",
        "generic.armorToughness" => "generic.armor_toughness",
        _ => return None,
    })
}

fn rename_text(m: &mut Map, key: &str, new: fn(&str) -> Option<&'static str>) {
    if let Some(new) = m.text(key).and_then(new) {
        m.put(key, s(new));
    }
}

pub(super) fn attributes(m: &mut Map) {
    m.each("Attributes", |a| rename_text(a, "Name", attribute_1_16));
}

pub(super) fn attributes_item(tag: &mut Map) {
    tag.each("AttributeModifiers", |a| rename_text(a, "AttributeName", attribute_1_16));
}

fn jump_strength(name: &str) -> Option<&'static str> {
    (short(name) == "horse.jump_strength").then_some("minecraft:generic.jump_strength")
}

pub(super) fn jump(m: &mut Map) {
    m.each("Attributes", |a| rename_text(a, "Name", jump_strength));
}

pub(super) fn jump_item(tag: &mut Map) {
    tag.each("AttributeModifiers", |a| rename_text(a, "AttributeName", jump_strength));
}

/// `StriderGravityFix`.
pub(super) fn strider_gravity(m: &mut Map) {
    if m.yes("NoGravity") {
        m.put("NoGravity", Nbt::Byte(0));
    }
}

/// `RedstoneWireConnectionsFix`: wire with one connection used to say only that one, and now also
/// says the opposite side; wire with none is a cross.
pub(super) fn wire(m: &mut Map) {
    if m.text("Name") != Some("minecraft:redstone_wire") {
        return;
    }
    let Some(p) = properties(m) else { return };
    let joined = |side: &str| p.text(side).unwrap_or("none") != "none";
    let (east, west, north, south) = (joined("east"), joined("west"), joined("north"), joined("south"));
    let sides = [
        ("east", east || north || south),
        ("west", west || north || south),
        ("north", north || east || west),
        ("south", south || east || west),
    ];
    for (side, stays) in sides {
        if !stays && p.contains_key(side) {
            p.put(side, s("side"));
        }
    }
}

/// `VillagerFollowRangeFix`.
pub(super) fn villager_range(m: &mut Map) {
    m.each("Attributes", |a| {
        if a.text("Name") == Some("generic.follow_range") && number(a.get("Base")) == Some(16.0) {
            a.put("Base", Nbt::Double(48.0));
        }
    });
}

/// `EntityShulkerRotationFix`.
pub(super) fn shulker_rotation(m: &mut Map) {
    if let Some(l) = elements(m.get("Rotation")).filter(|l| !l.is_empty()) {
        let turned = |(i, v): (usize, &Nbt)| number(Some(v)).unwrap_or(180.0) - if i == 0 { 180.0 } else { 0.0 };
        m.put("Rotation", Nbt::List(l.iter().enumerate().map(turned).map(Nbt::Double).collect()));
    }
}

/// `CauldronRenameFix`.
pub(super) fn cauldron(m: &mut Map) {
    if m.text("Name") != Some("minecraft:cauldron") {
        return;
    }
    if m.compound("Properties").and_then(|p| p.text("level")).unwrap_or("0") == "0" {
        m.remove("Properties");
    } else {
        m.put("Name", s("minecraft:water_cauldron"));
    }
}

/// `AbstractArrowPickupFix`.
pub(super) fn arrow_pickup(m: &mut Map) {
    if !m.contains_key("pickup") {
        let player = !m.has_number("player") || m.yes("player");
        m.put("pickup", flag(player));
        m.remove("player");
    }
}

/// `SpawnerDataFix`.
pub(super) fn spawner_data(m: &mut Map) {
    if let Some(data) = m.remove("SpawnData") {
        m.put("SpawnData", map([("entity", data)]));
    }
    m.each("SpawnPotentials", |p| {
        let weight = whole(p.remove("Weight").as_ref()).unwrap_or(1) as i32;
        let entity = p.remove("Entity").unwrap_or_else(|| map([]));
        let mut data = std::mem::take(p);
        data.put("entity", entity);
        p.put("data", Nbt::Compound(data));
        p.put("weight", Nbt::Int(weight));
    });
}

/// `EntityVariantFix` for cats and `VariantRenameFix`.
pub(super) fn cat_variant(m: &mut Map) {
    if let Some(v) = m.remove("CatType") {
        let names = [
            "tabby",
            "black",
            "red",
            "siamese",
            "british",
            "calico",
            "persian",
            "ragdoll",
            "white",
            "jellie",
            "all_black",
        ];
        let name = |n: i64| usize::try_from(n).ok().and_then(|n| names.get(n)).copied().unwrap_or("tabby");
        m.put("variant", whole(Some(&v)).map_or(v, |n| s(format!("minecraft:{}", name(n)))));
    }
}

pub(super) fn british_cat(m: &mut Map) {
    if m.text("variant") == Some("minecraft:british") {
        m.put("variant", s("minecraft:british_shorthair"));
    }
}

/// `EntityVariantFix` for frogs.
pub(super) fn frog_variant(m: &mut Map) {
    if let Some(v) = m.remove("Variant") {
        let name = |n: i64| match n {
            0 => Some("temperate"),
            1 => Some("warm"),
            2 => Some("cold"),
            _ => None,
        };
        let new = whole(Some(&v)).and_then(name).map(|n| s(format!("minecraft:{n}")));
        m.put("variant", new.unwrap_or(v));
    }
}

pub(super) fn painting_fields(m: &mut Map) {
    m.rename("Motive", "variant");
    m.rename("Facing", "facing");
}

pub(super) fn goat_horns(m: &mut Map) {
    m.put("HasLeftHorn", flag(true));
    m.put("HasRightHorn", flag(true));
}

/// `GoatHornIdFix`.
pub(super) fn goat_horn(m: &mut Map) {
    if m.text("id").map(short) != Some("goat_horn") {
        return;
    }
    let Some(tag) = m.compound_mut("tag") else { return };
    let sounds = ["ponder", "sing", "seek", "feel", "admire", "call", "yearn", "dream"];
    let sound = usize::try_from(tag.int("SoundVariant", 0)).ok().and_then(|i| sounds.get(i)).unwrap_or(&sounds[0]);
    tag.remove("SoundVariant");
    tag.put("instrument", s(format!("minecraft:{sound}_goat_horn")));
}

pub(super) fn filtered_book(m: &mut Map) {
    if matches!(m.text("id").map(short), Some("writable_book" | "written_book"))
        && let Some(tag) = m.compound_mut("tag")
    {
        tag.drop_all(&["filtered_title", "filtered_pages"]);
    }
}

pub(super) fn filtered_sign(m: &mut Map) {
    m.drop_all(&["FilteredText1", "FilteredText2", "FilteredText3", "FilteredText4"]);
}

/// `EffectDurationFix`.
fn effect_durations(m: &mut Map, key: &str) {
    m.each(key, |e| {
        let duration = e.int("Duration", -1);
        if let Some(f) = e.compound_mut("FactorCalculationData") {
            let started = f.int("effect_changed_timestamp", -1);
            f.remove("effect_changed_timestamp");
            f.put("ticks_active", Nbt::Int(started.wrapping_sub(duration)));
        }
    });
}

pub(super) fn entity_durations(m: &mut Map) {
    for key in ["Effects", "ActiveEffects", "CustomPotionEffects"] {
        effect_durations(m, key);
    }
}

pub(super) fn item_durations(m: &mut Map) {
    if is_potion(m)
        && let Some(tag) = m.compound_mut("tag")
    {
        effect_durations(tag, "CustomPotionEffects");
    }
}

pub(super) fn brushable_id(m: &mut Map) {
    m.put("id", s("minecraft:brushable_block"));
}

pub(super) fn brushable_fields(m: &mut Map) {
    m.rename("loot_table", "LootTable");
    m.rename("loot_table_seed", "LootTableSeed");
}

const SIGN_FIELDS: [&str; 10] = [
    "Text1",
    "Text2",
    "Text3",
    "Text4",
    "FilteredText1",
    "FilteredText2",
    "FilteredText3",
    "FilteredText4",
    "Color",
    "GlowingText",
];

/// `BlockEntitySignDoubleSidedEditableTextFix`.
pub(super) fn sign_sides(m: &mut Map) {
    let line = |prefix: &str, i: usize| m.get(&format!("{prefix}{i}")).cloned();
    let lines: Vec<Nbt> = (1..5).map(|i| line("Text", i).unwrap_or_else(|| s(EMPTY_TEXT))).collect();
    let filtered: Vec<Option<Nbt>> = (1..5).map(|i| line("FilteredText", i)).collect();
    let mut front = Map::new();
    if filtered.iter().any(Option::is_some) {
        let filtered = filtered.into_iter().zip(&lines).map(|(f, l)| f.unwrap_or_else(|| l.clone()));
        front.put("filtered_messages", Nbt::List(filtered.collect()));
    }
    front.put("messages", Nbt::List(lines));
    front.put("color", m.get("Color").cloned().unwrap_or_else(|| s("black")));
    front.put("has_glowing_text", m.get("GlowingText").cloned().unwrap_or(flag(false)));
    let blank = Nbt::List(vec![s(EMPTY_TEXT); 4]);
    m.drop_all(&SIGN_FIELDS);
    m.put("front_text", Nbt::Compound(front));
    m.put("back_text", map([("messages", blank), ("color", s("black")), ("has_glowing_text", flag(false))]));
    m.put("is_waxed", flag(false));
    m.put("_filtered_correct", flag(true));
}

/// `DropInvalidSignDataFix`.
pub(super) fn sign_filters(m: &mut Map) {
    if m.yes("_filtered_correct") {
        m.remove("_filtered_correct");
        return;
    }
    for side in ["front_text", "back_text"] {
        let Some(t) = m.compound_mut(side) else { continue };
        let Some(filtered) = elements(t.get("filtered_messages")) else { continue };
        let lines = elements(t.get("messages")).unwrap_or_default();
        let empty = s(EMPTY_TEXT);
        let filtered: Vec<Nbt> = filtered
            .into_iter()
            .enumerate()
            .map(|(i, l)| if l == empty { lines.get(i).cloned().unwrap_or(l) } else { l })
            .collect();
        if filtered == lines {
            t.remove("filtered_messages");
        } else {
            t.put("filtered_messages", Nbt::List(filtered));
        }
    }
    m.drop_all(&SIGN_FIELDS);
}

fn effect_id(m: &mut Map, from: &str, to: &str) {
    let id = whole(m.remove(from).as_ref()).and_then(|n| find_number("effect", n as i32));
    if let Some(id) = id {
        m.put(to, s(format!("minecraft:{id}")));
    }
}

/// `MobEffectIdFix.updateMobEffectInstance`.
fn effect(m: &mut Map) {
    effect_id(m, "Id", "id");
    for (from, to) in [
        ("Ambient", "ambient"),
        ("Amplifier", "amplifier"),
        ("Duration", "duration"),
        ("ShowParticles", "show_particles"),
        ("ShowIcon", "show_icon"),
    ] {
        m.rename(from, to);
    }
    if let Some(Nbt::Compound(mut hidden)) = m.remove("HiddenEffect") {
        effect(&mut hidden);
        m.put("hidden_effect", Nbt::Compound(hidden));
    }
}

fn effects(m: &mut Map, from: &str, to: &str) {
    m.each(from, effect);
    if let Some(l @ Nbt::List(_)) = m.remove(from) {
        m.put(to, l);
    }
}

/// `MobEffectIdFix` for beacons.
pub(super) fn beacon_effects(m: &mut Map) {
    effect_id(m, "Primary", "primary_effect");
    effect_id(m, "Secondary", "secondary_effect");
}

/// `MobEffectIdFix` for entities.
pub(super) fn entity_effects(m: &mut Map) {
    match m.text("id").map(short).unwrap_or_default() {
        "mooshroom" => {
            let mut entry = Map::new();
            if let Some(id) = whole(m.get("EffectId")).and_then(|n| find_number("effect", n as i32)) {
                entry.put("id", s(format!("minecraft:{id}")));
            }
            if let Some(duration) = m.get("EffectDuration") {
                entry.put("duration", duration.clone());
            }
            if !entry.is_empty() {
                m.put("stew_effects", Nbt::List(vec![Nbt::Compound(entry)]));
            }
            m.drop_all(&["EffectId", "EffectDuration"]);
        }
        "arrow" => effects(m, "CustomPotionEffects", "custom_potion_effects"),
        "area_effect_cloud" => effects(m, "Effects", "effects"),
        _ => {}
    }
    effects(m, "ActiveEffects", "active_effects");
}

/// `MobEffectIdFix` for items.
pub(super) fn item_effects(m: &mut Map) {
    let stew = m.text("id").map(short) == Some("suspicious_stew");
    let potion = is_potion(m);
    let Some(tag) = m.compound_mut("tag") else { return };
    if stew {
        tag.each("Effects", |e| {
            effect_id(e, "EffectId", "id");
            e.rename("EffectDuration", "duration");
        });
        if let Some(l @ Nbt::List(_)) = tag.remove("Effects") {
            tag.put("effects", l);
        }
    } else if potion {
        effects(tag, "CustomPotionEffects", "custom_potion_effects");
    }
}

/// `PrimedTntBlockStateFixer`.
pub(super) fn primed_tnt(m: &mut Map) {
    m.put("block_state", crate::state_to_compound(&BlockState::new("tnt"), false));
    if let Some(fuse) = m.get("Fuse").cloned() {
        m.put("fuse", fuse);
    }
}

/// `FixProjectileStoredItem`.
pub(super) fn arrow_item(m: &mut Map) {
    let item = match m.text("id").map(short) {
        Some("spectral_arrow") => "spectral_arrow",
        _ if m.text("Potion").unwrap_or("minecraft:empty") == "minecraft:empty" => "arrow",
        _ => "tipped_arrow",
    };
    m.put("item", map([("id", s(format!("minecraft:{item}"))), ("Count", Nbt::Int(1))]));
}

pub(super) fn trident_item(m: &mut Map) {
    m.rename("Trident", "item");
}

/// `RenameEnchantmentsFix`.
pub(super) fn sweeping(tag: &mut Map) {
    for key in ["Enchantments", "StoredEnchantments"] {
        tag.each(key, |e| {
            if e.text("id").map(short) == Some("sweeping") {
                e.put("id", s("minecraft:sweeping_edge"));
            }
        });
    }
}

/// `HorseBodyArmorItemFix`.
pub(super) fn horse_armour(m: &mut Map) {
    let Some(armour) = m.remove("ArmorItem") else { return };
    if let Some(l) = m.list_mut("ArmorItems")
        && l.len() > 2
    {
        l[2] = map([]);
    }
    if let Some(l) = m.list_mut("ArmorDropChances")
        && l.len() > 2
    {
        l[2] = Nbt::Float(0.085);
    }
    body_armour(m, armour);
}

pub(super) fn llama_carpet(m: &mut Map) {
    if let Some(carpet) = m.remove("DecorItem") {
        body_armour(m, carpet);
    }
}

fn body_armour(m: &mut Map, item: Nbt) {
    m.put("body_armor_item", item);
    m.put("body_armor_drop_chance", Nbt::Float(2.0));
}

/// `ChestedHorsesInventoryZeroIndexingFix`.
pub(super) fn chested_slots(m: &mut Map) {
    m.each("Items", |i| {
        if i.contains_key("Slot") {
            i.put("Slot", Nbt::Byte((i.int("Slot", 2) - 2) as i8));
        }
    });
}

/// `FixWolfHealth`.
pub(super) fn wolf_health(m: &mut Map) {
    let mut raised = false;
    m.each("Attributes", |a| {
        if a.text("Name").map(short) == Some("generic.max_health") && number(a.get("Base")) == Some(20.0) {
            a.put("Base", Nbt::Double(40.0));
            raised = true;
        }
    });
    if raised && let Some(health) = number(m.get("Health")) {
        m.put("Health", Nbt::Float(health as f32 * 2.0));
    }
}

/// `BlockPosFormatAndRenamesFix` for entities.
pub(super) fn entity_positions(m: &mut Map) {
    match m.text("id").map(short).unwrap_or_default() {
        "bee" => {
            block_pos(m, "HivePos", "hive_pos");
            block_pos(m, "FlowerPos", "flower_pos");
        }
        "end_crystal" => block_pos(m, "BeamTarget", "beam_target"),
        "wandering_trader" => block_pos(m, "WanderTarget", "wander_target"),
        "witch" | "ravager" | "pillager" | "illusioner" | "evoker" | "vindicator" => {
            block_pos(m, "PatrolTarget", "patrol_target");
        }
        _ => {}
    }
    block_pos(m, "Leash", "leash");
}

pub(super) fn beehive_position(m: &mut Map) {
    block_pos(m, "FlowerPos", "flower_pos");
}

pub(super) fn gateway_position(m: &mut Map) {
    block_pos(m, "ExitPortal", "exit_portal");
}

pub(super) fn compass_position(m: &mut Map) {
    if m.text("id") == Some("minecraft:compass")
        && let Some(tag) = m.compound_mut("tag")
    {
        block_pos(tag, "LodestonePos", "LodestonePos");
    }
}

/// `BeehiveFieldRenameFix`, with the names `V3818` gives the bees and their data.
pub(super) fn beehive_fields(m: &mut Map) {
    m.each("Bees", |b| {
        b.rename("EntityData", "entity_data");
        b.rename("TicksInHive", "ticks_in_hive");
        b.rename("MinOccupationTicks", "min_ticks_in_hive");
    });
    m.rename("Bees", "bees");
}

/// `BannerPatternFormatFix`.
pub(super) fn banner_patterns(m: &mut Map) {
    m.each("Patterns", |p| {
        if let Some(id) =
            p.text("Pattern").map(|id| find("pattern", id).map_or(id.into(), |n| format!("minecraft:{n}")))
        {
            p.remove("Pattern");
            p.put("pattern", s(id));
        }
        let colour = dye(p.int("Color", 0));
        p.remove("Color");
        p.put("color", s(colour));
    });
    m.rename("Patterns", "patterns");
}

/// `TippedArrowPotionToItemFix`.
pub(super) fn arrow_potion(m: &mut Map) {
    let moved: Vec<(&str, Nbt)> =
        [("Potion", "Potion"), ("custom_potion_effects", "custom_potion_effects"), ("Color", "CustomPotionColor")]
            .into_iter()
            .filter_map(|(from, to)| Some((to, m.remove(from)?)))
            .collect();
    if moved.is_empty() {
        return;
    }
    if let Some(item) = m.compound_mut("item") {
        let tag = super::flatten::tag_mut(item);
        for (key, v) in moved {
            tag.put(key, v);
        }
    }
}

/// `AreaEffectCloudPotionFix`.
pub(super) fn cloud_potion(m: &mut Map) {
    let mut contents = Map::new();
    for (from, to) in [("Color", "custom_color"), ("effects", "custom_effects"), ("Potion", "potion")] {
        if let Some(v) = m.remove(from) {
            contents.put(to, v);
        }
    }
    if !contents.is_empty() {
        m.put("potion_contents", Nbt::Compound(contents));
    }
}

/// `UnflattenTextComponentFix`.
pub(super) fn unflatten(v: &mut Nbt) {
    if let Nbt::String(t) = v {
        *v = json::unflatten(t);
    }
}

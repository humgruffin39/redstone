//! The fixers from 1.20.5 on: items' tags to components, and what changed in both since.

use super::json::{self, translatable, translation};
use super::later::{drop_block_entity, parse_uuid};
use super::tag::{Map, Tag, dye, elements, flag, inline_pos, map, namespaced, number, s, short, text, whole};
use rdk_core::nbt::{Nbt, from_snbt};
use std::sync::LazyLock;

/// An item on its way from a tag to components.
struct Stack {
    id: String,
    tag: Map,
    components: Map,
}

impl Stack {
    fn is(&self, id: &str) -> bool {
        short(&self.id) == id
    }

    fn set(&mut self, component: &str, v: Nbt) {
        self.components.put(&format!("minecraft:{component}"), v);
    }

    fn set_some(&mut self, component: &str, v: Option<Nbt>) {
        if let Some(v) = v {
            self.set(component, v);
        }
    }

    /// `moveTagToComponent`.
    fn shift(&mut self, key: &str, component: &str) {
        let v = self.tag.remove(key);
        self.set_some(component, v);
    }

    fn shift_unless(&mut self, key: &str, component: &str, default: Nbt) {
        let v = self.tag.remove(key).filter(|v| *v != default);
        self.set_some(component, v);
    }

    fn hide(&self, mut component: Map, hidden: bool) -> Nbt {
        if hidden {
            component.put("show_in_tooltip", flag(false));
        }
        Nbt::Compound(component)
    }
}

/// `ItemStackComponentizationFix`.
pub(super) fn componentize(m: &mut Map) {
    let (Some(id), Some(count)) = (m.text("id").map(namespaced), whole(m.get("Count"))) else { return };
    m.drop_all(&["id", "Count"]);
    let tag = match m.remove("tag") {
        Some(Nbt::Compound(t)) => t,
        _ => Map::new(),
    };
    let mut item = Stack { id, tag, components: Map::new() };
    fix_stack(&mut item);
    m.put("id", s(item.id));
    m.put("count", Nbt::Int(count as i32));
    if !item.tag.is_empty() {
        item.components.put("minecraft:custom_data", Nbt::Compound(item.tag));
    }
    if !item.components.is_empty() {
        m.put("components", Nbt::Compound(item.components));
    }
}

fn fix_stack(i: &mut Stack) {
    let hide = i.tag.int("HideFlags", 0);
    i.tag.remove("HideFlags");
    i.shift_unless("Damage", "damage", Nbt::Int(0));
    i.shift_unless("RepairCost", "repair_cost", Nbt::Int(0));
    i.shift("CustomModelData", "custom_model_data");
    if let Some(state) = i.tag.remove("BlockStateTag") {
        i.set("block_state", state_component(state));
    }
    i.shift("EntityTag", "entity_data");
    if let Some(Nbt::Compound(mut b)) = i.tag.remove("BlockEntityTag") {
        block_entity(i, &mut b);
        // A tag that says no more than the kind of block entity goes.
        if b.keys().any(|k| k != "id") {
            i.set("block_entity_data", Nbt::Compound(b));
        }
    }
    let unbreakable = i.tag.yes("Unbreakable");
    if i.tag.remove("Unbreakable").is_some() && unbreakable {
        let component = i.hide(Map::new(), hide & 4 != 0);
        i.set("unbreakable", component);
    }
    enchantments(i, "Enchantments", "enchantments", hide & 1 != 0);
    if i.is("enchanted_book") {
        enchantments(i, "StoredEnchantments", "stored_enchantments", hide & 32 != 0);
    }
    display(i, hide);
    predicates(i, "CanDestroy", "can_break", hide & 8 != 0);
    predicates(i, "CanPlaceOn", "can_place_on", hide & 16 != 0);
    if let Some(modifiers) = i.tag.remove("AttributeModifiers") {
        let list = elements(Some(&modifiers)).unwrap_or_default().iter().map(modifier).collect();
        let component = i.hide(Map::from([("modifiers".into(), Nbt::List(list))]), hide & 2 != 0);
        i.set("attribute_modifiers", component);
    }
    if let Some(mut trim) = i.tag.remove("Trim") {
        if hide & 128 != 0
            && let Nbt::Compound(t) = &mut trim
        {
            t.put("show_in_tooltip", flag(false));
        }
        i.set("trim", trim);
    }
    if hide & 32 != 0 {
        i.set("hide_additional_tooltip", map([]));
    }
    match short(&i.id).to_string().as_str() {
        "crossbow" => {
            i.tag.remove("Charged");
            i.shift_unless("ChargedProjectiles", "charged_projectiles", Nbt::List(vec![]));
        }
        "bundle" => i.shift_unless("Items", "bundle_contents", Nbt::List(vec![])),
        "filled_map" => {
            i.shift("map", "map_id");
            let mut marks = Map::new();
            for mark in elements(i.tag.remove("Decorations").as_ref()).unwrap_or_default() {
                let Nbt::Compound(mark) = mark else { continue };
                marks.entry(mark.text("id").unwrap_or_default().into()).or_insert_with(|| decoration(&mark));
            }
            if !marks.is_empty() {
                i.set("map_decorations", Nbt::Compound(marks));
            }
        }
        "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow" => {
            let mut c = Map::new();
            if let Some(Nbt::String(p)) = i.tag.remove("Potion")
                && p != "minecraft:empty"
            {
                c.put("potion", s(p));
            }
            into(&mut i.tag, "CustomPotionColor", &mut c, "custom_color");
            into(&mut i.tag, "custom_potion_effects", &mut c, "custom_effects");
            if !c.is_empty() {
                i.set("potion_contents", Nbt::Compound(c));
            }
        }
        "writable_book" => {
            if let Some(pages) = pages(i) {
                i.set("writable_book_content", map([("pages", pages)]));
            }
        }
        "written_book" => {
            let pages = pages(i);
            let title = i.tag.text("title").unwrap_or_default().to_string();
            let filtered = i.tag.text("filtered_title").map(str::to_string);
            i.tag.drop_all(&["title", "filtered_title"]);
            let mut c = Map::from([("title".to_string(), filterable(&title, filtered.as_deref()))]);
            for key in ["author", "resolved", "generation"] {
                into(&mut i.tag, key, &mut c, key);
            }
            if let Some(pages) = pages {
                c.put("pages", pages);
            }
            i.set("written_book_content", Nbt::Compound(c));
        }
        "suspicious_stew" => i.shift("effects", "suspicious_stew_effects"),
        "debug_stick" => i.shift("DebugProperty", "debug_stick_state"),
        "pufferfish_bucket"
        | "salmon_bucket"
        | "cod_bucket"
        | "tropical_fish_bucket"
        | "axolotl_bucket"
        | "tadpole_bucket" => {
            let mut c = Map::new();
            for key in [
                "NoAI",
                "Silent",
                "NoGravity",
                "Glowing",
                "Invulnerable",
                "Health",
                "Age",
                "Variant",
                "HuntingCooldown",
                "BucketVariantTag",
            ] {
                into(&mut i.tag, key, &mut c, key);
            }
            if !c.is_empty() {
                i.set("bucket_entity_data", Nbt::Compound(c));
            }
        }
        "goat_horn" => i.shift("instrument", "instrument"),
        "knowledge_book" => i.shift("Recipes", "recipes"),
        "compass" => {
            let (pos, dimension) = (i.tag.remove("LodestonePos"), i.tag.remove("LodestoneDimension"));
            if pos.is_some() || dimension.is_some() {
                let tracked = !i.tag.has_number("LodestoneTracked") || i.tag.yes("LodestoneTracked");
                i.tag.remove("LodestoneTracked");
                let mut c = Map::new();
                if let (Some(pos), Some(dimension)) = (pos, dimension) {
                    c.put("target", map([("pos", pos), ("dimension", dimension)]));
                }
                if !tracked {
                    c.put("tracked", flag(false));
                }
                i.set("lodestone_tracker", Nbt::Compound(c));
            }
        }
        "firework_rocket" => {
            if let Some(Nbt::Compound(mut f)) = i.tag.remove("Fireworks") {
                let explosions = elements(f.get("Explosions")).unwrap_or_default().into_iter().map(explosion).collect();
                let flight = Nbt::Byte(f.int("Flight", 0) as i8);
                i.set("fireworks", map([("explosions", Nbt::List(explosions)), ("flight_duration", flight)]));
                f.drop_all(&["Explosions", "Flight"]);
                if !f.is_empty() {
                    i.tag.put("Fireworks", Nbt::Compound(f));
                }
            }
        }
        "firework_star" => {
            if let Some(Nbt::Compound(mut e)) = i.tag.remove("Explosion") {
                i.set("firework_explosion", explosion(Nbt::Compound(e.clone())));
                e.drop_all(&["Type", "Colors", "FadeColors", "Trail", "Flicker"]);
                if !e.is_empty() {
                    i.tag.put("Explosion", Nbt::Compound(e));
                }
            }
        }
        "player_head" => {
            if let Some(owner) = i.tag.remove("SkullOwner") {
                i.set("profile", profile(&owner));
            }
        }
        _ => {}
    }
}

fn into(from: &mut Map, key: &str, to: &mut Map, new: &str) {
    if let Some(v) = from.remove(key) {
        to.put(new, v);
    }
}

/// `fixBlockStateTag`: numbers become text, and those of boolean properties `true` or `false`.
fn state_component(state: Nbt) -> Nbt {
    const BOOLEANS: [&str; 45] = [
        "attached",
        "bottom",
        "conditional",
        "disarmed",
        "drag",
        "enabled",
        "extended",
        "eye",
        "falling",
        "hanging",
        "has_bottle_0",
        "has_bottle_1",
        "has_bottle_2",
        "has_record",
        "has_book",
        "inverted",
        "in_wall",
        "lit",
        "locked",
        "occupied",
        "open",
        "persistent",
        "powered",
        "short",
        "signal_fire",
        "snowy",
        "triggered",
        "unstable",
        "waterlogged",
        "berries",
        "bloom",
        "shrieking",
        "can_summon",
        "up",
        "down",
        "north",
        "east",
        "south",
        "west",
        "slot_0_occupied",
        "slot_1_occupied",
        "slot_2_occupied",
        "slot_3_occupied",
        "slot_4_occupied",
        "slot_5_occupied",
    ];
    let Nbt::Compound(m) = state else { return state };
    let fixed = m.into_iter().map(|(k, v)| {
        let boolean = BOOLEANS.contains(&k.as_str()) || matches!(k.as_str(), "cracked" | "crafting");
        let v = match (whole(Some(&v)), &v) {
            (Some(n), _) if boolean => s((n as i8 != 0).to_string()),
            (_, Nbt::Float(f)) => s(java_float(*f as f64)),
            (_, Nbt::Double(f)) => s(java_float(*f)),
            (Some(n), _) => s(n.to_string()),
            _ => v,
        };
        (k, v)
    });
    Nbt::Compound(fixed.collect())
}

/// `Number.toString` of the plain values a state can have.
fn java_float(v: f64) -> String {
    if v.fract() == 0.0 { format!("{v:.1}") } else { v.to_string() }
}

/// `fixBlockEntityTag`.
fn block_entity(i: &mut Stack, b: &mut Map) {
    let id = b.text("id").map(|id| short(id).to_string()).unwrap_or_default();
    let lock = b.remove("Lock");
    i.set_some("lock", lock);
    if let Some(table) = b.remove("LootTable") {
        let mut loot = Map::from([("loot_table".to_string(), table)]);
        let seed = b.long("LootTableSeed");
        if seed != 0 {
            loot.put("seed", Nbt::Long(seed));
        }
        i.set("container_loot", Nbt::Compound(loot));
        b.remove("LootTableSeed");
    }
    match id.as_str() {
        "skull" => {
            let sound = b.remove("note_block_sound");
            i.set_some("note_block_sound", sound);
        }
        "decorated_pot" => {
            let sherds = b.remove("sherds");
            i.set_some("pot_decorations", sherds);
            if let Some(item) = b.remove("item") {
                i.set("container", Nbt::List(vec![map([("slot", Nbt::Int(0)), ("item", item)])]));
            }
        }
        "banner" => {
            let patterns = b.remove("patterns");
            i.set_some("banner_patterns", patterns);
            if b.has_number("Base") {
                i.set("base_color", s(dye(b.int("Base", 0))));
            }
            b.remove("Base");
        }
        "shulker_box" | "chest" | "trapped_chest" | "furnace" | "ender_chest" | "dispenser" | "dropper"
        | "brewing_stand" | "hopper" | "barrel" | "smoker" | "blast_furnace" | "campfire" | "chiseled_bookshelf"
        | "crafter" => {
            let slots: Vec<Nbt> = elements(b.remove("Items").as_ref())
                .unwrap_or_default()
                .into_iter()
                .map(|item| {
                    let Nbt::Compound(mut item) = item else { return map([("slot", Nbt::Int(0)), ("item", item)]) };
                    let slot = item.int("Slot", 0) & 255;
                    item.remove("Slot");
                    map([("slot", Nbt::Int(slot)), ("item", Nbt::Compound(item))])
                })
                .collect();
            if !slots.is_empty() {
                i.set("container", Nbt::List(slots));
            }
        }
        "beehive" => {
            let bees = b.remove("bees");
            i.set_some("bees", bees);
        }
        _ => {}
    }
}

fn enchantments(i: &mut Stack, key: &str, component: &str, hidden: bool) {
    let raw = i.tag.remove(key);
    let mut levels = Map::new();
    for e in elements(raw.as_ref()).unwrap_or_default() {
        let Nbt::Compound(e) = e else { continue };
        if let (Some(id), true) = (e.text("id"), e.has_number("lvl")) {
            let level = e.int("lvl", 0).clamp(0, 255);
            if level > 0 {
                levels.put(id, Nbt::Int(level));
            }
        }
    }
    let none = levels.is_empty();
    if !none || hidden {
        let c = i.hide(Map::from([("levels".to_string(), Nbt::Compound(levels))]), hidden);
        i.set(component, c);
    }
    // An empty list gave the glint without an enchantment.
    if raw.is_some() && none {
        i.set("enchantment_glint_override", flag(true));
    }
}

fn display(i: &mut Stack, hide: i32) {
    let mut d = match i.tag.remove("display") {
        Some(Nbt::Compound(d)) => d,
        Some(other) => return i.tag.put("display", other),
        None => Map::new(),
    };
    let strict = |v: &Nbt| text(Some(v)).is_some_and(json::is_strict);
    let name = d.remove("Name").filter(strict);
    i.set_some("custom_name", name);
    if let Some(lore) = d.remove("Lore") {
        i.set("lore", Nbt::List(elements(Some(&lore)).unwrap_or_default().into_iter().filter(strict).collect()));
    }
    let hidden = hide & 64 != 0;
    if d.has_number("color") || hidden {
        let c = i.hide(Map::from([("rgb".to_string(), Nbt::Int(d.int("color", 10511680)))]), hidden);
        i.set("dyed_color", c);
    }
    d.remove("color");
    if let Some(key) = d.text("LocName").map(translatable) {
        i.set("item_name", s(key));
    }
    d.remove("LocName");
    if i.is("filled_map") {
        let colour = d.remove("MapColor");
        i.set_some("map_color", colour);
    }
    if !d.is_empty() {
        i.tag.put("display", Nbt::Compound(d));
    }
}

/// `fixBlockStatePredicates`.
fn predicates(i: &mut Stack, key: &str, component: &str, hidden: bool) {
    let Some(old) = i.tag.remove(key) else { return };
    let list = elements(Some(&old)).unwrap_or_default().into_iter().map(|v| match &v {
        Nbt::String(t) => predicate(t),
        _ => v,
    });
    let c = i.hide(Map::from([("predicates".to_string(), Nbt::List(list.collect()))]), hidden);
    i.set(component, c);
}

fn predicate(text: &str) -> Nbt {
    let (props, nbt) = (text.find('['), text.find('{'));
    let end = props.unwrap_or(text.len()).min(nbt.unwrap_or(text.len()));
    let mut out = Map::from([("blocks".to_string(), s(text[..end].trim()))]);
    if let (Some(from), Some(to)) = (props, text.find(']'))
        && from < to
    {
        let pairs = text[from + 1..to].split(',').filter_map(|p| p.split_once('='));
        out.put("state", Nbt::Compound(pairs.map(|(k, v)| (k.trim().to_string(), s(v.trim()))).collect()));
    }
    if let (Some(from), Some(to)) = (nbt, text.find('}'))
        && from < to
    {
        out.put("nbt", s(&text[from..=to]));
    }
    Nbt::Compound(out)
}

/// `fixAttributeModifier`.
fn modifier(old: &Nbt) -> Nbt {
    let empty = Map::new();
    let old = if let Nbt::Compound(m) = old { m } else { &empty };
    let mut new = Map::from([("name".to_string(), s("")), ("amount".to_string(), Nbt::Double(0.0))]);
    new.put("operation", s(operation(old.int("Operation", 0)).unwrap_or("add_value")));
    for (from, to) in
        [("AttributeName", "type"), ("Slot", "slot"), ("UUID", "uuid"), ("Name", "name"), ("Amount", "amount")]
    {
        if let Some(v) = old.get(from) {
            new.put(to, v.clone());
        }
    }
    Nbt::Compound(new)
}

fn operation(id: i32) -> Option<&'static str> {
    match id {
        0 => Some("add_value"),
        1 => Some("add_multiplied_base"),
        2 => Some("add_multiplied_total"),
        _ => None,
    }
}

/// `fixMapDecoration`.
fn decoration(mark: &Map) -> Nbt {
    let kinds = [
        "player",
        "frame",
        "red_marker",
        "blue_marker",
        "target_x",
        "target_point",
        "player_off_map",
        "player_off_limits",
        "mansion",
        "monument",
        "banner_white",
        "banner_orange",
        "banner_magenta",
        "banner_light_blue",
        "banner_yellow",
        "banner_lime",
        "banner_pink",
        "banner_gray",
        "banner_light_gray",
        "banner_cyan",
        "banner_purple",
        "banner_blue",
        "banner_brown",
        "banner_green",
        "banner_red",
        "banner_black",
        "red_x",
        "village_desert",
        "village_plains",
        "village_savanna",
        "village_snowy",
        "village_taiga",
        "jungle_temple",
        "swamp_hut",
    ];
    let kind = usize::try_from(mark.int("type", 0)).ok().and_then(|i| kinds.get(i)).unwrap_or(&"player");
    let at = |key: &str| number(mark.get(key)).unwrap_or(0.0);
    map([
        ("type", s(format!("minecraft:{kind}"))),
        ("x", Nbt::Double(at("x"))),
        ("z", Nbt::Double(at("z"))),
        ("rotation", Nbt::Float(at("rot") as f32)),
    ])
}

fn pages(i: &mut Stack) -> Option<Nbt> {
    let pages = elements(i.tag.remove("pages").as_ref()).unwrap_or_default();
    let filtered = match i.tag.remove("filtered_pages") {
        Some(Nbt::Compound(f)) => f,
        _ => Map::new(),
    };
    let page = |(n, p): (usize, &Nbt)| filterable(text(Some(p)).unwrap_or_default(), filtered.text(&n.to_string()));
    (!pages.is_empty()).then(|| Nbt::List(pages.iter().enumerate().map(page).collect()))
}

fn filterable(raw: &str, filtered: Option<&str>) -> Nbt {
    let mut out = Map::from([("raw".to_string(), s(raw))]);
    if let Some(f) = filtered {
        out.put("filtered", s(f));
    }
    Nbt::Compound(out)
}

/// `fixFireworkExplosion`.
fn explosion(e: Nbt) -> Nbt {
    let Nbt::Compound(mut e) = e else { return e };
    let shape = match e.int("Type", 0) {
        1 => "large_ball",
        2 => "star",
        3 => "creeper",
        4 => "burst",
        _ => "small_ball",
    };
    e.remove("Type");
    e.put("shape", s(shape));
    for (from, to) in
        [("Colors", "colors"), ("FadeColors", "fade_colors"), ("Trail", "has_trail"), ("Flicker", "has_twinkle")]
    {
        e.rename(from, to);
    }
    Nbt::Compound(e)
}

/// `ItemStackComponentizationFix.fixProfile`.
fn profile(owner: &Nbt) -> Nbt {
    let valid = |n: &str| n.encode_utf16().count() <= 16 && n.chars().all(|c| c > ' ' && c < '\u{7f}');
    let m = match owner {
        Nbt::String(name) if valid(name) => return map([("name", s(name))]),
        Nbt::Compound(m) => m,
        _ => return map([]),
    };
    let mut out = Map::new();
    let name = m.text("Name").unwrap_or_default();
    if valid(name) {
        out.put("name", s(name));
    }
    if let Some(id) = m.get("Id") {
        out.put("id", id.clone());
    }
    let mut properties = Vec::new();
    for (key, list) in m.compound("Properties").into_iter().flatten() {
        for p in elements(Some(list)).unwrap_or_default() {
            let Nbt::Compound(p) = p else { continue };
            let mut new = Map::from([("name".to_string(), s(key.as_str()))]);
            new.put("value", s(p.text("Value").unwrap_or_default()));
            if let Some(signature) = p.text("Signature") {
                new.put("signature", s(signature));
            }
            properties.push(Nbt::Compound(new));
        }
    }
    if !properties.is_empty() {
        out.put("properties", Nbt::List(properties));
    }
    Nbt::Compound(out)
}

/// `PlayerHeadBlockProfileFix`.
pub(super) fn head_profile(m: &mut Map) {
    let (owner, extra) = (m.remove("SkullOwner"), m.remove("ExtraType"));
    if let Some(owner) = owner.or(extra) {
        m.put("profile", profile(&owner));
    }
}

/// `ParticleUnflatteningFix` for the one saved particle. Its options are left out: they only show.
pub(super) fn cloud_particle(m: &mut Map) {
    if let Some(kind) = m.text("Particle").map(|p| namespaced(p.split(' ').next().unwrap_or(p))) {
        m.put("Particle", map([("type", s(kind))]));
    }
}

/// `LodestoneCompassComponentFix`, which here takes out what 24w10a wrote before `target`.
pub(super) fn lodestone(c: &mut Map) {
    rename_id(c, "minecraft:lodestone_target", &["minecraft:lodestone_tracker"]);
    if let Some(Nbt::Compound(mut l)) = c.remove("minecraft:lodestone_target") {
        if let (Some(pos), Some(dimension)) = (l.remove("pos"), l.remove("dimension")) {
            l.put("target", map([("pos", pos), ("dimension", dimension)]));
        }
        c.put("minecraft:lodestone_tracker", Nbt::Compound(l));
    }
}

/// `ItemStackCustomNameToOverrideComponentFix`.
pub(super) fn override_name(m: &mut Map) {
    let id = m.text("id").map(short).unwrap_or_default().to_string();
    let Some(c) = m.compound_mut("components") else { return };
    let Some(key) = c.text("minecraft:custom_name").and_then(translation) else { return };
    let map_name = |k: &str| {
        k.strip_prefix("filled_map.").is_some_and(|k| {
            matches!(
                k,
                "buried_treasure"
                    | "explorer_jungle"
                    | "explorer_swamp"
                    | "mansion"
                    | "monument"
                    | "trial_chambers"
                    | "village_desert"
                    | "village_plains"
                    | "village_savanna"
                    | "village_snowy"
                    | "village_taiga"
            )
        })
    };
    if (id == "white_banner" && key == OMINOUS) || (id == "filled_map" && map_name(&key)) {
        c.rename("minecraft:custom_name", "minecraft:item_name");
    }
}

const OMINOUS: &str = "block.minecraft.ominous_banner";

/// `BannerEntityCustomNameToOverrideComponentFix`.
pub(super) fn banner_override_name(m: &mut Map) {
    if m.text("CustomName").and_then(translation).as_deref() == Some(OMINOUS) {
        let name = m.remove("CustomName").expect("just read");
        let components = [("minecraft:item_name", name), ("minecraft:hide_additional_tooltip", map([]))];
        m.put("components", map(components));
    }
}

/// `TrialSpawnerConfigFix`.
pub(super) fn trial_config(m: &mut Map) {
    let mut config = Map::new();
    for key in [
        "spawn_range",
        "total_mobs",
        "simultaneous_mobs",
        "total_mobs_added_per_player",
        "simultaneous_mobs_added_per_player",
        "ticks_between_spawn",
        "spawn_potentials",
        "loot_tables_to_eject",
        "items_to_drop_when_ominous",
    ] {
        if let Some(v) = m.remove(key) {
            config.put(key, v);
        }
    }
    if !config.is_empty() {
        m.put("normal_config", Nbt::Compound(config));
    }
}

fn is_empty_stack(item: Option<&Map>) -> bool {
    item.is_none_or(|i| short(i.text("id").unwrap_or("air")) == "air" || i.int("count", 0) == 0)
}

/// `EmptyItemInVillagerTradeFix`.
pub(super) fn empty_trade(m: &mut Map) {
    if is_empty_stack(m.compound("buyB")) {
        m.remove("buyB");
    }
}

/// `RemoveEmptyItemInBrushableBlockFix`.
pub(super) fn empty_brushable(m: &mut Map) {
    if m.contains_key("item") && is_empty_stack(m.compound("item")) {
        m.remove("item");
    }
}

/// `AttributeModifierIdFix.fixModifiers`.
fn modifier_ids(list: &mut Vec<Nbt>) {
    let mut out: Vec<(String, Map)> = Vec::new();
    for v in std::mem::take(list) {
        let Nbt::Compound(mut m) = v else { continue };
        let parts: Vec<u32> =
            elements(m.get("uuid")).unwrap_or_default().iter().map(|n| whole(Some(n)).unwrap_or(0) as u32).collect();
        let uuid = <[u32; 4]>::try_from(parts).ok().map(|p| p.iter().fold(0u128, |a, n| a << 32 | *n as u128));
        let known = uuid.and_then(known_modifier);
        let named = match m.text("name").unwrap_or_default() {
            "Random spawn bonus" => Some("random_spawn_bonus"),
            "Random zombie-spawn bonus" => Some("zombie_random_spawn_bonus"),
            "Leader zombie bonus" => Some("leader_zombie_bonus"),
            "Zombie reinforcement callee charge" => Some("reinforcement_callee_charge"),
            "Zombie reinforcement caller charge" => Some("reinforcement_caller_charge"),
            _ => None,
        };
        let id = format!(
            "minecraft:{}",
            known.or(named).map_or_else(|| uuid.map_or("unknown".into(), hyphens), str::to_string)
        );
        let old = out.iter_mut().find(|(k, _)| *k == id);
        if let (None, Some(_), Some((_, old))) = (known, named, &old) {
            let amount = number(old.get("amount")).unwrap_or(0.0) + number(m.get("amount")).unwrap_or(0.0);
            let old = &mut out.iter_mut().find(|(k, _)| *k == id).expect("just found").1;
            old.put("amount", Nbt::Double(amount));
            continue;
        }
        m.drop_all(&["uuid", "name"]);
        m.put("id", s(id.clone()));
        match out.iter_mut().find(|(k, _)| *k == id) {
            Some((_, slot)) => *slot = m,
            None => out.push((id, m)),
        }
    }
    *list = out.into_iter().map(|(_, m)| Nbt::Compound(m)).collect();
}

fn known_modifier(uuid: u128) -> Option<&'static str> {
    static KNOWN: LazyLock<Vec<(u128, &'static str)>> = LazyLock::new(|| {
        let lines = include_str!("items.txt").lines().filter_map(|l| l.strip_prefix("modifier ")?.split_once(' '));
        lines.filter_map(|(uuid, name)| Some((parse_uuid(uuid)?, name))).collect()
    });
    KNOWN.iter().find(|(id, _)| *id == uuid).map(|(_, name)| *name)
}

fn hyphens(id: u128) -> String {
    let t = format!("{id:032x}");
    format!("{}-{}-{}-{}-{}", &t[..8], &t[8..12], &t[12..16], &t[16..20], &t[20..])
}

pub(super) fn modifier_component(c: &mut Map) {
    if let Some(l) = c.compound_mut("minecraft:attribute_modifiers").and_then(|a| a.list_mut("modifiers")) {
        modifier_ids(l);
    }
}

pub(super) fn modifier_entity(m: &mut Map) {
    m.each("Attributes", |a| {
        a.rename("Name", "id");
        a.rename("Base", "base");
        a.each("Modifiers", |x| {
            x.rename("UUID", "uuid");
            x.rename("Name", "name");
            x.rename("Amount", "amount");
            if x.contains_key("Operation") {
                let new = operation(x.int("Operation", 0)).unwrap_or("invalid");
                x.remove("Operation");
                x.put("operation", s(new));
            }
        });
        if let Some(l) = a.list_mut("Modifiers") {
            modifier_ids(l);
        }
        a.rename("Modifiers", "modifiers");
    });
    m.rename("Attributes", "attributes");
}

/// `JukeboxTicksSinceSongStartedFix`.
pub(super) fn jukebox_ticks(m: &mut Map) {
    let ticks = m.long("TickCount") - m.long("RecordStartTick");
    m.drop_all(&["IsPlaying", "TickCount", "RecordStartTick"]);
    if ticks > 0 {
        m.put("ticks_since_song_started", Nbt::Long(ticks));
    }
}

/// `OminousBannerRarityFix`.
fn ominous_rarity(c: &mut Map) {
    if c.text("minecraft:item_name").and_then(translation).as_deref() == Some(OMINOUS) {
        c.put("minecraft:item_name", s(translatable(OMINOUS)));
        c.put("minecraft:rarity", s("uncommon"));
    }
}

pub(super) fn ominous_rarity_item(m: &mut Map) {
    if m.text("id") == Some("minecraft:white_banner")
        && let Some(c) = m.compound_mut("components")
    {
        ominous_rarity(c);
    }
}

pub(super) fn ominous_rarity_block(m: &mut Map) {
    if let Some(c) = m.compound_mut("components") {
        ominous_rarity(c);
    }
}

/// `AttributeIdPrefixFix`.
fn bare_attribute(m: &mut Map, key: &str) {
    if let Some(id) = m.text(key) {
        let full = namespaced(id);
        let bare = ["generic.", "horse.", "player.", "zombie."].iter().find_map(|p| short(&full).strip_prefix(p));
        if let Some(bare) = bare.filter(|_| full.starts_with("minecraft:")) {
            m.put(key, s(format!("minecraft:{bare}")));
        }
    }
}

pub(super) fn attribute_prefix(m: &mut Map) {
    m.each("attributes", |a| bare_attribute(a, "id"));
}

pub(super) fn attribute_prefix_component(c: &mut Map) {
    if let Some(a) = c.compound_mut("minecraft:attribute_modifiers") {
        a.each("modifiers", |x| bare_attribute(x, "type"));
    }
}

/// `FoodToConsumableFix`.
pub(super) fn consumable(c: &mut Map) {
    let Some(food) = c.compound_mut("minecraft:food") else { return };
    let seconds = number(food.remove("eat_seconds").as_ref()).unwrap_or(1.6_f32 as f64) as f32;
    let effects = elements(food.remove("effects").as_ref()).unwrap_or_default().into_iter().map(|e| {
        let empty = Map::new();
        let e = if let Nbt::Compound(m) = &e { m } else { &empty };
        map([
            ("type", s("minecraft:apply_effects")),
            ("effects", Nbt::List(e.get("effect").cloned().into_iter().collect())),
            ("probability", Nbt::Float(number(e.get("probability")).unwrap_or(1.0) as f32)),
        ])
    });
    let effects = Nbt::List(effects.collect());
    let rest = food.remove("using_converts_to");
    if let Some(rest) = rest {
        c.put("minecraft:use_remainder", rest);
    }
    let consumable = [("consume_seconds", Nbt::Float(seconds)), ("on_consume_effects", effects)];
    c.put("minecraft:consumable", map(consumable));
}

/// `TrialSpawnerConfigInRegistryFix`.
pub(super) fn trial_registry(m: &mut Map) {
    static KNOWN: LazyLock<Vec<(&'static str, Map, [Map; 3])>> = LazyLock::new(|| {
        let lines: Vec<&str> = include_str!("trials.txt").lines().collect();
        let read = |t: &str| match from_snbt(t) {
            Ok(Nbt::Compound(m)) => m,
            _ => panic!("a bad trial spawner configuration"),
        };
        lines
            .chunks_exact(3)
            .map(|c| {
                let (normal, ominous) = (read(c[1]), read(c[2]));
                let mut merged = normal.clone();
                merged.extend(ominous.clone());
                let mut bare = merged.clone();
                for (key, default) in [
                    ("spawn_range", 4.0),
                    ("total_mobs", 6.0),
                    ("simultaneous_mobs", 2.0),
                    ("total_mobs_added_per_player", 2.0),
                    ("simultaneous_mobs_added_per_player", 1.0),
                    ("ticks_between_spawn", 40.0),
                ] {
                    if number(bare.get(key)) == Some(default) {
                        bare.remove(key);
                    }
                }
                (c[0], normal, [ominous, merged, bare])
            })
            .collect()
    });
    let (Some(normal), Some(ominous)) = (m.compound("normal_config"), m.compound("ominous_config")) else { return };
    let found = KNOWN.iter().find(|(_, n, o)| n == normal && o.contains(ominous)).map(|k| k.0);
    if let Some(name) = found {
        m.put("normal_config", s(format!("minecraft:{name}/normal")));
        m.put("ominous_config", s(format!("minecraft:{name}/ominous")));
    }
}

/// `FireResistantToDamageResistantComponentFix`.
pub(super) fn fire_resistant(c: &mut Map) {
    rename_id(c, "minecraft:fire_resistant", &["minecraft:damage_resistant"]);
    if c.remove("minecraft:fire_resistant").is_some() {
        c.put("minecraft:damage_resistant", map([("types", s("#minecraft:is_fire"))]));
    }
}

/// `BoatSplitFix`.
pub(super) fn boat_split(m: &mut Map) {
    let chest = if m.text("id").map(short) == Some("chest_boat") { "_chest" } else { "" };
    let kind = match m.text("Type").unwrap_or("oak") {
        k @ ("spruce" | "birch" | "jungle" | "acacia" | "cherry" | "dark_oak" | "mangrove") => k,
        "bamboo" => "bamboo",
        _ => "oak",
    };
    let hull = if kind == "bamboo" { "raft" } else { "boat" };
    let id = format!("minecraft:{kind}{chest}_{hull}");
    m.remove("Type");
    m.put("id", s(id));
}

/// `LockComponentPredicateFix.fixLock`: the name as JSON text, as `V4290` never turns it into NBT.
fn lock(v: Nbt) -> Option<Nbt> {
    let Nbt::String(name) = v else { return None };
    if name.is_empty() {
        return None;
    }
    let quoted = format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""));
    Some(map([("components", map([("minecraft:custom_name", s(quoted))]))]))
}

pub(super) fn lock_component(c: &mut Map) {
    if let Some(new) = c.remove("minecraft:lock").and_then(lock) {
        c.put("minecraft:lock", new);
    }
}

pub(super) fn lock_block(m: &mut Map) {
    if let Some(new) = m.remove("Lock").and_then(lock) {
        m.put("lock", new);
    }
}

/// `InvalidLockComponentFix.isBrokenLock`: a lock on the empty name.
fn broken_lock(m: &mut Map, key: &str) {
    let only = |m: &Map, k: &str| m.len() == 1 && m.contains_key(k);
    let broken = m
        .compound(key)
        .filter(|l| only(l, "components"))
        .and_then(|l| l.compound("components"))
        .is_some_and(|c| only(c, "minecraft:custom_name") && c.text("minecraft:custom_name") == Some("\"\""));
    if broken {
        m.remove(key);
    }
}

pub(super) fn broken_lock_block(m: &mut Map) {
    broken_lock(m, "lock");
}

pub(super) fn broken_lock_component(c: &mut Map) {
    broken_lock(c, "minecraft:lock");
}

pub(super) fn salmon_size(m: &mut Map) {
    if m.text("type") != Some("large") {
        m.put("type", s("medium"));
    }
}

pub(super) fn tnt_minecart_fuse(m: &mut Map) {
    m.rename("TNTFuse", "fuse");
}

pub(super) fn equippable_asset(c: &mut Map) {
    if let Some(e) = c.compound_mut("minecraft:equippable") {
        e.rename("model", "asset_id");
    }
}

/// `CustomModelDataExpandFix`.
pub(super) fn model_data(c: &mut Map) {
    if let Some(v) = c.remove("minecraft:custom_model_data") {
        let value = Nbt::Float(number(Some(&v)).unwrap_or(0.0) as f32);
        c.put("minecraft:custom_model_data", map([("floats", Nbt::List(vec![value]))]));
    }
}

/// `BlockEntityFurnaceBurnTimeFix`.
pub(super) fn furnace_times(m: &mut Map) {
    m.rename("CookTime", "cooking_time_spent");
    m.rename("CookTimeTotal", "cooking_total_time");
    m.rename("BurnTime", "lit_time_remaining");
    if let Some(t) = m.get("lit_time_remaining").cloned() {
        m.put("lit_total_time", t);
    }
}

/// `EntityAttributeBaseValueFix` for the follow ranges of 1.21.4.
pub(super) fn follow_ranges(m: &mut Map) {
    let (from, to) = match m.text("id").map(short) {
        Some("villager" | "bee" | "allay") => (48.0, 16.0),
        Some("llama") => (40.0, 16.0),
        Some("piglin_brute") => (16.0, 12.0),
        Some("warden") => (16.0, 24.0),
        _ => return,
    };
    m.each("attributes", |a| {
        if a.text("id").map(short) == Some("follow_range") {
            let base = number(a.get("base")).unwrap_or(0.0);
            a.put("base", Nbt::Double(if base == from { to } else { base }));
        }
    });
}

/// `LegacyHoverEventFix`: an event with the old `value`.
pub(super) fn old_hover(v: &mut Nbt) {
    let Nbt::Compound(m) = v else { return };
    let Some(Nbt::Compound(hover)) = m.get_mut("hoverEvent") else { return };
    if !hover.contains_key("value") {
        return;
    }
    if hover.text("action") == Some("show_text") {
        hover.rename("value", "contents");
    } else {
        let told = format!("Legacy hoverEvent: {}", json::stable(&json::from_nbt(&Nbt::Compound(hover.clone()))));
        *hover =
            Map::from([("action".to_string(), s("show_text")), ("contents".to_string(), map([("text", s(told))]))]);
    }
}

/// `TextComponentStringifiedFlagsFix`.
pub(super) fn text_flags(v: &mut Nbt) {
    let Nbt::Compound(m) = v else { return };
    for key in ["bold", "italic", "underlined", "strikethrough", "obfuscated"] {
        if let Some(on) = m.text(key).map(|t| t.eq_ignore_ascii_case("true")) {
            m.put(key, flag(on));
        }
    }
}

/// `TextComponentHoverAndClickEventFix`.
pub(super) fn text_events(v: &mut Nbt) {
    let Nbt::Compound(m) = v else { return };
    if let Some(Nbt::Compound(mut hover)) = m.remove("hoverEvent") {
        let action = hover.text("action").unwrap_or_default().to_string();
        if action == "show_text" {
            hover.rename("contents", "value");
        } else if action == "show_item" || action == "show_entity" {
            let contents = match hover.remove("contents") {
                Some(Nbt::Compound(c)) => c,
                _ => Map::new(),
            };
            let fields: &[(&str, &str)] = if action == "show_item" {
                &[("id", "id"), ("count", "count"), ("components", "components")]
            } else {
                &[("id", "uuid"), ("type", "id"), ("name", "name")]
            };
            for (from, to) in fields {
                if let Some(v) = contents.get(*from) {
                    hover.put(to, v.clone());
                }
            }
        }
        m.put("hover_event", Nbt::Compound(hover));
    }
    if let Some(Nbt::Compound(mut click)) = m.remove("clickEvent") {
        let value = click.text("value").unwrap_or_default().to_string();
        let chat = value.chars().all(|c| c != '\u{a7}' && c >= ' ' && c != '\u{7f}');
        let web = value
            .split_once("://")
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"));
        let keep = match click.text("action").unwrap_or_default() {
            "open_url" => {
                click.rename("value", "url");
                web
            }
            "open_file" => {
                click.rename("value", "path");
                true
            }
            "run_command" | "suggest_command" => {
                click.rename("value", "command");
                chat
            }
            "change_page" => {
                let page = whole(click.get("value")).map(|n| n as i32).or_else(|| value.parse().ok());
                click.remove("value");
                click.put("page", Nbt::Int(page.unwrap_or(1).max(1)));
                page.is_some()
            }
            _ => true,
        };
        if keep {
            m.put("click_event", Nbt::Compound(click));
        }
    }
}

/// `DropChancesFormatFix`.
pub(super) fn drop_chances(m: &mut Map) {
    let mut out = Map::new();
    for (key, slots) in [
        ("ArmorDropChances", &["feet", "legs", "chest", "head"][..]),
        ("HandDropChances", &["mainhand", "offhand"][..]),
    ] {
        let chances = elements(m.remove(key).as_ref()).unwrap_or_default();
        for (slot, chance) in slots.iter().zip(chances) {
            let chance = number(Some(&chance)).unwrap_or(0.085_f32 as f64) as f32;
            if chance != 0.085 {
                out.put(slot, Nbt::Float(chance));
            }
        }
    }
    if let Some(body) = number(m.remove("body_armor_drop_chance").as_ref()).map(|b| b as f32).filter(|b| *b != 0.085) {
        out.put("body", Nbt::Float(body));
    }
    if !out.is_empty() {
        m.put("drop_chances", Nbt::Compound(out));
    }
}

/// `LegacyBlockPropertyRenameAndFix`.
fn rename_property(m: &mut Map, block: &str, from: &str, to: &str, value: fn(&str) -> &str) {
    if m.text("Name").map(short) == Some(block)
        && let Some(p) = m.compound_mut("Properties")
        && let Some(v) = p.remove(from)
    {
        let new = value(text(Some(&v)).unwrap_or_default()).to_string();
        p.put(to, s(new));
    }
}

pub(super) fn creaking_heart(m: &mut Map) {
    let state = |v: &str| if v == "true" { "awake" } else { "uprooted" };
    rename_property(m, "creaking_heart", "active", "creaking_heart_state", state);
}

pub(super) fn test_block(m: &mut Map) {
    rename_property(m, "test_block", "test_block_mode", "mode", |v| v);
}

pub(super) fn cloud_duration(m: &mut Map) {
    m.put("potion_duration_scale", Nbt::Float(0.25));
}

/// `EntitySpawnerItemVariantComponentFix`.
pub(super) fn bucket_variants(m: &mut Map) {
    let id = m.text("id").map(short).unwrap_or_default().to_string();
    let Some(c) = m.compound_mut("components") else { return };
    if id == "painting" {
        if c.compound("minecraft:entity_data").and_then(|e| e.text("id")) != Some("minecraft:painting") {
            return;
        }
        let Some(Nbt::Compound(mut data)) = c.remove("minecraft:entity_data") else { return };
        let variant = data.remove("variant");
        if data.keys().any(|k| k != "id") {
            c.put("minecraft:entity_data", Nbt::Compound(data));
        }
        if let Some(variant) = variant {
            c.put("minecraft:painting/variant", variant);
        }
        return;
    }
    let Some(data) = c.compound_mut("minecraft:bucket_entity_data") else { return };
    match id.as_str() {
        "salmon_bucket" => {
            if let Some(size) = data.remove("type") {
                c.put("minecraft:salmon/size", size);
            }
        }
        "axolotl_bucket" if data.has_number("Variant") => {
            let variant = match data.int("Variant", 0) {
                1 => "wild",
                2 => "gold",
                3 => "cyan",
                4 => "blue",
                _ => "lucy",
            };
            data.remove("Variant");
            c.put("minecraft:axolotl/variant", s(variant));
        }
        "tropical_fish_bucket" if data.has_number("BucketVariantTag") => {
            let packed = data.int("BucketVariantTag", 0);
            data.remove("BucketVariantTag");
            let pattern = match packed & 65535 {
                1 => "flopper",
                256 => "sunstreak",
                257 => "stripey",
                512 => "snooper",
                513 => "glitter",
                768 => "dasher",
                769 => "blockfish",
                1024 => "brinely",
                1025 => "betty",
                1280 => "spotty",
                1281 => "clayfish",
                _ => "kob",
            };
            c.put("minecraft:tropical_fish/pattern", s(pattern));
            c.put("minecraft:tropical_fish/base_color", s(dye(packed >> 16 & 255)));
            c.put("minecraft:tropical_fish/pattern_color", s(dye(packed >> 24 & 255)));
        }
        _ => {}
    }
}

/// `SaddleEquipmentSlotFix`.
pub(super) fn saddle(m: &mut Map) {
    if let Some(item) = m.remove("SaddleItem") {
        m.put("saddle", item);
        saddle_drops(m);
    }
}

pub(super) fn saddle_flag(m: &mut Map) {
    let saddled = m.yes("Saddle");
    m.remove("Saddle");
    if saddled {
        m.put("saddle", map([("id", s("minecraft:saddle")), ("count", Nbt::Int(1))]));
        saddle_drops(m);
    }
}

fn saddle_drops(m: &mut Map) {
    if m.compound("drop_chances").is_none() {
        m.put("drop_chances", map([]));
    }
    m.compound_mut("drop_chances").expect("just made").put("saddle", Nbt::Float(2.0));
}

/// `EquipmentFormatFix`.
pub(super) fn equipment(m: &mut Map) {
    let mut out = Map::new();
    for (key, slots) in
        [("ArmorItems", &["feet", "legs", "chest", "head"][..]), ("HandItems", &["mainhand", "offhand"][..])]
    {
        for (slot, item) in slots.iter().zip(elements(m.remove(key).as_ref()).unwrap_or_default()) {
            if matches!(&item, Nbt::Compound(i) if i.contains_key("id")) {
                out.put(slot, item);
            }
        }
    }
    for (key, slot) in [("body_armor_item", "body"), ("saddle", "saddle")] {
        if let Some(item) = m.remove(key) {
            out.put(slot, item);
        }
    }
    if !out.is_empty() {
        m.put("equipment", Nbt::Compound(out));
    }
}

/// `EntityFallDistanceFloatToDoubleFix`.
pub(super) fn fall_distance(m: &mut Map) {
    if let Some(v) = m.remove("FallDistance") {
        m.put("fall_distance", Nbt::Double(number(Some(&v)).unwrap_or(0.0) as f32 as f64));
    }
}

/// `ThrownPotionSplitFix`.
pub(super) fn potion_split(m: &mut Map) {
    let lingering = m.compound("Item").and_then(|i| i.text("id")).map(short) == Some("lingering_potion");
    m.put("id", s(if lingering { "minecraft:lingering_potion" } else { "minecraft:splash_potion" }));
}

/// `TooltipDisplayComponentFix`.
pub(super) fn tooltips(c: &mut Map) {
    let mut hidden: Vec<String> = Vec::new();
    for key in ["minecraft:can_place_on", "minecraft:can_break"] {
        let Some(p) = c.compound(key) else { continue };
        let Some(list) = p.get("predicates").cloned() else { continue };
        if p.has_number("show_in_tooltip") && !p.yes("show_in_tooltip") {
            hidden.push(key.into());
        }
        c.put(key, list);
    }
    for (key, inner) in [
        ("minecraft:trim", None),
        ("minecraft:unbreakable", None),
        ("minecraft:dyed_color", Some("rgb")),
        ("minecraft:attribute_modifiers", Some("modifiers")),
        ("minecraft:enchantments", Some("levels")),
        ("minecraft:stored_enchantments", Some("levels")),
        ("minecraft:jukebox_playable", Some("song")),
    ] {
        let Some(v) = c.compound_mut(key) else { continue };
        if v.has_number("show_in_tooltip") && !v.yes("show_in_tooltip") {
            hidden.push(key.into());
        }
        v.remove("show_in_tooltip");
        if let Some(inside) = inner.and_then(|k| v.remove(k)) {
            c.put(key, inside);
        }
    }
    let all = c.remove("minecraft:hide_tooltip").is_some();
    if c.remove("minecraft:hide_additional_tooltip").is_some() {
        for key in [
            "banner_patterns",
            "bees",
            "block_entity_data",
            "block_state",
            "bundle_contents",
            "charged_projectiles",
            "container",
            "container_loot",
            "firework_explosion",
            "fireworks",
            "instrument",
            "map_id",
            "painting/variant",
            "pot_decorations",
            "potion_contents",
            "tropical_fish/pattern",
            "written_book_content",
        ] {
            let key = format!("minecraft:{key}");
            if c.contains_key(&key) {
                hidden.push(key);
            }
        }
    }
    if all || !hidden.is_empty() {
        // The game writes them in the order of a hash set, which carries no meaning.
        hidden.sort();
        let hidden = Nbt::List(hidden.into_iter().map(s).collect());
        c.put("minecraft:tooltip_display", map([("hide_tooltip", flag(all)), ("hidden_components", hidden)]));
    }
}

/// `InlineBlockPosFormatFix`.
pub(super) fn inline_positions(m: &mut Map) {
    inline_pos(m, ["SleepingX", "SleepingY", "SleepingZ"], "sleeping_pos");
    match m.text("id").map(short).unwrap_or_default() {
        "vex" => {
            m.rename("LifeTicks", "life_ticks");
            inline_pos(m, ["BoundX", "BoundY", "BoundZ"], "bound_pos");
        }
        "phantom" => {
            m.rename("Size", "size");
            inline_pos(m, ["AX", "AY", "AZ"], "anchor_pos");
        }
        "turtle" => {
            m.drop_all(&["TravelPosX", "TravelPosY", "TravelPosZ"]);
            inline_pos(m, ["HomePosX", "HomePosY", "HomePosZ"], "home_pos");
            m.rename("HasEgg", "has_egg");
        }
        "item_frame" | "glow_item_frame" | "painting" | "leash_knot" => {
            inline_pos(m, ["TileX", "TileY", "TileZ"], "block_pos");
        }
        _ => {}
    }
}

/// The particle of a cloud, called `Particle` before `V4420`.
pub(super) fn cloud_custom_particle(m: &mut Map) {
    m.rename("Particle", "custom_particle");
}

/// `AddFieldFix`: every waypoint icon has a style.
pub(super) fn waypoint_style(m: &mut Map) {
    if let Some(icon) = m.compound_mut("locator_bar_icon")
        && !icon.contains_key("style")
    {
        icon.put("style", s("minecraft:default"));
    }
}

/// `CopperGolemWeatherStateFix`.
pub(super) fn golem_weather(m: &mut Map) {
    if m.contains_key("weather_state") {
        let state = match m.int("weather_state", 0) {
            1 => "exposed",
            2 => "weathered",
            3 => "oxidized",
            _ => "unaffected",
        };
        m.put("weather_state", s(state));
    }
}

/// `TridentAnimationFix`.
pub(super) fn trident_animation(c: &mut Map) {
    if let Some(v) = c.compound_mut("minecraft:consumable")
        && v.text("animation") == Some("spear")
    {
        v.put("animation", s("trident"));
    }
}

pub(super) fn villager_finalized(m: &mut Map) {
    m.put("VillagerDataFinalized", flag(true));
}

/// `RenameNameplateToNameTagFix`.
fn name_tag_distance(m: &mut Map, key: &str) {
    if m.text(key).map(short) == Some("nameplate_distance") {
        m.put(key, s("minecraft:name_tag_distance"));
    }
}

pub(super) fn name_tag(m: &mut Map) {
    m.each("attributes", |a| name_tag_distance(a, "id"));
}

pub(super) fn name_tag_component(c: &mut Map) {
    c.each("minecraft:attribute_modifiers", |a| name_tag_distance(a, "type"));
}

pub(super) fn bed_item(c: &mut Map) {
    drop_block_entity(c, "minecraft:block_entity_data", &["bed"]);
}

pub(super) fn bed_falling(m: &mut Map) {
    drop_block_entity(m, "TileEntityData", &["bed"]);
}

/// `PotDecorationsComponentUnflatteningFix.unpackList`.
fn pot_sides(m: &mut Map, key: &str, or_empty: bool) {
    let list = match m.get(key) {
        Some(v) => elements(Some(v)),
        None if or_empty => Some(Vec::new()),
        None => None,
    };
    let Some(list) = list else { return };
    let ids: Vec<&str> = (0..4).map(|i| text(list.get(i)).unwrap_or("minecraft:brick")).collect();
    if ids.contains(&"") {
        return;
    }
    let sides = ["back", "left", "right", "front"].into_iter().zip(ids);
    let sides: Map = sides.map(|(side, id)| (side.to_string(), map([("id", s(id))]))).collect();
    m.put(key, Nbt::Compound(sides));
}

pub(super) fn pot_component(c: &mut Map) {
    pot_sides(c, "minecraft:pot_decorations", false);
}

pub(super) fn pot_block(m: &mut Map) {
    pot_sides(m, "sherds", true);
}

pub(super) fn sign_operator(m: &mut Map) {
    m.put("allow_op_features", flag(true));
}

/// `BlockStateFieldNamesFix`.
pub(super) fn state_fields(m: &mut Map) {
    m.rename("Name", "id");
    m.rename("Properties", "properties");
}

/// `ExtraDataFixUtils.fixComponentsIds`: `from` becomes each of `to` among the components an item
/// lacks (`!id`) and those its tooltip hides.
fn rename_id(c: &mut Map, from: &str, to: &[&str]) {
    if let Some(v) = c.remove(&format!("!{from}")) {
        for id in to {
            c.put(&format!("!{id}"), v.clone());
        }
    }
    let hidden = c.compound_mut("minecraft:tooltip_display").and_then(|t| t.list_mut("hidden_components"));
    if let Some(hidden) = hidden
        && let Some(at) = hidden.iter().position(|id| text(Some(id)).map(namespaced).as_deref() == Some(from))
    {
        hidden.splice(at..=at, to.iter().map(|id| s(*id)));
    }
}

/// `SwingAnimationComponentSplitFix`.
pub(super) fn swing_animation(c: &mut Map) {
    let to = ["minecraft:attack_animation", "minecraft:interact_animation"];
    rename_id(c, "minecraft:swing_animation", &to);
    if let Some(v) = c.remove("minecraft:swing_animation") {
        for id in to {
            c.put(id, v.clone());
        }
    }
}

/// `ExtraDataFixUtils.getPlainTranslationKey`.
fn is_named(c: &Map, key: &str) -> bool {
    c.compound("minecraft:item_name").is_some_and(|n| n.len() == 1 && n.text("translate") == Some(key))
}

/// `ExplorerMapItemFix`.
pub(super) fn explorer_map(m: &mut Map) {
    if m.text("id") != Some("minecraft:filled_map") {
        return;
    }
    let Some(c) = m.compound_mut("components") else { return };
    let mark = c.compound("minecraft:map_decorations").and_then(|d| d.compound("+")).and_then(|d| d.text("type"));
    let (item, name) = match mark.map(short).unwrap_or_default() {
        "mansion" => ("woodland_explorer_map", "mansion"),
        "monument" => ("ocean_explorer_map", "monument"),
        "trial_chambers" => ("trial_explorer_map", "trial_chambers"),
        "jungle_temple" => ("jungle_explorer_map", "explorer_jungle"),
        "swamp_hut" => ("swamp_explorer_map", "explorer_swamp"),
        "village_desert" => ("desert_village_map", "village_desert"),
        "village_plains" => ("plains_village_map", "village_plains"),
        "village_savanna" => ("savanna_village_map", "village_savanna"),
        "village_snowy" => ("snowy_village_map", "village_snowy"),
        "village_taiga" => ("taiga_village_map", "village_taiga"),
        "red_x" => ("buried_treasure_map", "buried_treasure"),
        _ => return,
    };
    if is_named(c, &format!("filled_map.{name}")) {
        c.remove("minecraft:item_name");
    }
    m.put("id", s(format!("minecraft:{item}")));
}

/// `RemoveDataComponentFix` and `RemoveBlockTransformerComponentFix`.
pub(super) fn map_colour(c: &mut Map) {
    rename_id(c, "minecraft:map_color", &[]);
    c.remove("minecraft:map_color");
}

pub(super) fn block_transformer(c: &mut Map) {
    c.remove("minecraft:block_transformer");
}

/// `UnfilledBuriedTreasureMapFix`.
pub(super) fn treasure_map(m: &mut Map) {
    if m.text("id") == Some("minecraft:map")
        && let Some(c) = m.compound_mut("components")
        && is_named(c, "filled_map.buried_treasure")
    {
        c.put("minecraft:item_name", map([("translate", s("item.minecraft.buried_treasure_map"))]));
    }
}

/// `DefaultComponentSoundRemainderFix`: the sounds these components no longer take for granted.
pub(super) fn default_sounds(c: &mut Map) {
    for (component, sound, or) in [
        ("minecraft:equippable", "equip_sound", "minecraft:item.armor.equip_generic"),
        ("minecraft:equippable", "shearing_sound", "minecraft:item.shears.snip"),
        ("minecraft:consumable", "sound", "minecraft:entity.generic.eat"),
    ] {
        if let Some(m) = c.compound_mut(component)
            && !m.contains_key(sound)
        {
            m.put(sound, s(or));
        }
    }
}

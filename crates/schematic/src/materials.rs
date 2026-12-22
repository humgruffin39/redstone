//! What a build takes: the items to place, what goes in its containers, and the tools.

use crate::compare::{Held, held, items};
use crate::{get, list, text};
use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::role::is_unbuilt;
use rdk_core::{BlockState, Pos, Volume, full_name};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// How a block is made by hand: an item placed, perhaps several times in the same place, then
/// other items used on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    /// The item placed, and how many times: twice for a double slab. `None` when the block comes
    /// with another, as the upper half of a door does.
    pub item: Option<(String, u32)>,
    /// The block the item places, when it is not the block itself.
    pub first: Option<BlockState>,
    /// The items then used on it, with how many times.
    pub then: Vec<(String, u32)>,
    /// Whether a water bucket is emptied into it.
    pub water: bool,
    /// Whether survival has no way of getting the block.
    pub unobtainable: bool,
    /// What the hands cannot do, or what to know.
    pub note: Option<String>,
}

/// Blocks that survival has no way of getting or moving.
const UNOBTAINABLE: &[&str] = &[
    "bedrock", "barrier", "light", "command_block", "chain_command_block", "repeating_command_block", "structure_block",
    "structure_void", "jigsaw", "test_block", "test_instance_block", "end_portal_frame", "end_portal", "end_gateway",
    "spawner", "trial_spawner", "vault", "reinforced_deepslate", "budding_amethyst", "frosted_ice", "petrified_oak_slab",
    "suspicious_sand", "suspicious_gravel",
];

/// What to right-click a placed block with, by the block it becomes: `(result, placed, item)`.
const WORKED: &[(&str, &str, &str)] = &[
    ("farmland", "dirt", "iron_hoe"),
    ("dirt_path", "dirt", "iron_shovel"),
    ("water_cauldron", "cauldron", "water_bucket"),
    ("lava_cauldron", "cauldron", "lava_bucket"),
    ("powder_snow_cauldron", "cauldron", "powder_snow_bucket"),
    ("candle_cake", "cake", "candle"),
];

/// Plants whose grown or lower part has no item of its own.
const PLANTS: &[(&str, &str)] = &[
    ("kelp_plant", "kelp"),
    ("weeping_vines_plant", "weeping_vines"),
    ("twisting_vines_plant", "twisting_vines"),
    ("cave_vines_plant", "glow_berries"),
    ("cave_vines", "glow_berries"),
    ("bamboo_sapling", "bamboo"),
    ("tall_seagrass", "seagrass"),
    ("attached_melon_stem", "melon_seeds"),
    ("attached_pumpkin_stem", "pumpkin_seeds"),
];

/// Properties that count how many of the item went into the one place.
const COUNTS: &[&str] = &["candles", "pickles", "eggs", "layers", "flower_amount", "segment_amount"];

/// Whether an item is used and kept.
pub fn is_tool(item: &str) -> bool {
    let id = item.trim_start_matches("minecraft:");
    id == "flint_and_steel" || ["_hoe", "_shovel", "_axe"].iter().any(|t| id.ends_with(t))
}

/// Whether an entity was only passing when the build was saved: something dropped, falling or shot,
/// which nobody puts there.
pub fn in_flight(entity: &str) -> bool {
    let id = entity.trim_start_matches("minecraft:");
    const PASSING: &[&str] = &[
        "item", "experience_orb", "falling_block", "tnt", "snowball", "egg", "ender_pearl", "trident", "potion",
        "splash_potion", "lingering_potion", "experience_bottle", "eye_of_ender", "firework_rocket", "wind_charge",
        "breeze_wind_charge", "fishing_bobber", "lightning_bolt", "area_effect_cloud",
    ];
    PASSING.contains(&id) || id.ends_with("arrow") || id.ends_with("fireball")
}

/// How the block `s` is made. `data` tells which item places it.
pub fn recipe(data: &GameData, s: &BlockState) -> Recipe {
    let id = s.short_name();
    let mut r = Recipe::default();
    let with_other = s.get("half") == Some("upper") || s.get("part") == Some("head");
    if is_unbuilt(s) || with_other {
        // An upper half in water is watered by itself.
        r.water = with_other && s.get("waterlogged") == Some("true");
        return r;
    }
    if UNOBTAINABLE.contains(&id) || id.starts_with("infested_") {
        r.unobtainable = true;
        r.note = Some(format!("{id} cannot be had in survival"));
    }
    match id {
        "water" => return Recipe { water: true, ..r },
        "bubble_column" => return Recipe { water: true, note: Some("a water source over the block that bubbles".into()), ..r },
        "lava" => return Recipe { item: Some((full_name("lava_bucket"), 1)), ..r },
        "fire" | "soul_fire" => {
            r.then.push((full_name("flint_and_steel"), 1));
            return r;
        }
        "nether_portal" => {
            r.note = Some("light the frame from inside".into());
            return r;
        }
        _ => {}
    }
    r.water = s.get("waterlogged") == Some("true");
    let block = data.block(&s.name);
    let one = |id: &str| Some((full_name(id), 1));
    if let Some(plant) = id.strip_prefix("potted_") {
        r.item = one("flower_pot");
        r.first = Some(BlockState::new("flower_pot"));
        // The potted azaleas are named after their bushes.
        r.then.push((full_name(plant.strip_suffix("_bush").filter(|p| p.ends_with("azalea")).unwrap_or(plant)), 1));
        return r;
    }
    if let Some(candle) = id.strip_suffix("_cake").filter(|c| c.ends_with("candle") && *c != "candle") {
        r.item = one("cake");
        r.first = Some(BlockState::new("cake"));
        r.then.push((full_name(candle), 1));
        lit(s, &mut r);
        return r;
    }
    if let Some((_, first, item)) = WORKED.iter().find(|w| w.0 == id) {
        r.item = one(first);
        r.first = Some(BlockState::new(first));
        r.then.push((full_name(item), 1));
        let level = s.get("level").and_then(|l| l.parse::<u32>().ok()).unwrap_or(3);
        if id == "water_cauldron" && level < 3 {
            r.then.push((full_name("glass_bottle"), 3 - level));
        } else if level < 3 {
            r.note = Some(format!("{id} fills to level {level} by itself, in snow"));
        }
        lit(s, &mut r);
        return r;
    }
    // Water plants go into water that is there.
    r.water |= matches!(id, "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass");
    if let Some((_, item)) = PLANTS.iter().find(|p| p.0 == id) {
        r.item = one(item);
        // The end of a plant becomes its body once more grows or is put on it.
        r.first = id.strip_suffix("_plant").map(BlockState::new);
        if id == "tall_seagrass" || id.starts_with("attached_") {
            r.note = Some(format!("{id} grows from {item}"));
        }
        return r;
    }
    let count = COUNTS.iter().find_map(|k| s.get(k)).and_then(|n| n.parse().ok());
    let faces = ["north", "east", "south", "west", "up", "down"].iter().filter(|d| s.get(d) == Some("true")).count();
    let count = match count {
        Some(n) => n,
        None if s.get("type") == Some("double") && id.ends_with("_slab") => 2,
        None if block.is_some_and(|b| b.is_a("MultifaceBlock") || b.is_a("VineBlock")) => faces.max(1) as u32,
        None => 1,
    };
    match block.map(|b| b.item.as_str()).filter(|i| *i != "minecraft:air" && !i.is_empty()) {
        Some(item) => r.item = Some((item.to_string(), count)),
        None if block.is_none() => r.note = Some(format!("{id} is not a block of this game")),
        None => r.note = Some(format!("{id} has no item that places it")),
    }
    if id == "chorus_plant" {
        r.note = Some("chorus_plant grows from a chorus_flower".into());
    }
    if id == "frogspawn" {
        r.note = Some("frogspawn is laid by frogs".into());
    }
    if id == "respawn_anchor"
        && let Some(n) = s.get("charges").and_then(|n| n.parse().ok()).filter(|&n| n > 0)
    {
        r.then.push((full_name("glowstone"), n));
    }
    if id == "end_portal_frame" && s.get("eye") == Some("true") {
        r.then.push((full_name("ender_eye"), 1));
    }
    if id == "composter" && s.get("level").is_some_and(|l| l != "0") {
        r.note = Some(format!("fill the composter to level {}", s.get("level").unwrap_or("0")));
    }
    lit(s, &mut r);
    r
}

/// Candles are lit by hand and campfires put out.
fn lit(s: &BlockState, r: &mut Recipe) {
    let id = s.short_name();
    if (id.ends_with("candle") || id.ends_with("candle_cake")) && s.get("lit") == Some("true") {
        r.then.push((full_name("flint_and_steel"), 1));
    }
    if id.ends_with("campfire") && s.get("lit") == Some("false") {
        r.then.push((full_name("iron_shovel"), 1));
    }
}

/// So many of one item.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Need {
    pub item: String,
    pub count: u64,
    pub max_stack: u32,
}

impl Need {
    pub fn stacks(&self) -> u64 {
        self.count.div_ceil(self.max_stack as u64)
    }

    fn amount(&self) -> String {
        let (full, rest) = (self.count / self.max_stack as u64, self.count % self.max_stack as u64);
        match (self.max_stack, full, rest) {
            (1, ..) | (_, 0, _) => String::new(),
            (_, n, 0) => format!("{n} st"),
            (_, n, r) => format!("{n} st + {r}"),
        }
    }
}

/// A hopper kept full so that it takes only one item: the item sorted out, and what fills the
/// other slots.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Filter {
    pub at: Pos,
    pub items: Vec<String>,
    pub filler: String,
}

/// Everything a build takes.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Materials {
    /// The items to place or use up, most first.
    pub blocks: Vec<Need>,
    /// The items to put into containers, frames and the like.
    pub contents: Vec<Need>,
    pub filters: Vec<Filter>,
    /// Items used and kept.
    pub tools: Vec<String>,
    /// Places a water bucket is emptied into; two buckets and a spring serve for all of them.
    pub water: usize,
    pub notes: Vec<String>,
}

/// The stacks a shulker box holds.
const BOX: u64 = 27;

impl Materials {
    /// How many stacks all of it makes.
    pub fn stacks(&self) -> u64 {
        self.blocks.iter().chain(&self.contents).map(Need::stacks).sum()
    }

    /// How many shulker boxes carry it.
    pub fn boxes(&self) -> u64 {
        self.stacks().div_ceil(BOX)
    }

    pub fn text(&self) -> String {
        let mut out = format!("{} stacks, {} shulker boxes\n", self.stacks(), self.boxes());
        for (title, needs) in [("to place", &self.blocks), ("to put inside", &self.contents)] {
            if needs.is_empty() {
                continue;
            }
            writeln!(out, "{title}:").unwrap();
            for n in needs {
                writeln!(out, "  {:6}  {:12} {}", n.count, n.amount(), n.item).unwrap();
            }
        }
        if self.water > 0 {
            writeln!(out, "water to pour: {} (two buckets and a 2x2 spring are enough)", self.water).unwrap();
        }
        if !self.tools.is_empty() {
            writeln!(out, "tools: {}", self.tools.join(", ")).unwrap();
        }
        let mut alike: BTreeMap<(&Vec<String>, &str), Vec<Pos>> = BTreeMap::new();
        for f in &self.filters {
            alike.entry((&f.items, &f.filler)).or_default().push(f.at);
        }
        for ((items, filler), at) in alike {
            let at = at.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
            writeln!(out, "filter for {}, filled up with {filler}, at {at}", items.join(" and ")).unwrap();
        }
        for n in &self.notes {
            writeln!(out, "note: {n}").unwrap();
        }
        out
    }
}

/// An item as a list names it: with the name it was given or its other components.
fn label(h: &Held) -> String {
    let id = h.item.trim_start_matches("minecraft:");
    let Some(Nbt::Compound(c)) = &h.components else { return id.to_string() };
    let mut out = id.to_string();
    let mut keys: Vec<&String> = c.keys().collect();
    keys.sort();
    for k in keys {
        match k.trim_start_matches("minecraft:") {
            "custom_name" => {
                let name = match &c[k] {
                    Nbt::String(s) => s.trim_matches('"').to_string(),
                    v => text(get(v, "text")).map_or_else(|| to_snbt(v), str::to_string),
                };
                write!(out, " named \"{name}\"").unwrap();
            }
            // What is inside is listed by itself.
            "container" | "bundle_contents" => {}
            short => write!(out, " with {short} {}", to_snbt(&c[k])).unwrap(),
        }
    }
    out
}

/// Counts a stack, and the stacks inside it if it is a box.
fn count(h: &Held, into: &mut BTreeMap<String, (u64, String)>) {
    into.entry(label(h)).or_insert_with(|| (0, h.item.clone())).0 += h.count.max(0) as u64;
    let Some(c) = &h.components else { return };
    for e in list(get(c, "minecraft:container")) {
        if let Some(inner) = get(e, "item").and_then(held) {
            count(&inner, into);
        }
    }
    for inner in list(get(c, "minecraft:bundle_contents")).iter().filter_map(held) {
        count(&inner, into);
    }
}

/// What an armour stand wears and holds, in the form of any version.
fn worn(tag: &Nbt) -> Vec<Held> {
    let mut out: Vec<Held> = ["ArmorItems", "HandItems"].iter().flat_map(|k| list(get(tag, k))).filter_map(held).collect();
    if let Some(Nbt::Compound(m)) = get(tag, "equipment") {
        out.extend(m.values().filter_map(held));
    }
    out
}

/// The filter a hopper's items make: all five slots taken, most of them by the same single item.
fn filter(at: Pos, inside: &[Held]) -> Option<Filter> {
    if inside.len() != 5 {
        return None;
    }
    let same = |h: &Held| inside.iter().filter(|o| label(o) == label(h) && o.count == h.count).count();
    let filler = inside.iter().max_by_key(|h| same(h)).filter(|h| same(h) >= 2 && same(h) < 5)?;
    let sorted: Vec<String> = inside
        .iter()
        .filter(|h| label(h) != label(filler))
        .map(|h| format!("{} {}", h.count, label(h)))
        .collect();
    (!sorted.is_empty()).then(|| Filter { at, items: sorted, filler: format!("{} {}", filler.count, label(filler)) })
}

/// Counts what `v` takes.
pub fn materials(v: &Volume, data: &GameData) -> Materials {
    let mut out = Materials::default();
    let mut blocks: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut inside: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut tools: BTreeSet<String> = BTreeSet::new();
    let mut notes: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |item: &str, n: u64| {
        let short = item.trim_start_matches("minecraft:").to_string();
        blocks.entry(short).or_insert_with(|| (0, item.to_string())).0 += n;
    };
    for (s, n) in v.counts() {
        let r = recipe(data, &s);
        if let Some((item, k)) = &r.item {
            add(item, *k as u64 * n as u64);
        }
        for (item, k) in &r.then {
            if is_tool(item) || item == "minecraft:glass_bottle" {
                tools.insert(item.trim_start_matches("minecraft:").to_string());
            } else {
                add(item, *k as u64 * n as u64);
            }
        }
        if r.water {
            out.water += n;
        }
        if let Some(note) = r.note {
            *notes.entry(note).or_default() += n;
        }
    }
    for (at, tag) in &v.block_entities {
        let held_items = items(tag);
        if v.try_get(*at).is_some_and(|s| s.is("hopper")) {
            out.filters.extend(filter(*at, &held_items));
        }
        let single = ["RecordItem", "Book", "item"].iter().filter_map(|k| get(tag, k).and_then(held));
        for h in held_items.into_iter().chain(single) {
            count(&h, &mut inside);
        }
        if let Some(table) = text(get(tag, "LootTable")) {
            *notes.entry(format!("a container still to be filled from {table}")).or_default() += 1;
        }
    }
    for e in v.entities.iter().filter(|e| !in_flight(&e.id)) {
        // A minecart or a frame is placed from an item of the same name.
        if data.item(&full_name(&e.id)).is_none() {
            *notes.entry(format!("entity {}", e.id)).or_default() += 1;
            continue;
        }
        add(&full_name(&e.id), 1);
        if let Some(tag) = &e.nbt {
            for h in items(tag).into_iter().chain(get(tag, "Item").and_then(held)).chain(worn(tag)) {
                count(&h, &mut inside);
            }
        }
    }
    let needs = |m: BTreeMap<String, (u64, String)>| {
        let max = |item: &str| data.item(item).map_or(64, |i| i.max_stack.max(1));
        let mut v: Vec<Need> =
            m.into_iter().map(|(name, (count, item))| Need { item: name, count, max_stack: max(&item) }).collect();
        v.sort_by_key(|n| std::cmp::Reverse(n.count));
        v
    };
    out.blocks = needs(blocks);
    out.contents = needs(inside);
    if out.water > 0 {
        tools.insert("water_bucket".into());
    }
    out.tools = tools.into_iter().collect();
    out.notes = notes.into_iter().map(|(n, k)| if k == 1 { n } else { format!("{n} (x{k})") }).collect();
    out
}


#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::Area;
    use rdk_core::nbt::from_snbt;

    fn data() -> GameData {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        GameData::from_json(&text).expect("game data")
    }

    fn row(blocks: &[&str]) -> Volume {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(blocks.len() as i32 - 1, 0, 0)));
        for (i, b) in blocks.iter().enumerate() {
            v.set(Pos::new(i as i32, 0, 0), BlockState::parse(b).unwrap());
        }
        v
    }

    fn placed(blocks: &[&str]) -> Vec<(String, u64)> {
        let mut n: Vec<_> = materials(&row(blocks), &data()).blocks.into_iter().map(|n| (n.item, n.count)).collect();
        n.sort();
        n
    }

    #[test]
    fn blocks_turn_into_the_items_that_place_them() {
        let got = placed(&[
            "oak_door[half=lower]",
            "oak_door[half=upper]",
            "red_bed[part=foot]",
            "red_bed[part=head]",
            "smooth_stone_slab[type=double]",
            "smooth_stone_slab[type=top]",
            "redstone_wire",
            "redstone_wall_torch",
            "potted_azalea_bush",
            "piston[extended=true,facing=up]",
            "piston_head[facing=up]",
            "candle[candles=3]",
            "water[level=0]",
            "water[level=4]",
            "lava[level=0]",
            "vine[east=true,north=true,south=false,up=false,west=false]",
            "farmland",
            "kelp_plant",
        ]);
        let want = [
            ("azalea", 1),
            ("candle", 3),
            ("dirt", 1),
            ("flower_pot", 1),
            ("kelp", 1),
            ("lava_bucket", 1),
            ("oak_door", 1),
            ("piston", 1),
            ("red_bed", 1),
            ("redstone", 1),
            ("redstone_torch", 1),
            ("smooth_stone_slab", 3),
            ("vine", 2),
        ];
        assert_eq!(got, want.map(|(i, n)| (i.to_string(), n)));
    }

    #[test]
    fn what_stacks_in_one_place_is_counted_by_the_piece() {
        let v = row(&[
            "sea_pickle[pickles=4,waterlogged=true]",
            "snow[layers=5]",
            "turtle_egg[eggs=2]",
            "pink_petals[flower_amount=3]",
            "glow_lichen[down=true,east=true,north=false,south=false,up=false,west=false]",
            "oak_slab[type=double,waterlogged=false]",
            "white_candle_cake[lit=true]",
            "respawn_anchor[charges=2]",
            "potted_cactus",
            "chest[waterlogged=true]",
            "kelp_plant",
            "sunflower[half=lower]",
        ]);
        let m = materials(&v, &data());
        let mut got: Vec<_> = m.blocks.iter().map(|n| (n.item.as_str(), n.count)).collect();
        got.sort();
        let want = [
            ("cactus", 1),
            ("cake", 1),
            ("chest", 1),
            ("flower_pot", 1),
            ("glow_lichen", 2),
            ("glowstone", 2),
            ("kelp", 1),
            ("oak_slab", 2),
            ("pink_petals", 3),
            ("respawn_anchor", 1),
            ("sea_pickle", 4),
            ("snow", 5),
            ("sunflower", 1),
            ("turtle_egg", 2),
            ("white_candle", 1),
        ];
        assert_eq!(got, want);
        // The pickles, the chest and the kelp are in water.
        assert_eq!(m.water, 3);
        assert_eq!(m.tools, ["flint_and_steel", "water_bucket"]);
    }

    #[test]
    fn what_is_done_to_a_block_once_it_stands_is_told() {
        let then = |t: &str| -> Vec<(String, u32)> { recipe(&data(), &BlockState::parse(t).unwrap()).then };
        let some = |i: &str, n: u32| vec![(full_name(i), n)];
        assert_eq!(then("respawn_anchor[charges=3]"), some("glowstone", 3));
        assert_eq!(then("respawn_anchor[charges=0]"), []);
        assert_eq!(then("end_portal_frame[eye=true,facing=north]"), some("ender_eye", 1));
        assert_eq!(then("campfire[facing=north,lit=false]"), some("iron_shovel", 1));
        assert_eq!(then("campfire[facing=north,lit=true]"), []);
        assert_eq!(then("water_cauldron[level=1]"), [some("water_bucket", 1), some("glass_bottle", 2)].concat());
        let water = |t: &str| recipe(&data(), &BlockState::parse(t).unwrap()).water;
        // The upper half of a plant or door in water is watered by itself.
        assert!(water("small_dripleaf[facing=north,half=upper,waterlogged=true]"));
        assert!(!water("small_dripleaf[facing=north,half=upper,waterlogged=false]"));
        assert!(water("kelp[age=3]") && water("seagrass") && !water("sugar_cane"));
    }

    #[test]
    fn entities_bring_what_they_hold() {
        let mut v = row(&["stone"]);
        for (id, tag) in [
            ("item_frame", r#"{Item:{id:"minecraft:clock",count:1}}"#),
            ("hopper_minecart", r#"{Items:[{Slot:0b,id:"minecraft:dirt",count:5}]}"#),
            ("armor_stand", r#"{equipment:{head:{id:"minecraft:iron_helmet",count:1}}}"#),
            ("villager", "{}"),
            ("arrow", "{}"),
            ("minecraft:item", r#"{Item:{id:"minecraft:gold_ingot",count:9}}"#),
        ] {
            let nbt = from_snbt(tag).ok();
            v.entities.push(rdk_core::Entity { id: id.into(), pos: [0.5, 1.0, 0.5], uuid: None, nbt });
        }
        let m = materials(&v, &data());
        let names = |n: &[Need]| {
            let mut v: Vec<_> = n.iter().map(|n| (n.item.clone(), n.count)).collect();
            v.sort();
            v
        };
        let own = |l: &[(&str, u64)]| l.iter().map(|(i, n)| (i.to_string(), *n)).collect::<Vec<_>>();
        let placed = [("armor_stand", 1), ("hopper_minecart", 1), ("item_frame", 1), ("stone", 1)];
        assert_eq!(names(&m.blocks), own(&placed));
        assert_eq!(names(&m.contents), own(&[("clock", 1), ("dirt", 5), ("iron_helmet", 1)]));
        assert_eq!(m.notes, ["entity villager"]);
    }

    /// Blocks no recipe, loot table or trade of the game gives.
    #[test]
    fn what_survival_does_not_give_is_told() {
        let d = data();
        for id in ["bedrock", "suspicious_sand", "reinforced_deepslate", "infested_stone", "command_block"] {
            let r = recipe(&d, &BlockState::new(id));
            assert!(r.unobtainable && r.note.is_some(), "{id}");
        }
        assert!(!recipe(&d, &BlockState::new("stone")).unobtainable);
    }

    #[test]
    fn every_block_has_a_recipe_or_says_why_not() {
        let d = data();
        for b in &d.blocks {
            let s = d.to_state(b.default_state);
            let r = recipe(&d, &s);
            let known = r.item.is_some() || r.water || !r.then.is_empty() || r.note.is_some() || is_unbuilt(&s);
            assert!(known || s.get("half") == Some("upper") || s.get("part") == Some("head"), "{s}");
            for (item, _) in r.item.iter().chain(&r.then) {
                assert!(d.item(item).is_some(), "{s} takes {item}, which is no item");
            }
        }
    }

    #[test]
    fn stacks_and_boxes_are_counted_by_the_items_own_limits() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(99, 0, 1)));
        for x in 0..100 {
            v.set(Pos::new(x, 0, 0), BlockState::new("stone"));
            // Minecarts and beds do not stack.
            v.set(Pos::new(x, 0, 1), BlockState::parse("white_bed[part=foot]").unwrap());
        }
        let m = materials(&v, &data());
        assert_eq!(m.stacks(), 2 + 100);
        assert_eq!(m.boxes(), 4);
        assert!(m.text().contains("100  1 st + 36    stone"), "{}", m.text());
    }

    #[test]
    fn contents_and_filters_are_listed_apart() {
        let mut v = row(&["hopper", "chest"]);
        let filler = r#"id:"minecraft:stick",count:1,components:{"minecraft:custom_name":"x"}"#;
        let hopper = format!(
            r#"{{Items:[{{Slot:0b,id:"minecraft:iron_ingot",count:41}},{{Slot:1b,{filler}}},{{Slot:2b,{filler}}},{{Slot:3b,{filler}}},{{Slot:4b,{filler}}}]}}"#
        );
        v.block_entities.insert(Pos::ZERO, from_snbt(&hopper).unwrap());
        let chest = r#"{Items:[{Slot:3b,id:"minecraft:shulker_box",count:1,components:{"minecraft:container":[{slot:0,item:{id:"minecraft:dirt",count:64}}]}}]}"#;
        v.block_entities.insert(Pos::new(1, 0, 0), from_snbt(chest).unwrap());
        let m = materials(&v, &data());
        let got: Vec<_> = m.contents.iter().map(|n| (n.item.as_str(), n.count)).collect();
        assert_eq!(got, [("dirt", 64), ("iron_ingot", 41), ("stick named \"x\"", 4), ("shulker_box", 1)]);
        assert_eq!(m.filters.len(), 1);
        assert_eq!(m.filters[0].items, ["41 iron_ingot"]);
        assert_eq!(m.filters[0].filler, "1 stick named \"x\"");
    }
}

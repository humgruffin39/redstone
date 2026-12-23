//! The 1.13 flattening: numeric ids and the block states of 1.12 and earlier to block states of
//! their own (`BlockStateData`, `ChunkPalettedStorageFix`, `ItemStackTheFlatteningFix`).

use super::tables::{find, find_number, flat_item};
use super::tag::{Map, Tag, dye, map, namespaced, s, short};
use rdk_core::nbt::Nbt;
use rdk_core::{BlockState, Pos, Volume};
use std::collections::HashMap;
use std::sync::LazyLock;

/// What `BlockStateData` calls a skull, whose block depends on its block entity.
const FILTER: &str = "minecraft:%%FILTER_ME%%";

struct Tables {
    /// By `id << 4 | meta`; an unregistered meta has the block's first registered state.
    new: Vec<Option<BlockState>>,
    /// The old state each number stands for.
    old: Vec<Option<BlockState>>,
    /// By old name, the old states with their numbers. `*` stands for any value.
    by_old: HashMap<String, Vec<(BlockState, usize)>>,
    /// The first number registered under an old name.
    by_name: HashMap<String, usize>,
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut t =
        Tables { new: vec![None; 4096], old: vec![None; 4096], by_old: HashMap::new(), by_name: HashMap::new() };
    for line in include_str!("blocks.txt").lines() {
        let mut words = line.split(' ');
        let (Some(id), Some(new)) = (words.next().and_then(|n| n.parse::<usize>().ok()), words.next()) else {
            continue;
        };
        for old in words {
            let old = BlockState::parse(if old == "=" { new } else { old }).expect("a state of the table");
            t.by_name.entry(old.name.clone()).or_insert(id);
            if t.old[id].is_none() {
                let mut plain = old.clone();
                for (k, v) in &mut plain.props {
                    if v == "*" {
                        *v = if k == "hinge" {
                            "left"
                        } else if old.name.ends_with("redstone_wire") {
                            "none"
                        } else {
                            "false"
                        }
                        .into();
                    }
                }
                t.old[id] = Some(plain);
            }
            t.by_old.entry(old.name.clone()).or_default().push((old, id));
        }
        t.new[id] = Some(BlockState::parse(new).expect("a state of the table"));
    }
    // The upper half of a door ignores the bit that has no state of its own.
    for number in 0..t.old.len() {
        if t.old[number].is_none() && t.old[number & !4].as_ref().is_some_and(|s| s.name.ends_with("door")) {
            t.old[number] = t.old[number & !4].clone();
        }
    }
    for table in [&mut t.new, &mut t.old] {
        for block in table.chunks_mut(16) {
            let first = block.iter().flatten().next().cloned();
            for state in block {
                if state.is_none() {
                    state.clone_from(&first);
                }
            }
        }
    }
    t
});

fn old_number(state: &BlockState) -> Option<usize> {
    let fits = |old: &BlockState| {
        old.props.len() == state.props.len()
            && old.props.iter().zip(&state.props).all(|(a, b)| a.0 == b.0 && (a.1 == "*" || a.1 == b.1))
    };
    TABLES.by_old.get(&state.name)?.iter().find(|(old, _)| fits(old)).map(|(_, id)| *id)
}

/// Whether 1.12 had this state.
pub(super) fn is_old_state(state: &BlockState) -> bool {
    old_number(state).is_some()
}

/// The 1.12 state of a numeric id and its meta, as `.schematic` files hold them.
pub(crate) fn numeric_state(id: usize, meta: usize) -> Option<&'static BlockState> {
    TABLES.old.get(id << 4 | meta & 15)?.as_ref()
}

/// The numeric id a block name had.
pub(crate) fn numeric_id(name: &str) -> Option<usize> {
    TABLES.by_name.get(&namespaced(name)).map(|id| id >> 4)
}

fn put_state(m: &mut Map, state: &BlockState) {
    let new = state_tag(state);
    m.clear();
    if let Nbt::Compound(new) = new {
        m.extend(new);
    }
}

fn state_tag(state: &BlockState) -> Nbt {
    crate::state_to_compound(state, false)
}

/// `BlockStateData.getTag`.
fn tag_of(number: usize) -> Nbt {
    TABLES.new.get(number).and_then(Option::as_ref).map_or_else(|| state_tag(&BlockState::air()), state_tag)
}

/// `BlockStateData.upgradeBlockStateTag`: a state the table does not have stays.
pub(super) fn state(m: &mut Map) {
    let Ok(old) = crate::state_from_compound(&Nbt::Compound(m.clone())) else { return };
    if let Some(new) = old_number(&old).and_then(|n| TABLES.new[n].as_ref()) {
        put_state(m, new);
    }
}

/// `BlockStateData.upgradeBlock` for a name.
pub(super) fn block_name(name: &str) -> Option<&'static str> {
    let id = *TABLES.by_name.get(&namespaced(name))?;
    TABLES.new[id].as_ref().map(|s| s.short_name())
}

/// What `ChunkPalettedStorageFix` works out from neighbours and block entities. The game does it
/// for worlds and not for its structure files, whose beds all turn red; a schematic is a piece of a
/// world, and Litematica repairs the same things.
pub(super) fn repair(v: &mut Volume) {
    let up = |p: Pos| Pos::new(p.x, p.y + 1, p.z);
    let down = |p: Pos| Pos::new(p.x, p.y - 1, p.z);
    let wanted = |s: &BlockState| {
        let n = s.short_name();
        matches!(
            n,
            "grass_block"
                | "podzol"
                | "mycelium"
                | "note_block"
                | "carved_pumpkin"
                | "flower_pot"
                | "red_bed"
                | "white_banner"
                | "white_wall_banner"
                | "peony"
        ) || n.ends_with("_door")
            || n == short(FILTER)
            || s.get("half") == Some("upper")
    };
    let touched: Vec<bool> = v.palette.iter().map(wanted).collect();
    if !touched.contains(&true) {
        return;
    }
    let places: Vec<Pos> =
        v.area.iter().enumerate().filter(|(i, _)| touched[v.blocks[*i] as usize]).map(|(_, p)| p).collect();
    for p in places {
        let state = v.get(p).clone();
        let name_at = |v: &Volume, p: Pos| v.try_get(p).map_or("air", |s| s.short_name()).to_string();
        let tag = match v.block_entities.get(&p) {
            Some(Nbt::Compound(m)) => Some(m),
            _ => None,
        };
        let new = match state.short_name() {
            "grass_block" | "podzol" | "mycelium" => matches!(name_at(v, up(p)).as_str(), "snow" | "snow_layer")
                .then(|| BlockState::new(&state.name).with("snowy", "true")),
            "note_block" => tag.map(|t| {
                BlockState::new("note_block")
                    .with("powered", if t.yes("powered") { "true" } else { "false" })
                    .with("note", &t.int("note", 0).clamp(0, 24).to_string())
            }),
            "red_bed" => tag
                .map(|t| t.int("color", 0))
                .filter(|c| *c != 14 && (0..16).contains(c))
                .map(|c| BlockState { name: format!("minecraft:{}_bed", dye(c)), ..state.clone() }),
            "carved_pumpkin" => {
                matches!(name_at(v, down(p)).as_str(), "grass_block" | "dirt").then(|| BlockState::new("pumpkin"))
            }
            "flower_pot" => tag.map(|t| potted(t.text("Item").unwrap_or_default(), t.int("Data", 0))),
            "white_banner" | "white_wall_banner" => tag
                .map(|t| t.int("Base", 0))
                .filter(|c| *c != 15 && (0..16).contains(c))
                .map(|c| BlockState { name: state.name.replace("white", dye(15 - c)), ..state.clone() }),
            "%%FILTER_ME%%" => tag.map(|t| {
                let facing = state.get("facing").unwrap_or_default();
                let kinds = ["skeleton", "wither_skeleton", "zombie", "player", "creeper", "dragon"];
                let (kind, rot) = (t.int("SkullType", 0), t.int("Rot", 0));
                let part = if kind < 2 { "skull" } else { "head" };
                let standing = matches!(facing, "up" | "down");
                match kinds.get(kind as usize) {
                    Some(k) if !standing => BlockState::new(&format!("{k}_wall_{part}")).with("facing", facing),
                    Some(k) if (0..16).contains(&rot) => {
                        BlockState::new(&format!("{k}_{part}")).with("rotation", &rot.to_string())
                    }
                    _ => BlockState::new("skeleton_wall_skull").with("facing", "north"),
                }
            }),
            n if n.ends_with("_door") => {
                let above = v.try_get(up(p)).cloned();
                if let (Some("lower"), Some(upper)) = (state.get("half"), above)
                    && upper.name == state.name
                {
                    let mut both = state.clone();
                    for key in ["hinge", "powered"] {
                        both = both.with(key, upper.get(key).unwrap_or_default());
                    }
                    v.set(up(p), both.clone().with("half", "upper"));
                    Some(both)
                } else {
                    None
                }
            }
            _ if state.get("half") == Some("upper") => {
                let below = name_at(v, down(p));
                matches!(below.as_str(), "sunflower" | "lilac" | "tall_grass" | "large_fern" | "rose_bush" | "peony")
                    .then(|| BlockState::new(&below).with("half", "upper"))
            }
            _ => None,
        };
        if let Some(new) = new {
            v.set(p, new);
        }
    }
    let palette = v.palette.iter().map(|s| if s.name == FILTER { BlockState::air() } else { s.clone() }).collect();
    super::set_palette(v, palette);
}

fn potted(item: &str, data: i32) -> BlockState {
    let plant = match (short(item), data) {
        ("red_flower", 0..=8) => [
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
        ][data as usize],
        ("yellow_flower", 0) => "dandelion",
        ("sapling", 0..=5) => {
            ["oak_sapling", "spruce_sapling", "birch_sapling", "jungle_sapling", "acacia_sapling", "dark_oak_sapling"]
                [data as usize]
        }
        ("red_mushroom", 0) => "red_mushroom",
        ("brown_mushroom", 0) => "brown_mushroom",
        ("deadbush", 0) => "dead_bush",
        ("tallgrass", 2) => "fern",
        ("cactus", 0) => "cactus",
        _ => return BlockState::new("flower_pot"),
    };
    BlockState::new(&format!("potted_{plant}"))
}

/// `BlockEntityBlockStateFix`.
pub(super) fn piston(m: &mut Map) {
    let number = (m.int("blockId", 0) << 4 | m.int("blockData", 0) & 15) as usize;
    m.drop_all(&["blockId", "blockData"]);
    m.put("blockState", tag_of(number));
}

/// The numeric id of a field that holds one or a block's name (`EntityBlockStateFix.getBlockId`).
fn block_id(v: &Nbt) -> Option<i32> {
    match v {
        Nbt::String(name) => Some(id_of(name)),
        v => super::tag::whole(Some(v)).map(|n| n as i32),
    }
}

fn id_of(name: &str) -> i32 {
    static IDS: LazyLock<HashMap<&'static str, i32>> = LazyLock::new(|| {
        include_str!("items.txt")
            .lines()
            .filter_map(|l| l.strip_prefix("block ")?.split_once(' '))
            .filter_map(|(id, name)| Some((name, id.parse().ok()?)))
            .collect()
    });
    IDS.get(short(name)).copied().unwrap_or(0)
}

fn to_state(m: &mut Map, from: &str, data: &str, to: &str) {
    if let Some(id) = m.get(from).and_then(block_id) {
        let number = (id << 4 | m.int(data, 0) & 15) as usize;
        m.remove(from);
        m.put(to, tag_of(number));
    }
    m.remove(data);
}

/// `EntityBlockStateFix`.
pub(super) fn entity_states(m: &mut Map) {
    let Some(id) = m.text("id").map(|id| short(id).to_string()) else { return };
    match id.as_str() {
        "falling_block" => {
            let id = m
                .get("Block")
                .and_then(block_id)
                .unwrap_or_else(|| if m.has_number("TileID") { m.int("TileID", 0) } else { m.int("Tile", 0) & 255 });
            let number = (id << 4 | m.int("Data", 0) & 15) as usize;
            m.drop_all(&["Block", "Data", "TileID", "Tile"]);
            m.put("BlockState", tag_of(number));
        }
        "enderman" => to_state(m, "carried", "carriedData", "carriedBlockState"),
        "arrow" | "spectral_arrow" => to_state(m, "inTile", "inData", "inBlockState"),
        "egg" | "ender_pearl" | "fireball" | "potion" | "small_fireball" | "snowball" | "wither_skull"
        | "xp_bottle" => _ = m.remove("inTile"),
        _ if id.ends_with("minecart") => to_state(m, "DisplayTile", "DisplayData", "DisplayState"),
        _ => {}
    }
}

/// `ItemStackMapIdFix`.
pub(super) fn map_id(m: &mut Map) {
    if m.text("id").map(short) == Some("filled_map") {
        let id = m.int("Damage", 0);
        tag_mut(m).put("map", Nbt::Int(id));
    }
}

/// An item's tag, made when it is missing.
pub(super) fn tag_mut(m: &mut Map) -> &mut Map {
    if m.compound("tag").is_none() {
        m.put("tag", map([]));
    }
    m.compound_mut("tag").expect("just made")
}

/// `ItemStackTheFlatteningFix`.
pub(super) fn item(m: &mut Map) {
    let Some(id) = m.text("id").map(|id| short(id).to_string()) else { return };
    let damage = m.int("Damage", 0);
    if let Some(new) = flat_item(&id, damage) {
        m.put("id", s(format!("minecraft:{new}")));
    }
    if find("tool", &id).is_some() {
        tag_mut(m).put("Damage", Nbt::Int(damage));
    }
    m.remove("Damage");
}

/// `BlockEntityJukeboxFix`.
pub(super) fn jukebox(m: &mut Map) {
    let record = m.int("Record", 0);
    if record > 0
        && let Some(id) = find_number("id", record).and_then(|id| flat_item(id, 0))
    {
        m.put("RecordItem", map([("id", s(format!("minecraft:{id}"))), ("Count", Nbt::Byte(1))]));
        m.remove("Record");
    }
}

/// The numeric ids whose states also hang on their neighbours
/// (`ChunkPalettedStorageFix.MappingConstants.VIRTUAL`).
const VIRTUAL: [usize; 42] = [
    25, 26, 51, 53, 54, 55, 67, 85, 93, 94, 101, 102, 106, 107, 108, 109, 113, 114, 128, 132, 134, 135, 136, 139, 146,
    156, 160, 163, 164, 180, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 199, 203,
];

/// Where a 1.12 volume holds such blocks.
pub(super) fn neighbourly(v: &Volume) -> Vec<Pos> {
    let id = |s: &BlockState| numeric_id(&s.name).is_some_and(|id| VIRTUAL.contains(&id));
    let kinds: Vec<bool> = v.palette.iter().map(id).collect();
    if !kinds.contains(&true) {
        return Vec::new();
    }
    v.area.iter().zip(&v.blocks).filter(|(_, i)| kinds[**i as usize]).map(|(p, _)| p).collect()
}

/// `LeavesFix`: leaves get their distance from the nearest log, and `persistent` for `decayable`.
/// The game measures within a chunk and lets the borders update; here the volume is one piece.
pub(super) fn leaves(v: &mut Volume) {
    let log = |s: &BlockState| {
        let n = s.short_name();
        let kind = n.strip_prefix("stripped_").unwrap_or(n);
        // The bark blocks are called wood by now.
        ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"]
            .iter()
            .any(|t| kind.strip_prefix(t).is_some_and(|k| k == "_log" || (k == "_wood" && kind == n)))
    };
    let leaf = |s: &BlockState| s.get("decayable").is_some();
    if !v.palette.iter().any(leaf) {
        return;
    }
    let mut far: Vec<Pos> = Vec::new();
    let mut near: Vec<Pos> = Vec::new();
    for p in v.area.iter() {
        let s = v.get(p);
        if log(s) {
            near.push(p);
        } else if leaf(s) {
            far.push(p);
        }
    }
    for p in far {
        let s = v.get(p);
        let persistent = if s.get("decayable") == Some("false") { "true" } else { "false" };
        let new = BlockState::new(&s.name).with("persistent", persistent).with("distance", "7");
        v.set(p, new);
    }
    for distance in 1..7 {
        for p in std::mem::take(&mut near) {
            for d in rdk_core::Dir::ALL {
                let n = p.offset(d);
                let Some(s) = v.try_get(n) else { continue };
                if s.get("persistent").is_some() && s.get("distance") == Some("7") {
                    let new = s.clone().with("distance", &distance.to_string());
                    v.set(n, new);
                    near.push(n);
                }
            }
        }
    }
}

//! The `.schematic` format of MCEdit, WorldEdit and Schematica from before 1.13: a numeric block id
//! and four bits of data for every block.
//!
//! Reading gives the block states 1.12 had for them, which [`crate::upgrade`] then flattens.

use crate::upgrade::{numeric_id, numeric_state};
use crate::{Schematic, float, get, int, list, text};
use anyhow::{Context, Result, bail};
use rdk_core::nbt::Nbt;
use rdk_core::{Area, BlockState, Entity, Pos, Volume};
use std::collections::HashMap;

/// The data version of 1.12.2, the last version these ids belong to.
const LAST_NUMERIC: i32 = 1343;
/// The version of 1.8.9, for files that name their block entities as before 1.11.
const OLD_NAMES: i32 = 99;

pub fn read(root: &Nbt) -> Result<Schematic> {
    // Some writers keep the root compound's name as a key.
    let s = get(root, "Schematic").unwrap_or(root);
    let side = |key: &str| int(get(s, key)).map(|n| n as u16 as i32).with_context(|| format!("no {key}"));
    let (w, h, l) = (side("Width")?, side("Height")?, side("Length")?);
    if w == 0 || h == 0 || l == 0 {
        bail!("an empty schematic");
    }
    if text(get(s, "Materials")).is_some_and(|m| m != "Alpha") {
        bail!("it holds the blocks of another edition ({})", text(get(s, "Materials")).unwrap_or_default());
    }
    let area = Area::new(Pos::new(0, 0, 0), Pos::new(w - 1, h - 1, l - 1));
    let bytes = |key: &str| match get(s, key) {
        Some(Nbt::ByteArray(b)) => Some(b),
        _ => None,
    };
    let (ids, data) = (bytes("Blocks").context("no Blocks")?, bytes("Data").context("no Data")?);
    if ids.len() != area.volume() || data.len() != ids.len() {
        bail!("{} blocks and {} data values for {} positions", ids.len(), data.len(), area.volume());
    }
    let names = names(s);
    // The high four bits of an id share a byte with the next block's; the two writers disagree on
    // which half comes first.
    let high = bytes("AddBlocks");
    let first_is_low = get(s, "SchematicaMapping").is_none();
    let mut palette = vec![BlockState::air()];
    let mut known: HashMap<(usize, usize), u32> = HashMap::new();
    let mut blocks = Vec::with_capacity(ids.len());
    for i in 0..ids.len() {
        let add = high
            .and_then(|h| h.get(i / 2))
            .map_or(0, |b| if (i % 2 == 0) == first_is_low { *b as u8 & 15 } else { *b as u8 >> 4 });
        let key = ((add as usize) << 8 | ids[i] as u8 as usize, data[i] as usize & 15);
        // `Volume` counts `x` fastest, then `z`, then `y`, as this format does.
        blocks.push(*known.entry(key).or_insert_with(|| {
            palette.push(block(&names, key.0, key.1));
            palette.len() as u32 - 1
        }));
    }
    let mut v = Volume::from_parts(area, palette, blocks);
    for be in list(get(s, "TileEntities")) {
        let at = |key: &str| int(get(be, key)).map(|n| n as i32);
        let (Some(x), Some(y), Some(z), Nbt::Compound(m)) = (at("x"), at("y"), at("z"), be) else { continue };
        let p = Pos::new(x, y, z);
        if area.contains(p) {
            let mut m = m.clone();
            for key in ["x", "y", "z"] {
                m.remove(key);
            }
            v.block_entities.insert(p, Nbt::Compound(m));
        }
    }
    // WorldEdit saves where entities were in the world, along with the corner of the copy.
    let origin = ["WEOriginX", "WEOriginY", "WEOriginZ"].map(|k| int(get(s, k)).unwrap_or(0) as f64);
    for e in list(get(s, "Entities")) {
        let p = list(get(e, "Pos"));
        let (Some(x), Some(y), Some(z)) = (float(p.first()), float(p.get(1)), float(p.get(2))) else { continue };
        let Some(id) = text(get(e, "id")) else { continue };
        v.entities.push(Entity {
            id: id.strip_prefix("minecraft:").unwrap_or(id).to_string(),
            pos: [x - origin[0], y - origin[1], z - origin[2]],
            uuid: None,
            nbt: Some(e.clone()),
        });
    }
    let data_version = match int(get(s, "MinecraftDataVersion")).or_else(|| int(get(s, "DataVersion"))) {
        Some(n) if n > 0 => n as i32,
        _ if has_new_names(s) => LAST_NUMERIC,
        _ => OLD_NAMES,
    };
    Ok(Schematic { volume: v, name: String::new(), author: String::new(), data_version })
}

/// Whether the ids of block entities and entities have a namespace, as since 1.11. A file without
/// any reads the same either way, and one with both kinds has old entities in it.
fn has_new_names(s: &Nbt) -> bool {
    let mut ids =
        list(get(s, "TileEntities")).iter().chain(list(get(s, "Entities"))).filter_map(|t| text(get(t, "id")));
    let first = ids.next().is_some_and(|id| id.contains(':'));
    first && ids.all(|id| id.contains(':'))
}

/// The names the file gives its ids; without them they are the game's own.
fn names(s: &Nbt) -> HashMap<usize, String> {
    if let Some(Nbt::Compound(m)) = get(s, "SchematicaMapping") {
        return m.iter().filter_map(|(name, id)| Some((int(Some(id))? as usize, name.clone()))).collect();
    }
    if let Some(Nbt::Compound(m)) = get(s, "BlockIDs") {
        return m.iter().filter_map(|(id, name)| Some((id.parse().ok()?, text(Some(name))?.to_string()))).collect();
    }
    HashMap::new()
}

/// An id the game never had gets a name it does not know, so that what comes next refuses the file
/// and says which block it was.
fn block(names: &HashMap<usize, String>, id: usize, meta: usize) -> BlockState {
    let own = match names.get(&id) {
        Some(name) => match numeric_id(name) {
            Some(own) => own,
            None => return BlockState::new(name),
        },
        None => id,
    };
    numeric_state(own, meta).cloned().unwrap_or_else(|| BlockState::new(&format!("unknown:block_{id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::nbt::from_snbt;

    fn file(more: &str) -> Nbt {
        // One layer, two wide and two long: a repeater, wool, and two blocks of ids past 255.
        from_snbt(&format!("{{Width:2s,Height:1s,Length:2s,Materials:Alpha,{more}}}")).unwrap()
    }

    #[test]
    fn ids_and_data_become_the_states_of_1_12_and_then_of_today() {
        let mut s = read(&file("Blocks:[B;93b,35b,64b,0b],Data:[B;6b,14b,13b,0b]")).unwrap();
        let at = |s: &Schematic, x, z| s.volume.get(Pos::new(x, 0, z)).full();
        assert_eq!(at(&s, 0, 0), "minecraft:unpowered_repeater[delay=2,facing=north,locked=false]");
        crate::upgrade(&mut s).unwrap();
        assert_eq!(at(&s, 0, 0), "minecraft:repeater[delay=2,facing=north,locked=false,powered=false]");
        assert_eq!(at(&s, 1, 0), "minecraft:red_wool");
        // The upper half of a door only knows its hinge and its power, whatever the third bit says.
        assert!(at(&s, 0, 1).contains("half=upper"));
        assert_eq!(at(&s, 1, 1), "minecraft:air");
    }

    #[test]
    fn a_mapping_says_what_an_id_is() {
        let s = read(&file(
            "Blocks:[B;1b,2b,3b,0b],Data:[B;0b,0b,0b,0b],SchematicaMapping:{\"minecraft:stone\":3s,\"mod:pipe\":2s,\"minecraft:glass\":1s}",
        ))
        .unwrap();
        let name = |x, z| s.volume.get(Pos::new(x, 0, z)).name.clone();
        assert_eq!([name(0, 0), name(1, 0), name(0, 1)], ["minecraft:glass", "mod:pipe", "minecraft:stone"]);
    }

    #[test]
    fn the_high_bits_of_an_id_come_low_half_first() {
        let s = read(&file("Blocks:[B;4b,1b,1b,1b],Data:[B;0b,0b,0b,0b],AddBlocks:[B;1b,0b]")).unwrap();
        assert_eq!(s.volume.get(Pos::new(0, 0, 0)).name, "unknown:block_260");
        assert_eq!(s.volume.get(Pos::new(1, 0, 0)).name, "minecraft:stone");
    }
}

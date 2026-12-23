//! Litematica's format: named regions, each a palette and tightly packed indices in a long array.

use crate::{
    DATA_VERSION, Schematic, compound, entity_parts, fits, float, get, int, list, state_from_compound, state_to_compound, text, triple,
};
use anyhow::{Context, Result, bail};
use fastnbt::LongArray;
use rdk_core::nbt::Nbt;
use rdk_core::{Area, Entity, Pos, Volume};

/// Bits per palette index: enough for the palette, never fewer than two.
fn bits_for(len: usize) -> u32 {
    (usize::BITS - len.saturating_sub(1).leading_zeros()).max(2)
}

fn unpack(longs: &[i64], bits: u32, count: usize) -> Result<Vec<u32>> {
    let need = (count * bits as usize).div_ceil(64);
    if longs.len() < need {
        bail!("the block array is too short: {} longs for {count} blocks", longs.len());
    }
    let mask = (1u64 << bits) - 1;
    Ok((0..count)
        .map(|i| {
            let start = i * bits as usize;
            let (a, b, off) = (start >> 6, (start + bits as usize - 1) >> 6, (start & 63) as u32);
            let lo = (longs[a] as u64) >> off;
            let v = if a == b { lo } else { lo | ((longs[b] as u64) << (64 - off)) };
            (v & mask) as u32
        })
        .collect())
}

fn pack(values: &[u32], bits: u32) -> Vec<i64> {
    let mut longs = vec![0u64; (values.len() * bits as usize).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        let start = i * bits as usize;
        let (a, b, off) = (start >> 6, (start + bits as usize - 1) >> 6, (start & 63) as u32);
        longs[a] |= (v as u64) << off;
        if a != b {
            longs[b] |= (v as u64) >> (64 - off);
        }
    }
    longs.into_iter().map(|l| l as i64).collect()
}

struct Region {
    area: Area,
    palette: Vec<rdk_core::BlockState>,
    blocks: Vec<u32>,
    tiles: Vec<(Pos, Nbt)>,
    entities: Vec<Entity>,
}

fn region(r: &Nbt) -> Result<Region> {
    let pos = triple(get(r, "Position")).context("a region has no Position")?;
    let size = triple(get(r, "Size")).context("a region has no Size")?;
    // A negative size grows from the position toward lower coordinates.
    if pos.iter().chain(&size).any(|n| n.unsigned_abs() > 1 << 29) {
        bail!("a region is too large or too far away");
    }
    let min: Vec<i32> = (0..3).map(|i| (pos[i] + if size[i] < 0 { size[i] + 1 } else { 0 }) as i32).collect();
    let abs: Vec<i32> = size.iter().map(|s| s.unsigned_abs() as i32).collect();
    if abs.contains(&0) {
        bail!("a region has an empty size");
    }
    let area = Area::new(
        Pos::new(min[0], min[1], min[2]),
        Pos::new(min[0] + abs[0] - 1, min[1] + abs[1] - 1, min[2] + abs[2] - 1),
    );
    fits(area)?;
    let palette = list(get(r, "BlockStatePalette")).iter().map(state_from_compound).collect::<Result<Vec<_>>>()?;
    if palette.is_empty() {
        bail!("a region has an empty palette");
    }
    let longs = match get(r, "BlockStates") {
        Some(Nbt::LongArray(a)) => a.to_vec(),
        _ => bail!("a region has no BlockStates"),
    };
    let blocks = unpack(&longs, bits_for(palette.len()), area.volume())?;
    if let Some(bad) = blocks.iter().find(|&&b| b as usize >= palette.len()) {
        bail!("a block refers to palette entry {bad} of {}", palette.len());
    }
    let tiles = list(get(r, "TileEntities"))
        .iter()
        .filter_map(|t| {
            let p = Pos::new(int(get(t, "x"))? as i32, int(get(t, "y"))? as i32, int(get(t, "z"))? as i32);
            let mut t = t.clone();
            if let Nbt::Compound(m) = &mut t {
                for k in ["x", "y", "z"] {
                    m.remove(k);
                }
            }
            Some((area.min + p, t))
        })
        .collect();
    // `addEntitiesToSchematic` keeps entities relative to the region's position, which is its lowest
    // corner only for a positive size; block entities are relative to the lowest corner.
    let entities = list(get(r, "Entities"))
        .iter()
        .filter_map(|e| {
            let p = list(get(e, "Pos"));
            let at = |i: usize| float(p.get(i));
            let id = text(get(e, "id"))?;
            Some(Entity {
                id: id.strip_prefix("minecraft:").unwrap_or(id).to_string(),
                pos: [at(0)? + pos[0] as f64, at(1)? + pos[1] as f64, at(2)? + pos[2] as f64],
                uuid: None,
                nbt: Some(e.clone()),
            })
        })
        .collect();
    Ok(Region { area, palette, blocks, tiles, entities })
}

pub fn read(root: &Nbt) -> Result<Schematic> {
    let regions = match get(root, "Regions") {
        Some(Nbt::Compound(m)) => m,
        _ => bail!("no Regions"),
    };
    let mut names: Vec<&String> = regions.keys().collect();
    names.sort();
    let parts = names
        .iter()
        .map(|n| region(&regions[*n]).with_context(|| format!("region `{n}`")))
        .collect::<Result<Vec<_>>>()?;
    let Some(first) = parts.first() else { bail!("the file has no regions") };
    let (mut lo, mut hi) = (first.area.min, first.area.max);
    for p in &parts {
        lo = Pos::new(lo.x.min(p.area.min.x), lo.y.min(p.area.min.y), lo.z.min(p.area.min.z));
        hi = Pos::new(hi.x.max(p.area.max.x), hi.y.max(p.area.max.y), hi.z.max(p.area.max.z));
    }
    fits(Area::new(lo, hi))?;
    let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), hi - lo));
    for p in parts {
        for (i, at) in p.area.iter().enumerate() {
            let s = &p.palette[p.blocks[i] as usize];
            if !s.is_air() {
                v.set(at - lo, s.clone());
            }
        }
        for (at, t) in p.tiles {
            v.block_entities.insert(at - lo, t);
        }
        for mut e in p.entities {
            e.pos = [e.pos[0] - lo.x as f64, e.pos[1] - lo.y as f64, e.pos[2] - lo.z as f64];
            v.entities.push(e);
        }
    }
    let meta = get(root, "Metadata");
    Ok(Schematic {
        volume: v,
        name: meta.and_then(|m| text(get(m, "Name"))).unwrap_or_default().to_string(),
        author: meta.and_then(|m| text(get(m, "Author"))).unwrap_or_default().to_string(),
        // Litematica raises a missing or lower data version, as 1.12 builds wrote 0, to 1.12's.
        data_version: int(get(root, "MinecraftDataVersion")).unwrap_or(0).max(LEGACY_DATA_VERSION) as i32,
    })
}

/// Litematica's `datafixerDefaultSchema`.
const LEGACY_DATA_VERSION: i64 = 1139;

pub fn write(s: &Schematic) -> Nbt {
    let v = &s.volume;
    let size = v.area.size();
    let bits = bits_for(v.palette.len());
    let xyz = |p: Pos| compound(vec![("x", Nbt::Int(p.x)), ("y", Nbt::Int(p.y)), ("z", Nbt::Int(p.z))]);
    let tiles = v
        .block_entities
        .iter()
        .map(|(p, t)| {
            let r = *p - v.area.min;
            let mut t = t.clone();
            if let Nbt::Compound(m) = &mut t {
                m.insert("x".into(), Nbt::Int(r.x));
                m.insert("y".into(), Nbt::Int(r.y));
                m.insert("z".into(), Nbt::Int(r.z));
            }
            t
        })
        .collect();
    let entities = v
        .entities
        .iter()
        .map(|e| {
            let (id, pos, mut tag) = entity_parts(e, v.area.min);
            tag.insert("id".into(), Nbt::String(id));
            tag.insert("Pos".into(), pos);
            Nbt::Compound(tag)
        })
        .collect();
    let region = compound(vec![
        ("Position", xyz(Pos::new(0, 0, 0))),
        ("Size", xyz(size)),
        ("BlockStatePalette", Nbt::List(v.palette.iter().map(|st| state_to_compound(st, false)).collect())),
        ("BlockStates", Nbt::LongArray(LongArray::new(pack(&v.blocks, bits)))),
        ("TileEntities", Nbt::List(tiles)),
        ("Entities", Nbt::List(entities)),
        ("PendingBlockTicks", Nbt::List(Vec::new())),
        ("PendingFluidTicks", Nbt::List(Vec::new())),
    ]);
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let meta = compound(vec![
        ("Name", Nbt::String(s.name.clone())),
        ("Author", Nbt::String(s.author.clone())),
        ("Description", Nbt::String(String::new())),
        ("EnclosingSize", xyz(size)),
        ("RegionCount", Nbt::Int(1)),
        ("TotalBlocks", Nbt::Int(v.count_solid() as i32)),
        ("TotalVolume", Nbt::Int(v.area.volume() as i32)),
        ("TimeCreated", Nbt::Long(now)),
        ("TimeModified", Nbt::Long(now)),
    ]);
    let version = if s.data_version > 0 { s.data_version } else { DATA_VERSION };
    compound(vec![
        ("Version", Nbt::Int(7)),
        ("SubVersion", Nbt::Int(1)),
        ("MinecraftDataVersion", Nbt::Int(version)),
        ("Metadata", meta),
        ("Regions", compound(vec![(if s.name.is_empty() { "main" } else { &s.name }, region)])),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_crosses_long_boundaries() {
        let values: Vec<u32> = (0..200).map(|i| (i * 7 % 37) as u32).collect();
        let bits = bits_for(37);
        assert_eq!(bits, 6);
        assert_eq!(unpack(&pack(&values, bits), bits, values.len()).unwrap(), values);
    }

    /// Two regions with sizes of either sign: each cart stands on its rail, which the block array and
    /// the block entity beside it are counted from the lowest corner for.
    #[test]
    fn entities_are_counted_from_the_position_and_blocks_from_the_lowest_corner() {
        let xyz = |[x, y, z]: [i32; 3]| compound(vec![("x", Nbt::Int(x)), ("y", Nbt::Int(y)), ("z", Nbt::Int(z))]);
        let region = |pos: [i32; 3], size: [i32; 3], rail: [i32; 3], cart: [f64; 3]| {
            let abs = size.map(i32::abs);
            let mut blocks = vec![0; (abs[0] * abs[1] * abs[2]) as usize];
            blocks[((rail[1] * abs[2] + rail[2]) * abs[0] + rail[0]) as usize] = 1;
            let name = |n: &str| compound(vec![("Name", Nbt::String(format!("minecraft:{n}")))]);
            let mut chest = xyz(rail);
            if let Nbt::Compound(m) = &mut chest {
                m.insert("id".into(), Nbt::String("minecraft:chest".into()));
            }
            let cart = compound(vec![
                ("id", Nbt::String("minecraft:minecart".into())),
                ("Pos", Nbt::List(cart.map(Nbt::Double).to_vec())),
            ]);
            compound(vec![
                ("Position", xyz(pos)),
                ("Size", xyz(size)),
                ("BlockStatePalette", Nbt::List(vec![name("air"), name("rail")])),
                ("BlockStates", Nbt::LongArray(LongArray::new(pack(&blocks, 2)))),
                ("TileEntities", Nbt::List(vec![chest])),
                ("Entities", Nbt::List(vec![cart])),
            ])
        };
        let root = compound(vec![(
            "Regions",
            compound(vec![
                // The lowest corner is 1 0 0, so the rail at 3 2 1 of it is at 4 2 1.
                ("a", region([5, 3, 0], [-5, -4, 3], [3, 2, 1], [-0.5, -0.94, 1.5])),
                ("b", region([10, 0, 0], [2, 1, -4], [1, 0, 0], [1.5, 0.06, -2.5])),
            ]),
        )]);
        let v = read(&root).unwrap().volume;
        let rails: Vec<Pos> = v.solid().map(|(p, _)| p).collect();
        let mut carts: Vec<Pos> =
            v.entities.iter().map(|e| Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32)).collect();
        carts.sort_by_key(|p| p.x);
        let mut at: Vec<Pos> = rails.clone();
        at.sort_by_key(|p| p.x);
        assert_eq!(at.len(), 2);
        assert_eq!(carts, at);
        assert!(at.iter().all(|p| v.block_entities.contains_key(p)));
    }
}

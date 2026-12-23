//! The Sponge schematic format WorldEdit saves as `.schem`: version 2 (fields at the top) and
//! version 3 (fields under `Schematic`, blocks under `Blocks`). Blocks are varint palette indices.

use crate::{DATA_VERSION, Schematic, compound, entity_parts, fits, float, get, int, list, text, triple};
use anyhow::{Context, Result, bail};
use fastnbt::{ByteArray, IntArray};
use rdk_core::nbt::Nbt;
use rdk_core::{Area, BlockState, Entity, Pos, Volume};

fn varints(bytes: &[i8], count: usize) -> Result<Vec<u32>> {
    let mut out = Vec::with_capacity(count);
    let (mut value, mut shift) = (0u32, 0);
    for &b in bytes {
        let b = b as u8;
        value |= ((b & 0x7f) as u32) << shift;
        if b & 0x80 == 0 {
            out.push(value);
            value = 0;
            shift = 0;
        } else {
            shift += 7;
            if shift > 28 {
                bail!("a block index is too long");
            }
        }
    }
    if out.len() != count {
        bail!("{} block indices for {count} blocks", out.len());
    }
    Ok(out)
}

fn to_varints(values: &[u32]) -> Vec<i8> {
    let mut out = Vec::with_capacity(values.len());
    for &v in values {
        let mut v = v;
        loop {
            if v < 0x80 {
                out.push(v as u8 as i8);
                break;
            }
            out.push(((v & 0x7f) as u8 | 0x80) as i8);
            v >>= 7;
        }
    }
    out
}

pub fn read(root: &Nbt) -> Result<Schematic> {
    let s = get(root, "Schematic").unwrap_or(root);
    let version = int(get(s, "Version")).unwrap_or(2);
    let (w, h, l) = (
        int(get(s, "Width")).context("no Width")? as u16 as i32,
        int(get(s, "Height")).context("no Height")? as u16 as i32,
        int(get(s, "Length")).context("no Length")? as u16 as i32,
    );
    let blocks_tag = if version >= 3 { get(s, "Blocks").context("no Blocks")? } else { s };
    let palette_tag = match get(blocks_tag, "Palette") {
        Some(Nbt::Compound(m)) => m,
        _ => bail!("no block palette"),
    };
    let mut palette = vec![BlockState::air(); palette_tag.len()];
    for (name, i) in palette_tag {
        let i = int(Some(i)).context("bad palette index")? as usize;
        if i >= palette.len() {
            bail!("palette index {i} is past the palette's {} entries", palette.len());
        }
        palette[i] = BlockState::parse(name)?;
    }
    let data = match get(blocks_tag, if version >= 3 { "Data" } else { "BlockData" }) {
        Some(Nbt::ByteArray(b)) => b,
        _ => bail!("no block data"),
    };
    let area = Area::new(Pos::new(0, 0, 0), Pos::new(w - 1, h - 1, l - 1));
    fits(area)?;
    // Sponge orders blocks x fastest, then z, then y: the same as `Area::index`.
    let indices = varints(data, area.volume())?;
    let mut v = Volume::new(area);
    for (i, p) in area.iter().enumerate() {
        let s = palette.get(indices[i] as usize).context("a block index is past the palette")?;
        if !s.is_air() {
            v.set(p, s.clone());
        }
    }
    for be in list(get(blocks_tag, "BlockEntities")) {
        let Some([x, y, z]) = triple(get(be, "Pos")) else { continue };
        let mut tag = if version >= 3 { get(be, "Data").cloned().unwrap_or(compound(vec![])) } else { be.clone() };
        if let Nbt::Compound(m) = &mut tag {
            m.remove("Pos");
            if let Some(id) = text(get(be, "Id")) {
                m.remove("Id");
                m.insert("id".into(), Nbt::String(id.to_string()));
            }
        }
        v.block_entities.insert(Pos::new(x as i32, y as i32, z as i32), tag);
    }
    for e in list(get(s, "Entities")) {
        let p = list(get(e, "Pos"));
        let Some(id) = text(get(e, "Id")) else { continue };
        let (Some(x), Some(y), Some(z)) = (float(p.first()), float(p.get(1)), float(p.get(2))) else { continue };
        let nbt = if version >= 3 { get(e, "Data").cloned() } else { Some(e.clone()) };
        v.entities.push(Entity {
            id: id.strip_prefix("minecraft:").unwrap_or(id).to_string(),
            pos: [x, y, z],
            uuid: None,
            nbt,
        });
    }
    let meta = get(s, "Metadata");
    Ok(Schematic {
        volume: v,
        name: meta.and_then(|m| text(get(m, "Name"))).unwrap_or_default().to_string(),
        author: meta.and_then(|m| text(get(m, "Author"))).unwrap_or_default().to_string(),
        data_version: int(get(s, "DataVersion")).unwrap_or(0) as i32,
    })
}

/// Writes version 3.
pub fn write(s: &Schematic) -> Nbt {
    let v = &s.volume;
    let size = v.area.size();
    let palette = Nbt::Compound(v.palette.iter().enumerate().map(|(i, st)| (st.full(), Nbt::Int(i as i32))).collect());
    let bes = v
        .block_entities
        .iter()
        .map(|(p, t)| {
            let r = *p - v.area.min;
            let id = text(get(t, "id")).unwrap_or_default().to_string();
            let mut data = t.clone();
            if let Nbt::Compound(m) = &mut data {
                m.remove("id");
            }
            compound(vec![
                ("Pos", Nbt::IntArray(IntArray::new(vec![r.x, r.y, r.z]))),
                ("Id", Nbt::String(id)),
                ("Data", data),
            ])
        })
        .collect();
    let entities = v
        .entities
        .iter()
        .map(|e| {
            let (id, pos, mut tag) = entity_parts(e, v.area.min);
            tag.retain(|k, _| k != "id" && k != "Pos");
            compound(vec![("Pos", pos), ("Id", Nbt::String(id)), ("Data", Nbt::Compound(tag))])
        })
        .collect();
    let blocks = compound(vec![
        ("Palette", palette),
        ("Data", Nbt::ByteArray(ByteArray::new(to_varints(&v.blocks)))),
        ("BlockEntities", Nbt::List(bes)),
    ]);
    let meta = compound(vec![("Name", Nbt::String(s.name.clone())), ("Author", Nbt::String(s.author.clone()))]);
    let version = if s.data_version > 0 { s.data_version } else { DATA_VERSION };
    compound(vec![(
        "Schematic",
        compound(vec![
            ("Version", Nbt::Int(3)),
            ("DataVersion", Nbt::Int(version)),
            ("Metadata", meta),
            ("Width", Nbt::Short(size.x as i16)),
            ("Height", Nbt::Short(size.y as i16)),
            ("Length", Nbt::Short(size.z as i16)),
            ("Offset", Nbt::IntArray(IntArray::new(vec![0, 0, 0]))),
            ("Blocks", blocks),
            ("Entities", Nbt::List(entities)),
        ]),
    )])
}

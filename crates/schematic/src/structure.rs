//! The game's own structure file (`.nbt`, from structure blocks): a palette and a list of the
//! blocks that are not structure void.

use crate::{
    DATA_VERSION, Schematic, compound, entity_parts, fits, float, get, int, list, state_from_compound, state_to_compound, text, triple,
};
use anyhow::{Context, Result, bail};
use rdk_core::nbt::Nbt;
use rdk_core::{Area, Entity, Pos, Volume};

/// How far from its corner a structure may have blocks. The game has no such limit, but no build
/// comes near this and a damaged file would ask for more memory than there is.
const FURTHEST: i32 = 2048;

pub fn read(root: &Nbt) -> Result<Schematic> {
    let [x, y, z] = triple(get(root, "size")).context("no size")?;
    if x <= 0 || y <= 0 || z <= 0 {
        bail!("an empty structure");
    }
    if [x, y, z].iter().any(|n| *n > 1 << 29) {
        bail!("a structure of {x} {y} {z} blocks is too large");
    }
    let palette_tag = match get(root, "palette") {
        Some(p) => list(Some(p)),
        // Several palettes are variants of one structure; the first is the base.
        None => list(list(get(root, "palettes")).first()),
    };
    let palette = palette_tag.iter().map(state_from_compound).collect::<Result<Vec<_>>>()?;
    let pos = |b: &Nbt| {
        let [x, y, z] = triple(get(b, "pos")).context("a block has no pos")?;
        anyhow::Ok(Pos::new(x as i32, y as i32, z as i32))
    };
    // `StructureTemplate.placeInWorld` places every block listed, also those outside the size.
    let mut area = Area::new(Pos::new(0, 0, 0), Pos::new(x as i32 - 1, y as i32 - 1, z as i32 - 1));
    for b in list(get(root, "blocks")) {
        let p = pos(b)?;
        if [p.x, p.y, p.z].iter().any(|c| c.abs() > FURTHEST) {
            bail!("a block is at {} {} {}, too far from the structure's corner", p.x, p.y, p.z);
        }
        area.min = Pos::new(area.min.x.min(p.x), area.min.y.min(p.y), area.min.z.min(p.z));
        area.max = Pos::new(area.max.x.max(p.x), area.max.y.max(p.y), area.max.z.max(p.z));
    }
    fits(area)?;
    let mut v = Volume::new(area);
    for b in list(get(root, "blocks")) {
        let p = pos(b)?;
        let state = int(get(b, "state")).context("a block has no state")? as usize;
        let s = palette.get(state).context("a block's state is past the palette")?;
        v.set(p, s.clone());
        if let Some(n) = get(b, "nbt") {
            v.block_entities.insert(p, n.clone());
        }
    }
    for e in list(get(root, "entities")) {
        let p = list(get(e, "pos"));
        let Some(n) = get(e, "nbt") else { continue };
        let Some(id) = text(get(n, "id")) else { continue };
        let (Some(x), Some(y), Some(z)) = (float(p.first()), float(p.get(1)), float(p.get(2))) else { continue };
        v.entities.push(Entity {
            id: id.strip_prefix("minecraft:").unwrap_or(id).to_string(),
            pos: [x, y, z],
            uuid: None,
            nbt: Some(n.clone()),
        });
    }
    Ok(Schematic {
        volume: v,
        name: String::new(),
        author: text(get(root, "author")).unwrap_or_default().to_string(),
        data_version: int(get(root, "DataVersion")).unwrap_or(0) as i32,
    })
}

pub fn write(s: &Schematic) -> Nbt {
    let v = &s.volume;
    let size = v.area.size();
    let blocks = v
        .area
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let r = p - v.area.min;
            let mut pairs = vec![
                ("pos", Nbt::List(vec![Nbt::Int(r.x), Nbt::Int(r.y), Nbt::Int(r.z)])),
                ("state", Nbt::Int(v.blocks[i] as i32)),
            ];
            if let Some(t) = v.block_entities.get(&p) {
                pairs.push(("nbt", t.clone()));
            }
            compound(pairs)
        })
        .collect();
    let entities = v
        .entities
        .iter()
        .map(|e| {
            let (id, pos, mut tag) = entity_parts(e, v.area.min);
            tag.insert("id".into(), Nbt::String(id));
            tag.insert("Pos".into(), pos.clone());
            let block = |i: usize, min: i32| Nbt::Int(e.pos[i].floor() as i32 - min);
            let at = vec![block(0, v.area.min.x), block(1, v.area.min.y), block(2, v.area.min.z)];
            compound(vec![("pos", pos), ("blockPos", Nbt::List(at)), ("nbt", Nbt::Compound(tag))])
        })
        .collect();
    let version = if s.data_version > 0 { s.data_version } else { DATA_VERSION };
    compound(vec![
        ("DataVersion", Nbt::Int(version)),
        ("size", Nbt::List(vec![Nbt::Int(size.x), Nbt::Int(size.y), Nbt::Int(size.z)])),
        (
            "palette",
            Nbt::List(
                v.palette.iter().map(|st| state_to_compound(st, version >= crate::LOWERCASE_STATE_KEYS)).collect(),
            ),
        ),
        ("blocks", Nbt::List(blocks)),
        ("entities", Nbt::List(entities)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_outside_the_size_are_read_where_they_are() {
        let ints = |l: [i32; 3]| Nbt::List(l.map(Nbt::Int).to_vec());
        let file = |at: [i32; 3]| {
            compound(vec![
                ("size", ints([2, 1, 2])),
                ("palette", Nbt::List(vec![compound(vec![("Name", Nbt::String("minecraft:stone".into()))])])),
                ("blocks", Nbt::List(vec![compound(vec![("pos", ints(at)), ("state", Nbt::Int(0))])])),
            ])
        };
        for at in [[2, 0, 0], [0, 3, 1], [-1, 0, 0]] {
            let v = read(&file(at)).unwrap().volume;
            let solid: Vec<Pos> = v.solid().map(|(p, _)| p).collect();
            assert_eq!(solid, [Pos::new(at[0], at[1], at[2])]);
        }
        assert!(read(&file([i32::MAX, 0, 0])).is_err());
    }
}

use crate::{decode_nbt, encode_nbt};
use anyhow::Result;
use rdk_core::{Pos, Volume};
use rdk_schematic::Schematic;

/// Brings a schematic saved by an older game up to the bench server's version with the game's own
/// data fixers. Block states, block entities and items in them are all upgraded.
pub fn upgrade(server: &mut rdk_real::Server, s: &Schematic) -> Result<Schematic> {
    let now = server.call("hello", serde_json::Value::Null)?["data_version"].as_i64().unwrap_or(0) as i32;
    if s.data_version == now || s.data_version == 0 {
        return Ok(s.clone());
    }
    // Large schematics go over in pieces, so the server's memory is not the limit.
    const PIECE: i32 = 48;
    let area = s.volume.area;
    if area.volume() > (PIECE * PIECE * PIECE) as usize {
        let meta = |volume: Volume| Schematic {
            volume,
            name: s.name.clone(),
            author: s.author.clone(),
            data_version: s.data_version,
        };
        let mut out = meta(Volume::new(area));
        let mut x = area.min.x;
        while x <= area.max.x {
            let mut y = area.min.y;
            while y <= area.max.y {
                let mut z = area.min.z;
                while z <= area.max.z {
                    let piece =
                        rdk_core::Area::new(Pos::new(x, y, z), Pos::new(x + PIECE - 1, y + PIECE - 1, z + PIECE - 1));
                    let part = meta(s.volume.crop(piece));
                    // A structure has no position, so the upgraded piece comes back at the origin.
                    let done = upgrade(server, &part)?.volume.moved_to(part.volume.area.min);
                    out.volume.paste(&done);
                    z += PIECE;
                }
                y += PIECE;
            }
            x += PIECE;
        }
        out.data_version = now;
        return Ok(out);
    }
    let mut named = s.clone();
    rdk_schematic::name_block_entities(&mut named.volume);
    let tag = encode_nbt(&rdk_schematic::to_structure(&named))?;
    let r = server.call("upgrade", serde_json::json!({ "structure": tag, "data_version": s.data_version }))?;
    let text = r["structure"].as_str().ok_or_else(|| anyhow::anyhow!("no structure in the reply"))?;
    let mut out = rdk_schematic::from_structure(&decode_nbt(text)?)?;
    out.name = s.name.clone();
    out.data_version = now;
    Ok(out)
}

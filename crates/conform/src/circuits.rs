//! Real machines as cases: a schematic pasted as it is, left to run, then each of its levers and
//! buttons used in turn. Cases made this way are big, so shrinking starts by cutting away what is
//! far from where the traces part, then drops blocks in halves, quarters and so on.

use crate::{Case, Step, decode_nbt, encode_nbt};
use anyhow::Result;
use rdk_core::{Pos, Volume};
use rdk_schematic::Schematic;

/// Ticks to let a machine settle after pasting, and after each input.
const SETTLE: u32 = 40;
/// The most inputs used, so huge builds stay quick.
const MAX_INPUTS: usize = 12;

/// A case from a schematic: its blocks and block entities, a wait, then each lever and button used,
/// with waits between.
pub fn case_from_volume(v: &Volume, name: &str, profile: &str) -> Result<Case> {
    let mut setup = Vec::new();
    let mut inputs = Vec::new();
    for (p, s) in v.solid() {
        let r = p - v.area.min;
        setup.push((r.x, r.y, r.z, s.full()));
        let id = s.short_name();
        if id == "lever" || id.ends_with("_button") {
            inputs.push(r);
        }
    }
    let mut block_entities = Vec::new();
    for (p, tag) in &v.block_entities {
        let r = *p - v.area.min;
        block_entities.push((r.x, r.y, r.z, encode_nbt(tag)?));
    }
    let mut steps = vec![Step::Wait { ticks: SETTLE }];
    for at in inputs.into_iter().take(MAX_INPUTS) {
        steps.push(Step::Use { at, look: None });
        steps.push(Step::Wait { ticks: SETTLE });
    }
    Ok(Case {
        name: name.into(),
        profile: profile.into(),
        setup,
        block_entities,
        steps,
        start: None,
        dimension: None,
        random_tick_speed: None,
        experiments: Vec::new(),
        drift: None,
        trace: None,
    })
}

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
    let tag = encode_nbt(&rdk_schematic::to_structure(s))?;
    let r = server.call("upgrade", serde_json::json!({ "structure": tag, "data_version": s.data_version }))?;
    let text = r["structure"].as_str().ok_or_else(|| anyhow::anyhow!("no structure in the reply"))?;
    let mut out = rdk_schematic::from_structure(&decode_nbt(text)?)?;
    out.name = s.name.clone();
    out.data_version = now;
    Ok(out)
}

/// The case with only the blocks within `radius` of `center` (and their block entities).
pub fn crop(case: &Case, center: Pos, radius: i32) -> Case {
    let near = |x: i32, y: i32, z: i32| {
        (x - center.x).abs() <= radius && (y - center.y).abs() <= radius && (z - center.z).abs() <= radius
    };
    let mut c = case.clone();
    c.setup.retain(|&(x, y, z, _)| near(x, y, z));
    c.block_entities.retain(|&(x, y, z, _)| near(x, y, z));
    c.steps.retain(|s| s.target().is_none_or(|p| near(p.x, p.y, p.z)));
    c
}

/// Drops setup blocks in ever smaller groups while `fails` holds (Zeller's ddmin, removal only).
pub fn shrink_blocks(case: &Case, mut fails: impl FnMut(&Case) -> bool) -> Case {
    let mut best = case.clone();
    let mut parts = 2;
    while best.setup.len() >= 2 {
        let n = best.setup.len();
        let size = n.div_ceil(parts);
        let mut cut = false;
        let mut start = 0;
        while start < best.setup.len() {
            let end = (start + size).min(best.setup.len());
            let mut c = best.clone();
            let gone: Vec<(i32, i32, i32)> = c.setup[start..end].iter().map(|b| (b.0, b.1, b.2)).collect();
            c.setup.drain(start..end);
            c.block_entities.retain(|b| !gone.contains(&(b.0, b.1, b.2)));
            if fails(&c) {
                best = c;
                cut = true;
            } else {
                start = end;
            }
        }
        if cut {
            parts = (parts - 1).max(2);
        } else if size == 1 {
            break;
        } else {
            parts = (parts * 2).min(best.setup.len());
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_crops_follow_the_mobs_feet() {
        let case: Case = serde_json::from_value(serde_json::json!({
            "name": "mob bounds", "profile": "p", "setup": [],
            "steps": [
                {"do":"summon_mob","at":[-9,1,0],"mob":"cow","height_16":24},
                {"do":"summon_mob","at":[9,1,0],"mob":"warden"},
                {"do":"wait","ticks":3}
            ]
        }))
        .unwrap();
        let feet = Pos::new(-9, 2, 0);
        assert_eq!(crate::mob_pos(feet.below(), 24), [-8.5, 102.5, 0.5]);
        assert!(case.area().contains(feet));
        assert!(case.area().contains(Pos::new(9, 1, 0)));
        assert_eq!(crop(&case, feet, 0).steps, [case.steps[0].clone(), Step::Wait { ticks: 3 }]);
    }

    #[test]
    fn ddmin_finds_the_two_blocks_that_matter() {
        let setup: Vec<_> = (0..300).map(|i| (i, 0, 0, "stone".to_string())).collect();
        let case = Case {
            name: "t".into(),
            profile: "p".into(),
            setup,
            block_entities: Vec::new(),
            steps: Vec::new(),
            start: None,
            dimension: None,
            random_tick_speed: None,
            experiments: Vec::new(),
            drift: None,
            trace: None,
        };
        let needs = |c: &Case| c.setup.iter().any(|b| b.0 == 17) && c.setup.iter().any(|b| b.0 == 230);
        let small = shrink_blocks(&case, needs);
        let xs: Vec<i32> = small.setup.iter().map(|b| b.0).collect();
        assert_eq!(xs, vec![17, 230]);
    }
}

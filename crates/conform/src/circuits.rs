//! Real machines as cases: a schematic pasted as it is, left to run, then each of its levers and
//! buttons used in turn. Cases made this way are big, so shrinking starts by cutting away what is
//! far from where the traces part, then drops blocks in halves, quarters and so on.

use crate::{Case, Elsewhere, Step, encode_nbt};
use anyhow::Result;
use rdk_core::nbt::Nbt;
use rdk_core::{Pos, Volume};
use rdk_sim::Dimension;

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
        elsewhere: Vec::new(),
        random_tick_speed: None,
        experiments: Vec::new(),
        chunks: None,
        drift: None,
        trace: None,
        contents: None,
    })
}

/// Adds a schematic to a case as what stands in another dimension, its lowest corner at `at`.
pub fn build_elsewhere(case: &mut Case, dimension: Dimension, v: &Volume, at: Pos) -> Result<()> {
    let moved = v.moved_to(at);
    let setup = moved.solid().map(|(p, s)| (p.x, p.y, p.z, s.full())).collect();
    let tag = |(p, t): (&Pos, &Nbt)| Ok((p.x, p.y, p.z, encode_nbt(t)?));
    let block_entities = moved.block_entities.iter().map(tag).collect::<Result<_>>()?;
    case.elsewhere.push(Elsewhere { dimension, setup, block_entities });
    Ok(())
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
    fn a_schematic_is_built_in_another_dimension() {
        let mut v = Volume::new(rdk_core::Area::new(Pos::new(3, 3, 3), Pos::new(4, 3, 3)));
        v.set(Pos::new(4, 3, 3), "barrel[facing=up,open=false]".parse().unwrap());
        let tag = rdk_core::nbt::from_snbt("{Items:[]}").unwrap();
        v.block_entities.insert(Pos::new(4, 3, 3), tag.clone());
        let mut case = case_from_volume(&v, "t", "p").unwrap();
        build_elsewhere(&mut case, Dimension::TheEnd, &v, Pos::new(0, 1, 0)).unwrap();
        let [end] = &case.elsewhere[..] else { panic!("{:?}", case.elsewhere) };
        assert_eq!(end.dimension, Dimension::TheEnd);
        let [(1, 1, 0, state)] = &end.setup[..] else { panic!("{:?}", end.setup) };
        assert!(state.contains("barrel["), "{state}");
        assert_eq!(end.block_entities, [(1, 1, 0, encode_nbt(&tag).unwrap())]);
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
            elsewhere: Vec::new(),
            random_tick_speed: None,
            experiments: Vec::new(),
            chunks: None,
            drift: None,
            trace: None,
            contents: None,
        };
        let needs = |c: &Case| c.setup.iter().any(|b| b.0 == 17) && c.setup.iter().any(|b| b.0 == 230);
        let small = shrink_blocks(&case, needs);
        let xs: Vec<i32> = small.setup.iter().map(|b| b.0).collect();
        assert_eq!(xs, vec![17, 230]);
    }
}

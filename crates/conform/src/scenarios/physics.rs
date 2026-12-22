//! How things are pushed, carried, held and thrown back.

use super::{NO_SPEED, tracks};
use crate::bench::{Setup, World, abs, at, number};
use crate::report::Report;
use anyhow::Result;
use rdk_core::Area;

/// A stone trough along x from 0 to `end`, three wide and open above, with water sources in its
/// first row; `z` is the middle of its floor.
fn trough(w: &mut World, z: i32, end: i32) -> Result<()> {
    w.fill(at(-1, 0, z - 2), at(end + 1, 4, z + 2), "stone")?;
    w.fill(at(0, 1, z - 1), at(end, 4, z + 1), "air")?;
    for side in -1..=1 {
        w.set(at(0, 1, z + side), "water[level=0]")?;
    }
    Ok(())
}

/// Iron golems in the water of a farm: they never run out of breath, and a stream and a bubble
/// column carry them.
pub fn golem_trap(w: &mut World, r: &mut Report) -> Result<()> {
    // Under a roof in a full tank, beside a cow, which does drown.
    w.reset(&Setup::new((-2, 0, -2), (12, 8, 2)))?;
    for (x, mob) in [(0, "iron_golem"), (8, "cow")] {
        w.fill(at(x - 2, 0, -2), at(x + 2, 6, 2), "glass")?;
        w.fill(at(x - 1, 1, -1), at(x + 1, 5, 1), "water[level=0]")?;
        let tag = format!(r#"{{CustomName:"{mob}",PersistenceRequired:1b,{NO_SPEED}}}"#);
        w.summon(mob, [x as f64 + 0.5, 1.0, 0.5], &tag)?;
    }
    let area = Area::new(at(-2, 0, -2), at(12, 8, 2));
    let samples = w.sample(400, 20, area, true)?;
    for mob in ["iron_golem", "cow"] {
        let state: Vec<_> = samples
            .iter()
            .map(|s| s.iter().find(|e| e.name == mob).map(|e| (number(e.get(&["Air"])), number(e.get(&["Health"])))))
            .collect();
        r.exact(format!("{mob} under water, breath and health every 20 ticks"), state);
    }

    // A stream carries one that takes no step of its own.
    w.reset(&Setup::new((-1, 0, -2), (9, 6, 2)))?;
    trough(w, 0, 8)?;
    w.tick(80)?;
    let changes = w.changes()?;
    r.events("the stream spreads", changes);
    w.summon("iron_golem", [1.5, 1.0, 0.5], &format!(r#"{{CustomName:"golem",{NO_SPEED}}}"#))?;
    let samples = w.sample(300, 1, Area::new(at(-1, 0, -2), at(9, 6, 2)), false)?;
    r.track("a golem in a stream", tracks(&samples, &["golem".into()]).remove(0));

    // A bubble column three wide lifts one, and a downward one holds it.
    w.reset(&Setup::new((-2, 0, -2), (10, 60, 2)))?;
    for (x, floor, drag) in [(0, "soul_sand", false), (8, "magma_block", true)] {
        w.fill(at(x - 2, 0, -2), at(x + 2, 12, 2), "glass")?;
        w.fill(at(x - 1, 0, -1), at(x + 1, 0, 1), floor)?;
        w.fill(at(x - 1, 1, -1), at(x + 1, 10, 1), &format!("bubble_column[drag={drag}]"))?;
        w.fill(at(x - 1, 11, -1), at(x + 1, 12, 1), "air")?;
        let y = if drag { 7.0 } else { 1.0 };
        w.summon("iron_golem", [x as f64 + 0.5, y, 0.5], &format!(r#"{{CustomName:"{floor}",{NO_SPEED}}}"#))?;
    }
    let samples = w.sample(120, 1, Area::new(at(-2, 0, -2), at(10, 60, 2)), false)?;
    let names = ["soul_sand".to_string(), "magma_block".to_string()];
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(format!("a golem in the bubbles over {n}"), t);
    }

    // Free to walk, golems reach the end of the stream sooner or later.
    let lanes = 48;
    w.reset(&Setup::new((-1, 0, -2), (9, 6, 6 * lanes)))?;
    for lane in 0..lanes {
        trough(w, 6 * lane, 8)?;
    }
    w.tick(80)?;
    for lane in 0..lanes {
        w.summon("iron_golem", [1.5, 1.0, 6.0 * lane as f64 + 0.5], &format!(r#"{{CustomName:"{lane}"}}"#))?;
    }
    let samples = w.sample(400, 1, Area::new(at(-1, 0, -2), at(9, 6, 6 * lanes)), false)?;
    let names: Vec<String> = (0..lanes).map(|l| l.to_string()).collect();
    let times = tracks(&samples, &names)
        .iter()
        .map(|t| t.iter().position(|p| p.is_some_and(|p| p[0] > 7.0)).unwrap_or(400) as f64)
        .collect();
    r.sample("ticks for a walking golem to go through the stream", times);
    Ok(())
}

/// Things put inside a block, still or moving, come to rest on the planes of its shape.
pub fn stuck_entities(w: &mut World, r: &mut Report) -> Result<()> {
    const BLOCKS: &[&str] = &[
        "oak_stairs[facing=north,half=bottom,shape=straight]",
        "oak_stairs[facing=east,half=bottom,shape=straight]",
        "oak_stairs[facing=south,half=top,shape=straight]",
        "oak_stairs[facing=west,half=bottom,shape=inner_left]",
        "oak_stairs[facing=north,half=top,shape=outer_right]",
        "hopper[facing=down]",
        "hopper[facing=east]",
        "piston_head[facing=up,short=false]",
        "piston_head[facing=up,short=true]",
        "piston_head[facing=north,short=false]",
        "piston_head[facing=down,short=false]",
        "cauldron",
        "lectern[facing=north]",
        "anvil[facing=north]",
        "brewing_stand",
        "end_portal_frame[eye=true]",
        "grindstone[face=floor,facing=north]",
        "snow[layers=7]",
        "soul_sand",
        "chest[facing=north]",
    ];
    const HEIGHTS: [f64; 6] = [0.05, 0.2, 0.4, 0.6, 0.8, 0.95];
    const MOTIONS: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [0.2, -0.3, 0.1], [-0.15, 0.25, -0.3]];
    // `Entity.collide` treats each kind's box the same way; a wide and a narrow one differ in which
    // planes they meet.
    for (kind, dx) in [("tnt", 0.0), ("armor_stand", 0.17)] {
        let end = at(4 * BLOCKS.len() as i32, 6, 4 * (HEIGHTS.len() * MOTIONS.len()) as i32);
        let setup = Setup::new((-2, -1, -2), (end.x, end.y, end.z));
        w.reset(&setup)?;
        w.fill(at(-2, -1, -2), at(end.x, -1, end.z), "stone")?;
        let mut names = Vec::new();
        for (i, block) in BLOCKS.iter().enumerate() {
            for j in 0..HEIGHTS.len() * MOTIONS.len() {
                let p = at(4 * i as i32, 1, 4 * j as i32);
                w.put(&[(p, block, "")])?;
                let (h, m) = (HEIGHTS[j % HEIGHTS.len()], MOTIONS[j / HEIGHTS.len()]);
                let name = format!("{i} {j}");
                let tag =
                    format!(r#"{{CustomName:"{name}",fuse:20000s,Motion:[{:?}d,{:?}d,{:?}d]}}"#, m[0], m[1], m[2]);
                w.summon(kind, [p.x as f64 + 0.5 + dx, p.y as f64 + h, p.z as f64 + 0.5 + dx], &tag)?;
                names.push(name);
            }
        }
        let samples = w.sample(12, 1, setup.area, false)?;
        let tracks = tracks(&samples, &names);
        for (block, all) in BLOCKS.iter().zip(tracks.chunks(HEIGHTS.len() * MOTIONS.len())) {
            // Twelve samples of each height in turn, for each motion in turn.
            r.track(format!("{kind} in {block}"), all.concat());
        }
    }
    Ok(())
}

/// Leads pull boats and animals over a stretch, and break past their length.
pub fn leads(w: &mut World, r: &mut Report) -> Result<()> {
    const REACH: [f64; 6] = [4.0, 6.5, 8.0, 10.0, 11.5, 13.5];
    let end = 6 * 2 * REACH.len() as i32;
    let setup = Setup::new((-2, 0, -4), (18, 10, end));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -4), at(18, 0, end), "stone")?;
    let mut names = Vec::new();
    for (k, kind) in ["oak_boat", "cow"].into_iter().enumerate() {
        for (i, reach) in REACH.iter().enumerate() {
            let post = at(0, 1, 6 * (k * REACH.len() + i) as i32);
            w.put(&[(post, "oak_fence", "")])?;
            let name = format!("{kind} on a lead {reach} blocks away");
            let knot = abs(post).replace(' ', ",");
            let still = if kind == "cow" { NO_SPEED } else { "Rotation:[0f,0f]" };
            let tag = format!(r#"{{CustomName:"{name}",leash:[I;{knot}],{still}}}"#);
            w.summon(kind, [reach + 0.5, 1.0, post.z as f64 + 0.5], &tag)?;
            names.push(name);
        }
    }
    let samples = w.sample(100, 1, setup.area, false)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
    }
    let left = w.entities(setup.area)?;
    let count = |id: &str| left.iter().filter(|e| e.id == id).count();
    r.exact("knots left and leads dropped", (count("leash_knot"), count("item")));
    Ok(())
}

/// Boats and minecarts fall on what throws them back, and run into each other.
pub fn vehicle_bounces(w: &mut World, r: &mut Report) -> Result<()> {
    const FLOORS: [&str; 5] =
        ["slime_block", "red_bed[facing=north,part=head]", "honey_block", "stone", "hay_block[axis=y]"];
    let kinds = ["oak_boat", "oak_chest_boat", "minecart", "hopper_minecart"];
    let setup = Setup::new((-2, 0, -2), (8 * FLOORS.len() as i32, 14, 8 * kinds.len() as i32 + 14));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (i, floor) in FLOORS.iter().enumerate() {
        for (k, kind) in kinds.iter().enumerate() {
            let p = at(8 * i as i32, 1, 8 * k as i32);
            w.fill(at(p.x - 1, 1, p.z - 1), at(p.x + 1, 1, p.z + 1), floor)?;
            let name = format!("{kind} falling on {}", floor.split('[').next().unwrap_or(floor));
            let y = 5.0 + 0.3 * k as f64;
            w.summon(kind, [p.x as f64 + 0.5, y, p.z as f64 + 0.5], &format!(r#"{{CustomName:"{name}"}}"#))?;
            names.push(name);
        }
    }
    // A moving minecart meets one at rest on a rail, and a boat another on ice.
    let z = 8 * kinds.len() as i32 + 2;
    w.fill(at(0, 1, z), at(16, 1, z), "stone")?;
    w.fill(at(0, 2, z), at(16, 2, z), "rail[shape=east_west]")?;
    w.fill(at(0, 1, z + 4), at(16, 1, z + 8), "ice")?;
    for (name, kind, x, z, vx) in [
        ("the minecart that runs", "minecart", 1.5, z as f64 + 0.5, 0.4),
        ("the minecart it meets", "minecart", 5.5, z as f64 + 0.5, 0.0),
        ("the boat that slides", "oak_boat", 1.5, z as f64 + 6.5, 0.6),
        ("the boat it meets", "oak_boat", 6.0, z as f64 + 6.5, 0.0),
    ] {
        let y = if kind == "minecart" { 2.0625 } else { 2.0 };
        w.summon(kind, [x, y, z], &format!(r#"{{CustomName:"{name}",Motion:[{vx:?}d,0.0d,0.0d]}}"#))?;
        names.push(name.to_string());
    }
    let samples = w.sample(120, 1, setup.area, false)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
    }
    Ok(())
}

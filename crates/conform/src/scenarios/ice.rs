use super::devices::SOMEONE;
use super::{NO_SPEED, tracks, within};
use crate::Event;
use crate::bench::{Act, Setup, World, abs, at};
use crate::report::Report;
use anyhow::Result;
use rdk_core::{Area, Dir};
use rdk_sim::Dimension;
use std::collections::BTreeMap;

pub fn fluids_and_ice(w: &mut World, r: &mut Report) -> Result<()> {
    const WASHED: [&str; 8] = [
        "redstone_wire",
        "torch",
        "repeater[facing=west]",
        "comparator[facing=west]",
        "lever[face=floor]",
        "short_grass",
        "snow[layers=2]",
        "oak_sapling",
    ];
    for fluid in ["lava", "water"] {
        let end = 4 * WASHED.len() as i32;
        w.reset(&Setup::new((-2, 0, -2), (6, 5, end)))?;
        for (i, block) in WASHED.iter().enumerate() {
            let z = 4 * i as i32;
            w.fill(at(-1, 0, z - 1), at(5, 2, z + 1), "stone")?;
            w.fill(at(0, 1, z), at(4, 2, z), "air")?;
            w.put(&[(
                at(2, 0, z),
                if block.contains("sap") || block.contains("grass") { "dirt" } else { "stone" },
                "",
            )])?;
            w.put(&[(at(2, 1, z), block, ""), (at(2, 3, z), "sculk_sensor", "")])?;
        }
        w.tick(5)?;
        for i in 0..WASHED.len() as i32 {
            w.set(at(0, 1, 4 * i), &format!("{fluid}[level=0]"))?;
        }
        w.tick(160)?;
        let events = w.changes()?;
        let sensor = |e: &&Event| e.6.starts_with("sculk_sensor");
        let mut heard = BTreeMap::new();
        for (i, block) in WASHED.iter().enumerate() {
            let z = 4 * i as i32;
            let mut lane = within(&events, Area::new(at(-2, 0, z - 1), at(6, 5, z + 1)));
            if fluid == "lava" {
                // The dropped item moves at random, and falls into the lava at some point.
                let first = lane.iter().filter(sensor).find(|e| e.6.contains("phase=active"));
                *heard.entry(format!("{:?}", first.map(|e| e.0))).or_default() += 1;
                lane.retain(|e| !sensor(&e));
            }
            r.events(format!("{fluid} over {block}"), lane);
        }
        r.counts(format!("{fluid}: when the sensors first hear something"), heard);
    }

    // The name, the ice's offset from the water, the ice and the fluid.
    type Cell = (&'static str, (i32, i32, i32), &'static str, &'static str);
    const CELLS: &[Cell] = &[
        ("east", (1, 0, 0), "blue_ice", "water[level=0]"),
        ("north", (0, 0, -1), "blue_ice", "water[level=0]"),
        ("above", (0, 1, 0), "blue_ice", "water[level=0]"),
        ("below", (0, -1, 0), "blue_ice", "water[level=0]"),
        ("across", (1, 0, 1), "blue_ice", "water[level=0]"),
        ("packed", (1, 0, 0), "packed_ice", "water[level=0]"),
        ("a wet slab", (1, 0, 0), "blue_ice", "oak_slab[type=bottom,waterlogged=true]"),
        ("running water", (1, 0, 0), "blue_ice", "water[level=3]"),
        ("lava", (1, 0, 0), "blue_ice", "lava[level=0]"),
    ];
    let end = 6 * CELLS.len() as i32;
    w.reset(&Setup::new((-2, -1, -2), (end, 4, 22)))?;
    for (i, (_, (x, y, z), ice, _)) in CELLS.iter().enumerate() {
        let c = at(6 * i as i32, 1, 0);
        w.fill(at(c.x - 2, 0, -2), at(c.x + 2, 3, 2), "stone")?;
        w.fill(at(c.x, 1, 0), at(c.x, 3, 0), "air")?;
        w.put(&[(at(c.x + x, c.y + y, z + c.z), ice, "")])?;
        // Here the ice is placed beside the water.
        w.fill(at(c.x - 2, 0, 4), at(c.x + 2, 3, 8), "stone")?;
        w.fill(at(c.x, 1, 6), at(c.x, 3, 6), "air")?;
        // Here the water flows past the ice.
        w.fill(at(c.x - 1, 0, 10), at(c.x + 1, 3, 20), "stone")?;
        w.fill(at(c.x, 1, 11), at(c.x, 3, 19), "air")?;
        w.put(&[(at(c.x + x, c.y + y, 16 + z), ice, "")])?;
    }
    for (i, (.., fluid)) in CELLS.iter().enumerate() {
        w.set(at(6 * i as i32, 1, 0), fluid)?;
        w.set(at(6 * i as i32, 1, 6), fluid)?;
        w.set(at(6 * i as i32, 1, 11), fluid)?;
    }
    w.tick(20)?;
    for (i, (_, (x, y, z), ice, _)) in CELLS.iter().enumerate() {
        w.set(at(6 * i as i32 + x, 1 + y, 6 + z), ice)?;
    }
    w.tick(120)?;
    let events = w.changes()?;
    for (i, (name, ..)) in CELLS.iter().enumerate() {
        let x = 6 * i as i32;
        for (z, end, what) in [(-2, 2, "put beside"), (4, 8, "there before"), (10, 20, "running past")] {
            let area = Area::new(at(x - 2, 0, z), at(x + 2, 3, end));
            r.events(format!("blue ice, {name}: {what}"), within(&events, area));
        }
    }

    brittle_ice(w, r)
}

fn brittle_ice(w: &mut World, r: &mut Report) -> Result<()> {
    const ON: [&str; 8] = ["villager", "cow", "stray", "frostbite", "skeleton", "armor_stand", "iron_golem", "chicken"];
    for griefing in [true, false] {
        let end = 6 * ON.len() as i32;
        w.reset(&Setup::new((-3, -4, -3), (12, 6, end)))?;
        w.command(&format!("gamerule mob_griefing {griefing}"))?;
        for (i, mob) in ON.iter().enumerate() {
            let z = 6 * i as i32;
            for (x, stays) in [(0, true), (8, false)] {
                w.fill(at(x - 1, 1, z), at(x + 1, 1, z), "brittle_ice[age=0]")?;
                let tag = format!(r#"{{CustomName:"{mob} {stays}",PersistenceRequired:1b,{NO_SPEED}}}"#);
                w.summon(mob, [x as f64 + 0.5, 2.0, z as f64 + 0.5], &tag)?;
            }
        }
        w.tick(3)?;
        for mob in ON {
            w.command(&format!(r#"tp @e[name="{mob} false"] {}"#, abs(at(10, -30, 0))))?;
        }
        w.tick(160)?;
        let events = w.changes()?;
        for (i, mob) in ON.iter().enumerate() {
            let z = 6 * i as i32;
            for (x, what) in [(0, "stands on"), (8, "leaves")] {
                let area = Area::new(at(x - 2, 0, z - 1), at(x + 2, 2, z + 1));
                r.events(format!("mob_griefing {griefing}: a {mob} {what} brittle ice"), within(&events, area));
            }
        }
    }
    w.command("gamerule mob_griefing true")
}

pub fn icicles(w: &mut World, r: &mut Report) -> Result<()> {
    const ROOTS: [&str; 7] = ["packed_ice", "blue_ice", "ice", "stone", "snow_block", "dripstone_block", "brittle_ice"];
    const EACH: i32 = 64;
    let setup = Setup { random_tick_speed: 200, ..Setup::new((-1, 0, -1), (2 * EACH, 14, 2 * ROOTS.len() as i32 + 3)) };
    w.reset(&setup)?;
    for x in 0..EACH {
        for (i, root) in ROOTS.iter().enumerate() {
            let p = at(2 * x, 13, 2 * i as i32);
            w.put(&[(p, root, ""), (p.below(), "icicle[vertical_direction=down,thickness=tip,attached=true]", "")])?;
        }
        // An icicle from the floor and one from above, two blocks apart, grow to meet.
        let z = 2 * ROOTS.len() as i32;
        w.put(&[
            (at(2 * x, 13, z), "packed_ice", ""),
            (at(2 * x, 12, z), "icicle[vertical_direction=down,thickness=tip,attached=true]", ""),
            (at(2 * x, 9, z), "packed_ice", ""),
            (at(2 * x, 10, z), "icicle[vertical_direction=up,thickness=tip,attached=true]", ""),
        ])?;
    }
    for (ticks, when) in [(300, "early"), (1200, "later"), (6000, "in the end")] {
        w.tick(ticks)?;
        let v = w.volume(setup.area)?;
        for (i, root) in ROOTS.iter().chain(&["one below"]).enumerate() {
            let mut seen = BTreeMap::new();
            for x in 0..EACH {
                let mut said = Vec::new();
                for y in (0..=12).rev() {
                    let b = v.get(at(2 * x, y, 2 * i as i32));
                    if b.short_name() == "icicle" {
                        said.push(format!("{y}:{}", b.to_string().trim_start_matches("icicle")));
                    }
                }
                *seen.entry(said.join(" ")).or_insert(0) += 1;
            }
            r.counts(format!("icicles under {root}, {when}"), seen);
        }
    }

    // The name, the position of the heat source and its block.
    type Melt = (&'static str, (i32, i32, i32), &'static str);
    const NEAR: &[Melt] = &[
        ("nothing", (0, 0, 0), "air"),
        ("a torch", (1, 5, 0), "torch"),
        ("a soul torch", (1, 5, 0), "soul_torch"),
        ("a redstone torch", (1, 5, 0), "redstone_torch"),
        ("magma just below", (0, 4, 0), "magma_block"),
        ("magma two below", (0, 3, 0), "magma_block"),
        ("magma three below", (0, 2, 0), "magma_block"),
        ("a campfire below", (0, 4, 0), "campfire"),
        ("lava two below", (0, 3, 0), "lava[level=0]"),
    ];
    for dimension in [Dimension::Overworld, Dimension::TheNether] {
        let end = 40 * NEAR.len() as i32;
        w.reset(&Setup { dimension, random_tick_speed: 400, ..Setup::new((-2, 0, -2), (end, 12, 14)) })?;
        for (i, (_, (x, y, z), block)) in NEAR.iter().enumerate() {
            let c = 40 * i as i32;
            w.fill(at(c - 2, 0, -2), at(c + 2, 0, 12), "stone")?;
            w.fill(at(c, 7, 0), at(c, 7, 0), "stone")?;
            w.put(&[
                (at(c, 6, 0), "icicle[vertical_direction=down,thickness=frustum,attached=true]", ""),
                (at(c, 5, 0), "icicle[vertical_direction=down,thickness=tip,attached=false]", ""),
                (at(c, 1, 8), "stone", ""),
                (at(c, 2, 8), "icicle[vertical_direction=up,thickness=frustum,attached=true]", ""),
                (at(c, 3, 8), "icicle[vertical_direction=up,thickness=tip,attached=false]", ""),
            ])?;
            if *block != "air" {
                let hold = at(c + x, y - 1, *z);
                w.put(&[(hold, "stone", "")])?;
                w.set(at(c + x, *y, *z), block)?;
                if *x == 1 {
                    w.put(&[(at(c + 1, 2, 8), "stone", "")])?;
                    w.set(at(c + 1, 3, 8), block)?;
                }
            }
        }
        w.tick(1200)?;
        for (i, (name, ..)) in NEAR.iter().enumerate() {
            let c = 40 * i as i32;
            let mut left = Vec::new();
            for (y, z) in [(6, 0), (5, 0), (2, 8), (3, 8)] {
                left.push(w.block(at(c, y, z))?);
            }
            r.exact(format!("{}: icicles with {name}", dimension.id()), left);
            let fallen = w.entities(Area::new(at(c - 2, 0, -2), at(c + 2, 12, 12)))?;
            let mut kinds: Vec<&str> = fallen.iter().map(|e| e.id.as_str()).collect();
            kinds.sort();
            r.exact(format!("{}: what fell with {name}", dimension.id()), kinds);
        }
    }
    Ok(())
}

pub fn plants_and_walls(w: &mut World, r: &mut Report) -> Result<()> {
    w.reset(&Setup::new((-3, 0, -3), (40, 8, 30)))?;
    w.fill(at(-3, 0, -3), at(40, 0, 30), "stone")?;
    const OVER: [&str; 6] = ["honey_block", "slime_block", "stone", "glass", "soul_sand", "mud"];
    for (i, over) in OVER.iter().enumerate() {
        let x = 4 * i as i32;
        for dz in [-1, 1] {
            w.put(&[(at(x, 1, dz), "stone", "")])?;
        }
        w.set(at(x, 1, 0), "cobblestone_wall")?;
        w.set(at(x, 2, 0), over)?;
        let wall = w.block(at(x, 1, 0))?;
        r.exact(format!("a wall under {over}"), wall);
    }

    for (i, (state, held)) in [
        ("birch_leaves[distance=1]", "oak_leaves[distance=2]"),
        ("birch_leaves[distance=2]", "oak_leaves[distance=2]"),
        ("birch_leaves[distance=7]", "oak_leaves[distance=2]"),
        ("birch_leaves[distance=1]", "oak_leaves[distance=7]"),
        ("air", "oak_leaves[distance=2]"),
        ("oak_log[axis=y]", "oak_leaves[distance=2]"),
    ]
    .iter()
    .enumerate()
    {
        let z = 6 + 3 * i as i32;
        w.put(&[
            (at(0, 1, z), "oak_log[axis=y]", ""),
            (at(1, 1, z), "oak_leaves[distance=1]", ""),
            (at(2, 1, z), held, ""),
            (at(3, 1, z), "oak_leaves[distance=3]", ""),
            (at(4, 1, z), "observer[facing=west,powered=false]", ""),
        ])?;
        w.set(at(1, 1, z), state)?;
    }
    w.tick(20)?;
    r.events("walls and leaves", w.changes()?);

    const GROUND: [&str; 12] = [
        "glass",
        "oak_fence",
        "stone",
        "oak_slab[type=bottom]",
        "oak_slab[type=top]",
        "mycelium",
        "podzol",
        "hopper",
        "honey_block",
        "oak_leaves[persistent=true]",
        "cobblestone_wall",
        "soul_sand",
    ];
    for (i, ground) in GROUND.iter().enumerate() {
        for (z, plant) in [(4, "brown_mushroom"), (7, "red_mushroom"), (10, "small_dripleaf")] {
            let p = at(10 + 2 * i as i32, 1, z);
            w.set(p, ground)?;
            let used = w.use_item(p, Dir::Up, plant)?;
            let up = w.block(p.above())?;
            r.exact(format!("{plant} on {ground}"), (used, up));
        }
    }
    for (i, state) in
        ["small_dripleaf[half=lower,facing=north]", "small_dripleaf[half=upper,facing=north]"].into_iter().enumerate()
    {
        let p = at(10 + 3 * i as i32, 1, 20);
        w.put(&[(p, "clay", ""), (p.above(), state, "")])?;
        let used = w.use_item(p.above(), Dir::Up, "bone_meal")?;
        let now = (used, w.block(p.above())?, w.block(p.above().above())?);
        r.exact(format!("bone meal on {state} alone"), now);
    }

    const FLOORS: [&str; 4] = ["stone", "glass", "mycelium", "podzol"];
    for (light, name) in [(false, "in the dark"), (true, "in the light")] {
        w.reset(&Setup { random_tick_speed: 600, ..Setup::new((-2, 0, -2), (40, 6, 142)) })?;
        for (i, floor) in FLOORS.iter().enumerate() {
            for j in 0..16 {
                let (x, z) = (10 * i as i32, 9 * j);
                w.fill(at(x - 2, 0, z - 2), at(x + 6, 5, z + 6), "stone")?;
                w.fill(at(x, 1, z), at(x + 4, 4, z + 4), "air")?;
                w.fill(at(x, 0, z), at(x + 4, 0, z + 4), floor)?;
                if light {
                    w.fill(at(x, 5, z), at(x + 4, 5, z + 4), "glowstone")?;
                }
                w.put(&[(at(x + 2, 1, z + 2), "brown_mushroom", "")])?;
            }
        }
        w.tick(400)?;
        for (i, floor) in FLOORS.iter().enumerate() {
            let mut found = Vec::new();
            for j in 0..16 {
                let (x, z) = (10 * i as i32, 9 * j);
                let v = w.volume(Area::new(at(x, 1, z), at(x + 4, 4, z + 4)))?;
                found.push(v.solid().count() as f64);
            }
            r.sample(format!("mushrooms on {floor} {name}"), found);
        }
    }
    paths(w, r)
}

fn paths(w: &mut World, r: &mut Report) -> Result<()> {
    const WHO: [(&str, &str); 6] = [
        ("cow", "NoAI:1b,"),
        ("armor_stand", ""),
        ("minecart", ""),
        ("item", ""),
        ("tnt", "fuse:200,"),
        ("chicken", "NoAI:1b,"),
    ];
    const OVER: [&str; 6] =
        ["air", "stone", "glass", "oak_sign", "oak_fence_gate[facing=north]", "oak_slab[type=bottom]"];
    let tag = |name: &str, kind: &str, more: &str| {
        let item = if kind == "item" { r#"Item:{id:"minecraft:stone",count:1},PickupDelay:32767s,"# } else { "" };
        format!(r#"{{CustomName:"{name}",{more}{item}Motion:[0.0d,0.0d,0.0d]}}"#)
    };
    let cell = |i: usize, k: usize| at(5 * i as i32, 1, 5 * k as i32);
    let setup = Setup::new((-2, 0, -2), (32, 8, 32));

    for standing in [false, true] {
        w.reset(&setup)?;
        w.fill(at(-2, 0, -2), at(32, 0, 32), "stone")?;
        let mut placed = Vec::new();
        for (i, over) in OVER.iter().enumerate() {
            for (k, (kind, more)) in WHO.iter().enumerate() {
                let p = cell(i, k);
                w.put(&[(p.above(), over, "")])?;
                let name = format!("{kind} under {over}");
                w.summon(kind, [p.x as f64 + 0.5, 1.0, p.z as f64 + 0.5], &tag(&name, kind, more))?;
                let used = if standing {
                    w.player([p.x as f64 + 2.5, 1.0, p.z as f64 + 0.5], false)?;
                    w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with dirt_path"))?;
                    w.act(Act::Click(p.below(), Dir::Up))?
                } else {
                    w.use_item(p.below(), Dir::Up, "dirt_path")?
                };
                let there = w.entities(setup.area)?;
                let y = there.iter().find(|e| e.name == name).map(|e| e.pos[1]);
                placed.push((name, used, w.block(p)?, y));
            }
        }
        for (name, used, block, y) in placed {
            r.exact(format!("a path put at a {name}, by one standing there {standing}"), (used, block, y));
        }
    }

    for over in ["stone", "oak_sign"] {
        w.reset(&setup)?;
        w.fill(at(-2, 0, -2), at(32, 0, 32), "stone")?;
        const HEIGHTS: [f64; 5] = [1.9375, 1.95, 2.3, 1.5, 0.9];
        // An item in a block is thrown out of it by chance.
        let inside = |kind: &str, y: f64, over: &str| kind == "item" && (over == "stone" || y < 1.9);
        let mut names = Vec::new();
        for (i, y) in HEIGHTS.iter().enumerate() {
            for (k, (kind, more)) in WHO.iter().enumerate() {
                if inside(kind, *y, over) {
                    continue;
                }
                let p = cell(i, k);
                w.put(&[(p, "dirt_path", "")])?;
                let name = format!("{kind} from {y}");
                let more = format!("{more}NoGravity:1b,");
                let x = p.x as f64 + if i == 1 { 0.95 } else { 0.5 };
                w.summon(kind, [x, *y, p.z as f64 + 0.5], &tag(&name, kind, &more))?;
                names.push(name);
            }
        }
        for i in 0..HEIGHTS.len() {
            for k in 0..WHO.len() {
                w.set(cell(i, k).above(), over)?;
            }
        }
        let samples = w.sample(6, 1, setup.area, false)?;
        for (n, t) in names.iter().zip(tracks(&samples, &names)) {
            r.track(format!("{n}, over a path that {over} turns to dirt"), t);
        }
        r.events(format!("paths under {over}"), w.changes()?);
    }
    Ok(())
}

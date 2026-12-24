use super::tracks;
use crate::bench::{Seen, Setup, World, abs, at, items, number, text};
use crate::report::Report;
use anyhow::Result;
use rdk_core::{Area, Dir};
use rdk_sim::Dimension;

/// -1 stands for a number that is not saved.
pub(super) fn numbers(samples: &[Vec<Seen>], name: &str, keys: [&str; 3]) -> Vec<Option<[f64; 3]>> {
    let of = |e: &Seen| keys.map(|k| if k == "y" { e.pos[1] } else { number(e.get(&[k])).unwrap_or(-1.0) });
    samples.iter().map(|s| s.iter().find(|e| e.name == name).map(of)).collect()
}

pub(super) fn motions(samples: &[Vec<Seen>], name: &str) -> Vec<Option<[f64; 3]>> {
    let of = |e: &Seen| {
        let m = items(e.get(&["Motion"]));
        [0, 1, 2].map(|i| number(m.get(i)).unwrap_or(f64::NAN))
    };
    samples.iter().map(|s| s.iter().find(|e| e.name == name).map(of)).collect()
}

fn faller(kind: &str, name: &str) -> String {
    let more = match kind {
        "falling_block" => {
            r#",BlockState:{Name:"minecraft:sand"},DropItem:0b,HurtEntities:1b,FallHurtAmount:2.0f,FallHurtMax:40,Time:1"#
        }
        "tnt_minecart" => ",explosion_power:0.0f",
        "item" => r#",Item:{id:"minecraft:stone",count:1},PickupDelay:32767s,Motion:[0.0d,0.0d,0.0d]"#,
        _ => "",
    };
    format!(r#"{{CustomName:"{name}"{more}}}"#)
}

pub fn falls(w: &mut World, r: &mut Report) -> Result<()> {
    const PAST: [&str; 13] = [
        "air",
        "water[level=0]",
        "water[level=7]",
        "vine[south=true]",
        "ladder[facing=north]",
        "cobweb",
        "lava[level=0]",
        "powder_snow",
        "bubble_column[drag=false]",
        "scaffolding[distance=0]",
        "sweet_berry_bush[age=3]",
        "twisting_vines_plant",
        "oak_slab[type=bottom,waterlogged=true]",
    ];
    const KINDS: [&str; 5] = ["mannequin", "tnt_minecart", "falling_block", "armor_stand", "item"];
    let setup = Setup::new((-2, 0, -2), (18 * PAST.len() as i32, 34, 36 * KINDS.len() as i32));
    w.reset(&setup)?;
    w.fill(setup.area.min, at(setup.area.max.x, 0, setup.area.max.z), "stone")?;
    let mut names = Vec::new();
    for (i, block) in PAST.iter().enumerate() {
        for (k, kind) in KINDS.iter().enumerate() {
            // Lava lights TNT, whose fuse is random.
            if *kind == "tnt_minecart" && block.starts_with("lava") {
                continue;
            }
            for (j, beside) in [0.0, 0.7].into_iter().enumerate() {
                let p = at(18 * i as i32, 16, 36 * k as i32 + 18 * j as i32);
                w.put(&[(at(p.x, p.y, p.z + 1), "stone", ""), (p, block, "")])?;
                let name = format!("{kind} {beside} beside {block}");
                w.summon(kind, [p.x as f64 + 0.5 + beside, 31.0, p.z as f64 + 0.5], &faller(kind, &name))?;
                names.push(name);
            }
        }
    }
    let samples = w.sample(110, 1, setup.area, true)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
        r.track(format!("{n}: fall, ground, health"), numbers(&samples, n, ["fall_distance", "OnGround", "Health"]));
    }

    let setup = Setup::new((-2, 0, -2), (6 * PAST.len() as i32, 34, 2));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(setup.area.max.x, 0, 2), "stone")?;
    let mut names = Vec::new();
    for (i, block) in PAST.iter().enumerate() {
        let x = 6 * i as i32;
        w.put(&[(at(x, 16, 1), "stone", ""), (at(x, 16, 0), block, "")])?;
        w.summon("villager", [x as f64 + 0.5, 1.0, 0.5], &format!(r#"{{CustomName:"{block}",NoAI:1b}}"#))?;
        w.summon("falling_block", [x as f64 + 0.5, 20.0, 0.5], &faller("falling_block", "block"))?;
        names.push(block.to_string());
    }
    let samples = w.sample(80, 1, setup.area, true)?;
    for n in &names {
        r.track(
            format!("a villager under a block past {n}"),
            numbers(&samples, n, ["Health", "HurtTime", "DeathTime"]),
        );
    }
    r.events("where the blocks end up", w.changes()?);
    Ok(())
}

pub fn landings(w: &mut World, r: &mut Report) -> Result<()> {
    const FLOORS: [&str; 13] = [
        "farmland[moisture=7]",
        "farmland[moisture=0]",
        "stone",
        "honey_block",
        "slime_block",
        "red_bed[facing=north,part=head]",
        "hay_block[axis=y]",
        "soul_sand",
        "mud",
        "snow[layers=5]",
        "dirt_path",
        "oak_slab[type=bottom]",
        "icicle[vertical_direction=up,thickness=tip]",
    ];
    const KINDS: [&str; 4] = ["item", "mannequin", "falling_block", "armor_stand"];
    const HEIGHTS: [f64; 3] = [2.0, 3.6, 9.0];
    // The sensors must not hear each other's cells.
    let setup = Setup::new((-2, 0, -2), (20 * FLOORS.len() as i32, 16, 20 * (KINDS.len() * HEIGHTS.len()) as i32));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (i, floor) in FLOORS.iter().enumerate() {
        for j in 0..KINDS.len() * HEIGHTS.len() {
            let (kind, height) = (KINDS[j / HEIGHTS.len()], HEIGHTS[j % HEIGHTS.len()]);
            let (x, z) = (20 * i as i32, 20 * j as i32);
            w.fill(at(x - 1, 0, z - 1), at(x + 1, 0, z + 1), "stone")?;
            w.put(&[(at(x, 1, z), floor, ""), (at(x + 1, 1, z), "sculk_sensor", "")])?;
            let name = format!("{kind} from {height} on {floor}");
            w.summon(kind, [x as f64 + 0.5, 2.0 + height, z as f64 + 0.5], &faller(kind, &name))?;
            names.push(name);
        }
    }
    let samples = w.sample(80, 1, setup.area, true)?;
    let mut events = w.changes()?;
    // Later the sensors hear items that move at random.
    events.retain(|e| e.0 <= 50);
    for (j, n) in names.iter().enumerate() {
        r.track(n.clone(), numbers(&samples, n, ["y", "fall_distance", "OnGround"]));
        r.track(format!("{n}: health"), numbers(&samples, n, ["Health", "HurtTime", "Fire"]));
        let rows = KINDS.len() * HEIGHTS.len();
        let (x, z) = (20 * (j / rows) as i32, 20 * (j % rows) as i32);
        r.events(format!("{n}: blocks"), super::within(&events, Area::new(at(x - 1, 0, z - 1), at(x + 1, 14, z + 1))));
    }

    let heights = [2.9, 2.999, 3.0, 3.001, 3.2, 3.5, 3.9, 4.0, 4.1, 5.0, 8.0];
    let setup = Setup::new((-2, 0, -2), (4 * heights.len() as i32, 14, 2));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(setup.area.max.x, 0, 2), "stone")?;
    let names: Vec<String> = heights.iter().map(|h| format!("a cart of TNT from {h}")).collect();
    for (i, (h, n)) in heights.iter().zip(&names).enumerate() {
        w.summon("tnt_minecart", [4.0 * i as f64 + 0.5, 1.0 + h, 0.5], &faller("tnt_minecart", n))?;
    }
    let samples = w.sample(40, 1, setup.area, true)?;
    for n in &names {
        r.track(n.clone(), numbers(&samples, n, ["y", "fall_distance", "OnGround"]));
    }
    Ok(())
}

pub fn currents(w: &mut World, r: &mut Report) -> Result<()> {
    const SPEEDS: [f64; 7] = [0.0, -0.001, -0.0035, -0.004, -0.01, 0.002, 0.05];
    const KINDS: [&str; 3] = ["item", "mannequin", "oak_boat"];
    for dimension in [Dimension::Overworld, Dimension::TheNether] {
        for fluid in ["lava", "water"] {
            if fluid == "water" && dimension == Dimension::TheNether {
                continue;
            }
            let lanes = (SPEEDS.len() * KINDS.len()) as i32;
            let setup = Setup { dimension, ..Setup::new((-2, 0, -2), (8, 5, 4 * lanes)) };
            w.reset(&setup)?;
            w.fill(at(-2, 0, -2), at(8, 3, 4 * lanes), "stone")?;
            let mut names = Vec::new();
            for j in 0..lanes {
                let (kind, vx) = (KINDS[j as usize / SPEEDS.len()], SPEEDS[j as usize % SPEEDS.len()]);
                let z = 4 * j;
                w.fill(at(0, 1, z), at(6, 3, z), "air")?;
                for x in 0..=6 {
                    let level = if fluid == "lava" && dimension == Dimension::Overworld { 2 * x } else { x };
                    if level < 8 {
                        w.put(&[(at(x, 1, z), &format!("{fluid}[level={level}]"), "")])?;
                    }
                }
                let name = format!("{kind} at {vx} in {fluid} of {}", dimension.id());
                let more = if kind == "item" {
                    r#",Item:{id:"minecraft:netherite_ingot",count:1},PickupDelay:32767s"#
                } else {
                    ""
                };
                let tag = format!(r#"{{CustomName:"{name}",Motion:[{vx:?}d,0.0d,0.0d]{more}}}"#);
                w.summon(kind, [2.5, 1.1, z as f64 + 0.5], &tag)?;
                names.push(name);
            }
            let samples = w.sample(60, 1, setup.area, true)?;
            for (n, t) in names.iter().zip(tracks(&samples, &names)) {
                r.track(n.clone(), t);
                r.track(format!("{n}: motion"), motions(&samples, n));
            }
        }
    }

    const PUSHED: [&str; 6] = ["mannequin", "armor_stand", "iron_golem", "item", "minecart", "oak_boat"];
    let setup = Setup::new((-2, 0, -2), (14, 6, 8 * PUSHED.len() as i32));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (i, kind) in PUSHED.iter().enumerate() {
        for (j, (wall, what)) in [(1, "a step"), (3, "a wall")].into_iter().enumerate() {
            let z = 8 * i as i32 + 4 * j as i32;
            w.fill(at(-1, 0, z - 1), at(12, 4, z + 1), "stone")?;
            w.fill(at(0, 1, z), at(11, 4, z), "air")?;
            w.fill(at(6, 1, z), at(11, wall, z), "stone")?;
            w.set(at(0, 1, z), "water[level=0]")?;
            let name = format!("{kind} in a stream at {what}");
            names.push(name);
        }
    }
    w.tick(60)?;
    for (j, name) in names.iter().enumerate() {
        let kind = PUSHED[j / 2];
        let more = match kind {
            "item" => r#",Item:{id:"minecraft:stone",count:1},PickupDelay:32767s,Motion:[0.0d,0.0d,0.0d]"#,
            "iron_golem" => r#",attributes:[{id:"minecraft:movement_speed",base:0.0d}]"#,
            _ => "",
        };
        w.summon(kind, [2.0, 1.0, 4.0 * j as f64 + 0.5], &format!(r#"{{CustomName:"{name}"{more}}}"#))?;
    }
    let samples = w.sample(200, 1, setup.area, false)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
    }
    Ok(())
}

pub fn blasts_and_frames(w: &mut World, r: &mut Report) -> Result<()> {
    const RIDDEN: [&str; 6] = ["minecart", "oak_boat", "pig", "", "armor_stand", "cow"];
    const FAR: [f64; 3] = [1.6, 2.5, 4.0];
    let setup = Setup::new((-6, 0, -6), (24 * RIDDEN.len() as i32, 12, 24 * FAR.len() as i32));
    w.reset(&setup)?;
    w.fill(setup.area.min, at(setup.area.max.x, 0, setup.area.max.z), "obsidian")?;
    let mut names = Vec::new();
    for (i, mount) in RIDDEN.iter().enumerate() {
        for (j, far) in FAR.iter().enumerate() {
            let (x, z) = (24.0 * i as f64 + 0.5, 24.0 * j as f64 + 0.5);
            let (a, b) = (format!("the rider on {mount} {far} from TNT"), format!("{mount} {far} from TNT"));
            let rider = format!(r#"{{id:"minecraft:mannequin",CustomName:"{a}"}}"#);
            names.push(a.clone());
            if mount.is_empty() {
                w.summon("mannequin", [x, 1.0, z], &rider)?;
            } else {
                let tag = format!(r#"{{CustomName:"{b}",NoAI:1b,Passengers:[{rider}]}}"#);
                w.summon(mount, [x, 1.0, z], &tag)?;
                names.push(b);
            }
            w.summon("tnt", [x + far, 1.0, z], r#"{fuse:3s,Motion:[0.0d,0.0d,0.0d]}"#)?;
        }
    }
    let samples = w.sample(40, 1, setup.area, true)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
        r.track(format!("{n}: motion"), motions(&samples, n));
        r.track(format!("{n}: health"), numbers(&samples, n, ["Health", "HurtTime", "OnGround"]));
    }

    const SIDES: [Dir; 6] = [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East];
    const HUNG: [&str; 3] = ["item_frame", "glow_item_frame", "painting"];
    let setup = Setup::new((-3, 0, -3), (10 * SIDES.len() as i32, 10, 10 * HUNG.len() as i32));
    w.reset(&setup)?;
    let mut shot = Vec::new();
    for (i, side) in SIDES.into_iter().enumerate() {
        for (k, kind) in HUNG.iter().enumerate() {
            let p = at(10 * i as i32, 5, 10 * k as i32);
            if *kind == "painting" && !side.is_horizontal() {
                continue;
            }
            w.put(&[(p, "stone", "")])?;
            let q = p.offset(side);
            let step = q - p;
            let [x, y, z] = abs(q).split(' ').map(|v| v.parse::<i32>().unwrap()).collect::<Vec<_>>()[..] else {
                unreachable!()
            };
            let facing = if *kind == "painting" {
                let turn = [Dir::South, Dir::West, Dir::North, Dir::East].iter().position(|d| *d == side).unwrap_or(0);
                format!(r#"facing:{turn}b,variant:"minecraft:kebab""#)
            } else {
                format!(r#"Facing:{i}b,Item:{{id:"minecraft:diamond",count:1}},ItemDropChance:1.0f"#)
            };
            let tag = format!("{{{facing},block_pos:[I;{x},{y},{z}]}}");
            w.summon(kind, [q.x as f64 + 0.5, q.y as f64 + 0.5, q.z as f64 + 0.5], &tag)?;
            let from = |c: i32, d: i32| c as f64 + 0.5 + 1.6 * f64::from(d);
            let ball = format!(
                r#"{{Item:{{id:"minecraft:snowball",count:1}},NoGravity:1b,Motion:[{:?}d,{:?}d,{:?}d]}}"#,
                -0.8 * f64::from(step.x),
                -0.8 * f64::from(step.y),
                -0.8 * f64::from(step.z)
            );
            shot.push((
                format!("{kind} on the {side:?} side"),
                q,
                ball,
                [from(q.x, step.x), from(q.y, step.y), from(q.z, step.z)],
            ));
        }
    }
    w.tick(2)?;
    for (.., ball, from) in &shot {
        w.summon("snowball", *from, ball)?;
    }
    let mut heights = vec![Vec::new(); shot.len()];
    for _ in 0..2 {
        let samples = w.sample(4, 1, setup.area, true)?;
        for s in &samples {
            for ((_, q, ..), seen) in shot.iter().zip(&mut heights) {
                let near = |e: &&Seen| (0..3).all(|k| (e.pos[k] - [q.x, q.y, q.z][k] as f64 - 0.5).abs() < 2.5);
                let mut all: Vec<(String, i64)> = s
                    .iter()
                    .filter(near)
                    .filter(|e| e.id != "snowball")
                    .map(|e| {
                        let item = text(e.get(&["Item", "id"])).unwrap_or("").to_string();
                        (format!("{} {item}", e.id), ((e.pos[1] - q.y as f64) * 1e4).round() as i64)
                    })
                    .collect();
                all.sort();
                seen.push(all);
            }
        }
    }
    for ((name, ..), seen) in shot.iter().zip(heights) {
        r.exact(format!("{name}, shot: what is there and how high"), seen);
    }

    // The border moves past a hanging frame, and nothing outside it can be clicked.
    let setup = Setup::new((-3, 0, -3), (30, 6, 3));
    w.reset(&setup)?;
    for x in [0, 20] {
        w.put(&[(at(x, 2, 0), "stone", "")])?;
        let used = w.use_item(at(x, 2, 0), Dir::South, "item_frame")?;
        r.exact(format!("a frame hung at {x}"), used);
    }
    w.command("worldborder center 0 0")?;
    w.command("worldborder set 20")?;
    let samples = w.sample(300, 50, setup.area, false)?;
    r.exact("frames left beyond the border", samples.iter().map(Vec::len).collect::<Vec<_>>());
    for x in [0, 20] {
        let used = w.use_item(at(x, 2, 0), Dir::North, "item_frame")?;
        r.exact(format!("a frame hung at {x} with the border at 10"), used);
    }
    let left = w.entities(setup.area)?.len();
    r.exact("frames in the end", left);
    w.command("worldborder set 59999968")?;
    cushions(w, r)
}

/// The jumps of orbs in lava follow from their ids.
pub fn cold_and_hot(w: &mut World, r: &mut Report) -> Result<()> {
    const COLD: [(&str, &str); 9] = [
        ("villager", ""),
        ("villager", ",Fire:400s"),
        ("villager", r#",equipment:{feet:{id:"minecraft:leather_boots",count:1}}"#),
        ("villager", r#",equipment:{feet:{id:"minecraft:iron_boots",count:1}}"#),
        ("stray", ""),
        ("blaze", ""),
        ("frostbite", ""),
        ("cow", ",TicksFrozen:139"),
        ("mannequin", ""),
    ];
    let setup = Setup { clock: 18000, ..Setup::new((-2, 0, -2), (6 * COLD.len() as i32, 5, 2)) };
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(setup.area.max.x, 0, 2), "stone")?;
    let mut names = Vec::new();
    for (i, (mob, more)) in COLD.iter().enumerate() {
        let name = format!("{i} a {mob}");
        let ai = if *mob == "mannequin" { "" } else { ",NoAI:1b" };
        let tag = format!(r#"{{CustomName:"{name}"{ai}{more}}}"#);
        w.summon(mob, [6.0 * i as f64 + 0.5, 1.0, 0.5], &tag)?;
        names.push(name);
    }
    w.tick(1)?;
    w.command("effect give @e freezing 15")?;
    let samples = w.sample(600, 1, setup.area, true)?;
    for n in &names {
        r.track(format!("{n} freezing"), numbers(&samples, n, ["TicksFrozen", "Health", "Fire"]));
    }

    let setup = Setup::new((-2, 0, -2), (40, 8, 2));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for i in 0..10 {
        let x = 4 * i;
        w.fill(at(x - 1, 0, -1), at(x + 1, 3, 1), "stone")?;
        w.fill(at(x, 1, 0), at(x, 3, 0), "air")?;
        w.put(&[(at(x, 1, 0), "lava[level=0]", "")])?;
        let name = format!("orb {i}");
        let tag = format!(
            r#"{{CustomName:"{name}",UUID:[I;{},{},{},{}],Value:3s,Health:50s,Motion:[0.0d,0.0d,0.0d]}}"#,
            7 * i + 1,
            -31 * i,
            i * i,
            1000 - i
        );
        w.summon("experience_orb", [x as f64 + 0.5, 2.2, 0.5], &tag)?;
        names.push(name);
    }
    let samples = w.sample(60, 1, setup.area, false)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(format!("{n} over lava"), t);
    }
    Ok(())
}

fn cushions(w: &mut World, r: &mut Report) -> Result<()> {
    const ON: [&str; 16] = [
        "rail[shape=east_west]",
        "rail[shape=ascending_east]",
        "powered_rail[shape=north_south]",
        "redstone_wire",
        "torch",
        "tripwire",
        "dandelion",
        "short_grass",
        "white_carpet",
        "snow[layers=1]",
        "ladder[facing=north]",
        "lever[face=floor,facing=north]",
        "stone_pressure_plate",
        "cobweb",
        "water[level=0]",
        "air",
    ];
    const UP: [f64; 6] = [0.0, 0.0625, 0.125, 0.5, 0.625, 1.0];
    let setup = Setup::new((-2, 0, -2), (3 * ON.len() as i32, 5, 3 * UP.len() as i32));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(3 * ON.len() as i32, 0, 3 * UP.len() as i32), "stone")?;
    let mut names = Vec::new();
    for (i, on) in ON.iter().enumerate() {
        for (k, up) in UP.iter().enumerate() {
            let (x, z) = (3 * i as i32, 3 * k as i32);
            w.fill(at(x - 1, 1, z - 1), at(x + 1, 1, z + 1), "glass")?;
            w.set(at(x, 1, z), "air")?;
            w.put(&[(at(x, 1, z), on, "")])?;
            let name = format!("{on} at {up}");
            let place = [x as f64 + 0.5, 1.0 + up, z as f64 + 0.5];
            w.summon("cushion", place, &format!(r#"{{CustomName:"{name}"}}"#))?;
            names.push(name);
        }
    }
    let left = |w: &mut World, r: &mut Report, when: &str| -> Result<()> {
        let seen = w.entities(setup.area)?;
        for n in &names {
            let place = seen.iter().find(|e| e.id == "cushion" && e.name == *n).map(|e| e.pos);
            r.exact(format!("a cushion on {n}, {when}"), place);
        }
        Ok(())
    };
    left(w, r, "at first")?;
    w.tick(105)?;
    left(w, r, "after its check")?;
    for i in 0..ON.len() as i32 {
        for k in 0..UP.len() as i32 {
            w.set(at(3 * i, 1, 3 * k), "air")?;
        }
    }
    w.tick(105)?;
    left(w, r, "with nothing there")
}

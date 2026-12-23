//! What moves items, what holds them, and what commands do with blocks.

use super::{NO_SPEED, tracks, within};
use crate::bench::{Setup, World, at, items, number, text};
use crate::report::Report;
use anyhow::Result;
use rdk_core::nbt::{Nbt, path};
use rdk_core::{Area, Pos};

/// The slots, items and counts of a saved list of items, in slot order.
pub(super) fn held(tag: Option<&Nbt>, keys: &[&str]) -> Vec<(i64, String, i64)> {
    let list = tag.and_then(|t| path(t, keys));
    let mut out: Vec<_> = items(list)
        .iter()
        .map(|i| {
            let n = |k: &str| number(path(i, &[k])).unwrap_or(0.0) as i64;
            (n("Slot"), text(path(i, &["id"])).unwrap_or("").to_string(), n("count"))
        })
        .collect();
    out.sort();
    out
}

/// Hoppers fill and empty the blocks that keep items without a screen, and comparators read them.
pub fn hoppers_into_blocks(w: &mut World, r: &mut Report) -> Result<()> {
    // A block, what the hopper above holds, what the block starts with, and the hopper below's.
    type Fixture<'a> = (&'a str, &'a str, &'a str, &'a str, Option<&'a str>);
    const BOOKS: &str = r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1},{Slot:1b,id:"minecraft:book",count:8}]}"#;
    const DISCS: &str =
        r#"{Items:[{Slot:0b,id:"minecraft:music_disc_11",count:1},{Slot:2b,id:"minecraft:music_disc_cat",count:1}]}"#;
    const BRICKS: &str = r#"{Items:[{Slot:0b,id:"minecraft:brick",count:5},{Slot:1b,id:"minecraft:stone",count:3}]}"#;
    let fixtures: &[Fixture] = &[
        ("a bookshelf filled", "chiseled_bookshelf[facing=north]", "", BOOKS, None),
        (
            "a bookshelf emptied",
            "chiseled_bookshelf[facing=north,slot_1_occupied=true,slot_4_occupied=true]",
            r#"{Items:[{Slot:1b,id:"minecraft:book",count:1},{Slot:4b,id:"minecraft:enchanted_book",count:1}]}"#,
            "{}",
            Some("{}"),
        ),
        ("a bookshelf passed through", "chiseled_bookshelf[facing=north]", "", BOOKS, Some("{}")),
        ("a jukebox filled", "jukebox", "", DISCS, None),
        ("a jukebox passed through", "jukebox", "", DISCS, Some("{}")),
        ("a pot filled", "decorated_pot[facing=north]", "", BRICKS, None),
        ("a pot passed through", "decorated_pot[facing=north]", "", BRICKS, Some("{}")),
        ("a shelf filled", "oak_shelf[facing=north]", "", BRICKS, None),
        ("a shelf passed through", "oak_shelf[facing=north]", "", BRICKS, Some("{}")),
    ];
    let area = |i: usize| Area::new(at(6 * i as i32 - 2, 0, -2), at(6 * i as i32 + 2, 6, 4));
    let last = area(fixtures.len() - 1).max;
    w.reset(&Setup::new((-2, 0, -2), (last.x, last.y, last.z)))?;
    for (i, (_, block, tag, above, below)) in fixtures.iter().enumerate() {
        let x = 6 * i as i32;
        w.put(&[
            (at(x, 2, 0), "stone", ""),
            (at(x, 2, 1), "stone", ""),
            (at(x, 2, 2), "stone", ""),
            (at(x, 3, 1), "comparator[facing=north,mode=compare,powered=false]", ""),
            (at(x, 3, 2), "redstone_wire[east=none,north=side,power=0,south=side,west=none]", ""),
            (at(x, 3, 0), block, tag),
            (at(x, 4, 0), "hopper[facing=down,enabled=true]", above),
        ])?;
        if let Some(below) = below {
            w.put(&[(at(x, 1, 0), "stone", ""), (at(x, 2, 0), "hopper[facing=down,enabled=true]", below)])?;
        }
    }
    // The first record plays for 71 seconds.
    w.tick(1600)?;
    let events = w.changes()?;
    for (i, (name, ..)) in fixtures.iter().enumerate() {
        let x = 6 * i as i32;
        r.events(format!("{name}: what changes and when"), within(&events, area(i)));
        let block = w.block_tag(at(x, 3, 0))?;
        let one = |k: &str| block.as_ref().and_then(|b| text(path(b, &[k, "id"]))).map(str::to_string);
        r.exact(format!("{name}: what it holds"), (held(block.as_ref(), &["Items"]), one("item"), one("RecordItem")));
        for (y, which) in [(4, "above"), (2, "below")] {
            let tag = w.block_tag(at(x, y, 0))?;
            r.exact(format!("{name}: the hopper {which}"), held(tag.as_ref(), &["Items"]));
        }
    }
    Ok(())
}

/// Chains of command blocks, `clone` and functions asked for in a condition.
pub fn command_blocks(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup::new((-1, 0, -1), (12, 6, 24));
    w.reset(&setup)?;
    w.function("rdk:yes", &["return 1"])?;
    w.function("rdk:no", &["return 0"])?;
    w.function("rdk:none", &["scoreboard players get nobody nothing"])?;
    w.function("rdk:deep", &["execute if function rdk:yes run return run function rdk:yes", "return fail"])?;
    let command = |c: &str, auto: bool| format!(r#"{{Command:"{c}",auto:{}b,TrackOutput:0b}}"#, u8::from(auto));
    let chain = |conditional: bool| format!("chain_command_block[conditional={conditional},facing=east]");

    // A chain runs in one tick, its conditional blocks after a success only.
    let steps: &[(&str, bool)] = &[
        ("setblock ~ ~2 ~ gold_block", false),
        ("setblock ~ ~2 ~ gold_block", true),
        ("execute if block ~ ~3 ~ bedrock", true),
        ("setblock ~ ~2 ~ iron_block", true),
        ("setblock ~ ~2 ~ iron_block", false),
        ("fill ~ ~2 ~ ~1 ~2 ~ diamond_block", true),
    ];
    for (z, conditional) in [(0, true), (3, false)] {
        w.put(&[(
            at(0, 1, z),
            "command_block[conditional=false,facing=east]",
            &command("setblock ~ ~2 ~ stone", false),
        )])?;
        for (i, (c, hard)) in steps.iter().enumerate() {
            let state = chain(*hard && conditional);
            w.put(&[(at(1 + i as i32, 1, z), &state, &command(c, true))])?;
        }
    }
    // `execute if function`, each condition over a block of its own.
    let tests = [
        "if function rdk:yes",
        "if function rdk:no",
        "unless function rdk:no",
        "if function rdk:none",
        "unless function rdk:none",
        "if function rdk:deep",
    ];
    w.put(&[(at(0, 1, 6), "command_block[conditional=false,facing=east]", &command("setblock ~ ~2 ~ stone", false))])?;
    for (i, t) in tests.iter().enumerate() {
        w.put(&[(
            at(1 + i as i32, 1, 6),
            &chain(false),
            &command(&format!("execute {t} run setblock ~ ~2 ~ emerald_block"), true),
        )])?;
    }
    // One that repeats, moving a block along and taking its own power away at the end.
    let repeat = "repeating_command_block[conditional=false,facing=east]";
    w.put(&[
        (at(0, 1, 9), repeat, &command("clone 0 103 9 10 103 9 1 103 9 replace move", false)),
        (at(1, 1, 9), &chain(true), &command("execute if block 8 103 9 copper_block run setblock 0 100 9 air", true)),
        (at(0, 3, 9), "copper_block", ""),
    ])?;
    // `clone` takes along the ticks that wait and wakes what is always active.
    w.put(&[
        (
            at(0, 1, 13),
            "command_block[conditional=false,facing=east]",
            &command("clone 3 101 13 6 102 13 3 101 17", false),
        ),
        (at(3, 1, 13), "redstone_block", ""),
        (at(4, 1, 13), "stone", ""),
        (at(5, 1, 13), repeat, &command("setblock ~ ~3 ~ stone", true)),
        (at(4, 2, 13), "repeater[delay=4,facing=west,locked=false,powered=false]", ""),
        (at(5, 2, 13), "redstone_lamp[lit=false]", ""),
        (at(3, 2, 13), "lever[face=floor,facing=east,powered=false]", ""),
    ])?;
    w.tick(2)?;
    w.set(at(3, 2, 13), "redstone_block")?;
    w.tick(2)?;
    for z in [0, 3, 6, 9, 13] {
        w.set(at(0, 0, z), "redstone_block")?;
    }
    w.tick(60)?;
    let events = w.changes()?;
    for (name, z, end) in [
        ("a chain with conditional blocks", 0, 1),
        ("a chain without", 3, 4),
        ("functions as conditions", 6, 7),
        ("a block moved by clone each tick", 9, 10),
        ("clone with ticks waiting", 12, 24),
    ] {
        r.events(name, within(&events, Area::new(at(-1, 0, z), at(12, 6, end))));
    }
    Ok(())
}

/// Things on the lid of a shulker box as it opens, is shut half way and opens again.
pub fn shulker_box_lid(w: &mut World, r: &mut Report) -> Result<()> {
    for facing in ["up", "east"] {
        let setup = Setup::new((-3, 0, -3), (4, 6, 5));
        w.reset(&setup)?;
        w.fill(at(-3, 0, -3), at(4, 0, 5), "stone")?;
        let b = at(0, 1, 0);
        w.put(&[(b, &format!("shulker_box[facing={facing}]"), "")])?;
        // On the lid, or on the floor right before it.
        let things: &[(&str, &str)] =
            &[("item", r#"Item:{id:"minecraft:stone",count:1},PickupDelay:32767s,"#), ("tnt", "fuse:2000s,")];
        let mut names = Vec::new();
        for (i, (kind, tag)) in things.iter().enumerate() {
            let side = 0.35 + 0.3 * i as f64;
            let p = if facing == "up" { [side, 2.0, side] } else { [1.3 + 0.36 * i as f64, 1.0, 0.5] };
            w.summon(kind, p, &format!(r#"{{CustomName:"{kind}",{tag}Motion:[0.0d,0.0d,0.0d]}}"#))?;
            names.push(kind.to_string());
        }
        let mut samples = w.sample(5, 1, setup.area, false)?;
        // Shut before it is open, then open to the end.
        for (open, ticks) in [(true, 4), (false, 3), (true, 15), (false, 20)] {
            w.open(b, open)?;
            samples.extend(w.sample(ticks, 1, setup.area, false)?);
        }
        for (n, mut t) in names.iter().zip(tracks(&samples, &names)) {
            // The box shut and opened again throws an item off its lid at a speed drawn by chance.
            if n == "item" && facing == "up" {
                t.truncate(18);
            }
            r.track(format!("{n} at a box facing {facing}"), t);
        }
    }
    Ok(())
}

/// Which of several chests at the same distance a copper golem goes to first: the first in the
/// order of the hash map of its chunk's block entities, or of the chunks. Both follow from where the
/// chests are and the order they were put in, so chance has no part in it.
pub fn copper_golem_chests(w: &mut World, r: &mut Report) -> Result<()> {
    const SIDES: [(&str, i32, i32); 4] = [("north", 0, -1), ("east", 1, 0), ("south", 0, 1), ("west", -1, 0)];
    // Which sides have a chest, for each row of cells.
    const SETS: [&[usize]; 7] = [&[0, 1, 2, 3], &[0, 1], &[0, 2], &[0, 3], &[1, 2], &[1, 3], &[2, 3]];
    let columns = 9;
    let end = at(5 * columns, 4, 5 * SETS.len() as i32);
    let setup = Setup::new((-2, 0, -2), (end.x, end.y, end.z));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(end.x, 0, end.z), "stone")?;
    let cell = |i: i32, k: usize| at(5 * i, 1, 5 * k as i32);
    for (k, set) in SETS.iter().enumerate() {
        for i in 0..columns {
            let c = cell(i, k);
            for (s, (facing, x, z)) in SIDES.iter().enumerate() {
                let p = at(c.x + x, 1, c.z + z);
                if set.contains(&s) {
                    w.put(&[(p, &format!("chest[facing={facing},type=single]"), "")])?;
                } else {
                    w.fill(p, p.above(), "glass")?;
                }
            }
            let tag = format!(r#"{{equipment:{{mainhand:{{id:"minecraft:stone",count:5}}}},{NO_SPEED}}}"#);
            w.summon("copper_golem", [c.x as f64 + 0.5, 1.0, c.z as f64 + 0.5], &tag)?;
        }
    }
    w.tick(500)?;
    for (k, set) in SETS.iter().enumerate() {
        let mut chosen = Vec::new();
        for i in 0..columns {
            let c = cell(i, k);
            let mut got = Vec::new();
            for &s in *set {
                let (facing, x, z) = SIDES[s];
                let tag = w.block_tag(Pos::new(c.x + x, 1, c.z + z))?;
                if !held(tag.as_ref(), &["Items"]).is_empty() {
                    got.push(facing);
                }
            }
            chosen.push(got.join("+"));
        }
        let names: Vec<&str> = set.iter().map(|&s| SIDES[s].0).collect();
        r.exact(format!("chests to the {}", names.join(", ")), chosen);
    }
    Ok(())
}

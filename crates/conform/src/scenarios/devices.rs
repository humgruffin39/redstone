//! Jukeboxes that go through a chest, what dispensers do with each kind of item, what is shot, and
//! what a player does by hand.

use super::containers::held;
use super::falls::{motions, numbers};
use super::{NO_SPEED, tracks, within};
use crate::bench::{Act, Setup, World, abs, at, items, number, text};
use crate::report::Report;
use anyhow::Result;
use rdk_core::nbt::{Nbt, path, to_snbt};
use rdk_core::{Area, Dir, Pos};
use rdk_sim::Dimension;
use std::collections::BTreeMap;

/// The player that [`World::player`] put there, as a selector that finds one with no client.
pub(super) const SOMEONE: &str = "@a[distance=..100000,limit=1]";

/// Jukeboxes under containers, whose records end soon.
pub fn jukeboxes(w: &mut World, r: &mut Report) -> Result<()> {
    let disc = |slot: i32, id: &str| format!(r#"{{Slot:{slot}b,id:"minecraft:music_disc_{id}",count:1}}"#);
    let chest = |all: &[String]| format!("{{Items:[{}]}}", all.join(","));
    let some = chest(&[disc(3, "11"), disc(9, "cat")]);
    let with_more = chest(&[disc(0, "13"), r#"{Slot:1b,id:"minecraft:stone",count:4}"#.into(), disc(26, "11")]);
    const PLAYING: &str = r#"{RecordItem:{id:"minecraft:music_disc_11",count:1},ticks_since_song_started:1380L}"#;
    const SAT: &str = r#"{RecordItem:{id:"minecraft:music_disc_11",count:1},ticks_since_song_started:1380L,playlist_position:3}"#;
    // What stands above, what it holds, whether a record plays and its tag, and whether a hopper is below.
    type Rig<'a> = (&'a str, &'a str, &'a str, &'a str, bool);
    let rigs: &[Rig] = &[
        ("a chest", "chest[facing=north]", &some, PLAYING, false),
        ("a chest from slot 3 on", "chest[facing=north]", &some, SAT, false),
        ("a trapped chest", "trapped_chest[facing=north]", &with_more, PLAYING, false),
        ("a copper chest", "copper_chest[facing=north]", &with_more, PLAYING, false),
        ("an empty chest", "chest[facing=north]", "{Items:[]}", PLAYING, false),
        ("a double chest", "chest[facing=north,type=left]", &some, PLAYING, false),
        ("a barrel", "barrel[facing=up]", &some, PLAYING, false),
        ("nothing", "air", "", PLAYING, false),
        ("a chest and no record", "chest[facing=north]", &some, "", false),
        ("a chest and a hopper below", "chest[facing=north]", &some, PLAYING, true),
        ("a chest and no record but a hopper below", "chest[facing=north]", &some, "", true),
    ];
    let gap = 12;
    let setup = Setup::new((-6, 0, -6), (gap * rigs.len() as i32, 6, 24));
    w.reset(&setup)?;
    w.fill(setup.area.min, at(setup.area.max.x, 0, setup.area.max.z), "stone")?;
    for (i, (_, above, holds, record, below)) in rigs.iter().enumerate() {
        let x = gap * i as i32;
        w.fill(at(x - 1, 1, 0), at(x + 3, 1, 3), "stone")?;
        let mode = above.contains("chest") && !above.contains("left");
        let state = format!("jukebox[has_record={},playlist_mode={mode}]", !record.is_empty());
        w.put(&[(at(x, 3, 0), above, holds), (at(x, 2, 0), &state, record)])?;
        if above.contains("left") {
            w.put(&[(at(x + 1, 3, 0), "chest[facing=north,type=right]", "")])?;
        }
        w.put(&[
            (at(x, 2, 1), "comparator[facing=north,mode=compare,powered=false]", ""),
            (at(x, 2, 2), "redstone_wire[east=none,north=side,power=0,south=side,west=none]", ""),
            (at(x - 1, 2, 0), "redstone_lamp[lit=false]", ""),
        ])?;
        if *below {
            w.put(&[(at(x, 1, 0), "hopper[facing=down,enabled=true]", "{Items:[]}")])?;
        }
        // A chest is put over one that plays, and taken off again later.
        w.put(&[(at(x, 1, 10), "stone", ""), (at(x, 2, 10), "jukebox[has_record=true,playlist_mode=false]", PLAYING)])?;
    }
    w.tick(10)?;
    for (i, (_, above, ..)) in rigs.iter().enumerate() {
        w.set(at(gap * i as i32, 3, 10), above)?;
    }
    w.tick(1700)?;
    for (i, _) in rigs.iter().enumerate() {
        w.set(at(gap * i as i32, 3, 10), "air")?;
        w.use_block(at(gap * i as i32, 2, 0), Dir::North)?;
    }
    w.tick(60)?;
    let events = w.changes()?;
    for (i, (name, ..)) in rigs.iter().enumerate() {
        let x = gap * i as i32;
        for (z, what) in [(0, "over it from the start"), (10, "put over it")] {
            let area = Area::new(at(x - 1, 0, z), at(x + 2, 5, z + 4));
            r.events(format!("a jukebox with {name} {what}"), within(&events, area));
            let mut left = Vec::new();
            for y in 1..=3 {
                let tag = w.block_tag(at(x, y, z))?;
                let one = |k: &str| tag.as_ref().and_then(|t| path(t, &[k])).map(to_snbt);
                left.push((
                    held(tag.as_ref(), &["Items"]),
                    ["RecordItem", "ticks_since_song_started", "playlist_position"].map(one),
                ));
            }
            r.exact(format!("a jukebox with {name} {what}: what is held"), left);
            let loose = w.entities(Area::new(at(x - 5, 0, z - 4), at(x + 6, 6, z + 5)))?;
            r.exact(format!("a jukebox with {name} {what}: items out"), loose.len());
        }
    }
    Ok(())
}

/// An item with its components, and the blocks before a dispenser it is tried on.
type Try = (&'static str, &'static str, &'static [&'static str]);

const TRIED: &[Try] = &[
    ("flint_and_steel", "", &["stone", "air", "tnt", "campfire[lit=false]", "candle[lit=false]", "water[level=0]", "soul_sand"]),
    ("fire_charge", "", &["stone"]),
    ("bone_meal", "", &["stone", "dirt", "small_dripleaf[half=lower,facing=north]", "air"]),
    ("glass_bottle", "", &["stone", "air", "water[level=0]", "beehive[honey_level=5]", "water_cauldron[level=3]"]),
    ("potion", r#""minecraft:potion_contents":{potion:"minecraft:water"}"#, &["dirt", "stone", "mud", "podzol", "coarse_dirt", "rooted_dirt", "air"]),
    ("potion", r#""minecraft:potion_contents":{potion:"minecraft:swiftness"}"#, &["dirt", "air"]),
    ("honeycomb", "", &["copper_block", "waxed_copper_block", "stone", "air", "oak_sign"]),
    ("shears", "", &["beehive[honey_level=5]", "beehive[honey_level=2]", "stone", "air"]),
    ("glowstone", "", &["respawn_anchor[charges=0]", "respawn_anchor[charges=4]", "stone", "air"]),
    ("carved_pumpkin", "", &["air", "stone", "water[level=0]"]),
    ("wither_skeleton_skull", "", &["air", "stone"]),
    ("shulker_box", "", &["air", "stone", "snow[layers=1]", "water[level=0]"]),
    ("water_bucket", "", &["air", "stone", "oak_slab[type=bottom,waterlogged=false]", "cauldron", "lava[level=0]", "torch"]),
    ("lava_bucket", "", &["air", "stone", "cauldron", "water[level=0]"]),
    ("powder_snow_bucket", "", &["air", "stone", "cauldron", "water[level=0]"]),
    ("cod_bucket", "", &["air", "stone"]),
    ("bucket", "", &["water[level=0]", "lava[level=0]", "powder_snow", "air", "stone", "oak_slab[type=bottom,waterlogged=true]", "water[level=3]"]),
    ("tnt", "", &["air", "stone", "water[level=0]"]),
    ("minecart", "", &["rail[shape=east_west]", "air", "stone", "powered_rail[shape=ascending_east]"]),
    ("hopper_minecart", "", &["rail[shape=east_west]", "stone"]),
    ("oak_boat", "", &["water[level=0]", "air", "stone"]),
    ("armor_stand", "", &["air", "stone"]),
    ("cow_spawn_egg", "", &["air", "stone", "water[level=0]"]),
    ("music_disc_11", "", &["jukebox", "air"]),
    ("ice_ball", "", &["air", "stone"]),
    ("snowball", "", &["stone"]),
    ("arrow", "", &["stone", "target"]),
    ("experience_bottle", "", &["stone"]),
    ("wind_charge", "", &["stone", "lever[face=wall,facing=west]"]),
    ("firework_rocket", "", &["air", "stone"]),
    ("diamond_helmet", "", &["air", "stone"]),
    ("saddle", "", &["air"]),
    ("chest", "", &["air"]),
    ("brush", "", &["air", "suspicious_sand"]),
    ("stone", "", &["air", "stone", "chest", "composter"]),
    ("wheat", "", &["composter", "chest"]),
    ("frosted_ice", "", &["air"]),
    ("brittle_ice", "", &["air", "water[level=0]"]),
    ("icicle", "", &["air"]),
];

/// Dispensers and droppers fired three times with each thing at each block.
pub fn dispensing(w: &mut World, r: &mut Report) -> Result<()> {
    let cells: Vec<(&str, &str, &str)> =
        TRIED.iter().flat_map(|(item, with, on)| on.iter().map(move |b| (*item, *with, *b))).collect();
    let gap = 10;
    let row = 12;
    for block in ["dispenser", "dropper"] {
        for tnt in [true, false] {
            if !tnt && block == "dropper" {
                continue;
            }
            let rows = cells.len().div_ceil(row as usize) as i32;
            let setup = Setup::new((-2, 0, -2), (gap * row, 6, gap * rows));
            w.reset(&setup)?;
            w.command(&format!("gamerule tnt_explodes {tnt}"))?;
            let place = |i: usize| at(gap * (i as i32 % row), 2, gap * (i as i32 / row));
            for (i, (item, with, before)) in cells.iter().enumerate() {
                let p = place(i);
                // Walls keep what comes out within its cell.
                w.fill(at(p.x - 2, 1, p.z - 2), at(p.x + 5, 5, p.z + 3), "glass")?;
                w.fill(at(p.x - 1, 2, p.z - 1), at(p.x + 4, 5, p.z + 2), "air")?;
                w.fill(at(p.x - 1, 1, p.z - 1), at(p.x + 4, 1, p.z + 2), "stone")?;
                let count = if ["minecart", "bucket", "boat", "potion", "bottle", "disc", "steel", "shears", "saddle", "helmet"]
                    .iter()
                    .any(|k| item.contains(k))
                    || *item == "brush"
                    || *item == "shulker_box"
                {
                    1
                } else {
                    3
                };
                let parts = if with.is_empty() { String::new() } else { format!(",components:{{{with}}}") };
                let tag = format!(r#"{{Items:[{{Slot:4b,id:"minecraft:{item}",count:{count}{parts}}}]}}"#);
                w.put(&[(p, &format!("{block}[facing=east,triggered=false]"), &tag), (p.offset(Dir::East), before, "")])?;
            }
            for _ in 0..3 {
                for i in 0..cells.len() {
                    w.set(place(i).below(), "redstone_block")?;
                }
                w.tick(5)?;
                for i in 0..cells.len() {
                    w.set(place(i).below(), "stone")?;
                }
                w.tick(3)?;
            }
            let events = w.changes()?;
            for (i, (item, with, before)) in cells.iter().enumerate() {
                let p = place(i);
                let name = format!("{block}, TNT {tnt}: {item}{} at {before}", if with.is_empty() { "" } else { with });
                let area = Area::new(at(p.x - 2, 0, p.z - 2), at(p.x + 5, 5, p.z + 3));
                r.events(name.clone(), within(&events, area));
                let tag = w.block_tag(p)?;
                let slots: Vec<String> =
                    items(tag.as_ref().and_then(|t| path(t, &["Items"]))).iter().map(to_snbt).collect();
                r.exact(format!("{name}: what is left"), slots);
                let front = w.block_tag(p.offset(Dir::East))?;
                r.exact(format!("{name}: what it holds"), held(front.as_ref(), &["Items"]));
                // What flies is soon out of the cell.
                let flies = ["arrow", "ball", "experience", "wind", "firework", "fire_charge"];
                if !flies.iter().any(|f| item.contains(f)) || block == "dropper" {
                    // Items that meet lie as one, by chance.
                    let mut out: BTreeMap<String, f64> = BTreeMap::new();
                    for e in w.entities(area)? {
                        let item = text(e.get(&["Item", "id"])).unwrap_or_default().to_string();
                        *out.entry(format!("{} {item}", e.id)).or_default() +=
                            number(e.get(&["Item", "count"])).unwrap_or(1.0);
                    }
                    r.exact(format!("{name}: what came out"), out);
                }
            }
        }
    }
    w.command("gamerule tnt_explodes true")
}

/// How fast and how straight dispensers shoot.
pub fn dispensed_shots(w: &mut World, r: &mut Report) -> Result<()> {
    const SHOT: [(&str, &str); 9] = [
        ("arrow", "arrow"),
        ("experience_bottle", "experience_bottle"),
        ("snowball", "snowball"),
        ("ice_ball", "ice_ball"),
        ("egg", "egg"),
        ("splash_potion", "splash_potion"),
        ("wind_charge", "wind_charge"),
        ("firework_rocket", "firework_rocket"),
        ("fire_charge", "small_fireball"),
    ];
    const EACH: i32 = 100;
    for facing in ["east", "up"] {
        let setup = Setup::new((-2, 0, -2), (10 * SHOT.len() as i32, 14, 4 * EACH));
        w.reset(&setup)?;
        for (i, (item, _)) in SHOT.iter().enumerate() {
            for j in 0..EACH {
                let tag = format!(r#"{{Items:[{{Slot:0b,id:"minecraft:{item}",count:1}}]}}"#);
                w.put(&[(
                    at(10 * i as i32, 2, 4 * j),
                    &format!("dispenser[facing={facing},triggered=false]"),
                    &tag,
                )])?;
            }
        }
        for i in 0..SHOT.len() as i32 {
            for j in 0..EACH {
                w.set(at(10 * i, 1, 4 * j), "redstone_block")?;
            }
        }
        // It fires in the fourth tick, in which what it shot moves once.
        let samples = w.sample(5, 1, setup.area, true)?;
        for (i, (item, entity)) in SHOT.iter().enumerate() {
            for (t, seen) in samples.iter().enumerate().skip(2) {
                let mut at_: [Vec<f64>; 6] = Default::default();
                for e in seen.iter().filter(|e| e.id == *entity) {
                    let j = (e.pos[2] / 4.0).round();
                    let from = [10.0 * i as f64, 2.0, 4.0 * j];
                    let m = items(e.get(&["Motion"]));
                    for k in 0..3 {
                        at_[k].push(e.pos[k] - from[k]);
                        at_[3 + k].push(number(m.get(k)).unwrap_or(f64::NAN));
                    }
                }
                for (v, what) in at_.into_iter().zip(["x", "y", "z", "speed x", "speed y", "speed z"]) {
                    r.sample(format!("{item} shot {facing}, tick {}: {what}", t + 1), v);
                }
            }
        }
    }
    Ok(())
}

/// What shots break, whom they hurt and how high they may fly.
pub fn shots(w: &mut World, r: &mut Report) -> Result<()> {
    const OWNER: &str = "[I;11,22,33,44]";
    const FLYING: [(&str, &str); 7] = [
        ("arrow", "damage:2.0d,"),
        ("snowball", r#"Item:{id:"minecraft:snowball",count:1},"#),
        ("ice_ball", r#"Item:{id:"minecraft:ice_ball",count:1},"#),
        ("egg", r#"Item:{id:"minecraft:stone",count:1},"#),
        ("trident", ""),
        ("small_fireball", ""),
        ("wind_charge", ""),
    ];
    const HIT: [&str; 6] =
        ["decorated_pot[facing=north]", "chorus_flower[age=0]", "target", "glass", "pointed_dripstone", "tnt"];
    for (griefing, owned) in [(true, true), (false, true), (false, false)] {
        let setup = Setup::new((-3, 0, -3), (12 * HIT.len() as i32, 8, 8 * FLYING.len() as i32 + 8));
        w.reset(&setup)?;
        w.command(&format!("gamerule mob_griefing {griefing}"))?;
        let last = 8.0 * FLYING.len() as f64 + 4.0;
        w.summon("skeleton", [0.5, 0.0, last], &format!("{{UUID:{OWNER},NoAI:1b,NoGravity:1b,Invulnerable:1b}}"))?;
        for (i, block) in HIT.iter().enumerate() {
            for (k, (kind, more)) in FLYING.iter().enumerate() {
                let p = at(12 * i as i32, 3, 8 * k as i32);
                w.put(&[(p.below(), "end_stone", ""), (p, block, "")])?;
                let who = if owned { format!("Owner:{OWNER},") } else { String::new() };
                let tag = format!("{{{who}Motion:[-0.9d,0.0d,0.0d],{more}NoGravity:1b}}");
                w.summon(kind, [p.x as f64 + 5.0, 3.5, p.z as f64 + 0.5], &tag)?;
            }
        }
        w.tick(16)?;
        let events = w.changes()?;
        for (i, block) in HIT.iter().enumerate() {
            for (k, (kind, _)) in FLYING.iter().enumerate() {
                let p = at(12 * i as i32, 3, 8 * k as i32);
                let area = Area::new(at(p.x - 1, 1, p.z - 1), at(p.x + 1, 5, p.z + 1));
                r.events(format!("griefing {griefing}, owned {owned}: {kind} at {block}"), within(&events, area));
            }
        }
    }
    w.command("gamerule mob_griefing true")?;

    // By how fast it goes when it hits.
    const FAST: [f64; 7] = [0.3, 0.7, 0.77, 0.9, 1.5, 1.6, 3.2];
    let setup = Setup::new((-3, 0, -3), (10, 6, 8 * FAST.len() as i32));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (i, v) in FAST.iter().enumerate() {
        let z = 8.0 * i as f64 + 0.5;
        let name = format!("a cow hit by an ice ball at {v}");
        w.summon("cow", [0.5, 1.0, z], &format!(r#"{{CustomName:"{name}",NoAI:1b}}"#))?;
        w.summon("ice_ball", [3.5, 1.5, z], &format!("{{Motion:[{:?}d,0.0d,0.0d],NoGravity:1b}}", -v))?;
        names.push(name);
    }
    let samples = w.sample(20, 1, setup.area, true)?;
    for n in &names {
        r.track(n.clone(), numbers(&samples, n, ["Health", "HurtTime", "TicksFrozen"]));
        r.track(format!("{n}: motion"), motions(&samples, n));
    }

    // Above the world, and at whoever threw it.
    let setup = Setup::new((-3, 236, -3), (60, 262, 12));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (k, kind) in ["fireball", "dragon_fireball", "small_fireball", "wither_skull", "wind_charge"].iter().enumerate() {
        for (j, y) in [249.5, 249.99, 250.0, 250.5, 251.0].into_iter().enumerate() {
            let name = format!("{kind} at {y}");
            let tag = format!(r#"{{CustomName:"{name}",ExplosionPower:1b,Motion:[0.0d,0.0d,0.0d]}}"#);
            w.summon(kind, [12.0 * k as f64 + 0.5, y, 2.0 * j as f64 + 0.5], &tag)?;
            names.push(name);
        }
    }
    let samples = w.sample(6, 1, setup.area, false)?;
    for (n, t) in names.iter().zip(tracks(&samples, &names)) {
        r.track(n.clone(), t);
    }
    r.exact("clouds left above the world", w.entities(setup.area)?.iter().filter(|e| e.id == "area_effect_cloud").count());

    let setup = Setup::new((-3, 0, -3), (30, 8, 3));
    w.reset(&setup)?;
    for (i, x) in [0.0, 20.0].into_iter().enumerate() {
        let id = format!("[I;5,6,7,{i}]");
        w.summon("cow", [x + 0.5, 1.0, 0.5], &format!("{{UUID:{id},NoAI:1b,NoGravity:1b}}"))?;
        let own = if i == 0 { id } else { "[I;5,6,7,0]".to_string() };
        let tag = format!("{{Owner:{own},HasBeenShot:1b,LeftOwner:1b,Motion:[-0.5d,0.0d,0.0d],acceleration_power:0.1d}}");
        w.summon("dragon_fireball", [x + 6.5, 1.5, 0.5], &tag)?;
    }
    let samples = w.sample(60, 1, setup.area, false)?;
    let seen: Vec<(usize, usize)> = samples
        .iter()
        .map(|s| {
            let count = |id: &str| s.iter().filter(|e| e.id == id).count();
            (count("dragon_fireball"), count("area_effect_cloud"))
        })
        .collect();
    r.exact("dragon fireballs and clouds, one thrown by the cow it hits", seen);
    Ok(())
}

/// Plates of each kind under one of everything, and weighted ones under growing crowds.
pub fn plates(w: &mut World, r: &mut Report) -> Result<()> {
    const PLATES: [&str; 5] = [
        "oak_pressure_plate[powered=false]",
        "stone_pressure_plate[powered=false]",
        "polished_blackstone_pressure_plate[powered=false]",
        "light_weighted_pressure_plate[power=0]",
        "heavy_weighted_pressure_plate[power=0]",
    ];
    const ON: [(&str, &str); 16] = [
        ("item", r#"Item:{id:"minecraft:stone",count:64}"#),
        ("sheep", NO_SPEED),
        ("chicken", NO_SPEED),
        ("armor_stand", ""),
        ("armor_stand", "Marker:1b"),
        ("mannequin", ""),
        ("arrow", ""),
        ("snowball", r#"Item:{id:"minecraft:snowball",count:1}"#),
        ("experience_orb", "Value:1s"),
        ("minecart", ""),
        ("oak_boat", ""),
        ("tnt", "fuse:200"),
        ("marker", ""),
        ("item_display", ""),
        ("end_crystal", ""),
        ("bat", "NoAI:1b"),
    ];
    const GOODS: [&str; 24] = [
        "stone", "dirt", "sand", "clay", "gravel", "coal", "flint", "stick", "string", "feather", "wheat", "bread",
        "apple", "bone", "sugar", "paper", "book", "egg", "bowl", "brick", "cod", "arrow", "ice", "glass",
    ];
    let cell = |i: usize, k: usize| at(5 * i as i32, 1, 5 * k as i32);
    let pen = |w: &mut World, p: Pos, plate: &str| -> Result<()> {
        w.fill(at(p.x - 1, 0, p.z - 1), at(p.x + 1, 0, p.z + 1), "stone")?;
        w.fill(at(p.x - 1, 2, p.z - 1), at(p.x + 1, 4, p.z + 1), "glass")?;
        w.fill(at(p.x, 1, p.z), at(p.x, 3, p.z), "air")?;
        w.put(&[(p, plate, ""), (at(p.x + 1, 1, p.z), "redstone_wire[west=side,east=side]", "")])
    };
    let events = |w: &mut World, r: &mut Report, what: &str, names: &[Vec<String>]| -> Result<()> {
        let all = w.changes()?;
        for (i, row) in names.iter().enumerate() {
            for (k, n) in row.iter().enumerate() {
                let p = cell(i, k);
                let near = Area::new(at(p.x - 1, 0, p.z - 1), at(p.x + 2, 4, p.z + 1));
                r.events(format!("{n}, {what}"), within(&all, near));
            }
        }
        Ok(())
    };

    w.reset(&Setup::new((-2, 0, -2), (5 * PLATES.len() as i32, 6, 5 * ON.len() as i32)))?;
    let mut names = vec![Vec::new(); PLATES.len()];
    for (i, plate) in PLATES.iter().enumerate() {
        for (k, (kind, tag)) in ON.iter().enumerate() {
            let p = cell(i, k);
            pen(w, p, plate)?;
            w.summon(kind, [p.x as f64 + 0.5, 2.0, p.z as f64 + 0.5], &format!("{{{tag}}}"))?;
            names[i].push(format!("{kind} {tag} on {plate}"));
        }
    }
    w.tick(60)?;
    events(w, r, "coming", &names)?;
    w.remove_entities(Area::new(at(-2, 0, -2), at(5 * PLATES.len() as i32, 6, 5 * ON.len() as i32)))?;
    w.tick(60)?;
    events(w, r, "gone", &names)?;

    const CROWDS: [usize; 8] = [1, 2, 9, 10, 11, 14, 15, 24];
    w.reset(&Setup::new((-2, 0, -2), (5 * PLATES.len() as i32, 6, 5 * CROWDS.len() as i32)))?;
    let mut names = vec![Vec::new(); PLATES.len()];
    for (i, plate) in PLATES.iter().enumerate() {
        for (k, &n) in CROWDS.iter().enumerate() {
            let p = cell(i, k);
            pen(w, p, plate)?;
            for id in &GOODS[..n] {
                let tag = format!(r#"{{Item:{{id:"minecraft:{id}",count:1}},Age:5900s}}"#);
                w.summon("item", [p.x as f64 + 0.5, 1.0, p.z as f64 + 0.5], &tag)?;
            }
            names[i].push(format!("{n} items on {plate}"));
        }
    }
    w.tick(200)?;
    events(w, r, "until they are too old", &names)
}

/// What the player there holds, and the item lying about.
pub(super) fn in_hand(w: &mut World) -> Result<String> {
    w.command("kill @e[type=marker]")?;
    w.command(&format!("summon marker {} {{Tags:[hand]}}", abs(at(0, 0, 0))))?;
    w.command(&format!(
        "data modify entity @e[type=marker,tag=hand,limit=1] data.hand set from entity {SOMEONE} Inventory"
    ))?;
    let all = w.entities(Area::new(at(-1, -1, -1), at(1, 1, 1)))?;
    let marker = all.iter().find(|e| e.id == "marker");
    let mut held: Vec<String> = items(marker.and_then(|m| m.get(&["data", "hand"]))).iter().map(to_snbt).collect();
    held.sort();
    Ok(held.join(", "))
}

/// Lecterns turned by hand, mud from bottles, the limits of the world, digging let go of early and
/// brewing with ice balls.
pub fn by_hand(w: &mut World, r: &mut Report) -> Result<()> {
    const PAGES: &str = r#"components:{"minecraft:writable_book_content":{pages:["a","b","c"]}}"#;
    let books = [
        ("a book with no pages", r#"{Book:{id:"minecraft:writable_book",count:1},Page:0}"#.to_string()),
        ("a book of three pages", format!(r#"{{Book:{{id:"minecraft:writable_book",count:1,{PAGES}}},Page:0}}"#)),
        ("one open past its end", format!(r#"{{Book:{{id:"minecraft:writable_book",count:1,{PAGES}}},Page:9}}"#)),
    ];
    let setup = Setup::new((-2, 0, -2), (30, 6, 30));
    w.reset(&setup)?;
    for (i, (name, tag)) in books.iter().enumerate() {
        let x = 8 * i as i32;
        w.fill(at(x - 1, 0, -1), at(x + 3, 1, 3), "stone")?;
        w.put(&[
            (at(x, 2, 0), "lectern[facing=north,has_book=true,powered=false]", tag),
            (at(x, 2, 1), "comparator[facing=north,mode=compare,powered=false]", ""),
            (at(x, 2, 2), "redstone_wire[east=none,north=side,power=0,south=side,west=none]", ""),
            (at(x + 1, 2, 0), "observer[facing=west,powered=false]", ""),
        ])?;
        w.player([x as f64 + 0.5, 2.0, -1.0], false)?;
        let mut turned = Vec::new();
        for button in [2, 2, 1, 1, 1, 102, 100, 2, 2, 2] {
            turned.push(w.act(Act::Button(at(x, 2, 0), button))?);
            w.tick(6)?;
            let tag = w.block_tag(at(x, 2, 0))?;
            turned.push(number(tag.as_ref().and_then(|t| path(t, &["Page"]))) == Some(0.0));
        }
        r.exact(format!("{name}: buttons taken, and whether it lies at its start"), turned);
        r.events(format!("{name}: what changes"), w.changes()?);
    }

    // Bottles, buckets and flint.
    type Click = (&'static str, &'static str, i32);
    const CLICKS: &[Click] = &[
        (r#"potion[potion_contents={potion:"minecraft:water"}]"#, "dirt", 1),
        (r#"potion[potion_contents={potion:"minecraft:water"}]"#, "stone", 1),
        (r#"potion[potion_contents={potion:"minecraft:swiftness"}]"#, "dirt", 1),
        ("ice_ball", "stone", 3),
        ("flint_and_steel", "stone", 1),
        ("fire_charge", "stone", 3),
        ("honeycomb", "copper_block", 3),
        ("iron_shovel", "dirt", 1),
        ("bone_meal", "small_dripleaf[half=lower,facing=north]", 3),
        ("brittle_ice", "stone", 3),
        ("icicle", "stone", 3),
    ];
    for creative in [false, true] {
        w.reset(&Setup::new((-2, 0, -2), (30, 6, 30)))?;
        for (i, (item, block, count)) in CLICKS.iter().enumerate() {
            let p = at(4, 1, 4);
            w.fill(at(0, 0, 0), at(8, 0, 8), "stone")?;
            w.fill(at(0, 1, 0), at(8, 4, 8), "air")?;
            w.put(&[(p.below(), "clay", ""), (p, block, "")])?;
            w.player([6.5, 1.0, 4.5], creative)?;
            w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with {item} {count}"))?;
            let used = w.act(Act::Click(p, Dir::Up))?;
            let now = (used, w.block(p)?, w.block(p.above())?);
            let mine = if creative { "in creative mode" } else { "in survival mode" };
            r.exact(format!("{i}: {item} on {block} {mine}"), now);
            let holds = in_hand(w)?;
            r.exact(format!("{i}: {item} on {block} {mine}, left"), holds);
        }
    }

    // At the top of the world: what is at 219 is at 319 in the overworld.
    for (dimension, top) in [(Dimension::Overworld, 219), (Dimension::TheNether, 155)] {
        let setup = Setup { dimension, ..Setup::new((-2, top - 6, -2), (8, top, 8)) };
        w.reset(&setup)?;
        w.fill(at(0, top - 1, 0), at(6, top - 1, 6), "stone")?;
        w.put(&[(at(3, top, 3), "stone", "")])?;
        for item in ["flint_and_steel", "stone", "water_bucket", "lava_bucket", "ice_ball"] {
            for (p, what) in [(at(3, top, 3), "at the top"), (at(3, top - 1, 1), "below the top")] {
                w.fill(at(0, top, 0), at(6, top, 2), "air")?;
                w.player([p.x as f64 + 0.5, p.y as f64 + 1.0, p.z as f64 + 0.5], false)?;
                w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with {item}"))?;
                w.command(&format!("execute as {SOMEONE} run rotate @s 0 90"))?;
                let used = w.act(Act::Click(p, Dir::Up))? || w.act(Act::Use)?;
                w.tick(1)?;
                let holds = {
                    let marker = "kill @e[type=marker]";
                    w.command(marker)?;
                    w.command(&format!("summon marker {} {{Tags:[hand]}}", abs(at(0, top - 3, 0))))?;
                    w.command(&format!(
                        "data modify entity @e[type=marker,limit=1] data.hand set from entity {SOMEONE} SelectedItem"
                    ))?;
                    let all = w.entities(setup.area)?;
                    all.iter().find(|e| e.id == "marker").and_then(|m| m.get(&["data", "hand"])).map(to_snbt)
                };
                let now = if p.y < top { w.block(p.above())? } else { String::new() };
                r.exact(format!("{}: {item} {what}", dimension.id()), (used, now, holds));
            }
        }
        r.events(format!("{}: what changes at the top", dimension.id()), w.changes()?);
    }

    // Digging that ends before the work is done.
    const DUG: [&str; 6] = ["dirt", "oak_planks", "gravel", "stone", "oak_leaves", "snow_block"];
    w.reset(&Setup::new((-2, 0, -2), (12, 4, 6)))?;
    w.fill(at(-2, 0, -2), at(12, 0, 6), "stone")?;
    w.player([3.5, 1.0, 4.5], false)?;
    for held_for in [0, 3, 9, 30] {
        for block in DUG {
            let p = at(3, 1, 2);
            w.put(&[(p, block, "")])?;
            w.changes()?;
            let mut said = vec![w.act(Act::Dig(p))?];
            w.tick(held_for)?;
            said.push(w.act(Act::Undig(p))?);
            let before = w.time()?;
            let mut gone = None;
            for _ in 0..400 {
                if w.block(p)? == "air" {
                    gone = Some(w.time()? - before);
                    break;
                }
                w.tick(1)?;
            }
            r.exact(format!("{block} let go after {held_for} ticks: broken at once, when"), (said, gone));
            w.put(&[(p, "air", "")])?;
        }
    }

    brewing(w, r)
}

fn brewing(w: &mut World, r: &mut Report) -> Result<()> {
    const POTIONS: [&str; 6] = ["awkward", "water", "freezing", "long_freezing", "mundane", "swiftness"];
    const ADDED: [&str; 7] =
        ["ice_ball", "redstone", "glowstone_dust", "gunpowder", "dragon_breath", "fermented_spider_eye", "blue_ice"];
    w.reset(&Setup::new((-1, 0, -1), (2 * POTIONS.len() as i32, 3, 2 * ADDED.len() as i32)))?;
    for (i, potion) in POTIONS.iter().enumerate() {
        for (k, added) in ADDED.iter().enumerate() {
            let one = |slot: i32, id: &str| {
                format!(
                    r#"{{Slot:{slot}b,id:"minecraft:{id}",count:1,components:{{"minecraft:potion_contents":{{potion:"minecraft:{potion}"}}}}}}"#
                )
            };
            let tag = format!(
                r#"{{Fuel:20b,Items:[{},{},{{Slot:3b,id:"minecraft:{added}",count:2}}]}}"#,
                one(0, "potion"),
                one(2, "splash_potion")
            );
            let stand = "brewing_stand[has_bottle_0=true,has_bottle_1=false,has_bottle_2=true]";
            w.put(&[(at(2 * i as i32, 1, 2 * k as i32), stand, &tag)])?;
        }
    }
    for (ticks, when) in [(399, "just before"), (3, "after one brew"), (900, "in the end")] {
        w.tick(ticks)?;
        for (i, potion) in POTIONS.iter().enumerate() {
            for (k, added) in ADDED.iter().enumerate() {
                let tag: Option<Nbt> = w.block_tag(Pos::new(2 * i as i32, 1, 2 * k as i32))?;
                let mut all: Vec<String> =
                    items(tag.as_ref().and_then(|t| path(t, &["Items"]))).iter().map(to_snbt).collect();
                all.sort();
                let n = |k: &str| number(tag.as_ref().and_then(|t| path(t, &[k])));
                r.exact(format!("{potion} and {added}, {when}"), (all, n("BrewTime"), n("Fuel")));
            }
        }
    }
    Ok(())
}

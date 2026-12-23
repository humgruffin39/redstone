//! Zombies that freeze, frostbites, and mobs that are turned, ridden and fed.

use super::devices::{SOMEONE, in_hand};
use super::falls::{motions, numbers};
use super::{NO_SPEED, tracks};
use crate::bench::{Act, Seen, Setup, World, abs, at, items, number};
use crate::report::Report;
use anyhow::Result;
use rdk_core::Dir;
use rdk_core::nbt::{path, to_snbt};

/// Midnight, when no zombie burns.
const NIGHT: i64 = 18000;

/// Mobs in shafts of powder snow until they freeze into others, and some that are let out of it.
pub fn freezing_mobs(w: &mut World, r: &mut Report) -> Result<()> {
    const MOBS: [(&str, &str); 10] = [
        ("zombie", ""),
        ("zombie", "IsBaby:1b,"),
        ("zombie", r#"equipment:{feet:{id:"minecraft:leather_boots",count:1}},"#),
        ("zombie", r#"equipment:{mainhand:{id:"minecraft:iron_sword",count:1},head:{id:"minecraft:iron_helmet",count:1}},CanPickUpLoot:1b,"#),
        ("husk", ""),
        ("zombie_villager", ""),
        ("drowned", ""),
        ("skeleton", ""),
        ("frostbite", ""),
        ("zombified_piglin", ""),
    ];
    for let_out in [false, true] {
        let gap = 5;
        let setup = Setup { clock: NIGHT, ..Setup::new((-2, 0, -2), (gap * MOBS.len() as i32, 6, 2)) };
        w.reset(&setup)?;
        let mut names = Vec::new();
        for (i, (mob, more)) in MOBS.iter().enumerate() {
            let x = gap * i as i32;
            w.fill(at(x - 1, 0, -1), at(x + 1, 4, 1), "stone")?;
            w.fill(at(x, 1, 0), at(x, 3, 0), "powder_snow")?;
            let name = format!("{i} {mob}");
            let tag = format!(r#"{{CustomName:"{name}",PersistenceRequired:1b,{more}{NO_SPEED}}}"#);
            w.summon(mob, [x as f64 + 0.5, 1.0, 0.5], &tag)?;
            names.push(name);
        }
        let mut samples = Vec::new();
        if let_out {
            samples.extend(w.sample(200, 1, setup.area, true)?);
            for i in 0..MOBS.len() as i32 {
                w.fill(at(gap * i, 1, 0), at(gap * i, 3, 0), "air")?;
            }
            samples.extend(w.sample(10, 1, setup.area, true)?);
            for i in 0..MOBS.len() as i32 {
                w.fill(at(gap * i, 1, 0), at(gap * i, 3, 0), "powder_snow")?;
            }
        }
        samples.extend(w.sample(520, 1, setup.area, true)?);
        let what = if let_out { "let out for a while" } else { "left there" };
        for n in &names {
            let mut runs: Vec<(String, usize)> = Vec::new();
            for s in &samples {
                let id = s.iter().find(|e| e.name == *n).map_or("nothing".to_string(), |e| e.id.clone());
                match runs.last_mut() {
                    Some((last, count)) if *last == id => *count += 1,
                    _ => runs.push((id, 1)),
                }
            }
            r.exact(format!("{n} in powder snow, {what}: what it is and for how long"), runs);
            for keys in [
                ["TicksFrozen", "Health", "FrostbiteConversionTime"],
                ["StrayConversionTime", "DrownedConversionTime", "y"],
            ] {
                r.track(format!("{n} in powder snow, {what}: {keys:?}"), numbers(&samples, n, keys));
            }
            let end = samples.last().and_then(|s| s.iter().find(|e| e.name == *n));
            let kept = end.map(|e| ["equipment", "IsBaby", "CanPickUpLoot"].map(|k| e.get(&[k]).map(to_snbt)));
            r.exact(format!("{n} in powder snow, {what}: what it keeps"), kept);
        }
    }
    Ok(())
}

/// How often frostbites throw at a player, and how fast.
pub fn frostbite_throws(w: &mut World, r: &mut Report) -> Result<()> {
    for difficulty in ["easy", "normal", "hard"] {
        let (mut gaps, mut first, mut speeds) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..4 {
            let setup = Setup { clock: NIGHT, ..Setup::new((-14, 0, -14), (14, 8, 14)) };
            w.reset(&setup)?;
            w.command(&format!("difficulty {difficulty}"))?;
            w.fill(at(-14, 0, -14), at(14, 0, 14), "stone")?;
            w.player([0.5, 1.0, 0.5], false)?;
            let mut who = Vec::new();
            for i in 0..8 {
                let turn = std::f64::consts::TAU * i as f64 / 8.0;
                let p = [0.5 + 8.0 * turn.cos(), 1.0, 0.5 + 8.0 * turn.sin()];
                let tag = format!(
                    r#"{{UUID:[I;9,9,9,{i}],equipment:{{mainhand:{{id:"minecraft:ice_ball",count:1}}}},PersistenceRequired:1b,{NO_SPEED}}}"#
                );
                w.summon("frostbite", p, &tag)?;
                who.push((format!("[I;9,9,9,{i}]"), p));
            }
            let samples = w.sample(500, 1, setup.area, true)?;
            for (id, p) in &who {
                let near = |s: &Vec<Seen>| {
                    s.iter()
                        .filter(|e| e.id == "ice_ball" && e.get(&["Owner"]).map(to_snbt).as_deref() == Some(id))
                        .find(|e| (0..3).map(|k| (e.pos[k] - p[k]).powi(2)).sum::<f64>() < 9.0)
                        .map(|e| items(e.get(&["Motion"])).iter().filter_map(|m| number(Some(m))).map(|m| m * m).sum::<f64>().sqrt())
                };
                let thrown: Vec<(usize, f64)> = (0..samples.len())
                    .filter(|&t| t == 0 || near(&samples[t - 1]).is_none())
                    .filter_map(|t| near(&samples[t]).map(|v| (t, v)))
                    .collect();
                first.extend(thrown.first().map(|t| t.0 as f64));
                gaps.extend(thrown.windows(2).map(|t| (t[1].0 - t[0].0) as f64));
                speeds.extend(thrown.iter().map(|t| t.1));
            }
        }
        r.sample(format!("{difficulty}: ticks between two throws"), gaps);
        r.sample(format!("{difficulty}: ticks to the first throw"), first);
        r.sample(format!("{difficulty}: speed after a tick"), speeds);
    }
    w.command("difficulty easy")
}

/// Zombies after a player that a command turns away each tick, and villagers on their way to work.
pub fn ways(w: &mut World, r: &mut Report) -> Result<()> {
    for turned in [false, true] {
        let mut ends: [Vec<f64>; 3] = Default::default();
        for _ in 0..2 {
            let setup = Setup { clock: NIGHT, ..Setup::new((-24, 0, -4), (24, 8, 70)) };
            w.reset(&setup)?;
            w.fill(at(-24, 0, -4), at(24, 0, 70), "stone")?;
            w.player([0.5, 1.0, 0.5], false)?;
            for i in 0..12 {
                let n = format!("z{i}");
                if turned {
                    let tag = format!(r#"{{Command:"rotate @e[type=zombie,name={n},limit=1] 90 0",auto:1b,TrackOutput:0b}}"#);
                    w.put(&[(at(i - 12, 0, -4), "repeating_command_block[conditional=false,facing=east]", &tag)])?;
                }
                let tag = format!(
                    r#"{{CustomName:"{n}",PersistenceRequired:1b,attributes:[{{id:"minecraft:follow_range",base:64.0d}}]}}"#
                );
                w.summon("zombie", [3.0 * i as f64 - 16.0, 1.0, 20.5], &tag)?;
            }
            w.tick(60)?;
            let from = w.entities(setup.area)?;
            w.tick(40)?;
            let to = w.entities(setup.area)?;
            for a in from.iter().filter(|e| e.id == "zombie") {
                let Some(b) = to.iter().find(|b| b.name == a.name) else { continue };
                ends[0].push(b.pos[0] - a.pos[0]);
                ends[1].push(b.pos[2] - a.pos[2]);
                ends[2].push(number(items(b.get(&["Rotation"])).first()).unwrap_or(f64::NAN));
            }
        }
        for (v, what) in ends.into_iter().zip(["east", "south", "yaw"]) {
            r.sample(format!("zombies after a player, turned {turned}: {what} in two seconds"), v);
        }
    }

    // A long way with one step on it.
    let (lanes, gap) = (6, 64);
    let mut times = Vec::new();
    for _ in 0..3 {
        let setup = Setup { clock: 2500, ..Setup::new((-2, 0, -2), (34, 6, gap * lanes)) };
        w.reset(&setup)?;
        for l in 0..lanes {
            let z = gap * l;
            w.fill(at(-1, 0, z - 1), at(33, 4, z + 1), "glass")?;
            w.fill(at(0, 1, z), at(32, 4, z), "air")?;
            w.put(&[(at(15, 1, z), "oak_slab[type=bottom]", ""), (at(32, 1, z), "composter[level=0]", "")])?;
            let site = abs(at(32, 1, z)).replace(' ', ",");
            let tag = format!(
                r#"{{CustomName:"v{l}",VillagerData:{{profession:"minecraft:farmer",level:1,type:"minecraft:plains"}},Brain:{{memories:{{"minecraft:job_site":{{value:{{dimension:"minecraft:overworld",pos:[I;{site}]}}}}}}}}}}"#
            );
            w.summon("villager", [0.5, 1.0, z as f64 + 0.5], &tag)?;
        }
        let samples = w.sample(600, 5, setup.area, false)?;
        for t in tracks(&samples, &(0..lanes).map(|l| format!("v{l}")).collect::<Vec<_>>()) {
            times.push(5.0 * t.iter().position(|p| p.is_some_and(|p| p[0] > 29.0)).unwrap_or(samples.len()) as f64);
        }
    }
    r.sample("ticks for a villager to get to work thirty blocks away", times);
    Ok(())
}

/// A sulfur cube fed blue ice over water, pigs urged on by a carrot, phantoms at a caged player and
/// dragons that climb.
pub fn fed_and_ridden(w: &mut World, r: &mut Report) -> Result<()> {
    for griefing in [true, false] {
        let setup = Setup::new((-8, 0, -8), (24, 8, 8));
        w.reset(&setup)?;
        w.command(&format!("gamerule mob_griefing {griefing}"))?;
        w.fill(at(-8, 0, -8), at(24, 1, 8), "stone")?;
        w.fill(at(-7, 1, -7), at(23, 1, 7), "water[level=0]")?;
        w.fill(at(-1, 1, -1), at(1, 1, 1), "stone")?;
        w.fill(at(13, 1, -1), at(15, 1, 1), "stone")?;
        w.summon("sulfur_cube", [0.5, 2.0, 0.5], &format!(r#"{{CustomName:"cube",Size:1,{NO_SPEED}}}"#))?;
        w.tick(5)?;
        let cube = w.nearest("sulfur_cube", setup.area)?;
        let fed = match &cube {
            Some(c) => w.interact(c, Some("blue_ice"), false)?,
            None => false,
        };
        r.exact(format!("mob_griefing {griefing}: a cube takes blue ice"), fed);
        w.tick(10)?;
        w.command(&format!("tp @e[type=sulfur_cube] {}", abs(at(14, 2, 0))))?;
        w.tick(10)?;
        // The order within a tick is that of the box the effect goes through.
        r.events(format!("mob_griefing {griefing}: water under a cube with blue ice"), w.changes()?);
    }
    w.command("gamerule mob_griefing true")?;

    // Boosts drawn, and one run to its end.
    let setup = Setup::new((-4, 0, -4), (60, 6, 4));
    w.reset(&setup)?;
    w.fill(at(-4, 0, -4), at(60, 0, 4), "stone")?;
    w.player([0.5, 1.0, 0.5], false)?;
    w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with carrot_on_a_stick"))?;
    let mut totals = Vec::new();
    for _ in 0..120 {
        w.command("kill @e[type=pig]")?;
        w.summon("pig", [0.5, 1.0, 0.5], r#"{equipment:{saddle:{id:"minecraft:saddle",count:1}},NoAI:0b}"#)?;
        w.command(&format!("ride {SOMEONE} mount @e[type=pig,limit=1]"))?;
        let used = w.act(Act::Use)?;
        w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with carrot_on_a_stick"))?;
        let pigs = w.entities(setup.area)?;
        let total = pigs.iter().find(|e| e.id == "pig").and_then(|p| number(p.get(&["item_based_steering", "boost_time_total"])));
        if used {
            totals.push(total.unwrap_or(-1.0));
        }
        w.command(&format!("ride {SOMEONE} dismount"))?;
        w.tick(12)?;
    }
    r.sample("how long a carrot urges a pig on", totals);

    w.reset(&setup)?;
    w.fill(at(-4, 0, -4), at(60, 0, 4), "stone")?;
    w.player([0.5, 1.0, 0.5], false)?;
    w.command(&format!("execute as {SOMEONE} run rotate @s -90 0"))?;
    w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with carrot_on_a_stick"))?;
    let tag = r#"{CustomName:"pig",equipment:{saddle:{id:"minecraft:saddle",count:1}},item_based_steering:{boosting:1b,boost_time:60,boost_time_total:150}}"#;
    w.summon("pig", [0.5, 1.0, 0.5], tag)?;
    w.command(&format!("ride {SOMEONE} mount @e[type=pig,limit=1]"))?;
    let samples = w.sample(140, 1, setup.area, true)?;
    r.track("a pig ridden by a carrot", tracks(&samples, &["pig".into()]).remove(0));
    let state: Vec<_> = samples
        .iter()
        .map(|s| s.iter().find(|e| e.id == "pig").and_then(|e| e.get(&["item_based_steering"])).map(to_snbt))
        .collect();
    r.exact("the boost it was loaded with", state);

    // Phantoms at a player behind bars, and at one without.
    for bars in [true, false] {
        let (mut lowest, mut low) = (Vec::new(), Vec::new());
        for _ in 0..8 {
            {
                let gap = 40;
                let setup = Setup { clock: NIGHT, ..Setup::new((-gap, 0, -gap), (gap, 50, gap)) };
                w.reset(&setup)?;
                w.fill(at(-3, 0, -3), at(3, 0, 3), "stone")?;
                if bars {
                    w.fill(at(-1, 1, -1), at(1, 3, 1), "iron_bars")?;
                    w.fill(at(0, 1, 0), at(0, 2, 0), "air")?;
                }
                w.player([0.5, 1.0, 0.5], false)?;
                for i in 0..3 {
                    let tag = format!(r#"{{CustomName:"p{i}",Size:0,anchor_pos:[I;0,122,0]}}"#);
                    w.summon("phantom", [6.0 * i as f64 - 6.0, 18.0, 5.5], &tag)?;
                }
                let samples = w.sample(600, 1, setup.area, false)?;
                for t in tracks(&samples, &(0..3).map(|i| format!("p{i}")).collect::<Vec<_>>()) {
                    let ys: Vec<f64> = t.iter().flatten().map(|p| p[1]).collect();
                    lowest.push(ys.iter().copied().fold(f64::INFINITY, f64::min));
                    low.push(ys.iter().filter(|y| **y < 4.0).count() as f64);
                }
            }
        }
        r.sample(format!("phantoms at a player, bars {bars}: how low they come"), lowest);
        r.sample(format!("phantoms at a player, bars {bars}: ticks near it"), low);
    }

    dragons(w, r)
}

/// How fast dragons rise and sink on their way round.
fn dragons(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup::new((-150, -40, -150), (150, 100, 150));
    let (mut up, mut mean, mut down) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..4 {
        w.reset(&Setup::new((-4, 0, -4), (4, 6, 4)))?;
        w.fill(at(-4, 0, -4), at(4, 0, 4), "bedrock")?;
        for i in 0..8 {
            let turn = std::f64::consts::TAU * i as f64 / 8.0;
            let tag = format!(r#"{{CustomName:"d{i}",DragonPhase:0}}"#);
            w.summon("ender_dragon", [60.0 * turn.cos(), -20.0, 60.0 * turn.sin()], &tag)?;
        }
        let samples = w.sample(200, 1, setup.area, false)?;
        for t in tracks(&samples, &(0..8).map(|i| format!("d{i}")).collect::<Vec<_>>()) {
            let ys: Vec<f64> = t.iter().flatten().map(|p| p[1]).collect();
            let steps: Vec<f64> = ys.windows(2).map(|y| y[1] - y[0]).collect();
            up.push(steps.iter().copied().fold(0.0, f64::max));
            down.push(steps.iter().copied().fold(0.0, f64::min));
            mean.push(ys.last().unwrap_or(&0.0) - ys.first().unwrap_or(&0.0));
        }
        w.remove_entities(setup.area)?;
    }
    r.sample("dragons: the fastest climb", up);
    r.sample("dragons: the fastest fall", down);
    r.sample("dragons: how far up in ten seconds", mean);
    Ok(())
}

/// What a warden makes of a cow's hit on an armour stand, and of frames that players break.
pub fn warden_hears(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup::new((-8, 0, -8), (8, 6, 8));
    // It would dig itself in at once.
    let stays = r#"Brain:{memories:{"minecraft:dig_cooldown":{value:{},ttl:1200L}}}"#;
    let cow = "@e[type=cow,limit=1]";
    let hits = [
        ("nothing", "", None, ""),
        ("a cow and an armour stand", "armor_stand", None, cow),
        ("a cow and a frame", "item_frame", None, cow),
        ("a creative player and a frame", "item_frame", Some(true), SOMEONE),
        ("a player and a frame", "item_frame", Some(false), SOMEONE),
        ("a player and an armour stand", "armor_stand", Some(false), SOMEONE),
    ];
    for (what, hit, player, by) in hits {
        w.reset(&setup)?;
        w.fill(at(-8, 0, -8), at(8, 0, 8), "stone")?;
        w.put(&[(at(0, 1, 6), "stone", "")])?;
        w.use_item(at(0, 1, 6), Dir::North, "item_frame")?;
        let warden = format!(r#"{{CustomName:"warden",{stays},{NO_SPEED}}}"#);
        w.summon("warden", [0.5, 1.0, 0.5], &warden)?;
        w.summon("armor_stand", [5.5, 1.0, 0.5], "{}")?;
        w.summon("cow", [-6.5, 1.0, -6.5], "{NoAI:1b,Silent:1b}")?;
        if let Some(creative) = player {
            w.player([6.5, 1.0, 6.5], creative)?;
        }
        w.tick(60)?;
        if !hit.is_empty() {
            w.command(&format!("damage @e[type={hit},limit=1] 1 minecraft:generic_kill by {by}"))?;
        }
        let mut heard: Vec<(Option<String>, Vec<Option<f64>>)> = Vec::new();
        for s in w.sample(60, 1, setup.area, true)? {
            let Some(e) = s.iter().find(|e| e.name == "warden") else { continue };
            let event = e.get(&["listener", "event", "game_event"]).map(to_snbt);
            let anger = items(e.get(&["anger", "suspects"])).iter().map(|a| number(path(a, &["anger"]))).collect();
            let now = (event, anger);
            if heard.last() != Some(&now) {
                heard.push(now);
            }
        }
        r.exact(format!("a warden hears of {what}"), heard);
        let left = w.entities(setup.area)?.iter().filter(|e| e.id == hit).count();
        r.exact(format!("what is left of {what}"), left);
    }
    Ok(())
}

/// Items that were frozen on several blocks, what a stack leaves that names its own remainder, and
/// cats that flee a player through water.
pub fn thaw_and_flee(w: &mut World, r: &mut Report) -> Result<()> {
    const ON: [&str; 6] = ["air", "fire[age=15]", "powder_snow", "water[level=0]", "soul_fire", "cobweb"];
    let setup = Setup::new((-2, 0, -2), (5 * ON.len() as i32, 5, 8));
    w.reset(&setup)?;
    let mut names = Vec::new();
    for (i, on) in ON.iter().enumerate() {
        for (k, frozen) in [5, 0].iter().enumerate() {
            let (x, z) = (5 * i as i32, 5 * k as i32);
            w.fill(at(x - 1, 0, z - 1), at(x + 1, 3, z + 1), "stone")?;
            w.fill(at(x, 1, z), at(x, 3, z), "air")?;
            let floor = if on.starts_with("soul") { "soul_sand" } else { "netherrack" };
            w.put(&[(at(x, 0, z), floor, ""), (at(x, 1, z), on, "")])?;
            let name = format!("an ingot in {on}, frozen for {frozen}");
            let tag = format!(
                r#"{{CustomName:"{name}",Item:{{id:"minecraft:netherite_ingot",count:1}},TicksFrozen:{frozen},Motion:[0.0d,0.0d,0.0d]}}"#
            );
            w.summon("item", [x as f64 + 0.5, 1.0, z as f64 + 0.5], &tag)?;
            names.push(name);
        }
    }
    let samples = w.sample(60, 1, setup.area, true)?;
    for n in &names {
        r.track(n.clone(), numbers(&samples, n, ["TicksFrozen", "Fire", "y"]));
    }

    for creative in [false, true] {
        for item in ["snowball", "egg", "ender_pearl", "firework_rocket", "stone"] {
            w.reset(&Setup::new((-2, 0, -2), (8, 6, 8)))?;
            w.fill(at(-2, 0, -2), at(8, 0, 8), "stone")?;
            w.player([0.5, 1.0, 0.5], creative)?;
            w.command(&format!("clear {SOMEONE}"))?;
            w.command(&format!(
                r#"item replace entity {SOMEONE} weapon.mainhand with {item}[use_remainder={{id:"stick",count:2}}] 2"#
            ))?;
            let mut left = Vec::new();
            for n in 0..2 {
                let used = match item {
                    "stone" | "firework_rocket" => w.act(Act::Click(at(1 + n, 0, 2), Dir::Up))?,
                    _ => w.act(Act::Use)?,
                };
                left.push((used, in_hand(w)?));
                // An item that rests is used no sooner.
                w.command("kill @e[type=!player]")?;
                w.tick(25)?;
            }
            r.exact(format!("two of {item} that leave sticks, creative {creative}"), left);
        }
    }

    let (mut leaps, mut ashore) = (Vec::new(), Vec::new());
    for _ in 0..12 {
        let setup = Setup::new((-14, -4, -12), (14, 5, 12));
        w.reset(&setup)?;
        w.fill(at(-14, -4, -12), at(14, 0, 12), "stone")?;
        w.fill(at(-4, -1, -10), at(4, 0, 10), "water[level=0]")?;
        w.player([-6.5, 1.0, 0.5], false)?;
        let names: Vec<String> = (0..4).map(|i| format!("c{i}")).collect();
        for (i, n) in names.iter().enumerate() {
            w.summon("cat", [0.5, 0.0, 5.0 * i as f64 - 7.0], &format!(r#"{{CustomName:"{n}",PersistenceRequired:1b}}"#))?;
        }
        let samples = w.sample(200, 1, setup.area, true)?;
        for n in &names {
            let up = motions(&samples, n).into_iter().flatten().map(|m| m[1]).fold(0.0, f64::max);
            leaps.push(up);
            let there = |s: &Vec<Seen>| s.iter().any(|e| e.name == *n && e.pos[1] >= 1.0);
            ashore.push(samples.iter().position(there).unwrap_or(samples.len()) as f64);
        }
    }
    r.sample("cats in water by a player: the fastest rise", leaps);
    r.sample("cats in water by a player: ticks until ashore", ashore);
    Ok(())
}

use super::devices::{SOMEONE, in_hand};
use super::falls::{motions, numbers};
use super::{NO_SPEED, tracks};
use crate::bench::{Act, Seen, Setup, World, abs, at, items, number, text};
use crate::report::Report;
use anyhow::Result;
use rdk_core::nbt::{path, to_snbt};
use rdk_core::{Area, Dir};

/// Midnight, so that no zombie burns.
const NIGHT: i64 = 18000;

pub fn freezing_mobs(w: &mut World, r: &mut Report) -> Result<()> {
    const MOBS: [(&str, &str); 10] = [
        ("zombie", ""),
        ("zombie", "IsBaby:1b,"),
        ("zombie", r#"equipment:{feet:{id:"minecraft:leather_boots",count:1}},"#),
        (
            "zombie",
            r#"equipment:{mainhand:{id:"minecraft:iron_sword",count:1},head:{id:"minecraft:iron_helmet",count:1}},CanPickUpLoot:1b,"#,
        ),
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
                        .map(|e| {
                            items(e.get(&["Motion"]))
                                .iter()
                                .filter_map(|m| number(Some(m)))
                                .map(|m| m * m)
                                .sum::<f64>()
                                .sqrt()
                        })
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
                    let tag =
                        format!(r#"{{Command:"rotate @e[type=zombie,name={n},limit=1] 90 0",auto:1b,TrackOutput:0b}}"#);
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

    // A long way with a single step in it.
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
        // Within a tick, the order follows the effect's scan of its box.
        r.events(format!("mob_griefing {griefing}: water under a cube with blue ice"), w.changes()?);
    }
    w.command("gamerule mob_griefing true")?;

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
        let total = pigs
            .iter()
            .find(|e| e.id == "pig")
            .and_then(|p| number(p.get(&["item_based_steering", "boost_time_total"])));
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

    dragons(w, r)?;
    armor_and_finds(w, r)?;
    foxes(w, r)?;
    fangs(w, r)?;
    reinforcements(w, r)?;
    traders(w, r)?;
    picked_off(w, r)
}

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

pub fn warden_hears(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup::new((-8, 0, -8), (8, 6, 8));
    // Otherwise it would dig in at once.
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
                // An item cannot be used again during its cooldown.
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
            w.summon(
                "cat",
                [0.5, 0.0, 5.0 * i as f64 - 7.0],
                &format!(r#"{{CustomName:"{n}",PersistenceRequired:1b}}"#),
            )?;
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

fn armor_and_finds(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: NIGHT, ..Setup::new((-2, 0, -2), (50, 5, 12)) };
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(50, 0, 12), "stone")?;
    let mut names = Vec::new();
    for i in 0..12 {
        let x = 4.0 * i as f64 + 0.5;
        w.player([x, 1.0, 2.5], false)?;
        w.summon("wolf", [x, 1.0, 0.5], &format!(r#"{{CustomName:"w{i}",NoAI:1b}}"#))?;
        w.command(&format!("data modify entity @e[type=wolf,name=w{i},limit=1] Owner set from entity {SOMEONE} UUID"))?;
        w.command(&format!("item replace entity {SOMEONE} weapon.mainhand with wolf_armor"))?;
        let cell = Area::new(at(4 * i, 0, 0), at(4 * i, 3, 0));
        let wolf = w.nearest("wolf", cell)?;
        let took = match &wolf {
            Some(t) => w.touch(t)?,
            None => false,
        };
        r.exact(format!("wolf {i} takes its armor"), took);
        for (kind, item, z) in [("fox", "diamond", 4.5), ("zombie", "iron_helmet", 8.5)] {
            let tag = format!(
                r#"{{CustomName:"{kind}{i}",CanPickUpLoot:1b,PersistenceRequired:1b,equipment:{{}},{NO_SPEED}}}"#
            );
            w.summon(kind, [x, 1.0, z], &tag)?;
            let tag = format!(r#"{{Item:{{id:"minecraft:{item}",count:1}},PickupDelay:0s,Motion:[0.0d,0.0d,0.0d]}}"#);
            w.summon("item", [x, 1.0, z], &tag)?;
            names.push(format!("{kind}{i}"));
        }
        names.push(format!("w{i}"));
    }
    w.tick(30)?;
    let seen = w.entities(setup.area)?;
    for n in &names {
        let e = seen.iter().find(|e| e.name == *n);
        let kept = e.map(|e| ["equipment", "drop_chances"].map(|k| e.get(&[k]).map(to_snbt)));
        r.exact(format!("{n}: what it wears and how likely it drops"), kept);
    }
    w.command("damage @e[type=wolf,name=w0,limit=1] 5 minecraft:mob_attack")?;
    for n in &names {
        w.command(&format!("damage @e[name={n},limit=1] 1000 minecraft:generic_kill"))?;
    }
    let left = w.entities(setup.area)?;
    for id in ["wolf_armor", "diamond", "iron_helmet"] {
        let id = format!("minecraft:{id}");
        let n = left.iter().filter(|e| text(e.get(&["Item", "id"])) == Some(&id)).count();
        r.exact(format!("{id} dropped by twelve"), n);
    }
    Ok(())
}

fn foxes(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: 6000, ..Setup::new((-2, 0, -2), (20, 5, 8)) };
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(20, 0, 8), "stone")?;
    let mut names = Vec::new();
    for (i, sleeping) in [true, false].iter().enumerate() {
        for (k, block) in ["stone", "air", "glass"].iter().enumerate() {
            let p = at(6 * k as i32, 1, 5 * i as i32);
            let name = format!("a fox in {block}, asleep {sleeping}");
            let tag = format!(r#"{{CustomName:"{name}",NoAI:1b,Sleeping:{sleeping}}}"#);
            w.put(&[(p, block, "")])?;
            w.summon("fox", [p.x as f64 + 0.5, 1.0, p.z as f64 + 0.5], &tag)?;
            names.push(name);
        }
    }
    let samples = w.sample(60, 1, setup.area, true)?;
    for n in &names {
        r.track(n.clone(), numbers(&samples, n, ["Health", "HurtTime", "Sleeping"]));
    }

    // Whether a fox goes to sleep with a villager in the room.
    for (what, bed) in [("asleep", true), ("awake", false)] {
        let mut waits = Vec::new();
        for _ in 0..3 {
            let (rooms, gap) = (8, 32);
            let setup = Setup { clock: 6000, ..Setup::new((-7, 0, -7), (gap * rooms, 5, 7)) };
            w.reset(&setup)?;
            for i in 0..rooms {
                let x = gap * i;
                w.fill(at(x - 6, 0, -6), at(x + 6, 3, 6), "stone")?;
                w.fill(at(x - 5, 0, -5), at(x + 5, 0, 5), "grass_block")?;
                w.fill(at(x - 5, 1, -5), at(x + 5, 2, 5), "air")?;
                w.put(&[
                    (at(x + 3, 1, 0), "red_bed[facing=east,part=foot,occupied=true]", ""),
                    (at(x + 4, 1, 0), "red_bed[facing=east,part=head,occupied=true]", ""),
                ])?;
                let pos = abs(at(x + 4, 1, 0)).replace(' ', ",");
                let sleep = if bed { format!("sleeping_pos:[I;{pos}],") } else { String::new() };
                let y = if bed { 1.6875 } else { 1.0 };
                let z = if bed { 0.5 } else { 2.5 };
                w.summon("villager", [x as f64 + 4.5, y, z], &format!("{{{sleep}NoAI:1b}}"))?;
                w.summon("fox", [x as f64 + 0.5, 1.0, 0.5], &format!(r#"{{CustomName:"f{i}"}}"#))?;
            }
            let samples = w.sample(1200, 10, setup.area, true)?;
            if bed {
                let still = samples[0].iter().filter(|e| e.get(&["sleeping_pos"]).is_some()).count();
                r.exact("villagers that lie in bed", still);
            }
            for i in 0..rooms {
                let n = format!("f{i}");
                let sleeps = |s: &Vec<Seen>| s.iter().any(|e| e.name == n && number(e.get(&["Sleeping"])) == Some(1.0));
                waits.push(10.0 * samples.iter().position(sleeps).unwrap_or(samples.len()) as f64);
            }
        }
        r.sample(format!("ticks until a fox sleeps by a villager that is {what}"), waits);
    }
    Ok(())
}

fn fangs(w: &mut World, r: &mut Report) -> Result<()> {
    for (x, z) in [(10.5, 4.5), (-7.5, 6.5), (2.0, 1.5)] {
        let setup = Setup { clock: NIGHT, ..Setup::new((-24, 0, -24), (24, 6, 24)) };
        w.reset(&setup)?;
        w.fill(at(-24, 0, -24), at(24, 0, 24), "stone")?;
        // Vexes would push the evoker about.
        let kill = r#"{Command:"kill @e[type=vex]",auto:1b,TrackOutput:0b}"#;
        w.put(&[(at(-24, 1, -24), "repeating_command_block[conditional=false,facing=up]", kill)])?;
        w.player([x, 1.0, z], false)?;
        w.summon("evoker", [0.5, 1.0, 0.5], &format!("{{PersistenceRequired:1b,{NO_SPEED}}}"))?;
        let mut all = std::collections::BTreeSet::new();
        for s in w.sample(500, 1, setup.area, true)? {
            for e in s.iter().filter(|e| e.id == "evoker_fangs") {
                let turn = items(e.get(&["Rotation"])).iter().map(to_snbt).collect::<Vec<_>>();
                all.insert((e.pos.map(|v| format!("{v:.6}")), turn));
            }
        }
        r.exact(format!("the fangs against a player at {x} {z}"), all);
    }
    Ok(())
}

fn reinforcements(w: &mut World, r: &mut Report) -> Result<()> {
    for on in ["nothing", "end_crystal", "marker"] {
        let mut calls = Vec::new();
        for _ in 0..3 {
            let setup = Setup { clock: NIGHT, ..Setup::new((-2, 0, -42), (2, 5, 42)) };
            w.reset(&setup)?;
            w.command("difficulty hard")?;
            for rule in ["spawn_mobs", "spawn_monsters"] {
                w.command(&format!("gamerule {rule} true"))?;
            }
            w.fill(at(-2, 0, -42), at(2, 5, 42), "stone")?;
            w.fill(at(-1, 1, -41), at(1, 3, 41), "air")?;
            if on != "nothing" {
                for z in (-41..=41).filter(|z: &i32| z.abs() > 5) {
                    w.summon(on, [0.5, 1.0, z as f64 + 0.5], "{}")?;
                }
            }
            let tag = r#"{Tags:[caller],PersistenceRequired:1b,Health:1000.0f,attributes:[{id:"minecraft:max_health",base:1000.0d},{id:"minecraft:spawn_reinforcements",base:50.0d},{id:"minecraft:knockback_resistance",base:1.0d},{id:"minecraft:movement_speed",base:0.0d}]}"#;
            w.summon("zombie", [0.5, 1.0, 0.5], tag)?;
            w.summon("cow", [0.5, 1.0, 2.5], "{NoAI:1b,Invulnerable:1b}")?;
            w.tick(1)?;
            for _ in 0..40 {
                w.command("damage @e[tag=caller,limit=1] 1 minecraft:mob_attack by @e[type=cow,limit=1]")?;
                let n = w.entities(setup.area)?.iter().filter(|e| e.id == "zombie").count();
                calls.push(n as f64 - 1.0);
                w.command("tp @e[type=zombie,tag=!caller] 0 -500 0")?;
                w.tick(21)?;
            }
        }
        if on == "end_crystal" {
            r.exact("zombies called to places full of crystals", calls.iter().sum::<f64>());
        }
        r.sample(format!("zombies called at each hit, {on} there"), calls);
    }
    for rule in ["spawn_mobs", "spawn_monsters"] {
        w.command(&format!("gamerule {rule} false"))?;
    }
    w.command("difficulty easy")
}

fn traders(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: NIGHT, ..Setup::new((-3, 0, -3), (40, 5, 3)) };
    w.reset(&setup)?;
    let mut names = Vec::new();
    for i in 0..6 {
        let x = 6 * i;
        w.fill(at(x - 1, 0, -1), at(x + 1, 3, 1), "glass")?;
        w.fill(at(x, 1, 0), at(x, 2, 0), "air")?;
        let name = format!("trader {i}");
        w.summon(
            "wandering_trader",
            [x as f64 + 0.5, 1.0, 0.5],
            &format!(r#"{{CustomName:"{name}",DespawnDelay:48000}}"#),
        )?;
        names.push(name);
    }
    for (time, what) in [(None, "at night"), (Some("time set 6000"), "by day")] {
        if let Some(t) = time {
            w.command(t)?;
        }
        let samples = w.sample(80, 1, setup.area, true)?;
        for n in &names {
            let mut runs: Vec<(Option<String>, usize)> = Vec::new();
            for s in &samples {
                let e = s.iter().find(|e| e.name == *n);
                let held = e.and_then(|e| e.get(&["equipment", "mainhand"])).map(to_snbt);
                match runs.last_mut() {
                    Some((last, count)) if *last == held => *count += 1,
                    _ => runs.push((held, 1)),
                }
            }
            r.exact(format!("{n} {what}: what it holds and for how long"), runs);
        }
    }
    Ok(())
}

fn picked_off(w: &mut World, r: &mut Report) -> Result<()> {
    const MOBS: [(&str, &str, &str); 7] = [
        ("zombie", "iron_helmet", ""),
        ("fox", "apple", ""),
        ("piglin", "gold_ingot", "IsImmuneToZombification:1b,"),
        ("villager", "bread", ""),
        ("allay", "stone", r#"equipment:{mainhand:{id:"minecraft:stone",count:1}},"#),
        ("pillager", "crossbow", ""),
        ("", "stone", ""),
    ];
    const UNDER: [(&str, &str); 3] = [("minecart", ""), ("armor_stand", "Small:1b,"), ("pig", "NoAI:1b,")];
    let setup = Setup { clock: NIGHT, ..Setup::new((-3, 0, -3), (8 * MOBS.len() as i32, 5, 8 * UNDER.len() as i32)) };
    w.reset(&setup)?;
    w.fill(at(-3, 0, -3), at(setup.area.max.x, 0, setup.area.max.z), "stone")?;
    let mut names = Vec::new();
    for (i, (mob, item, more)) in MOBS.iter().enumerate() {
        for (k, (under, tag)) in UNDER.iter().enumerate() {
            let (x, z) = (8 * i as i32, 8 * k as i32);
            w.fill(at(x - 1, 1, z - 1), at(x + 1, 3, z + 1), "glass")?;
            w.fill(at(x, 1, z), at(x, 2, z), "air")?;
            let place = [x as f64 + 0.5, 1.0, z as f64 + 0.5];
            let name = format!("{under} with {item} by {}", if mob.is_empty() { "nobody" } else { mob });
            // With nobody there, the item is about to be too old.
            let age = if mob.is_empty() { 5990 } else { 0 };
            let tag = format!(
                r#"{{CustomName:"{name}",{tag}Passengers:[{{id:"minecraft:item",Item:{{id:"minecraft:{item}",count:1}},PickupDelay:5s,Age:{age}s}}]}}"#
            );
            w.summon(under, place, &tag)?;
            if !mob.is_empty() {
                let tag = format!("{{CanPickUpLoot:1b,PersistenceRequired:1b,{more}{NO_SPEED}}}");
                w.summon(mob, place, &tag)?;
            }
            names.push(name);
        }
    }
    let samples = w.sample(60, 1, setup.area, true)?;
    for n in &names {
        let mut runs: Vec<(Option<Vec<String>>, usize)> = Vec::new();
        for s in &samples {
            let e = s.iter().find(|e| e.name == *n);
            let on = e.map(|e| {
                items(e.get(&["Passengers"])).iter().filter_map(|p| text(path(p, &["id"]))).map(String::from).collect()
            });
            match runs.last_mut() {
                Some((last, count)) if *last == on => *count += 1,
                _ => runs.push((on, 1)),
            }
        }
        r.exact(format!("{n}: what rides it and for how long"), runs);
    }
    Ok(())
}

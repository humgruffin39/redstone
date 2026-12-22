//! Spawners, trial spawners and mobs that spawn by themselves.

use super::within;
use crate::ORIGIN;
use crate::bench::{Seen, Setup, World, at, items, number, text};
use crate::report::Report;
use anyhow::{Context, Result};
use rdk_core::Area;
use rdk_core::nbt::to_snbt;
use rdk_sim::Dimension;
use std::collections::BTreeMap;

/// Midnight of a day with a new moon.
const MIDNIGHT: i64 = 4 * 24000 + 18001;

/// Lets a spawner spawn in any light.
const ANY_LIGHT: &str = "custom_spawn_rules:{block_light_limit:[0,15],sky_light_limit:[0,15]}";

/// `Pos` in a tag, for a place counted from the origin.
fn pos_tag(x: f64, y: f64, z: f64) -> String {
    format!("Pos:[{:?}d,{:?}d,{:?}d]", x + ORIGIN.x as f64, y + ORIGIN.y as f64, z + ORIGIN.z as f64)
}

/// The tick each count of things that `is` picks out was first seen, counted from 1.
fn steps(samples: &[Vec<Seen>], is: impl Fn(&Seen) -> bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (t, s) in samples.iter().enumerate() {
        let n = s.iter().filter(|e| is(e)).count();
        if out.last().map_or(n > 0, |l| l.1 != n) {
            out.push((t + 1, n));
        }
    }
    out
}

/// Spawners: when they spawn, with riders, gone on with from saved data, and what their mobs wear.
pub fn spawners(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: MIDNIGHT, ..Setup::new((-8, 0, -8), (40, 12, 8)) };
    w.reset(&setup)?;
    w.player([16.5, 6.0, 0.5], false)?;
    // Whoever spawns appears at a set place, a zombie with a rider, and is gone before the next.
    let tag = |x: i32| {
        let entity = format!(
            r#"{{id:"minecraft:zombie",NoAI:1b,NoGravity:1b,{},Passengers:[{{id:"minecraft:skeleton",NoAI:1b,Health:7f}}]}}"#,
            pos_tag(x as f64 + 3.5, 4.0, 0.5)
        );
        format!(
            "{{SpawnData:{{entity:{entity},{ANY_LIGHT}}},Delay:37s,MinSpawnDelay:50s,MaxSpawnDelay:50s,SpawnCount:2s,MaxNearbyEntities:7s,RequiredPlayerRange:32s,SpawnRange:4s}}"
        )
    };
    w.put(&[(at(0, 4, 0), "spawner", &tag(0))])?;
    let mut samples = w.sample(20, 1, setup.area, true)?;
    // Another spawner takes over from what the first one saves.
    let saved = w.block_tag(at(0, 4, 0))?.context("no spawner")?;
    let saved =
        to_snbt(&saved).replace(&format!("{:?}d", 3.5 + ORIGIN.x as f64), &format!("{:?}d", 27.5 + ORIGIN.x as f64));
    w.put(&[(at(24, 4, 0), "spawner", &saved)])?;
    for _ in 0..10 {
        samples.extend(w.sample(26, 1, setup.area, true)?);
        w.remove_entities(setup.area)?;
    }
    for (name, lo, hi) in [("a spawner", -8.0, 12.0), ("a spawner made from its data", 12.0, 40.0)] {
        let here = |e: &Seen, id: &str| e.id == id && e.pos[0] > lo && e.pos[0] < hi;
        r.exact(format!("{name}: zombies, by the tick"), steps(&samples, |e| here(e, "zombie")));
        r.exact(format!("{name}: skeletons, by the tick"), steps(&samples, |e| here(e, "skeleton")));
        let bare = |e: &&Seen| here(e, "zombie") && items(e.get(&["Passengers"])).len() != 1;
        r.exact(format!("{name}: zombies seen with no rider"), samples.iter().flatten().filter(bare).count());
    }

    // Many at once, for what they wear and how they come.
    let setup = Setup { clock: MIDNIGHT, ..Setup::new((-8, 0, -8), (8, 30, 8)) };
    let mut worn = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    for _ in 0..8 {
        w.reset(&setup)?;
        w.player([0.5, 15.0, 7.5], false)?;
        for (y, entity, equipment) in [
            (
                4,
                r#"{id:"minecraft:zombie",NoAI:1b,NoGravity:1b}"#,
                r#",equipment:{loot_table:"minecraft:equipment/trial_chamber_melee",slot_drop_chances:0.0f}"#,
            ),
            (20, r#"{id:"minecraft:zombie"}"#, ""),
        ] {
            let tag = format!(
                "{{SpawnData:{{entity:{entity},{ANY_LIGHT}{equipment}}},Delay:0s,SpawnCount:100s,MaxNearbyEntities:1000s,RequiredPlayerRange:32s,SpawnRange:4s}}"
            );
            w.put(&[(at(0, y, 0), "spawner", &tag)])?;
        }
        let seen = w.sample(1, 1, setup.area, true)?.pop().context("no samples")?;
        for e in seen.iter().filter(|e| e.id == "zombie") {
            if e.pos[1] < 12.0 {
                for slot in ["head", "chest", "legs", "feet", "mainhand"] {
                    let item = text(e.get(&["equipment", slot, "id"])).unwrap_or("nothing");
                    *worn.entry(format!("{slot} {}", item.trim_start_matches("minecraft:"))).or_insert(0) += 1;
                }
            } else {
                let baby = number(e.get(&["IsBaby"])) == Some(1.0);
                *kinds.entry(if baby { "baby" } else { "grown" }.to_string()).or_insert(0) += 1;
            }
        }
        *kinds.entry("chicken".to_string()).or_insert(0) += seen.iter().filter(|e| e.id == "chicken").count() as u32;
    }
    r.counts("what zombies from a spawner with equipment wear", worn);
    r.counts("how plain zombies from a spawner come", kinds);
    Ok(())
}

/// Trial spawners: every state in turn, with equipped mobs, and one gone on with from saved data.
pub fn trial_spawners(w: &mut World, r: &mut Report) -> Result<()> {
    let setup = Setup { clock: MIDNIGHT, ..Setup::new((-6, 0, -6), (22, 12, 6)) };
    w.reset(&setup)?;
    // A trial spawner asks whether mobs may spawn at all; on stone nothing else does.
    w.command("gamerule spawn_mobs true")?;
    w.player([8.5, 5.0, 0.5], false)?;
    let tag = |x: i32| {
        let entity = format!(r#"{{id:"minecraft:zombie",NoAI:1b,NoGravity:1b,{}}}"#, pos_tag(x as f64 + 0.5, 7.0, 3.5));
        let equipment = r#"{loot_table:"minecraft:equipment/trial_chamber_melee",slot_drop_chances:0.0f}"#;
        let spawns = format!("[{{data:{{entity:{entity},equipment:{equipment}}},weight:1}}]");
        let config =
            format!("{{total_mobs:3.0f,simultaneous_mobs:1.0f,ticks_between_spawn:25,spawn_potentials:{spawns}}}");
        format!(
            "{{normal_config:{config},ominous_config:{config},target_cooldown_length:200,required_player_range:14}}"
        )
    };
    let state = |s: &str| format!("trial_spawner[ominous=false,trial_spawner_state={s}]");
    let (first, second) = (at(0, 5, 0), at(16, 5, 0));
    w.put(&[(first, &state("inactive"), &tag(0))])?;
    let mut samples = w.sample(130, 1, setup.area, true)?;
    let saved = w.block_tag(first)?.context("no trial spawner")?;
    let place = |x: f64| format!("{:?}d", x + ORIGIN.x as f64);
    // The second counts the mobs of the first as its own until they are dead.
    let saved = to_snbt(&saved).replace(&place(0.5), &place(16.5));
    let now = w.block(first)?;
    r.exact("the state the second starts in", &now);
    w.put(&[(second, &now, &saved)])?;
    samples.extend(w.sample(60, 1, setup.area, true)?);
    for _ in 0..3 {
        w.command("kill @e[type=minecraft:zombie]")?;
        samples.extend(w.sample(150, 1, setup.area, true)?);
    }
    samples.extend(w.sample(300, 1, setup.area, true)?);
    let events = w.changes()?;
    for (name, p, lo, hi) in [("a trial spawner", first, -6.0, 8.0), ("one made from its data", second, 8.0, 22.0)] {
        r.events(format!("{name}: its states"), within(&events, Area::point(p)));
        let zombie =
            |e: &Seen| e.id == "zombie" && e.pos[0] > lo && e.pos[0] < hi && number(e.get(&["Health"])) > Some(0.0);
        r.exact(format!("{name}: living zombies, by the tick"), steps(&samples, zombie));
        let bare =
            samples.iter().flatten().filter(|e| zombie(e) && e.get(&["equipment", "mainhand"]).is_none()).count();
        r.exact(format!("{name}: zombies seen with no weapon"), bare);
    }
    Ok(())
}

/// How mobs come to a floor of seven chunks square at the bottom of the world with a player in the
/// middle, over many short runs that each start with none. Glass high above the floor makes most
/// tries miss it, or the first tick would reach the cap.
fn spawns(
    w: &mut World,
    r: &mut Report,
    setup: Setup,
    floor: &str,
    structure: Option<&str>,
    rounds: usize,
) -> Result<()> {
    let (low, high) = (setup.area.min, setup.area.max);
    w.reset(&setup)?;
    w.fill(low, at(high.x, low.y, high.z), floor)?;
    w.fill(at(low.x, low.y + 40, low.z), at(high.x, low.y + 40, high.z), "glass")?;
    if let Some(id) = structure {
        w.structure(id, Area::new(low, at(high.x, low.y + 10, high.z)))?;
    }
    w.player([8.5, low.y as f64 + 1.0, 8.5], true)?;
    let (mut kinds, mut groups, mut distances, mut heights) =
        (BTreeMap::new(), Vec::new(), Vec::new(), BTreeMap::new());
    let mut nth = 0;
    for _ in 0..rounds {
        // A round is too short for a mob to walk far or for the cap to be reached.
        let seen = w.sample(5, 5, setup.area, false)?.pop().unwrap_or_default();
        w.remove_entities(Area::new(low - at(16, 0, 16), high + at(16, 0, 16)))?;
        groups.push(seen.len() as f64);
        // Mobs of a group come together and stand together, so one in five is a draw of its own.
        for e in seen {
            nth += 1;
            if nth % 5 != 0 {
                continue;
            }
            distances.push(((e.pos[0] - 8.5).powi(2) + (e.pos[2] - 8.5).powi(2)).sqrt());
            *heights.entry(((e.pos[1] - low.y as f64).floor() as i32).to_string()).or_insert(0) += 1;
            *kinds.entry(e.id).or_insert(0) += 1;
        }
    }
    r.counts("the kinds that come", kinds);
    r.sample("how many come in five ticks", groups);
    r.sample("how far from the player", distances);
    r.exact(
        "whether all stand on the floor or fly over it",
        heights.keys().all(|h| h.parse::<i32>().is_ok_and(|h| h >= 1)),
    );
    r.counts("how high above the floor", heights);
    Ok(())
}

/// The seven chunks each way about the player's, from the bottom of the world up to `top` blocks.
fn plain(dimension: Dimension, biome: &'static str, top: i32) -> Setup {
    let low = dimension.kind().min_y - ORIGIN.y;
    Setup { dimension, clock: MIDNIGHT, spawning: Some(biome.to_string()), ..Setup::new((-48, low, -48), (63, low + top, 63)) }
}

pub fn plains(w: &mut World, r: &mut Report) -> Result<()> {
    spawns(w, r, plain(Dimension::Overworld, "plains", 44), "stone", None, 150)
}

/// The nether's own ground is cleared up to its roof, as spawns are tried at every height below
/// the highest block.
pub fn nether(w: &mut World, r: &mut Report) -> Result<()> {
    spawns(w, r, plain(Dimension::TheNether, "nether_wastes", 128), "netherrack", None, 150)
}

pub fn fortress(w: &mut World, r: &mut Report) -> Result<()> {
    // Its kinds come in groups, so their shares take more rounds to settle.
    let setup = plain(Dimension::TheNether, "nether_wastes", 128);
    spawns(w, r, setup, "nether_bricks", Some("minecraft:fortress"), 300)
}

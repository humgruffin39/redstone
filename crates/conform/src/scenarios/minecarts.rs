//! Minecarts in a world with the `minecart_improvements` experiment.

use super::falls::numbers;
use super::tracks;
use crate::bench::{Setup, World, abs, at, items, number};
use crate::report::Report;
use anyhow::Result;
use rdk_core::Pos;
use rdk_core::nbt::path;

/// What a lane is made of, from its west end: each a rail, how far up it is and how many there are.
type Lane = &'static [(&'static str, i32, i32)];

const FLAT: &str = "rail[shape=east_west]";
const UP: &str = "rail[shape=ascending_east]";
const DOWN: &str = "rail[shape=ascending_west]";
const BOOST: &str = "powered_rail[shape=east_west,powered=true]";
const BRAKE: &str = "powered_rail[shape=east_west,powered=false]";
const DETECT: &str = "detector_rail[shape=east_west,powered=false]";
const LOCK: &str = "activator_rail[shape=east_west,powered=true]";
const WET: &str = "rail[shape=east_west,waterlogged=true]";

/// A name, the rails, the minecart, where it starts and how fast, and more of its tag.
type Run = (&'static str, Lane, &'static str, f64, f64, &'static str);

/// Lanes of rails with a minecart each, run at three settings of `max_minecart_speed`.
const RUNS: &[Run] = &[
    ("coasting", &[(FLAT, 0, 40)], "minecart", 0.5, 0.4, ""),
    ("as fast as it may go", &[(FLAT, 0, 40)], "minecart", 0.5, 3.0, ""),
    ("coming from the east", &[(FLAT, 0, 40)], "minecart", 38.5, -1.0, ""),
    (
        "over a hill",
        &[(FLAT, 0, 4), (UP, 0, 1), (UP, 1, 1), (FLAT, 2, 3), (DOWN, 1, 1), (DOWN, 0, 1), (FLAT, 0, 29)],
        "minecart",
        0.5,
        0.8,
        "",
    ),
    ("back down a hill", &[(FLAT, 0, 4), (UP, 0, 1), (UP, 1, 1), (UP, 2, 1), (FLAT, 3, 33)], "minecart", 2.5, 0.2, ""),
    ("coming to rest in a dip", &[(DOWN, 0, 1), (UP, 0, 1)], "minecart", 0.75, 0.0, ""),
    ("boosted", &[(FLAT, 0, 3), (BOOST, 0, 6), (FLAT, 0, 31)], "minecart", 0.5, 0.3, ""),
    ("braked", &[(FLAT, 0, 3), (BRAKE, 0, 12), (FLAT, 0, 25)], "minecart", 0.5, 0.9, ""),
    (
        "over detector rails",
        &[(FLAT, 0, 4), (DETECT, 0, 3), (FLAT, 0, 5), (DETECT, 0, 1), (FLAT, 0, 27)],
        "chest_minecart",
        0.5,
        2.0,
        "",
    ),
    ("locked on the way", &[(FLAT, 0, 4), (LOCK, 0, 1), (FLAT, 0, 35)], "hopper_minecart", 0.5, 2.0, ""),
    ("lit on the way", &[(FLAT, 0, 4), (LOCK, 0, 1), (FLAT, 0, 35)], "tnt_minecart", 0.5, 0.3, ",explosion_power:0.0f"),
    ("under steam", &[(FLAT, 0, 40)], "furnace_minecart", 0.5, 0.1, ",Fuel:3600s,PushX:1.0d,PushZ:0.0d"),
    ("through water", &[(WET, 0, 40)], "minecart", 0.5, 1.0, ""),
    ("off the end", &[(FLAT, 0, 6)], "minecart", 0.5, 1.5, ""),
];

fn cart(name: &str, vx: f64, more: &str) -> String {
    format!(r#"{{CustomName:"{name}",Motion:[{vx:?}d,0.0d,0.0d]{more}}}"#)
}

/// Every lane and a ring with four corners, tick by tick; then what a minecart meets on its way,
/// and how each ends up turned.
pub fn improved_minecarts(w: &mut World, r: &mut Report) -> Result<()> {
    let ring = 6 * RUNS.len() as i32;
    let setup = Setup::new((-3, 0, -3), (44, 8, ring + 26));
    for speed in [8, 20, 100] {
        w.reset(&setup)?;
        w.command(&format!("gamerule max_minecart_speed {speed}"))?;
        let mut names = Vec::new();
        for (k, &(name, lane, kind, x, vx, more)) in RUNS.iter().enumerate() {
            let z = 6 * k as i32;
            let mut from = 0;
            for &(rail, up, n) in lane {
                w.fill(at(from, 1 + up, z), at(from + n - 1, 1 + up, z), "stone")?;
                w.fill(at(from, 2 + up, z), at(from + n - 1, 2 + up, z), rail)?;
                if rail == WET {
                    for side in [z - 1, z + 1] {
                        w.fill(at(from, 2, side), at(from + n - 1, 2, side), "stone")?;
                    }
                    w.put(&[(at(from - 1, 2, z), "stone", ""), (at(from + n, 2, z), "stone", "")])?;
                }
                if [BOOST, LOCK].contains(&rail) {
                    w.fill(at(from, 1, z), at(from + n - 1, 1, z), "redstone_block")?;
                }
                from += n;
            }
            w.summon(kind, [x, if name.contains("dip") { 2.5 } else { 2.1 }, z as f64 + 0.5], &cart(name, vx, more))?;
            names.push(name.to_string());
        }
        round(w, ring)?;
        w.summon("minecart", [3.5, 2.1, ring as f64 + 0.5], &cart("round a ring", 2.0, ""))?;
        names.push("round a ring".to_string());
        meetings(w, ring + 10, &mut names)?;

        let samples = w.sample(100, 1, setup.area, false)?;
        for (n, t) in names.iter().zip(tracks(&samples, &names)) {
            r.track(format!("{n}, at most {speed}"), t);
        }
        let seen = w.entities(setup.area)?;
        for n in &names {
            let Some(e) = seen.iter().find(|e| e.name == *n) else { continue };
            let saved = ["Rotation", "FlippedRotation", "Enabled"].map(|k| e.get(&[k]).cloned());
            r.exact(format!("{n}, at most {speed}: turned"), saved);
            let held = items(e.get(&["Items"])).iter().filter_map(|i| number(path(i, &["count"])));
            r.exact(format!("{n}, at most {speed}: holds"), held.sum::<f64>());
            r.exact(format!("{n}, at most {speed}: rider"), e.get(&["Passengers"]).is_some());
        }
        r.events(format!("the rails, at most {speed}"), w.changes()?);
    }

    // Falling, off rails, on to stone and into water.
    let setup = Setup::new((-2, 0, -2), (12, 60, 2));
    w.reset(&setup)?;
    w.fill(at(-2, 0, -2), at(12, 0, 2), "stone")?;
    w.put(&[(at(5, 1, 0), "water[level=0]", "")])?;
    let names = ["over stone", "over water", "a chest over stone"];
    for (i, (n, kind)) in names.iter().zip(["minecart", "minecart", "chest_minecart"]).enumerate() {
        w.summon(kind, [5.0 * i as f64 + 0.5, 50.0, 0.5], &cart(n, 0.0, ""))?;
    }
    let samples = w.sample(80, 1, setup.area, true)?;
    for n in names {
        r.track(format!("falling {n}"), numbers(&samples, n, ["fall_distance", "y", "Health"]));
    }
    Ok(())
}

/// A ring of rails from `z` on, seven by six.
fn round(w: &mut World, z: i32) -> Result<()> {
    w.fill(at(0, 1, z), at(6, 1, z + 5), "stone")?;
    for side in [z, z + 5] {
        w.fill(at(1, 2, side), at(5, 2, side), FLAT)?;
    }
    for x in [0, 6] {
        w.fill(at(x, 2, z + 1), at(x, 2, z + 4), "rail[shape=north_south]")?;
    }
    let corner = |x, dz| at(x, 2, z + dz);
    w.put(&[
        (corner(0, 0), "rail[shape=south_east]", ""),
        (corner(6, 0), "rail[shape=south_west]", ""),
        (corner(6, 5), "rail[shape=north_west]", ""),
        (corner(0, 5), "rail[shape=north_east]", ""),
    ])
}

/// Minecarts that run into another, into a mob, over items and into a wall, and one a piston
/// takes off its rails.
fn meetings(w: &mut World, z: i32, names: &mut Vec<String>) -> Result<()> {
    let mut add = |w: &mut World, name: &str, kind: &str, x: f64, dz: i32, vx: f64| -> Result<()> {
        names.push(name.to_string());
        w.summon(kind, [x, 2.1, (z + dz) as f64 + 0.5], &cart(name, vx, ""))
    };
    for dz in [0, 4, 8, 12] {
        w.fill(at(0, 1, z + dz), at(30, 1, z + dz), "stone")?;
        w.fill(at(0, 2, z + dz), at(30, 2, z + dz), FLAT)?;
    }
    add(w, "the chest minecart that is hit", "chest_minecart", 5.5, 0, 0.0)?;
    add(w, "the chest minecart that hits it", "chest_minecart", 0.5, 0, 0.8)?;
    add(w, "one that picks up a pig", "minecart", 0.5, 4, 0.3)?;
    let pig = r#"{CustomName:"the pig",NoAI:1b,Silent:1b}"#;
    w.summon("pig", [5.5, 2.0, (z + 4) as f64 + 0.5], pig)?;
    add(w, "one that picks up items", "hopper_minecart", 0.5, 8, 1.5)?;
    for x in [4, 6, 9] {
        let p: Pos = at(x, 2, z + 8);
        let item = r#"{Item:{id:"minecraft:stone",count:3},NoGravity:1b,PickupDelay:32767s}"#;
        w.summon("item", [p.x as f64 + 0.5, 2.1, p.z as f64 + 0.5], item)?;
    }
    add(w, "one that runs into a wall", "minecart", 0.5, 12, 1.5)?;
    w.put(&[(at(12, 2, z + 12), "stone", "")])?;

    let q = z + 15;
    w.fill(at(33, 1, q), at(38, 1, q), "stone")?;
    w.put(&[(at(35, 2, q), "rail[shape=north_south]", ""), (at(34, 2, q), "piston[facing=east,extended=false]", "")])?;
    add(w, "one a piston pushes", "minecart", 35.5, 15, 0.0)?;
    w.command(&format!("setblock {} redstone_block", abs(at(33, 2, q))))
}

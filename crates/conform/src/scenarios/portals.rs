//! What goes through a portal to another dimension and comes back.

use super::{NO_SPEED, tracks};
use crate::ORIGIN;
use crate::bench::{Setup, World, abs, at, items, number, text};
use crate::report::Report;
use anyhow::Result;
use rdk_core::Area;
use rdk_core::nbt::path;
use rdk_sim::Dimension::{self, Overworld, TheEnd, TheNether};

/// What travels: a name, the entity and more of its tag.
const TRAVELLERS: [(&str, &str, &str); 3] = [
    ("item", "item", r#"Item:{id:"minecraft:diamond",count:5},PickupDelay:32767s"#),
    (
        "hopper minecart",
        "hopper_minecart",
        r#"Items:[{Slot:0b,id:"minecraft:stone",count:20},{Slot:3b,id:"minecraft:iron_ingot",count:7}]"#,
    ),
    ("pig", "pig", "PersistenceRequired:1b"),
];

/// More than the 300 ticks something that went through waits before it goes again, once it is out
/// of the portal (`Entity.getDimensionChangingDelay`).
const WAIT: u32 = 330;

fn tag(name: &str, motion: [f64; 3], more: &str) -> String {
    let speed = if name == "pig" { format!(",{NO_SPEED}") } else { String::new() };
    format!("{{CustomName:\"{name}\",Motion:{motion:?},{more}{speed}}}")
}

/// Lets `n` ticks run and notes where `name` is after each, by dimension.
fn follow(w: &mut World, n: u32, area: Area, name: &str, seen: &mut [Track]) -> Result<()> {
    for _ in 0..n {
        w.tick(1)?;
        for (d, track) in seen.iter_mut() {
            w.enter(*d)?;
            let now = w.entities(area)?;
            track.push(tracks(&[now], &[name.to_string()])[0][0]);
        }
    }
    Ok(())
}

/// Where something was in a dimension tick by tick.
type Track = (Dimension, Vec<Option<[f64; 3]>>);

fn push(w: &mut World, name: &str, motion: [f64; 3]) -> Result<()> {
    w.command(&format!("data merge entity @e[name=\"{name}\",limit=1] {{Motion:{motion:?}}}"))
}

/// The tracks, the block changes on both sides and what the traveller still holds.
fn tell(w: &mut World, r: &mut Report, area: Area, name: &str, seen: Vec<Track>) -> Result<()> {
    for (d, track) in seen {
        w.enter(d)?;
        let left = w.entities(area)?;
        let left: Vec<_> = left.iter().filter(|e| e.name == name).collect();
        let held = |e: &crate::bench::Seen| -> Vec<_> {
            let one = |i| (text(path(i, &["id"])).map(str::to_string), number(path(i, &["count"])));
            items(e.get(&["Items"])).iter().chain(e.get(&["Item"])).map(one).collect()
        };
        let state: Vec<_> = left.iter().map(|e| (held(e), number(e.get(&["PortalCooldown"])))).collect();
        r.track(format!("the {name} in {}", d.id()), track);
        r.exact(format!("the {name} left in {}", d.id()), state);
        r.events(format!("the blocks for the {name} in {}", d.id()), w.changes()?);
    }
    Ok(())
}

/// Through a Nether portal into one that faces another way, away from it, and after the wait back.
/// Rails with a detector on each side carry the minecart, and a hopper in the Nether empties it.
pub fn nether_portals(w: &mut World, r: &mut Report) -> Result<()> {
    let (low, high) = (at(-10, 0, -10), at(16, 8, 14));
    let area = Area::new(low, high);
    for (name, id, more) in TRAVELLERS {
        w.reset(&Setup { levels: true, ..Setup::new((-10, 0, -10), (16, 8, 14)) })?;
        let cart = id == "hopper_minecart";
        w.fill(at(-10, 0, -10), at(16, 0, 14), "stone")?;
        w.fill(at(-1, 0, 0), at(2, 4, 0), "obsidian")?;
        w.fill(at(0, 1, 0), at(1, 3, 0), "nether_portal[axis=x]")?;
        if cart {
            for (a, b) in [(-8, -1), (1, 8)] {
                w.fill(at(0, 1, a), at(0, 1, b), "rail[shape=north_south]")?;
            }
            w.fill(at(0, 1, -4), at(0, 1, -4), "detector_rail[shape=north_south,powered=false]")?;
            w.fill(at(0, 1, 4), at(0, 1, 4), "detector_rail[shape=north_south,powered=false]")?;
        }
        w.enter(TheNether)?;
        w.fill(at(-10, 0, -10), at(16, 0, 14), "stone")?;
        w.fill(at(4, 0, 3), at(4, 4, 6), "obsidian")?;
        w.fill(at(4, 1, 4), at(4, 3, 5), "nether_portal[axis=z]")?;
        if cart {
            w.fill(at(-8, 1, 4), at(-8, 1, 5), "stone")?;
            // The minecart comes out as far along the portal as it went in.
            for z in [4, 5] {
                for (a, b) in [(-7, 3), (5, 14)] {
                    w.fill(at(a, 1, z), at(b, 1, z), "rail[shape=east_west]")?;
                }
                for x in [-2, 8] {
                    w.put(&[
                        (at(x, 1, z), "detector_rail[shape=east_west,powered=false]", ""),
                        (at(x + 1, 0, z), "hopper[facing=down]", ""),
                    ])?;
                }
            }
        }
        w.enter(Overworld)?;
        let (z, speed) = if cart { (-6.5, 0.4) } else { (-0.7, 0.5) };
        w.summon(id, [0.5, 1.0, z], &tag(name, [0.0, 0.0, speed], more))?;
        let mut seen = [(Overworld, Vec::new()), (TheNether, Vec::new())];
        follow(w, 40, area, name, &mut seen)?;
        // The minecart rolls out to the west; the others stop short and go on to the east.
        if !cart {
            push(w, name, [0.9, 0.0, 0.0])?;
        }
        follow(w, WAIT, area, name, &mut seen)?;
        push(w, name, if cart { [1.2, 0.0, 0.0] } else { [-1.2, 0.2, 0.0] })?;
        follow(w, 80, area, name, &mut seen)?;
        tell(w, r, area, name, seen.into())?;
    }
    Ok(())
}

/// Through an End portal onto the platform, which is made anew, and after the wait through a portal
/// there to the world's spawn point.
pub fn end_portals(w: &mut World, r: &mut Report) -> Result<()> {
    for (name, id, more) in TRAVELLERS {
        w.reset(&Setup { levels: true, ..Setup::new((-4, -56, -4), (106, 8, 4)) })?;
        let spawn = abs(at(8, 3, 0));
        w.command(&format!("execute in minecraft:overworld run setworldspawn {spawn} 0 0"))?;
        w.fill(at(-3, 0, -3), at(12, 0, 3), "stone")?;
        w.put(&[(at(0, 1, 0), "end_portal", "")])?;
        w.summon(id, [0.5, 4.0, 0.5], &tag(name, [0.0; 3], more))?;
        let mut seen = [(Overworld, Vec::new()), (TheEnd, Vec::new())];
        let area = Area::new(at(-4, -56, -4), at(106, 8, 4));
        follow(w, WAIT, area, name, &mut seen)?;
        w.enter(TheEnd)?;
        // `ServerLevel.END_SPAWN_POINT` is 100 50 0, and the platform's floor two below it.
        w.set(at(100, 49, 0) - ORIGIN, "end_portal")?;
        // What lies on the floor is below the plane of the portal.
        push(w, name, [0.0, 0.3, 0.0])?;
        follow(w, 60, area, name, &mut seen)?;
        tell(w, r, area, name, seen.into())?;
    }
    Ok(())
}

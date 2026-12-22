use super::{Tool, area, axis, boolean, integer, object, parse, pos, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Result, bail};
use rdk_bench::{Seen, container_size, items, number, short, slots_of};
use rdk_core::role::{Role, role};
use rdk_core::{Area, Axis, BlockState, Pos, StatePattern, Volume};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const TOOL: Tool = Tool {
    name: "look",
    title: "Look at a world",
    description: "Shows a world as it is now; ask for several things at once. `layers` draws an area as text, slice by slice, with arrows for what blocks face. \
        `at` tells all about single blocks: full state, the signal they get, what a comparator reads, items, tag and scheduled \
        ticks. `find` lists the blocks that match, `entities` those in an area, `scheduled` the pending block ticks in the order \
        they run.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    object(
        &["world"],
        json!({
            "world": string("the world's name"),
            "layers": area("what to draw"),
            "axis": axis(),
            "power": boolean("in the drawing, tell apart what comes and goes: power, lit, moisture and the like"),
            "cells": integer("the most blocks to draw; 6000 by default, 60000 at most"),
            "at": { "type": "array", "items": pos("a block"), "description": "blocks to tell about, 50 at most" },
            "find": string("block pattern, such as hopper or lever[powered=true]"),
            "entities": area("where to look for entities"),
            "scheduled": area("where to look for scheduled ticks"),
            "in": area("where `find` looks; everywhere without it"),
            "nbt": boolean("tell the whole tags of entities and of the blocks in `at`, not the start, and every slot"),
            "limit": integer("the most lines of each list; 50 by default, 1000 at most"),
            "offset": integer("how many lines of each list to skip")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    world: String,
    layers: Option<Area>,
    axis: Option<Axis>,
    #[serde(default)]
    power: bool,
    cells: Option<usize>,
    at: Option<Vec<Pos>>,
    find: Option<String>,
    entities: Option<Area>,
    scheduled: Option<Area>,
    #[serde(rename = "in")]
    area: Option<Area>,
    #[serde(default)]
    nbt: bool,
    limit: Option<usize>,
    offset: Option<usize>,
}

/// The properties that come and go in some state of `v`, which a drawing leaves out unasked.
fn passing(v: &Volume) -> Vec<&str> {
    let on = |s: &BlockState, k: &str, v: &str| role(s, k) == Role::Passing && !matches!(v, "false" | "0");
    let all = v.palette.iter().flat_map(|s| s.props.iter().filter(|(k, v)| on(s, k, v)).map(|(k, _)| k.as_str()));
    all.collect::<BTreeSet<_>>().into_iter().collect()
}

/// The largest box that is read for a drawing.
const MOST_DRAWN: usize = 20_000_000;

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let b = app.bench(&a.world)?;
    let (limit, offset) = (a.limit.unwrap_or(50).clamp(1, 1000), a.offset.unwrap_or(0));
    let mut parts = Vec::new();
    if let Some(area) = a.layers {
        let there = b.sim().blocks().filter(|(p, _)| area.contains(*p)).map(|(p, _)| Area::point(p));
        match there.reduce(|a, b| a.union(&b)) {
            None => parts.push(format!("no blocks in {}", show::area(area))),
            Some(full) if full.volume() > MOST_DRAWN => {
                bail!("the blocks there span {}, too much to draw at once: ask for a smaller area", show::area(full));
            }
            Some(full) => {
                let (axis, cells) = (a.axis.unwrap_or(Axis::Y), a.cells.unwrap_or(6000).clamp(1, 60_000));
                let v = b.world.volume(full)?;
                let (text, next) = show::layers(&v, axis, a.power, cells);
                parts.push(text);
                let left_out = passing(&v);
                if !a.power && !left_out.is_empty() {
                    parts.push(format!("not told apart: {}; `power` does", left_out.join(", ")));
                }
                parts.extend(next.map(|n| show::go_on(area, axis, n)));
            }
        }
    }
    for p in a.at.iter().flatten().take(50) {
        parts.push(block(b, *p, a.nbt)?);
    }
    if let Some(n) = a.at.as_ref().map(Vec::len).filter(|n| *n > 50) {
        parts.push(format!("50 of {n} blocks told about; ask for the others by themselves"));
    }
    if let Some(find) = &a.find {
        let want = StatePattern::parse(find)?;
        let sim = b.sim();
        let data = sim.data();
        if data.block_index(&want.0.name).is_none() {
            bail!("there is no block `{}`", want.0.short_name());
        }
        let mut known = HashMap::new();
        let mut found: Vec<(Pos, u32)> = sim
            .blocks()
            .filter(|(p, _)| a.area.is_none_or(|x| x.contains(*p)))
            .filter(|(_, s)| *known.entry(*s).or_insert_with(|| want.matches(&data.to_state(*s))))
            .collect();
        found.sort_by_key(|(p, _)| (p.y, p.z, p.x));
        let all = found.len();
        let lines = found.iter().map(|(p, s)| format!("{p} {}", show::state(data, *s)));
        parts.push(list(&format!("{all} {find}"), lines, all, limit, offset));
    }
    if let Some(area) = a.entities {
        let seen = b.world.entities(area)?;
        let all = seen.len();
        let lines = seen.iter().map(|e| entity(e, a.nbt));
        parts.push(list(&format!("{all} entities"), lines, all, limit, offset));
        let within =
            |p: &[f64; 3]| area.contains(Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32));
        if let Some(p) = b.world.bystander().filter(within) {
            parts.push(format!("and the bystander at {:.3} {:.3} {:.3}", p[0], p[1], p[2]));
        }
    }
    if let Some(area) = a.scheduled {
        let sim = b.sim();
        let due: Vec<_> = sim.scheduled().into_iter().filter(|t| area.contains(t.pos)).collect();
        let lines = due.iter().map(|t| {
            let name = short(&sim.data().blocks[t.block as usize].id);
            format!("{} {name}: in {} ticks, priority {}", t.pos, sim.delay(t), t.priority)
        });
        parts.push(list(&format!("{} scheduled ticks", due.len()), lines, due.len(), limit, offset));
    }
    if parts.is_empty() {
        bail!("say what to look at: `layers`, `at`, `find`, `entities` or `scheduled`");
    }
    Ok(parts.join("\n"))
}

fn list(head: &str, lines: impl Iterator<Item = String>, all: usize, limit: usize, offset: usize) -> String {
    let shown: Vec<String> = lines.skip(offset).take(limit).collect();
    let more = super::more(shown.len(), offset, all);
    let body: String = shown.iter().map(|l| format!("\n{l}")).collect();
    format!("{head}{}{body}{more}", if all == 0 { "" } else { ":" })
}

/// The most filled slots that are listed one by one unasked.
const MOST_SLOTS: usize = 9;

fn block(b: &mut Bench, p: Pos, nbt: bool) -> Result<String> {
    // A double chest is one container, so what is told are the slots of both halves.
    let held = b.world.container(p).ok();
    let sim = b.sim();
    let most = if nbt { 100_000 } else { 300 };
    let name = short(sim.data().name(sim.peek(p)));
    let mut out = format!("{p} {name}");
    out += &format!("\n  signal in: {}", sim.neighbor_signal(p));
    if let Some(n) = sim.read_by_comparator(p) {
        out += &format!("; a comparator reads {n}");
    }
    if let Some(tag) = sim.block_entity_data(p) {
        let double = held.as_ref().is_some_and(|(size, _)| container_size(&name).is_some_and(|own| *size > own));
        let slots = held.map_or_else(|| slots_of(&tag), |(_, slots)| slots);
        if container_size(&name).is_some() || !slots.is_empty() {
            let have: Vec<String> = slots
                .iter()
                .map(|s| {
                    let parts = s.components.as_ref().map_or(String::new(), |c| format!(" {}", show::cut(c, most)));
                    format!("[{}] {} {}{parts}", s.slot, s.count, s.item)
                })
                .collect();
            let told = match have.len() {
                0 => "none".into(),
                n if n > MOST_SLOTS && !nbt => {
                    let mut sums: BTreeMap<&str, u32> = BTreeMap::new();
                    slots.iter().for_each(|s| *sums.entry(&s.item).or_default() += s.count);
                    let sums: Vec<String> = sums.iter().map(|(i, n)| format!("{n} {i}")).collect();
                    format!("{} in {n} slots; `nbt` lists the slots", sums.join(", "))
                }
                _ => have.join(", "),
            };
            out += &format!("\n  items{}: {told}", if double { " of both halves" } else { "" });
        }
        // A hopper that waits for nothing has nothing to tell.
        let waits = number(rdk_core::nbt::path(&tag, &["TransferCooldown"])).is_some_and(|n| n > 0.0);
        let mut known = vec!["Items", "id", "x", "y", "z", "components"];
        known.extend((!waits).then_some("TransferCooldown"));
        if let Some(t) = show::tag(&tag, &known, most) {
            out += &format!("\n  tag: {t}");
        }
    }
    for t in sim.scheduled().iter().filter(|t| t.pos == p) {
        out += &format!("\n  scheduled tick in {} ticks, priority {}", sim.delay(t), t.priority);
    }
    Ok(out)
}

fn entity(e: &Seen, whole: bool) -> String {
    let p = e.pos;
    let mut out = format!("{} at {:.3} {:.3} {:.3}", e.id, p[0], p[1], p[2]);
    if !e.name.is_empty() {
        out += &format!(" named {}", e.name);
    }
    let motion: Vec<f64> = items(e.get(&["Motion"])).iter().filter_map(|n| number(Some(n))).collect();
    if let [x, y, z] = motion[..]
        && [x, y, z].iter().any(|v| v.abs() > 1e-6)
    {
        out += &format!(" moving {x:.4} {y:.4} {z:.4} a tick");
    }
    if let Some(item) = rdk_bench::text(e.get(&["Item", "id"])) {
        out += &format!(": {} {}", number(e.get(&["Item", "count"])).unwrap_or(1.0), short(item));
    }
    if let Some(h) = number(e.get(&["Health"])).filter(|_| e.id != "item") {
        out += &format!(", health {h}");
    }
    let slots = slots_of(&e.nbt);
    if e.id != "item" && !slots.is_empty() {
        let have: Vec<String> = slots.iter().map(|s| format!("[{}] {} {}", s.slot, s.count, s.item)).collect();
        out += &format!(", items {}", have.join(", "));
    }
    if whole && let Some(t) = show::tag(&e.nbt, &[], 100_000) {
        out += &format!("\n  {t}");
    }
    out
}

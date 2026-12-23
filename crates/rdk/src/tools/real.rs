use super::act::name;
use super::blueprint::{make_folder, may_write, open, whole};
use super::{Tool, integer, object, parse, seconds, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::causes::{Recorded, record};
use rdk_bench::cost::{self, Job};
use rdk_bench::{Disagreement, Op, Replay, Setup, World, bounds, replay};
use rdk_core::{Area, Pos};
use rdk_real::timing::Timing;
use rdk_schematic::Format;
use rdk_sim::Dimension;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const TOOL: Tool = Tool {
    name: "real",
    title: "The real game",
    description: "Runs things on the real game: a private copy of the server the profile names, on an empty world of its own; the \
        live server is only read. `compare` repeats everything done to a world since it was made, on the game and on the simulator, \
        and tells where they part: step results, the first block change that differs with the simulator's cause, and blocks, items \
        and entities at the end, in every dimension of a world made with `levels` (there, let both sides of a portal stand: one the \
        game has to make goes where its own terrain has room). `causes` does the same but compares what led to each change, so it finds a wrong order that a compare \
        passes. `time` measures what a machine as it stands now adds to a tick, against an empty world in turn, in microseconds; it takes minutes. \
        `during` works it meanwhile, for one that rests until it is used. `upgrade` converts a blueprint of an older game version with the game's own converters. `status` \
        and `stop` are about the copy, which starts by itself when needed (about a minute) and stays up. The world is not changed.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["action"],
        json!({
            "seconds": seconds(),
            "action": { "type": "string", "enum": ["compare", "causes", "time", "upgrade", "status", "stop"] },
            "world": string("for compare, causes and time: the world's name"),
            "margin": integer("how far around the machine to watch; 4 by default, 1 for time"),
            "ticks": integer("for causes: the last tick to record, 2000 by default; for time: ticks in a round, best a multiple of the machine's cycle, 1000 by default"),
            "limit": integer("for compare: how many differences of each kind to list; for time: how many blocks and entities; 10 by default"),
            "during": { "type": "array", "items": { "type": "object" }, "description": "for time: what to do in each round, `tick`s included; `ticks` more follow, 0 by default then" },
            "path": string("for upgrade: the old file"),
            "to": string("for upgrade: the file to write"),
            "overwrite": super::boolean("for upgrade: replace a file that is there")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    world: Option<String>,
    margin: Option<i32>,
    limit: Option<usize>,
    ticks: Option<u32>,
    #[serde(default)]
    during: Vec<Value>,
    path: Option<String>,
    to: Option<String>,
    #[serde(default)]
    overwrite: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Compare,
    Causes,
    Time,
    Upgrade,
    Status,
    Stop,
}

/// The largest area the game is asked to clear and read.
const MOST_BLOCKS: usize = 30_000_000;

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    match a.action {
        Action::Status => Ok(if app.running() {
            "the real game runs".into()
        } else {
            "the real game does not run; it starts when needed".into()
        }),
        Action::Stop => {
            Ok(if app.stop_server() { "stopped the real game".into() } else { "the real game did not run".into() })
        }
        Action::Upgrade => {
            let path = rdk_real::expand(&a.path.context("`path` names the old file")?);
            let to = rdk_real::expand(&a.to.context("`to` names the file to write")?);
            if Format::from_path(&to).is_none() {
                bail!("{}: the name must end in .litematic, .schem or .nbt", to.display());
            }
            may_write(&to, a.overwrite)?;
            let old = open(&path)?;
            let new = rdk_bench::upgrade(app.server()?, &old)?;
            make_folder(&to)?;
            rdk_schematic::write(&to, &new)?;
            Ok(format!(
                "upgraded data version {} to {} into {}",
                old.data_version,
                new.data_version,
                whole(&to).display()
            ))
        }
        Action::Causes => {
            let data = app.data()?;
            let world = a.world.clone().context("`world` names the world")?;
            one_dimension(app.bench(&world)?, &world)?;
            let Staged { ops, seed, setup } = stage(app, a.world, a.margin)?;
            let list: Vec<Op> = ops.iter().map(|o| Op::clone(o)).collect();
            let (ticks, stop) = (a.ticks.unwrap_or(2000) as u64, app.stop.clone());
            let (game, start, ids) = {
                let mut w = World::game(app.server()?, data.clone());
                w.stop = Some(stop.clone());
                let r = record(&mut w, &setup, &list, ticks).context("on the real game")?;
                (r, w.starts.clone(), w.ids.clone())
            };
            let mut w = World::sim(data, seed, start);
            (w.ids, w.stop) = (ids, Some(stop));
            let sim = record(&mut w, &setup, &list, ticks).context("on the simulator")?;
            Ok(causes(&game, &sim))
        }
        Action::Time => {
            let data = app.data()?;
            let world = a.world.context("`world` names the world")?;
            let b = app.bench(&world)?;
            one_dimension(b, &world)?;
            let blocks = b.sim().blocks().map(|(p, _)| Area::point(p)).reduce(|a, b| a.union(&b));
            let area =
                blocks.with_context(|| format!("`{world}` has no blocks"))?.grow(a.margin.unwrap_or(1).clamp(0, 64));
            if area.volume() > MOST_BLOCKS {
                bail!("the blocks span {}, more than {MOST_BLOCKS}", show::area(area));
            }
            let mut job = Job::new(Setup { area, causes: false, ..b.setup.clone() });
            // A paste loses the ticks that are scheduled, so what never rests is built as it was.
            if b.sim().scheduled().is_empty() {
                job.design = Some(b.world.volume(area)?);
            } else {
                job.start = b.ops.iter().map(|o| Op::clone(o)).collect();
            }
            job.during = super::act::read(a.during).context("during")?.into_iter().map(|s| s.op).collect();
            job.ticks = a.ticks.unwrap_or(if job.during.is_empty() { 1000 } else { 0 });
            // What it is at in the ticks timed, without which the time says little.
            let mut w = World::sim(data.clone(), b.seed, Vec::new());
            w.stop = Some(app.stop.clone());
            let load = cost::count(&mut w, &job).context("on the simulator")?;
            let t = cost::time(app.server()?, &data, &job, &cost::plan(&job))?;
            Ok(format!("{}\n{}", timed(&t, a.limit.unwrap_or(10)), at_work(&load)))
        }
        Action::Compare => {
            let data = app.data()?;
            let Staged { ops, seed, setup } = stage(app, a.world, a.margin)?;
            let area = setup.area;
            let started = std::time::Instant::now();
            let stop = app.stop.clone();
            let game = {
                let mut w = World::game(app.server()?, data.clone());
                w.stop = Some(stop.clone());
                replay(&mut w, &setup, ops.iter().map(Arc::as_ref)).context("on the real game")?
            };
            let took = started.elapsed().as_secs_f64();
            // The simulator again from the start, since it must begin at the time the game did.
            let mut w = World::sim(data, seed, vec![game.start]);
            w.ids = game.ids.clone();
            w.stop = Some(stop);
            let setup = Setup { causes: true, ..setup };
            let sim = replay(&mut w, &setup, ops.iter().map(Arc::as_ref)).context("on the simulator")?;
            let head = format!("{} steps in {}, {took:.1} s on the real game", ops.len(), show::area(area));
            Ok(format!("{head}\n{}", tell(&game, &sim, &ops, &mut w, a.limit.unwrap_or(10))))
        }
    }
}

/// What was done to a world, and the setup to do it in again.
struct Staged {
    ops: Vec<Arc<Op>>,
    seed: u64,
    setup: Setup,
}

/// Refuses a world with all dimensions, where causes and times are taken in one only.
fn one_dimension(b: &Bench, world: &str) -> Result<()> {
    if b.setup.levels {
        bail!("`{world}` has all three dimensions and this is recorded in one only: use a world without `levels`");
    }
    Ok(())
}

fn stage(app: &mut App, world: Option<String>, margin: Option<i32>) -> Result<Staged> {
    let world = world.context("`world` names the world")?;
    let b = app.bench(&world)?;
    if b.ops.is_empty() {
        bail!("nothing was done to `{world}` yet");
    }
    let logs = std::iter::once(&b.log).chain(b.others.iter().map(|o| &o.log));
    let changed = logs.flat_map(|l| l.since(0)).map(|(_, c)| Area::point(c.pos));
    let area = bounds(b.ops.iter().map(Arc::as_ref)).into_iter().chain(changed).reduce(|a, b| a.union(&b));
    let area = area.context("nothing done to the world names a place")?.grow(margin.unwrap_or(4).clamp(0, 64));
    let kinds: Vec<_> = if b.setup.levels {
        [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd].map(Dimension::kind).into()
    } else {
        vec![b.setup.dimension.kind()]
    };
    let low = kinds.iter().map(|k| k.min_y).min().unwrap_or(area.min.y);
    let high = kinds.iter().map(|k| k.max_y()).max().unwrap_or(area.max.y);
    let area = Area::new(
        Pos::new(area.min.x, area.min.y.max(low), area.min.z),
        Pos::new(area.max.x, area.max.y.min(high), area.max.z),
    );
    let blocks = area.volume() * kinds.len();
    if blocks > MOST_BLOCKS {
        bail!(
            "what was done spans {} with {blocks} blocks; {MOST_BLOCKS} is the most the game is asked for",
            show::area(area)
        );
    }
    Ok(Staged { ops: b.ops.clone(), seed: b.seed, setup: Setup { area, causes: false, ..b.setup.clone() } })
}

/// Where the causes of the changes part, in words.
fn causes(game: &Recorded, sim: &Recorded) -> String {
    let mut out = match rdk_sim::split(&game.causes.history, &sim.causes.history) {
        None => format!("AGREE: {} changes, each led to by the same", game.causes.history.changes.len()),
        Some(split) => format!("DISAGREE: {}", split.to_string().trim_end()),
    };
    if let Some(t) = game.causes.history.cut.into_iter().chain(sim.causes.history.cut).min() {
        out += &format!("\nonly what came before tick {t} was recorded; `ticks` sets how far");
    }
    for g in &game.causes.gaps {
        out += &format!("\nthe game's record lacks something, so a difference may be no more than that: {g}");
    }
    out
}

/// What a machine was at while it was timed.
fn at_work(l: &cost::Load) -> String {
    let mut out = format!(
        "by the simulator it works in {}, waits in {} and is full in {} of the {} ticks of a round",
        l.active_ticks,
        l.idle_ticks(),
        l.blocked_ticks,
        l.ticks
    );
    if let left @ [_, ..] = l.unseen().as_slice() {
        out += &format!("; this time is not what it takes {}", left.join(" or "));
    }
    out
}

/// How long a machine takes the real game, in words.
fn timed(t: &Timing, most: usize) -> String {
    let us =
        |s: &rdk_real::timing::Spread| format!("{:.2} ({:.2} to {:.2})", s.median / 1e3, s.low / 1e3, s.high / 1e3);
    let doubts: String = t.doubts.iter().map(|d| format!("DOUBTFUL: {d}\n")).collect();
    let mut out = format!(
        "{doubts}measured {} on {}, {}\nmicroseconds a tick, the median of {} rounds of {} ticks and its quartiles:\nadded by the machine {}\nthe whole tick {}, without the machine {}",
        t.when,
        t.machine,
        t.java,
        t.rounds,
        t.ticks,
        us(&t.whole.added),
        us(&t.whole.design),
        us(&t.whole.empty)
    );
    out += &format!("\none tick in twenty takes over {}; the longest {:.0}", us(&t.slow), t.longest / 1e3);
    if t.between.clear {
        out += &format!("\nset off by clicks between ticks {}", us(&t.between.added));
    }
    for (name, c) in t.parts.iter().filter(|(_, c)| c.clear) {
        out += &format!("\n  {name} {}", us(&c.added));
    }
    let shown = t.singles.iter().take(most);
    for s in shown {
        let at = s.pos.map_or(String::new(), |p| format!(" at {} {} {}", p[0], p[1], p[2]));
        out += &format!("\n  {} {}{at}: {:.3}, {:.2} runs a tick", s.kind, s.what, s.ns / 1e3, s.runs);
    }
    t.notes.iter().for_each(|n| out += &format!("\nnote: {n}"));
    out
}

/// How two runs compare, in words.
fn tell(game: &Replay, sim: &Replay, ops: &[Arc<Op>], w: &mut World, most: usize) -> String {
    let d = Disagreement::between(game, sim);
    let changes = |r: &Replay| r.events.len() + r.elsewhere.iter().map(|(_, e, _)| e.len()).sum::<usize>();
    let mut out = if d.none() {
        format!(
            "AGREE: {} block changes in the same order, and the same blocks, items and entities at the end",
            changes(game)
        )
    } else {
        format!("DISAGREE: {} block changes in the game, {} in the simulator", changes(game), changes(sim))
    };
    let mut part = |what: &str, all: usize, lines: Vec<String>| {
        if all > 0 {
            out += &format!("\n{what} ({all}):");
            lines.iter().for_each(|l| out += &format!("\n  {l}"));
            if all > lines.len() {
                out += &format!("\n  ... and {} more", all - lines.len());
            }
        }
    };
    let steps = d.steps.iter().take(most).map(|(i, g, s)| {
        let one = |d: &rdk_bench::Done| {
            format!(
                "{} after {} ticks{}",
                if d.failed { "failed" } else { "done" },
                d.ticks,
                d.said.as_ref().map_or(String::new(), |s| format!(" ({})", show::cut(s, 200)))
            )
        };
        format!("step {i} {}: game {}; simulator {}", name(&ops[*i]), one(g), one(s))
    });
    part("steps that came to something else", d.steps.len(), steps.collect());
    let here = w.simulator().map(|s| s.dimension());
    let others = d.elsewhere.iter().map(|(at, d)| (Some(*at), d));
    for (at, d) in std::iter::once((None, &d)).chain(others) {
        let place = at.map_or(String::new(), |at| format!(" in {}", at.id()));
        if let Some((sim, at)) = w.simulator_mut().zip(at.or(here)) {
            sim.enter_level(at);
        }
        if let Some(m) = &d.changes {
            let mut lines: Vec<String> = m.to_string().lines().map(str::to_string).collect();
            if m.at_random_tick() {
                lines.push(
                    "a random tick is by chance on both sides, so nothing after it compares; make the world without them"
                        .into(),
                );
            }
            if let Some(e) = &m.sim
                && let Some(why) = w.simulator().and_then(|s| s.why_changed(Pos::new(e.2, e.3, e.4), Some(e.0)))
            {
                lines.push("why the simulator did it:".into());
                lines.extend(rdk_sim::describe(&why[..why.len().min(8)]).lines().map(|l| format!("  {l}")));
            }
            part(&format!("the first change that differs{place}"), 1, lines);
        }
        let blocks =
            d.blocks.iter().take(most).map(|b| format!("{}: game {}, simulator {}", b.pos, b.expected, b.actual));
        part(&format!("blocks at the end{place}"), d.blocks.len(), blocks.collect());
        let or_none = |s: &str| if s.is_empty() { "nothing".to_string() } else { s.to_string() };
        let items =
            d.items.iter().take(most).map(|(p, g, s)| format!("{p}: game {}; simulator {}", or_none(g), or_none(s)));
        part(&format!("items at the end{place}"), d.items.len(), items.collect());
        let entities = d.entities.iter().take(most).map(|(k, g, s)| format!("{k}: game {g}, simulator {s}"));
        part(&format!("entities at the end{place}"), d.entities.len(), entities.collect());
    }
    let parted = d.changes.is_some() && d.elsewhere.is_empty();
    part("the simulator's notes", sim.notes.len(), sim.notes.iter().take(most).cloned().collect());
    if parted {
        out += "\nthe action `causes` tells what led to each change in the game too";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The simulator plays the game's part, with a slower repeater.
    #[test]
    fn a_difference_is_told_with_its_cause() {
        let data = rdk_bench::game_data("josanism").unwrap();
        let run = |delay: u32| {
            let ops: Vec<Arc<Op>> = [
                format!(r#"{{"do":"build","at":[0,60,0],"legend":{{"S":"stone","b":"stone_button[face=floor]","r":"repeater[facing=west,delay={delay}]","L":"redstone_lamp"}},"layers":[["SSS"],["brL"]]}}"#),
                r#"{"do":"use","at":[0,61,0]}"#.into(),
                r#"{"do":"until","check":{"at":[2,61,0],"is":"redstone_lamp[lit=true]"},"max":20}"#.into(),
            ]
            .iter()
            .map(|o| Arc::new(serde_json::from_str(o).unwrap()))
            .collect();
            let setup = Setup { origin: Pos::ZERO, causes: true, ..Setup::new((-2, 58, -2), (4, 64, 2)) };
            let mut w = World::sim(data.clone(), 1, Vec::new());
            let r = replay(&mut w, &setup, ops.iter().map(Arc::as_ref)).unwrap();
            (r, w, ops)
        };
        let ((game, ..), (sim, mut w, ops)) = (run(4), run(1));
        let said = tell(&game, &sim, &ops, &mut w, 10);
        for part in [
            "DISAGREE",
            "step 2 until: game done after 8 ticks",
            "simulator done after 2 ticks",
            "why the simulator did it",
        ] {
            assert!(said.contains(part), "no `{part}` in:\n{said}");
        }
        assert!(tell(&game, &game, &ops, &mut w, 10).starts_with("AGREE"));
    }

    #[test]
    fn causes_are_told_where_they_part() {
        let data = rdk_bench::game_data("josanism").unwrap();
        let run = |delay: u32, ticks: u64| {
            let ops: Vec<Op> = serde_json::from_str(&format!(
                r#"[{{"do":"build","at":[0,60,0],"legend":{{"S":"stone","b":"stone_button[face=floor]","r":"repeater[facing=west,delay={delay}]","L":"redstone_lamp"}},"layers":[["SSS"],["brL"]]}},
                    {{"do":"use","at":[0,61,0]}},{{"do":"tick","n":10}}]"#
            ))
            .unwrap();
            let setup = Setup { origin: Pos::ZERO, ..Setup::new((-2, 58, -2), (4, 64, 2)) };
            record(&mut World::sim(data.clone(), 1, Vec::new()), &setup, &ops, ticks).unwrap()
        };
        assert!(causes(&run(1, 100), &run(1, 100)).starts_with("AGREE: "));
        let said = causes(&run(1, 100), &run(2, 100));
        assert!(said.starts_with("DISAGREE: the causes part at change "), "{said}");
        assert!(causes(&run(1, 1), &run(1, 1)).contains("only what came before tick 2"), "{said}");
    }
}

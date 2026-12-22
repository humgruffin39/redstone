use super::act::name;
use super::blueprint::{make_folder, may_write, open, whole};
use super::{Tool, integer, object, parse, string};
use crate::app::App;
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::{Disagreement, Op, Replay, Setup, World, bounds, replay};
use rdk_core::{Area, Pos};
use rdk_schematic::Format;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const TOOL: Tool = Tool {
    name: "real",
    title: "The real game",
    description: "Runs things on the real game: a private copy of the server the profile names, on an empty world of its own; the \
        live server is only read. `compare` repeats everything done to a world since it was made, on the game and on the simulator, \
        and tells where they part: step results, the first block change that differs with the simulator's cause, and blocks, items \
        and entities at the end. `upgrade` converts a blueprint of an older game version with the game's own converters. `status` \
        and `stop` are about the copy, which starts by itself when needed (about a minute) and stays up. The world is not changed.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["action"],
        json!({
            "action": { "type": "string", "enum": ["compare", "upgrade", "status", "stop"] },
            "world": string("for compare: the world's name"),
            "margin": integer("for compare: how far around the machine to watch; 4 by default"),
            "limit": integer("for compare: how many differences of each kind to list; 10 by default"),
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
    path: Option<String>,
    to: Option<String>,
    #[serde(default)]
    overwrite: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Compare,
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
        Action::Compare => {
            let world = a.world.context("`world` names the world")?;
            let data = app.data()?;
            let b = app.bench(&world)?;
            if b.ops.is_empty() {
                bail!("nothing was done to `{world}` yet");
            }
            if b.setup.levels {
                bail!("`{world}` has all three dimensions and the real game is recorded in one only: compare a world without `levels`");
            }
            let (ops, seed, base) = (b.ops.clone(), b.seed, b.setup.clone());
            let changed = b.log.since(0).map(|(_, c)| Area::point(c.pos));
            let area = bounds(ops.iter().map(Arc::as_ref)).into_iter().chain(changed).reduce(|a, b| a.union(&b));
            let area =
                area.context("nothing done to the world names a place")?.grow(a.margin.unwrap_or(4).clamp(0, 64));
            let (low, high) = (b.sim().min_y(), b.sim().max_y());
            let area = Area::new(
                Pos::new(area.min.x, area.min.y.max(low), area.min.z),
                Pos::new(area.max.x, area.max.y.min(high), area.max.z),
            );
            if area.volume() > MOST_BLOCKS {
                bail!(
                    "what was done spans {} with {} blocks; {MOST_BLOCKS} is the most the game is asked for",
                    show::area(area),
                    area.volume()
                );
            }
            let setup = Setup { area, causes: false, ..base };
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
            Ok(format!("{head}\n{}", tell(&game, &sim, &ops, &w, a.limit.unwrap_or(10))))
        }
    }
}

/// How two runs compare, in words.
fn tell(game: &Replay, sim: &Replay, ops: &[Arc<Op>], w: &World, most: usize) -> String {
    let d = Disagreement::between(game, sim);
    let mut out = if d.none() {
        format!(
            "AGREE: {} block changes in the same order, and the same blocks, items and entities at the end",
            game.events.len()
        )
    } else {
        format!("DISAGREE: {} block changes in the game, {} in the simulator", game.events.len(), sim.events.len())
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
        part("the first change that differs", 1, lines);
    }
    let blocks = d.blocks.iter().take(most).map(|b| format!("{}: game {}, simulator {}", b.pos, b.expected, b.actual));
    part("blocks at the end", d.blocks.len(), blocks.collect());
    let or_none = |s: &str| if s.is_empty() { "nothing".to_string() } else { s.to_string() };
    let items =
        d.items.iter().take(most).map(|(p, g, s)| format!("{p}: game {}; simulator {}", or_none(g), or_none(s)));
    part("items at the end", d.items.len(), items.collect());
    let entities = d.entities.iter().take(most).map(|(k, g, s)| format!("{k}: game {g}, simulator {s}"));
    part("entities at the end", d.entities.len(), entities.collect());
    part("the simulator's notes", sim.notes.len(), sim.notes.iter().take(most).cloned().collect());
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
        let ((game, ..), (sim, w, ops)) = (run(4), run(1));
        let said = tell(&game, &sim, &ops, &w, 10);
        for part in [
            "DISAGREE",
            "step 2 until: game done after 8 ticks",
            "simulator done after 2 ticks",
            "why the simulator did it",
        ] {
            assert!(said.contains(part), "no `{part}` in:\n{said}");
        }
        assert!(tell(&game, &game, &ops, &w, 10).starts_with("AGREE"));
    }
}

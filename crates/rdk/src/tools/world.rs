use super::{Tool, area, boolean, integer, object, parse, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::{Op, Setup};
use rdk_core::{Area, Pos};
use rdk_sim::{ChunkRules, ChunkSystem, Dimension, NoteKind, Rules};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

pub const TOOL: Tool = Tool {
    name: "world",
    title: "Worlds",
    description: "Makes and keeps simulated worlds. Actions: `create` an empty one; `list` all; `info` (size, blocks, \
        saves, and every note on what was left to chance or not copied from the game); `save` and `restore` a named state \
        (blocks, items, entities, pending ticks, time and random numbers, exactly); `fork` into a second world `to`, from \
        now or from the save `name`; `drop` a world, or only its save `name`. `save` replaces a save of that name, `restore` gives up \
        what came after it, and `drop` cannot be undone. A world made with `levels` has all three \
        dimensions, ticking together with portals between them: `enter` goes to a `dimension`, where every tool then \
        works, so a build is loaded into each by entering it first.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["action"],
        json!({
            "action": { "type": "string", "enum": ["create", "list", "info", "enter", "save", "restore", "fork", "drop"] },
            "world": string("the world's name; needed but for `list`"),
            "name": string("the save's name, for save, restore, fork and drop"),
            "to": string("the new world's name, for fork"),
            "dimension": { "type": "string", "enum": ["overworld", "the_nether", "the_end"], "description": "for create and enter" },
            "levels": boolean("for create: with the other two dimensions too; `dimension` is where it begins and where mobs spawn"),
            "end_first": boolean("for create with `levels`: the End ticks before the Nether; the game may do either from one start to the next"),
            "clock": integer("for create: time of day; 6000 is noon (the default), 18000 midnight"),
            "random_tick_speed": integer("for create: 0 by default so runs repeat; the game's own is 3 (crops, ice, leaves...)"),
            "spawning": string("for create: the biome id mobs spawn by, such as plains; none spawn without it. Put a `player` near"),
            "chunks": {
                "type": "object",
                "description": "for create: let chunks load and unload as in the game, by tickets of players, portals, ender pearls \
                    and `forced` chunks (also /forceload). Without it every chunk is loaded and runs. Not for `real`",
                "properties": {
                    "forced": {
                        "type": ["array", "object"],
                        "items": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 },
                        "description": "force-loaded chunks as [chunk x, chunk z]: block x and z divided by 16, rounded down. With \
                            `levels`, these are of `dimension`, or give each its own: {\"overworld\":[[0,0]],\"the_nether\":[[0,0]]}"
                    },
                    "view_distance": integer("in chunks; 10 by default"),
                    "simulation_distance": integer("in chunks; 10 by default"),
                    "load_delay": integer("ticks a chunk or its entities take to be read from the disk; 0 by default"),
                    "autosave_in": integer("ticks until the server first saves all chunks; 6000 by default"),
                    "system": { "type": "string", "enum": ["vanilla", "moonrise"], "description": "whose code saves and unloads \
                        chunks: the game's own, or that of the mod Moonrise; by default the profile's" }
                },
                "additionalProperties": false
            },
            "seed": integer("for create: what chance is drawn from; 1 by default"),
            "in": area("for info: count blocks only here")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    world: Option<String>,
    name: Option<String>,
    to: Option<String>,
    dimension: Option<Dimension>,
    #[serde(default)]
    levels: bool,
    #[serde(default)]
    end_first: bool,
    clock: Option<i64>,
    random_tick_speed: Option<i32>,
    spawning: Option<String>,
    chunks: Option<Chunks>,
    seed: Option<u64>,
    #[serde(rename = "in")]
    area: Option<Area>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Chunks {
    forced: Forced,
    view_distance: i32,
    simulation_distance: i32,
    load_delay: u32,
    autosave_in: u32,
    system: Option<ChunkSystem>,
}

impl Default for Chunks {
    fn default() -> Chunks {
        let ChunkRules { view_distance, simulation_distance, forced, load_delay, autosave_in, system } = ChunkRules::default();
        Chunks { forced: Forced::Here(forced), view_distance, simulation_distance, load_delay, autosave_in, system }
    }
}

/// Force-loaded chunks of the dimension a world begins in, or of each.
#[derive(Deserialize)]
#[serde(untagged)]
enum Forced {
    Here(Vec<(i32, i32)>),
    In(HashMap<Dimension, Vec<(i32, i32)>>),
}

/// The force-loaded chunks of some dimensions.
type ForcedIn = Vec<(Dimension, Vec<(i32, i32)>)>;

impl Chunks {
    /// The rules for a world that begins in `home`, and the forced chunks of the others.
    fn rules(self, home: Dimension) -> (ChunkRules, ForcedIn) {
        let Chunks { forced, view_distance, simulation_distance, load_delay, autosave_in, system } = self;
        let (forced, others) = match forced {
            Forced::Here(list) => (list, Vec::new()),
            Forced::In(mut all) => (all.remove(&home).unwrap_or_default(), all.into_iter().collect()),
        };
        (ChunkRules { view_distance, simulation_distance, forced, load_delay, autosave_in, system }, others)
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Create,
    List,
    Info,
    Enter,
    Save,
    Restore,
    Fork,
    Drop,
}

/// Everywhere a block can be: a simulated world records every change.
fn everywhere() -> Area {
    Area::new(Pos::new(-30_000_000, -2048, -30_000_000), Pos::new(30_000_000, 2048, 30_000_000))
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    if a.action == Action::List {
        if app.worlds.is_empty() {
            return Ok("no worlds yet".into());
        }
        let one = |(n, b): (&String, &Bench)| {
            format!("{n}: tick {}, {} steps, {} saves", b.tick(), b.ops.len(), b.saves.len())
        };
        return Ok(app.worlds.iter().map(one).collect::<Vec<_>>().join("\n"));
    }
    let world = a.world.context("`world` names the world")?;
    let save = || a.name.as_deref().context("`name` names the save");
    match a.action {
        Action::Create => {
            if app.worlds.contains_key(&world) {
                bail!("there is a world `{world}` already; drop it first or choose another name");
            }
            let home = a.dimension.unwrap_or_default();
            let (chunks, forced_elsewhere) = a.chunks.map(|c| c.rules(home)).unzip();
            let forced_elsewhere: ForcedIn = forced_elsewhere.unwrap_or_default();
            if !a.levels && (a.end_first || !forced_elsewhere.is_empty()) {
                bail!("`end_first` and forced chunks of another dimension need a world with `levels`");
            }
            let mut setup = Setup {
                area: everywhere(),
                origin: Pos::ZERO,
                causes: true,
                dimension: home,
                levels: a.levels,
                end_first: a.end_first,
                random_tick_speed: a.random_tick_speed.unwrap_or(0),
                spawning: a.spawning,
                chunks,
                forced_elsewhere,
                ..Setup::new((0, 0, 0), (0, 0, 0))
            };
            setup.clock = a.clock.unwrap_or(setup.clock);
            let data = app.data()?;
            let mut said = format!(
                "made `{world}`: {}{}, random tick speed {}, clock {}, {}",
                setup.dimension.id(),
                if setup.levels { " with the other two dimensions" } else { "" },
                setup.random_tick_speed,
                setup.clock,
                setup.spawning.as_ref().map_or("no mobs spawn".into(), |b| format!("mobs spawn as in {b}"))
            );
            if let Some(c) = &setup.chunks {
                said += &format!(
                    "\nchunks load by tickets, {}: {} forced, view distance {}, simulation distance {}",
                    match c.system.unwrap_or_else(|| ChunkSystem::of(&data)) {
                        ChunkSystem::Vanilla => "saved and unloaded as without Moonrise",
                        ChunkSystem::Moonrise => "saved and unloaded as with Moonrise",
                    },
                    c.forced.len() + setup.forced_elsewhere.iter().map(|(_, c)| c.len()).sum::<usize>(),
                    c.view_distance,
                    c.simulation_distance
                );
            }
            let odd = Rules::unmodelled(&data);
            if !odd.is_empty() {
                said += &format!("\nsettings the simulator does not follow, so check on `real`: {}", odd.join("; "));
            }
            let bench = Bench::new(data, setup, a.seed.unwrap_or(1), app.stop.clone())?;
            app.worlds.insert(world, bench);
            Ok(said)
        }
        Action::Info => info(app.bench(&world)?, a.area),
        Action::Enter => {
            let d = a.dimension.context("`dimension` names where to go")?;
            let b = app.bench(&world)?;
            b.run(&Op::Enter(d))?;
            Ok(format!("`{world}` is in {} now", d.id()))
        }
        Action::Save => {
            let name = save()?;
            let b = app.bench(&world)?;
            let old = b.saves.get(name).map(|s| s.tick);
            b.save(name)?;
            let old = old.map_or(String::new(), |t| format!("; the save of that name from tick {t} is gone"));
            Ok(format!("saved `{world}` at tick {} as `{name}`{old}", b.tick()))
        }
        Action::Restore => {
            let name = save()?;
            let b = app.bench(&world)?;
            b.restore(name)?;
            Ok(format!("`{world}` is back at `{name}`, tick {}", b.tick()))
        }
        Action::Fork => {
            let to = a.to.context("`to` names the new world")?;
            if app.worlds.contains_key(&to) {
                bail!("there is a world `{to}` already; drop it first or choose another name");
            }
            let mut copy = app.bench(&world)?.fork();
            if let Some(name) = &a.name {
                app.bench(&world)?.restore_into(name, &mut copy)?;
            }
            let said = format!("`{to}` goes on from `{world}` at tick {}", copy.tick());
            app.worlds.insert(to, copy);
            Ok(said)
        }
        Action::Drop => {
            let b = app.bench(&world)?;
            if let Some(name) = &a.name {
                if b.saves.remove(name).is_none() {
                    bail!("no save `{name}`");
                }
                return Ok(format!("dropped the save `{name}`"));
            }
            app.worlds.remove(&world);
            Ok(format!("dropped `{world}`"))
        }
        Action::List => unreachable!("answered above"),
    }
}

fn info(b: &mut Bench, within: Option<Area>) -> Result<String> {
    let sim = b.sim();
    let data = sim.data();
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    let mut bounds: Option<Area> = None;
    for (p, s) in sim.blocks().filter(|(p, _)| within.is_none_or(|a| a.contains(*p))) {
        *counts.entry(data.state(s).block).or_default() += 1;
        bounds = Some(bounds.map_or(Area::point(p), |a| a.union(&Area::point(p))));
    }
    let mut out = format!("tick {} (game time {}), {} steps done", sim.ticks_run(), sim.game_time(), b.ops.len());
    match bounds {
        Some(a) => {
            let mut most: Vec<(usize, u32)> = counts.iter().map(|(b, n)| (*n, *b)).collect();
            most.sort_by(|a, b| b.cmp(a));
            let names: Vec<String> = most
                .iter()
                .take(20)
                .map(|(n, b)| format!("{n} {}", rdk_bench::short(&data.blocks[*b as usize].id)))
                .collect();
            let all: usize = counts.values().sum();
            out += &format!("\n{all} blocks in {}: {}", show::area(a), names.join(", "));
            if most.len() > 20 {
                out += &format!(" and {} more kinds", most.len() - 20);
            }
        }
        None => out += "\nno blocks",
    }
    let alive = sim.entities().iter().filter(|e| e.alive).count();
    out += &format!("\n{alive} entities, {} scheduled ticks, {} changes recorded", sim.scheduled().len(), b.log.end());
    if !b.others.is_empty() {
        let others: Vec<String> =
            b.others.iter().map(|o| format!("{} ({} changes)", o.dimension.id(), o.log.end())).collect();
        out += &format!("\nin {} now; there are also {}", sim.dimension().id(), others.join(" and "));
    }
    if !b.saves.is_empty() {
        let saves: Vec<String> = b.saves.iter().map(|(n, s)| format!("{n} (tick {})", s.tick)).collect();
        out += &format!("\nsaves: {}", saves.join(", "));
    }
    let notes = notes(b, 0, 15, false);
    if !notes.is_empty() {
        out += &format!("\n{notes}");
    }
    Ok(out)
}

/// The simulator's notes from the `from`th on, those alike told once; `uncopied` leaves out what was only
/// drawn by chance.
pub fn notes(b: &Bench, from: usize, most: usize, uncopied: bool) -> String {
    let mut alike: Vec<(String, usize, Pos)> = Vec::new();
    let new = b.sim().notes().iter().skip(from);
    for n in new.filter(|n| !uncopied || matches!(n.kind, NoteKind::NotCopied)) {
        let kind = match n.kind {
            NoteKind::Random => "by chance",
            NoteKind::NotCopied => "not copied",
        };
        let text = format!("note ({kind}) {}: {}", n.block, n.what);
        match alike.iter_mut().find(|(t, ..)| *t == text) {
            Some((_, count, _)) => *count += 1,
            None => alike.push((text, 1, n.pos)),
        }
    }
    let all = alike.len();
    let mut lines: Vec<String> = alike
        .into_iter()
        .take(most)
        .map(|(t, n, p)| if n == 1 { format!("{t} at {p}") } else { format!("{t} at {p} and {} more places", n - 1) })
        .collect();
    if all > most {
        lines.push(format!("{} more kinds of note", all - most));
    }
    lines.join("\n")
}

//! Conformance: the same case run on the simulator and on the real game, block change by block change.
//!
//! A case is a small world and what a person does to it. Running it on the game records the game's
//! trace into the case; the corpus keeps those cases, so `cargo test` checks the simulator against
//! the game with no server. [`fuzz`] makes random cases and shrinks the ones that disagree.

pub mod chance;
pub mod circuits;
pub mod explain;
pub mod fuzz;
pub mod record;
pub mod report;
pub mod scenarios;
pub mod spread;

/// The backend the scenarios are written against.
pub use rdk_bench as bench;
pub use rdk_bench::{Event, Mismatch, ORIGIN, Start, compare, decode_nbt, encode_nbt, game_data};

use anyhow::{Context, Result, anyhow, bail};
use rdk_bench::{FLOW_MARGIN, NOON, TIME_PERIOD, event_of, events_of};
use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, to_snbt};
use rdk_core::{Area, Dir, Pos, StatePattern};
use rdk_real::{CauseRecord, Ended};
use rdk_sim::{Dimension, Levels, MobOptions, NoteKind, Rules, Sim, Wires};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Space around a case's blocks that is cleared and watched too.
const MARGIN: i32 = 3;

/// A small world and what a person does to it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Case {
    /// What the case checks, in a few words.
    pub name: String,
    /// The profile whose game the trace comes from.
    pub profile: String,
    /// Blocks written before the case starts, with no updates: `[x, y, z, state]`.
    pub setup: Vec<(i32, i32, i32, String)>,
    /// Saved block entities for setup blocks, such as chest items: `[x, y, z, base64 NBT]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_entities: Vec<(i32, i32, i32, String)>,
    pub steps: Vec<Step>,
    /// The time the case starts at; recorded with the trace, or game time and clock 0 without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// The dimension the case runs in, where it is not the overworld.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimension: Option<Dimension>,
    /// What stands in other dimensions of the same server, which then all run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<Elsewhere>,
    /// The game rule `random_tick_speed` while the case runs, where the server's own is not wanted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random_tick_speed: Option<i32>,
    /// The game's experiments the case needs, by the id of the data pack that turns each on, such
    /// as `redstone_experiments`. A world has them from its start, so they take a server of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub experiments: Vec<String>,
    /// How chunks load and unload, where not every chunk is loaded and runs; `forced` counts from
    /// the chunk the case starts in. The bench keeps every chunk it touches loaded, so such a case
    /// runs on the simulator alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunks: Option<rdk_sim::ChunkRules>,
    /// Why the simulator is known to disagree, when it is. Replay then expects a mismatch, so a fix
    /// shows up as a case to unmark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<String>,
    /// The game's block changes, once recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Vec<Event>>,
    /// What the block entities hold at the end, by [`Run::contents`], if the case is about that;
    /// empty until recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<Vec<String>>,
}

/// The part of a case in a dimension other than its own. The steps act in the case's own.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Elsewhere {
    pub dimension: Dimension,
    /// As [`Case::setup`].
    pub setup: Vec<(i32, i32, i32, String)>,
    /// As [`Case::block_entities`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_entities: Vec<(i32, i32, i32, String)>,
}

/// One thing the person does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do")]
pub enum Step {
    /// Places a block as the bench player does, clicking it afterwards until it matches `state`.
    Place { at: Pos, state: String },
    /// Right-clicks a block with an empty hand: its top while looking down, or the face toward
    /// `look` while looking that way.
    Use {
        at: Pos,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<Dir>,
    },
    /// Breaks a block with an empty hand.
    Mine { at: Pos },
    /// Summons a mob centred over `at`, its feet `height_16` sixteenths above the block's base.
    SummonMob {
        at: Pos,
        mob: String,
        #[serde(default)]
        height_16: u8,
    },
    /// Lets the game run.
    Wait { ticks: u32 },
}

impl Step {
    /// The block the step acts on, or the block containing the mob's feet.
    fn target(&self) -> Option<Pos> {
        match self {
            Step::Place { at, .. } | Step::Use { at, .. } | Step::Mine { at } => Some(*at),
            Step::SummonMob { at, height_16, .. } => Some(at.offset_n(Dir::Up, i32::from(height_16 / 16))),
            Step::Wait { .. } => None,
        }
    }
}

fn mob_pos(at: Pos, height_16: u8) -> [f64; 3] {
    let p = at + ORIGIN;
    [p.x as f64 + 0.5, p.y as f64 + f64::from(height_16) / 16.0, p.z as f64 + 0.5]
}

/// The box around blocks and other places, with the margin a case is watched with.
fn area_of(setup: &[(i32, i32, i32, String)], places: impl Iterator<Item = Pos>) -> Area {
    let mut ps: Vec<Pos> = setup.iter().map(|&(x, y, z, _)| Pos::new(x, y, z)).collect();
    ps.extend(places);
    let first = ps.first().copied().unwrap_or(Pos::new(0, 0, 0));
    let (lo, hi) = ps.iter().fold((first, first), |(lo, hi), p| {
        (Pos::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)), Pos::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)))
    });
    let m = MARGIN;
    Area::new(Pos::new(lo.x - m, lo.y - 1, lo.z - m), Pos::new(hi.x + m, hi.y + m, hi.z + m))
}

/// What a case runs in on the simulator.
#[derive(Clone)]
enum SimWorld {
    One(Box<Sim>),
    /// A server's levels, and the case's own among them.
    Several(Levels, Dimension),
}

impl SimWorld {
    /// The case's own level. Ticking it ticks all there are.
    fn home(&mut self) -> &mut Sim {
        match self {
            SimWorld::One(sim) => sim,
            SimWorld::Several(levels, home) => levels.level(*home),
        }
    }

    fn seed(&mut self, seed: u64) {
        match self {
            SimWorld::One(sim) => sim.seed(seed),
            SimWorld::Several(levels, _) => levels.seed(seed),
        }
    }
}

/// The first line in which what two runs hold at the end ([`Run::contents`]) differs.
pub fn contents_differ(game: &[String], sim: &[String]) -> Option<String> {
    let missing = |from: &[String], of: &[String]| of.iter().find(|l| !from.contains(l)).cloned();
    match (missing(sim, game), missing(game, sim)) {
        (None, None) => None,
        (g, s) => {
            let show = |l: Option<String>| l.unwrap_or_else(|| "nothing else".into());
            Some(format!("contents at the end\n  game: {}\n  sim:  {}", show(g), show(s)))
        }
    }
}

/// What a block entity's saved tag holds, on one line after its place, or `None` if it is of a kind
/// that holds nothing. A hopper's cooldown is left out: Lithium lets hoppers sleep.
fn held(p: Pos, tag: &Nbt) -> Option<String> {
    let Nbt::Compound(m) = tag else { return None };
    let stack = |t: &Nbt| {
        let Nbt::Compound(s) = t else { return "?".to_string() };
        let Some(Nbt::String(id)) = s.get("id") else { return "?".to_string() };
        let count = s.get("count").map_or("1".to_string(), to_snbt);
        let more = s.get("components").map(to_snbt).unwrap_or_default();
        format!("{}*{count}{more}", id.trim_start_matches("minecraft:"))
    };
    let mut parts = Vec::new();
    if let Some(Nbt::List(items)) = m.get("Items") {
        let slot = |t: &Nbt| if let Nbt::Compound(s) = t { s.get("Slot").map(to_snbt) } else { None }.unwrap_or_default();
        let mut items: Vec<String> = items.iter().map(|t| format!("{} {}", slot(t), stack(t))).collect();
        items.sort();
        parts.push(format!("[{}]", items.join(", ")));
    }
    for k in ["item", "RecordItem", "Book"] {
        parts.extend(m.get(k).map(|t| format!("{k} {}", stack(t))));
    }
    const NUMBERS: [&str; 12] = [
        "BrewTime",
        "Fuel",
        "cooking_time_spent",
        "cooking_total_time",
        "lit_time_remaining",
        "crafting_ticks_remaining",
        "disabled_slots",
        "ticks_since_song_started",
        "playlist_position",
        "Page",
        "last_interacted_slot",
        "OutputSignal",
    ];
    for k in NUMBERS {
        parts.extend(m.get(k).map(|t| format!("{k} {}", to_snbt(t))));
    }
    (!parts.is_empty()).then(|| format!("{} {} {}: {}", p.x, p.y, p.z, parts.join(" ")))
}

/// Writes blocks as the bench pastes: each block, then its block entity's tag, which marks it changed.
fn paste(sim: &mut Sim, setup: &[(i32, i32, i32, String)], block_entities: &[(i32, i32, i32, String)]) -> Result<()> {
    let tags: std::collections::HashMap<(i32, i32, i32), &String> =
        block_entities.iter().map(|(x, y, z, b)| ((*x, *y, *z), b)).collect();
    for (x, y, z, s) in setup {
        let id = sim.data().id_of(&s.parse()?)?;
        let pos = Pos::new(*x, *y, *z) + ORIGIN;
        sim.put(pos, id);
        if let Some(b64) = tags.get(&(*x, *y, *z)) {
            sim.load_block_entity_in_level(pos, decode_nbt(b64)?);
            sim.block_entity_changed(pos);
        }
    }
    Ok(())
}

/// Blocks as the bench's `set` takes them, at [`ORIGIN`].
fn real_blocks(setup: &[(i32, i32, i32, String)], block_entities: &[(i32, i32, i32, String)]) -> Vec<Value> {
    let bes: std::collections::HashMap<(i32, i32, i32), &String> =
        block_entities.iter().map(|(x, y, z, b)| ((*x, *y, *z), b)).collect();
    setup
        .iter()
        .map(|(x, y, z, s)| match bes.get(&(*x, *y, *z)) {
            Some(b) => json!([x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z, s, b]),
            None => json!([x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z, s]),
        })
        .collect()
}

impl Case {
    /// An error if two parts of the case are in one dimension.
    fn check_dimensions(&self) -> Result<()> {
        let mut met = vec![self.dimension.unwrap_or_default()];
        for e in &self.elsewhere {
            if met.contains(&e.dimension) {
                bail!("the case has two parts in {}", e.dimension.id());
            }
            met.push(e.dimension);
        }
        Ok(())
    }

    /// The blocks the case can touch: its blocks and the places its steps act on, with a margin.
    pub fn area(&self) -> Area {
        area_of(&self.setup, self.steps.iter().filter_map(Step::target))
    }

    /// The case with no random ticks on either side.
    pub fn without_random_ticks(&self) -> Case {
        Case { random_tick_speed: Some(0), trace: None, ..self.clone() }
    }

    pub fn load(path: &Path) -> Result<Case> {
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("bad case {}", path.display()))
    }

    /// Writes the case with one step and one event per line, so diffs of the corpus stay readable.
    pub fn save(&self, path: &Path) -> Result<()> {
        let line = |v: &dyn erased::Json| v.json();
        let mut s = String::from("{\n");
        s += &format!("  \"name\": {},\n", line(&self.name));
        s += &format!("  \"profile\": {},\n", line(&self.profile));
        if let Some(d) = &self.drift {
            s += &format!("  \"drift\": {},\n", line(d));
        }
        if !self.experiments.is_empty() {
            s += &format!("  \"experiments\": {},\n", line(&self.experiments));
        }
        s += &list("setup", self.setup.iter().map(|b| line(b)));
        s += ",\n";
        if !self.block_entities.is_empty() {
            s += &list("block_entities", self.block_entities.iter().map(|b| line(b)));
            s += ",\n";
        }
        if let Some(t) = &self.start {
            s += &format!("  \"start\": {},\n", line(t));
        }
        if let Some(d) = &self.dimension {
            s += &format!("  \"dimension\": {},\n", line(d));
        }
        if !self.elsewhere.is_empty() {
            s += &list("elsewhere", self.elsewhere.iter().map(|e| line(e)));
            s += ",\n";
        }
        if let Some(n) = &self.random_tick_speed {
            s += &format!("  \"random_tick_speed\": {},\n", line(n));
        }
        if let Some(c) = &self.chunks {
            s += &format!("  \"chunks\": {},\n", line(c));
        }
        s += &list("steps", self.steps.iter().map(|st| line(st)));
        if let Some(t) = &self.trace {
            s += ",\n";
            s += &list("trace", t.iter().map(|e| line(e)));
        }
        if let Some(c) = &self.contents {
            s += ",\n";
            s += &list("contents", c.iter().map(|e| line(e)));
        }
        s += "\n}\n";
        std::fs::write(path, s).with_context(|| format!("cannot write {}", path.display()))
    }

    /// Runs the case on the simulator, at [`ORIGIN`] as on the game: the game orders some updates by
    /// where blocks are, so the same case elsewhere can run differently.
    pub fn run_sim(&self, data: Arc<GameData>) -> Result<Run> {
        self.run_sim_as(data, None, false)
    }

    /// [`Case::run_sim`] with the simulator's draws starting from `seed`.
    pub fn run_sim_drawing(&self, data: Arc<GameData>, seed: Option<u64>) -> Result<Run> {
        self.run_sim_as(data, seed, false)
    }

    /// [`Case::run_sim`], with [`Run::causes`] if `causes`.
    pub fn run_sim_with(&self, data: Arc<GameData>, causes: bool) -> Result<Run> {
        self.run_sim_as(data, None, causes)
    }

    fn run_sim_as(&self, data: Arc<GameData>, seed: Option<u64>, causes: bool) -> Result<Run> {
        let mut world = self.start_sim(data, seed, true)?;
        let sim = world.home();
        let mut issues = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            self.sim_step(sim, i, step, &mut issues)?;
        }
        let area = self.area();
        let (mut contents, mut dropped) = (Vec::new(), Vec::new());
        if self.contents.is_some() {
            let tags = area.iter().filter_map(|p| Some((p, sim.block_entity_data(p + ORIGIN)?)));
            contents = tags.filter_map(|(p, tag)| held(p, &tag)).collect();
            contents.sort();
            let lying = |e: &rdk_sim::Entity| match &e.kind {
                rdk_sim::EntityKind::Item { stack, .. } => Some((stack.item.clone(), stack.count)),
                _ => None,
            };
            dropped = sim.entities().iter().filter_map(lying).collect();
        }
        let changes = sim.take_changes();
        let why = changes
            .iter()
            .map(|c| c.cause.map(|id| rdk_sim::describe(&sim.why_upto(id, 8))).unwrap_or_default())
            .collect();
        let causes = causes.then(|| CauseRecord {
            history: sim.history(&changes).relative_to(ORIGIN),
            ended: Ended::Taken,
            gaps: Vec::new(),
        });
        let events = changes.into_iter().map(|c| event_of(sim.data(), &c, ORIGIN)).collect();
        let mut gaps = Vec::new();
        let mut told = |sim: &mut Sim| -> Vec<String> {
            let notes = sim.take_notes();
            gaps.extend(notes.iter().filter(|n| n.kind == NoteKind::NotCopied).map(|n| n.tick));
            notes.into_iter().map(note_of).collect()
        };
        let mut notes = told(sim);
        // `Rules::unmodelled` knows only the experiments of the game data, not those of a case.
        let rules = sim.rules();
        let mixed = rules.redstone_experiments && rules.wires == Wires::AlternateCurrent;
        let mut elsewhere = Vec::new();
        if let SimWorld::Several(levels, _) = &mut world {
            for e in &self.elsewhere {
                let sim = levels.level(e.dimension);
                let changes = sim.take_changes();
                elsewhere.push((e.dimension, changes.iter().map(|c| event_of(sim.data(), c, ORIGIN)).collect()));
                let place = e.dimension.id();
                notes.extend(told(sim).into_iter().map(|n| format!("{place}: {n}")));
            }
        }
        if mixed {
            notes.push("the redstone experiment is on with Alternate Current".to_string());
        }
        let start = self.start.unwrap_or_default();
        Ok(Run { events, elsewhere, notes, gaps, issues, why, start, causes, contents, dropped })
    }

    /// [`Case::run_sim_drawing`] for [`spread`], with looks as [`Case::run_real_looking`] takes them.
    fn run_sim_looking(&self, data: Arc<GameData>, seed: u64, faults: rdk_sim::Faults) -> Result<spread::Seen> {
        let mut world = self.start_sim(data, Some(seed), false)?;
        let sim = world.home();
        sim.break_for_tests(faults);
        let area = self.area();
        let (mut looks, mut now) = (Vec::new(), 0);
        for (i, step) in self.steps.iter().enumerate() {
            let Step::Wait { ticks } = step else {
                self.sim_step(sim, i, step, &mut Vec::new())?;
                continue;
            };
            for n in spread::waits(*ticks) {
                sim.run(u64::from(n));
                now += u64::from(n);
                let tags = area.iter().filter_map(|p| sim.block_entity_data(p + ORIGIN));
                looks.push(spread::Look::new(now, tags, rdk_bench::seen_in_sim(sim, area, ORIGIN, true)));
            }
        }
        let events = sim.take_changes().iter().map(|c| event_of(sim.data(), c, ORIGIN)).collect();
        Ok(spread::Seen { events, looks })
    }

    /// The ticks its steps take together.
    pub fn ticks(&self) -> u64 {
        self.steps.iter().map(|s| if let Step::Wait { ticks } = s { u64::from(*ticks) } else { 0 }).sum()
    }

    /// The case before its first step on the simulator: one level, or those of a server where it
    /// has parts elsewhere.
    fn start_sim(&self, data: Arc<GameData>, seed: Option<u64>, trace: bool) -> Result<SimWorld> {
        let mut rules = Rules::detect(&data);
        if let Some(d) = self.dimension {
            rules.set_dimension(&data, d);
        }
        if let Some(n) = self.random_tick_speed {
            rules.random_tick_speed = n;
        }
        for e in &self.experiments {
            match e.as_str() {
                "redstone_experiments" => rules.redstone_experiments = true,
                "minecart_improvements" => rules.minecart_improvements = true,
                _ => bail!("the simulator does not know the experiment {e}"),
            }
        }
        if let Some(mut c) = self.chunks.clone() {
            for (x, z) in &mut c.forced {
                *x += ORIGIN.x >> 4;
                *z += ORIGIN.z >> 4;
            }
            rules.chunks = Some(c);
        }
        let start = self.start.unwrap_or_default();
        self.check_dimensions()?;
        let home = rules.dimension;
        let mut world = if self.elsewhere.is_empty() {
            SimWorld::One(Box::new(Sim::new(data, rules)))
        } else {
            SimWorld::Several(Levels::new(data, rules), home)
        };
        if let Some(seed) = seed {
            world.seed(seed);
        }
        world.home().start_at(start.game_time, start.clock);
        if let SimWorld::Several(levels, _) = &mut world {
            for e in &self.elsewhere {
                let sim = levels.level(e.dimension);
                paste(sim, &e.setup, &e.block_entities)?;
                let area = area_of(&e.setup, std::iter::empty());
                sim.watch(vec![Area::new(area.min + ORIGIN, area.max + ORIGIN)]);
            }
        }
        let sim = world.home();
        sim.trace_causes(trace);
        paste(sim, &self.setup, &self.block_entities)?;
        sim.load_chunks();
        let area = self.area();
        sim.watch(vec![Area::new(area.min + ORIGIN, area.max + ORIGIN)]);
        Ok(world)
    }

    /// Does step `i` in the case's own level on the simulator.
    fn sim_step(&self, sim: &mut Sim, i: usize, step: &Step, issues: &mut Vec<String>) -> Result<()> {
        let at = |p: &Pos| *p + ORIGIN;
        sim.begin_action(None);
        match step {
            Step::Place { at: pos, state } => {
                let want = StatePattern::parse(state)?;
                match sim.place_like_player(at(pos), &want) {
                    None => issues.push(format!("step {i}: cannot place {state}")),
                    Some(s) if !want.matches(&sim.data().to_state(s)) => {
                        issues.push(format!("step {i}: placed {} instead of {state}", sim.data().name(s)))
                    }
                    Some(_) => {}
                }
            }
            Step::Use { at: pos, look } => {
                let facing = look.filter(|d| d.is_horizontal()).unwrap_or(Dir::South);
                sim.use_block(at(pos), facing);
            }
            Step::Mine { at: pos } => {
                sim.mine(at(pos));
            }
            Step::SummonMob { at, mob, height_16 } => {
                // The bench loads the mob from NBT, skipping finalizeSpawn.
                let opts = MobOptions { reason: None, ..Default::default() };
                sim.summon_mob(mob, mob_pos(*at, *height_16), &opts)
                    .or_else(|| sim.summon_living(mob, mob_pos(*at, *height_16), &opts.living))
                    .with_context(|| format!("step {i}: cannot summon mob {mob}"))?;
            }
            Step::Wait { ticks } => sim.run(*ticks as u64),
        }
        Ok(())
    }

    /// Empties the case's other dimensions on a bench server, builds its parts there if `build`,
    /// and goes back to the case's own.
    fn set_elsewhere(&self, server: &mut rdk_real::Server, build: bool) -> Result<()> {
        let shift = |p: Pos| json!([p.x + ORIGIN.x, p.y + ORIGIN.y, p.z + ORIGIN.z]);
        let m = Pos::new(FLOW_MARGIN, FLOW_MARGIN, FLOW_MARGIN);
        for e in &self.elsewhere {
            server.call("dimension", json!({ "dimension": e.dimension.id() }))?;
            let area = area_of(&e.setup, std::iter::empty());
            server.call("clear", json!({ "area": [shift(area.min - m), shift(area.max + m)] }))?;
            if build {
                server.call("set", json!({ "blocks": real_blocks(&e.setup, &e.block_entities), "update": false }))?;
            }
        }
        server.call("dimension", json!({ "dimension": self.dimension.unwrap_or_default().id() }))?;
        Ok(())
    }

    /// Runs the case on a bench server, at [`ORIGIN`].
    pub fn run_real(&self, server: &mut rdk_real::Server) -> Result<Run> {
        self.run_real_with(server, false)
    }

    /// [`Case::run_real`], with [`Run::causes`] if `causes`.
    pub fn run_real_with(&self, server: &mut rdk_real::Server, causes: bool) -> Result<Run> {
        self.run_real_as(server, causes, None)
    }

    /// [`Case::run_real`], with a look every so many ticks of waiting: see [`spread`].
    fn run_real_looking(&self, server: &mut rdk_real::Server, looks: &mut Vec<spread::Look>) -> Result<Run> {
        self.run_real_as(server, false, Some(looks))
    }

    fn run_real_as(
        &self,
        server: &mut rdk_real::Server,
        causes: bool,
        mut looks: Option<&mut Vec<spread::Look>>,
    ) -> Result<Run> {
        self.check_dimensions()?;
        if self.chunks.is_some() {
            bail!("the bench keeps every chunk loaded, so {} runs on the simulator alone", self.name);
        }
        server.call("dimension", json!({ "dimension": self.dimension.unwrap_or_default().id() }))?;
        let area = self.area();
        let shift = |p: Pos| json!([p.x + ORIGIN.x, p.y + ORIGIN.y, p.z + ORIGIN.z]);
        let real_area = json!([shift(area.min), shift(area.max)]);
        let m = Pos::new(FLOW_MARGIN, FLOW_MARGIN, FLOW_MARGIN);
        let bounds = [area.min - m, area.max + m].map(|p| [p.x, p.y, p.z]);
        // What a larger case left further out would shade this one or act on it.
        if let Some((lo, hi)) = server.used.replace((bounds[0], bounds[1])) {
            if (0..3).any(|i| lo[i] < bounds[0][i] || hi[i] > bounds[1][i]) {
                let [lo, hi] = [lo, hi].map(|[x, y, z]| shift(Pos::new(x, y, z)));
                server.call("clear", json!({ "area": [lo, hi] }))?;
            }
        }
        server.call("clear", json!({ "area": [shift(area.min - m), shift(area.max + m)] }))?;
        // The empty bench runs up to the period, then the clock is set, so every run starts alike.
        let hello = server.call("hello", Value::Null)?;
        let now = hello["game_time"].as_u64().ok_or_else(|| anyhow!("no game time in hello"))?;
        let ahead = now.next_multiple_of(TIME_PERIOD) - now;
        server.call("tick", json!({ "n": ahead }))?;
        let clock = self.start.map_or(NOON, |s| s.clock);
        server.call("start", json!({ "clock": clock, "random_tick_speed": self.random_tick_speed }))?;
        if !self.elsewhere.is_empty() {
            self.set_elsewhere(server, true)?;
        }
        let blocks = real_blocks(&self.setup, &self.block_entities);
        server.call("set", json!({ "blocks": blocks, "update": false }))?;
        server.call("watch", json!({ "areas": [real_area] }))?;
        for e in &self.elsewhere {
            let area = area_of(&e.setup, std::iter::empty());
            server.call("dimension", json!({ "dimension": e.dimension.id() }))?;
            server.call("watch", json!({ "areas": [[shift(area.min), shift(area.max)]], "others": true }))?;
        }
        server.call("dimension", json!({ "dimension": self.dimension.unwrap_or_default().id() }))?;
        let hello = server.call("hello", Value::Null)?;
        let base = hello["tick"].as_u64().ok_or_else(|| anyhow!("no tick in hello"))?;
        let start = Start { game_time: now + ahead, clock, end_first: false };
        if hello["game_time"].as_u64() != Some(start.game_time) || hello["clock"].as_i64() != Some(clock) {
            bail!("the bench did not start at {start:?}: {hello}");
        }
        if causes {
            server.start_causes(&[[area.min + ORIGIN, area.max + ORIGIN]], self.ticks(), None)?;
        }
        let mut issues = Vec::new();
        let mut now = 0;
        for (i, step) in self.steps.iter().enumerate() {
            match step {
                Step::Place { at, state } => match server.call("place", json!({ "pos": shift(*at), "state": state })) {
                    // The game refuses to place into an occupied block; that is a step that did not go as written.
                    Err(e) if server.alive() => issues.push(format!("step {i}: placing {state}: {e}")),
                    Err(e) => return Err(e),
                    Ok(r) => {
                        if let Some(list) = r["issues"].as_array().filter(|l| !l.is_empty()) {
                            let what: Vec<&str> = list.iter().filter_map(|v| v.as_str()).collect();
                            issues.push(format!("step {i}: placing {state}: {}", what.join(", ")));
                        }
                    }
                },
                Step::Use { at, look } => {
                    let (face, look) = match look {
                        Some(l) => (l.opposite(), *l),
                        None => (Dir::Up, Dir::Down),
                    };
                    server.call("use", json!({ "pos": shift(*at), "face": face, "look": look }))?;
                }
                Step::Mine { at } => {
                    server.call("mine", json!({ "pos": shift(*at) }))?;
                }
                Step::SummonMob { at, mob, height_16 } => {
                    server.call("summon", json!({ "entity": mob, "pos": mob_pos(*at, *height_16) }))?;
                }
                Step::Wait { ticks } => {
                    let Some(looks) = &mut looks else {
                        server.call("tick", json!({ "n": ticks }))?;
                        continue;
                    };
                    for n in spread::waits(*ticks) {
                        server.call("tick", json!({ "n": n }))?;
                        now += u64::from(n);
                        let got = server.call("get", json!({ "area": real_area }))?;
                        let tag = |b: &Value| decode_nbt(b[3].as_str().ok_or_else(|| anyhow!("no tag in {b}"))?);
                        let tags: Vec<Nbt> =
                            got["block_entities"].as_array().into_iter().flatten().map(tag).collect::<Result<_>>()?;
                        let entities = server.call("entities", json!({ "area": real_area, "nbt": true }))?;
                        looks.push(spread::Look::new(now, tags, rdk_bench::seen_in_game(&entities, ORIGIN)?));
                    }
                }
            }
        }
        let trace = server.call("trace", Value::Null)?;
        let mut elsewhere = Vec::new();
        for e in &self.elsewhere {
            server.call("dimension", json!({ "dimension": e.dimension.id() }))?;
            elsewhere.push((e.dimension, events_of(&server.call("trace", Value::Null)?, base, ORIGIN)?));
        }
        server.call("dimension", json!({ "dimension": self.dimension.unwrap_or_default().id() }))?;
        server.call("watch", json!({ "areas": [] }))?;
        let mut contents = Vec::new();
        if self.contents.is_some() {
            let got = server.call("get", json!({ "area": real_area }))?;
            for b in got["block_entities"].as_array().into_iter().flatten() {
                let at = |i: usize| b[i].as_i64().map(|n| n as i32).ok_or_else(|| anyhow!("a bad place in {b}"));
                let p = Pos::new(at(0)?, at(1)?, at(2)?) - ORIGIN;
                contents.extend(held(p, &decode_nbt(b[3].as_str().ok_or_else(|| anyhow!("no tag in {b}"))?)?));
            }
            contents.sort();
        }
        let mut causes = if causes { Some(server.take_causes()?) } else { None };
        if let Some(c) = &mut causes {
            c.history = std::mem::take(&mut c.history).relative_to(ORIGIN);
        }
        let events = events_of(&trace, base, ORIGIN)?;
        if !self.elsewhere.is_empty() {
            self.set_elsewhere(server, false)?;
        }
        Ok(Run {
            events,
            elsewhere,
            notes: Vec::new(),
            gaps: Vec::new(),
            issues,
            why: Vec::new(),
            start,
            causes,
            contents,
            dropped: Vec::new(),
        })
    }
}

fn list(key: &str, items: impl Iterator<Item = String>) -> String {
    let items: Vec<String> = items.map(|i| format!("    {i}")).collect();
    if items.is_empty() { format!("  \"{key}\": []") } else { format!("  \"{key}\": [\n{}\n  ]", items.join(",\n")) }
}

mod erased {
    /// Compact JSON for anything serialisable, behind one object-safe trait.
    pub trait Json {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).expect("serialisable")
        }
    }
}

/// A note of the simulator, placed from [`ORIGIN`].
fn note_of(n: rdk_sim::Note) -> String {
    format!("{} at {:?}: {}", n.block, n.pos - ORIGIN, n.what)
}

/// What one run of a case did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub events: Vec<Event>,
    /// The changes in each of the case's other dimensions.
    pub elsewhere: Vec<(Dimension, Vec<Event>)>,
    /// What the simulator could not copy, from its notes.
    pub notes: Vec<String>,
    /// The ticks in which the simulator came to something it does not copy, by the same notes.
    pub gaps: Vec<u64>,
    /// Steps that did not go as written, such as a block that could not be placed.
    pub issues: Vec<String>,
    /// For each simulated event, the start of the chain of updates that caused it.
    pub why: Vec<String>,
    /// When the case started.
    pub start: Start,
    /// What led to each change, when asked for, placed from [`ORIGIN`].
    pub causes: Option<CauseRecord>,
    /// Where the case has [`Case::contents`], what each block entity that can hold something holds
    /// at the end, one line each.
    pub contents: Vec<String>,
    /// On the simulator, and with `contents`, the items lying about at the end.
    pub dropped: Vec<(String, u32)>,
}

/// The corpus of this repository. `RDK_HOME` moves profiles and instances, not the cases.
pub fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("corpus")
}

/// Every case in a folder, sorted by file name.
pub fn load_corpus(dir: &Path) -> Result<Vec<(PathBuf, Case)>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("no corpus at {}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    paths.into_iter().map(|p| Case::load(&p).map(|c| (p, c))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(v: Value) -> Case {
        serde_json::from_value(v).unwrap()
    }

    fn changes(c: &Case, block: &str) -> Vec<(u64, String)> {
        let run = c.run_sim(game_data("josanism").unwrap()).unwrap();
        run.events.iter().filter(|e| e.6.starts_with(block)).map(|e| (e.0, e.6.clone())).collect()
    }

    /// `CreakingHeartBlockEntity.serverTick`: the ticker starts at 0 and acts once it is below 0,
    /// on the second tick, where `CREAKING_ACTIVE` holds from 12600 to 23400.
    #[test]
    fn a_creaking_heart_follows_the_clock_the_case_starts_at() {
        let at = |clock: i64| {
            case(json!({
                "name": "heart", "profile": "josanism",
                "setup": [
                    [0, 0, 0, "pale_oak_log[axis=y]"],
                    [0, 1, 0, "creaking_heart[axis=y,creaking_heart_state=dormant,natural=false]"],
                    [0, 2, 0, "pale_oak_log[axis=y]"]
                ],
                "start": { "game_time": 240, "clock": clock },
                "steps": [{ "do": "wait", "ticks": 10 }]
            }))
        };
        assert_eq!(changes(&at(NOON), "creaking_heart"), []);
        let night = changes(&at(18000), "creaking_heart");
        assert_eq!(night.len(), 1, "{night:?}");
        assert_eq!(night[0].0, 2);
        assert!(night[0].1.contains("creaking_heart_state=awake"), "{night:?}");
    }

    /// With `chunks`, a repeater runs only where its chunk ticks blocks, and the setting is saved
    /// with the case.
    #[test]
    fn a_case_may_leave_chunks_unloaded() {
        let at = |forced: i32| {
            case(json!({
                "name": "chunks", "profile": "josanism",
                "setup": [[8, 0, 8, "stone"], [8, 1, 8, "repeater[facing=west,delay=1]"]],
                "chunks": { "forced": [[forced, 0]] },
                "steps": [
                    { "do": "place", "at": [7, 1, 8], "state": "redstone_block" },
                    { "do": "wait", "ticks": 10 }
                ]
            }))
        };
        assert_eq!(changes(&at(1), "repeater").len(), 1);
        assert_eq!(changes(&at(2), "repeater"), []);
        let path = std::env::temp_dir().join(format!("rdk-chunks-{}.json", std::process::id()));
        at(2).save(&path).unwrap();
        let back = Case::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(back.unwrap().chunks, at(2).chunks);
    }

    /// `DaylightDetectorBlock.tickEntity` acts when the game time is a multiple of 20.
    #[test]
    fn a_daylight_detector_follows_the_game_time_the_case_starts_at() {
        for (game_time, tick) in [(240, 20), (247, 13)] {
            let c = case(json!({
                "name": "detector", "profile": "josanism",
                "setup": [[0, 0, 0, "daylight_detector[inverted=false,power=0]"]],
                "start": { "game_time": game_time, "clock": NOON },
                "steps": [{ "do": "wait", "ticks": 30 }]
            }));
            assert_eq!(changes(&c, "daylight_detector").first().map(|c| c.0), Some(tick), "from {game_time}");
        }
    }

    /// The same changes in the same order, the same draws and the same entities, whether causes are
    /// recorded or not.
    #[test]
    fn recording_causes_changes_nothing() {
        let data = game_data("josanism").unwrap();
        let mut cases: Vec<Case> = load_corpus(&corpus_dir()).unwrap().into_iter().map(|(_, c)| c).collect();
        for seed in 1000..1060 {
            cases.push(fuzz::random_case(seed, "josanism"));
            let mut random = fuzz::filled_case(seed, "josanism");
            random.random_tick_speed = Some(200);
            cases.push(random);
        }
        for c in &cases {
            let run = |trace: bool| {
                let mut world = c.start_sim(data.clone(), None, trace).unwrap();
                let sim = world.home();
                let mut issues = Vec::new();
                for (i, step) in c.steps.iter().enumerate() {
                    c.sim_step(sim, i, step, &mut issues).unwrap();
                }
                assert!(trace || sim.causes_kept() == 0, "{}", c.name);
                let changes = sim.take_changes();
                assert!(changes.iter().all(|e| e.cause.is_some() == trace), "{}", c.name);
                let changes: Vec<Event> = changes.iter().map(|e| event_of(sim.data(), e, ORIGIN)).collect();
                let entities: Vec<_> =
                    sim.entities().iter().map(|e| (e.uid, e.pos, e.vel, sim.entity_data(e.uid))).collect();
                (changes, entities, sim.draws_for_tests(), issues)
            };
            let (off, on) = (run(false), run(true));
            assert_eq!(off, on, "{} runs otherwise with its causes recorded", c.name);
        }
    }

    /// Runs itself again with another `RDK_HOME`, since a test cannot change its own safely.
    #[test]
    fn the_corpus_stays_that_of_the_repository_when_the_home_moves() {
        if std::env::var_os("RDK_HOME").is_some_and(|h| h == "no-such-home") {
            assert!(corpus_dir().join("experiment-line.json").is_file(), "{}", corpus_dir().display());
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::the_corpus_stays_that_of_the_repository_when_the_home_moves"])
            .env("RDK_HOME", "no-such-home")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
    }

    #[test]
    fn a_case_notes_an_experiment_that_alternate_current_does_not_follow() {
        let path = rdk_real::home().join(".rdk/instances/josanism/game.json");
        let mut data = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        data.mods.push(("alternate-current".into(), "1".into()));
        let data = Arc::new(data);
        for (experiments, noted) in [(vec!["redstone_experiments"], true), (vec![], false)] {
            let c = case(json!({
                "name": "mixed", "profile": "josanism", "experiments": experiments,
                "setup": [[0, 0, 0, "stone"]], "steps": [{ "do": "wait", "ticks": 1 }]
            }));
            let notes = c.run_sim(data.clone()).unwrap().notes;
            assert_eq!(notes.iter().any(|n| n.contains("Alternate Current")), noted, "{notes:?}");
        }
    }

    #[test]
    fn a_case_without_random_ticks_changes_nothing_by_chance() {
        let mut c = case(json!({
            "name": "ice", "profile": "josanism",
            "setup": [
                [0, 0, 0, "redstone_ore[lit=true]"], [2, 0, 0, "redstone_ore[lit=true]"],
                [0, 2, 0, "redstone_ore[lit=true]"], [2, 2, 0, "redstone_ore[lit=true]"]
            ],
            "random_tick_speed": 400,
            "steps": [{ "do": "wait", "ticks": 100 }]
        }));
        c.trace = Some(Vec::new());
        assert_eq!(changes(&c, "redstone_ore").len(), 4);
        let still = c.without_random_ticks();
        assert_eq!((still.random_tick_speed, &still.trace), (Some(0), &None));
        assert_eq!(changes(&still, "redstone_ore"), []);
    }

    #[test]
    fn a_mismatch_at_a_random_tick_is_told_apart() {
        let e = |phase: &str| Event(3, phase.into(), 0, 0, 0, "a".into(), "b".into());
        let part = |game: &[Event], sim: &[Event]| compare(game, sim).unwrap().at_random_tick();
        assert!(part(&[e("random_tick")], &[]));
        assert!(part(&[e("block_tick")], &[e("random_tick")]));
        assert!(!part(&[e("block_tick")], &[e("entity")]));
        // A random tick both sides agree on is no reason to doubt what follows.
        assert!(!part(&[e("random_tick"), e("block_tick")], &[e("random_tick")]));
    }

    /// Sand that falls into an End portal is in the case's own dimension and in the End, where it
    /// lands on the platform the portal makes (`EndPortalBlock.getPortalDestination`). A furnace in
    /// the Nether burns out with its fuel (`AbstractFurnaceBlockEntity.serverTick`).
    #[test]
    fn a_case_runs_the_dimensions_it_builds_in() {
        let fuel = encode_nbt(&rdk_core::nbt::from_snbt("{lit_time_remaining:3s,lit_total_time:3s}").unwrap()).unwrap();
        let c = case(json!({
            "name": "both", "profile": "josanism",
            "setup": [[0, 0, 0, "stone"], [0, 1, 0, "end_portal"], [0, 4, 0, "sand"], [0, 3, 0, "stone"]],
            "elsewhere": [
                {
                    "dimension": "the_nether", "setup": [[0, 0, 0, "furnace[facing=north,lit=true]"]],
                    "block_entities": [[0, 0, 0, fuel]]
                },
                { "dimension": "the_end", "setup": [[100, -52, 0, "stone"]] }
            ],
            "random_tick_speed": 0,
            "steps": [{ "do": "mine", "at": [0, 3, 0] }, { "do": "wait", "ticks": 60 }]
        }));
        let run = c.run_sim(game_data("josanism").unwrap()).unwrap();
        let [(nether, burnt), (end, changed)] = &run.elsewhere[..] else { panic!("{:?}", run.elsewhere) };
        assert_eq!((*nether, *end), (Dimension::TheNether, Dimension::TheEnd));
        let [out] = &burnt[..] else { panic!("{burnt:?}") };
        assert_eq!((out.0, out.6.as_str()), (3, "furnace[facing=north,lit=false]"));
        assert!(changed.iter().any(|e| (e.2, e.4) == (100, 0) && e.6 == "sand"), "{changed:?}");
        // The case's own trace has none of it.
        assert!(run.events.iter().all(|e| e.2 < 50), "{:?}", run.events);
        let twice = Case { dimension: Some(Dimension::TheEnd), ..c };
        assert!(twice.run_sim(game_data("josanism").unwrap()).is_err());
    }

    #[test]
    fn a_saved_case_keeps_its_start() {
        let c = case(json!({
            "name": "s", "profile": "p", "setup": [], "steps": [],
            "start": { "game_time": 480, "clock": 18000 }, "dimension": "the_nether", "random_tick_speed": 0,
            "elsewhere": [{ "dimension": "the_end", "setup": [[0, 1, 2, "stone"]] }],
            "experiments": ["redstone_experiments"]
        }));
        let path = std::env::temp_dir().join(format!("rdk-case-{}.json", std::process::id()));
        c.save(&path).unwrap();
        let back = Case::load(&path);
        std::fs::remove_file(&path).unwrap();
        let back = back.unwrap();
        assert_eq!((back.start, back.dimension, back.random_tick_speed), (c.start, Some(Dimension::TheNether), Some(0)));
        assert_eq!(back.experiments, c.experiments);
        let [end] = &back.elsewhere[..] else { panic!("{:?}", back.elsewhere) };
        assert_eq!((end.dimension, &end.setup), (Dimension::TheEnd, &c.elsewhere[0].setup));
    }
}

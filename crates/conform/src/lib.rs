//! Conformance: the same case run on the simulator and on the real game, block change by block change.
//!
//! A case is a small world and what a person does to it. Running it on the game records the game's
//! trace into the case; the corpus keeps those cases, so `cargo test` checks the simulator against
//! the game with no server. [`fuzz`] makes random cases and shrinks the ones that disagree.

pub mod circuits;
pub mod fuzz;

use anyhow::{Context, Result, anyhow, bail};
use rdk_core::data::GameData;
use rdk_core::{Area, Dir, Pos, StatePattern};
use rdk_sim::{MobOptions, Rules, Sim};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where cases run in the game's world: well above the bench world's flat ground.
pub const ORIGIN: Pos = Pos { x: 0, y: 100, z: 0 };

/// Space around a case's blocks that is cleared and watched too.
const MARGIN: i32 = 3;

/// How much further out the bench is cleared before a case runs: water and lava a case left
/// outside its area would flow into the next, and water flows 7 blocks.
const FLOW_MARGIN: i32 = 8;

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
    /// Why the simulator is known to disagree, when it is. Replay then expects a mismatch, so a fix
    /// shows up as a case to unmark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<String>,
    /// The game's block changes, once recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Vec<Event>>,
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

/// One block change: `[tick, phase, x, y, z, from, to]`, the tick counted from the case's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event(pub u64, pub String, pub i32, pub i32, pub i32, pub String, pub String);

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "tick {} {} ({}, {}, {}): {} -> {}", self.0, self.1, self.2, self.3, self.4, self.5, self.6)
    }
}

fn short(name: &str) -> String {
    name.strip_prefix("minecraft:").unwrap_or(name).to_string()
}

impl Case {
    /// The blocks the case can touch: its blocks and the places its steps act on, with a margin.
    pub fn area(&self) -> Area {
        let mut ps: Vec<Pos> = self.setup.iter().map(|&(x, y, z, _)| Pos::new(x, y, z)).collect();
        ps.extend(self.steps.iter().filter_map(Step::target));
        let first = ps.first().copied().unwrap_or(Pos::new(0, 0, 0));
        let (lo, hi) = ps.iter().fold((first, first), |(lo, hi), p| {
            (
                Pos::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
                Pos::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
            )
        });
        let m = MARGIN;
        Area::new(Pos::new(lo.x - m, lo.y - 1, lo.z - m), Pos::new(hi.x + m, hi.y + m, hi.z + m))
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
        s += &list("setup", self.setup.iter().map(|b| line(b)));
        s += ",\n";
        if !self.block_entities.is_empty() {
            s += &list("block_entities", self.block_entities.iter().map(|b| line(b)));
            s += ",\n";
        }
        s += &list("steps", self.steps.iter().map(|st| line(st)));
        if let Some(t) = &self.trace {
            s += ",\n";
            s += &list("trace", t.iter().map(|e| line(e)));
        }
        s += "\n}\n";
        std::fs::write(path, s).with_context(|| format!("cannot write {}", path.display()))
    }

    /// Runs the case on the simulator, at [`ORIGIN`] as on the game: the game orders some updates by
    /// where blocks are, so the same case elsewhere can run differently.
    pub fn run_sim(&self, data: Arc<GameData>) -> Result<Run> {
        let rules = Rules::detect(&data);
        let mut sim = Sim::new(data, rules);
        sim.trace_causes(true);
        let at = |p: &Pos| *p + ORIGIN;
        // As the bench pastes: each block, then its block entity's tag, which marks it changed.
        let tags: std::collections::HashMap<(i32, i32, i32), &String> =
            self.block_entities.iter().map(|(x, y, z, b)| ((*x, *y, *z), b)).collect();
        for (x, y, z, s) in &self.setup {
            let id = sim.data().id_of(&s.parse()?)?;
            let pos = Pos::new(*x, *y, *z) + ORIGIN;
            sim.put(pos, id);
            if let Some(b64) = tags.get(&(*x, *y, *z)) {
                sim.load_block_entity(pos, decode_nbt(b64)?);
                sim.block_entity_changed(pos);
            }
        }
        let area = self.area();
        sim.watch(vec![Area::new(area.min + ORIGIN, area.max + ORIGIN)]);
        let mut issues = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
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
                        .with_context(|| format!("step {i}: cannot summon mob {mob}"))?;
                }
                Step::Wait { ticks } => sim.run(*ticks as u64),
            }
        }
        let changes = sim.take_changes();
        let why = changes
            .iter()
            .map(|c| c.cause.map(|id| rdk_sim::describe(&sim.why_upto(id, 8))).unwrap_or_default())
            .collect();
        let events = changes
            .into_iter()
            .map(|c| {
                let d = sim.data();
                Event(
                    c.tick,
                    c.phase.name().into(),
                    c.pos.x - ORIGIN.x,
                    c.pos.y - ORIGIN.y,
                    c.pos.z - ORIGIN.z,
                    short(d.name(c.from)),
                    short(d.name(c.to)),
                )
            })
            .collect();
        let notes =
            sim.take_notes().into_iter().map(|n| format!("{} at {:?}: {}", n.block, n.pos - ORIGIN, n.what)).collect();
        Ok(Run { events, notes, issues, why })
    }

    /// Runs the case on a bench server, at [`ORIGIN`].
    pub fn run_real(&self, server: &mut rdk_real::Server) -> Result<Run> {
        let area = self.area();
        let shift = |p: Pos| json!([p.x + ORIGIN.x, p.y + ORIGIN.y, p.z + ORIGIN.z]);
        let real_area = json!([shift(area.min), shift(area.max)]);
        let m = Pos::new(FLOW_MARGIN, FLOW_MARGIN, FLOW_MARGIN);
        server.call("clear", json!({ "area": [shift(area.min - m), shift(area.max + m)] }))?;
        let bes: std::collections::HashMap<(i32, i32, i32), &String> =
            self.block_entities.iter().map(|(x, y, z, b)| ((*x, *y, *z), b)).collect();
        let blocks: Vec<Value> = self
            .setup
            .iter()
            .map(|(x, y, z, s)| match bes.get(&(*x, *y, *z)) {
                Some(b) => json!([x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z, s, b]),
                None => json!([x + ORIGIN.x, y + ORIGIN.y, z + ORIGIN.z, s]),
            })
            .collect();
        server.call("set", json!({ "blocks": blocks, "update": false }))?;
        server.call("watch", json!({ "areas": [real_area] }))?;
        let base = server.call("hello", Value::Null)?["tick"].as_u64().ok_or_else(|| anyhow!("no tick in hello"))?;
        let mut issues = Vec::new();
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
                    server.call("tick", json!({ "n": ticks }))?;
                }
            }
        }
        let trace = server.call("trace", Value::Null)?;
        server.call("watch", json!({ "areas": [] }))?;
        let mut events = Vec::new();
        for e in trace.as_array().ok_or_else(|| anyhow!("the trace is not a list"))? {
            let num = |i: usize| e[i].as_i64().ok_or_else(|| anyhow!("bad trace entry {e}"));
            let text = |i: usize| e[i].as_str().map(short).ok_or_else(|| anyhow!("bad trace entry {e}"));
            events.push(Event(
                (num(0)? as u64).saturating_sub(base),
                text(1)?,
                num(2)? as i32 - ORIGIN.x,
                num(3)? as i32 - ORIGIN.y,
                num(4)? as i32 - ORIGIN.z,
                text(5)?,
                text(6)?,
            ));
        }
        Ok(Run { events, notes: Vec::new(), issues, why: Vec::new() })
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

/// What one run of a case did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub events: Vec<Event>,
    /// What the simulator could not copy, from its notes.
    pub notes: Vec<String>,
    /// Steps that did not go as written, such as a block that could not be placed.
    pub issues: Vec<String>,
    /// For each simulated event, the start of the chain of updates that caused it.
    pub why: Vec<String>,
}

/// Where two traces first part ways.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub index: usize,
    pub game: Option<Event>,
    pub sim: Option<Event>,
    /// The events both agree on just before the mismatch.
    pub before: Vec<Event>,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        writeln!(f, "the traces part at change {}", self.index)?;
        for e in &self.before {
            writeln!(f, "  both: {e}")?;
        }
        let show = |e: &Option<Event>| e.as_ref().map_or("nothing more".to_string(), |e| e.to_string());
        writeln!(f, "  game: {}", show(&self.game))?;
        write!(f, "  sim:  {}", show(&self.sim))
    }
}

/// The first place the simulator's trace differs from the game's, if any.
pub fn compare(game: &[Event], sim: &[Event]) -> Option<Mismatch> {
    let index = game.iter().zip(sim).position(|(a, b)| a != b).unwrap_or(game.len().min(sim.len()));
    if index == game.len() && index == sim.len() {
        return None;
    }
    Some(Mismatch {
        index,
        game: game.get(index).cloned(),
        sim: sim.get(index).cloned(),
        before: game[index.saturating_sub(3)..index].to_vec(),
    })
}

/// NBT as the bench protocol carries it: base64 of uncompressed binary NBT.
pub fn encode_nbt(tag: &rdk_core::nbt::Nbt) -> Result<String> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(fastnbt::to_bytes(tag)?))
}

pub fn decode_nbt(b64: &str) -> Result<rdk_core::nbt::Nbt> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
    Ok(fastnbt::from_bytes(&bytes)?)
}

/// The corpus folder in the RDK home.
pub fn corpus_dir() -> PathBuf {
    rdk_real::home().join("corpus")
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

/// The game data a profile's bench server dumped, as `rdk-real` caches it.
pub fn game_data(profile: &str) -> Result<Arc<GameData>> {
    let path = rdk_real::home().join(".rdk").join("instances").join(profile).join("game.json");
    if !path.exists() {
        bail!("no game data for profile `{profile}` at {}; run the profile's server once", path.display());
    }
    let text = std::fs::read_to_string(&path)?;
    Ok(Arc::new(GameData::from_json(&text)?))
}

//! Building in a given order without taking anything back, and comparing what comes of it.

use super::hand::Access;
use super::site::{Fail, Goal, PACE, Site, Task, TaskKind, empty, load_entity, recipes};
use super::{Act, Options, Step, Trouble, TroubleKind};
use crate::TIME_PERIOD;
use anyhow::{Context, Result, bail};
use rdk_core::data::{GameData, StateId};
use rdk_core::{Area, BlockState, Dir, Entity, Pos, Volume, role};
use rdk_schematic::compare::{self, Comparison, Fault};
use rdk_schematic::materials::in_flight;
use rdk_sim::Sim;
use rdk_sim::blocks::Kind;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

/// How long a design just put down gets to come to rest, and how long it is then watched for parts
/// that never do.
const WARM_UP: u64 = 200;
const RESTLESS: u64 = 120;

/// What building in some order came to.
#[derive(Clone, Debug, Serialize)]
pub struct Rehearsal {
    pub steps: Vec<Step>,
    /// What went wrong on the way.
    pub troubles: Vec<Trouble>,
    /// How the outcome differs from the design at rest, power included.
    pub outcome: Comparison,
    /// What each lever and button does, against the design at rest.
    pub inputs: Vec<InputRun>,
    /// Parts that hang on a block which comes after them in the order, and were put once it stood.
    pub waited: Vec<Pos>,
    /// Blocks that never rest, which are left out of every comparison.
    pub restless: usize,
    /// Blocks drawn with power or a shape they do not keep; the outcome is compared with what they
    /// turn to.
    pub stale: usize,
    /// Places that rest as drawn only until a neighbour changes, so that building by hand cannot
    /// give them.
    pub unstable: Vec<Pos>,
}

/// One lever or button used on the finished build and on the design.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InputRun {
    pub at: Pos,
    pub block: String,
    /// Whether the same blocks change on the same ticks in the same order.
    pub same: bool,
    /// Whether only the order within a tick differs.
    pub order_only: bool,
    /// The first difference, in words.
    pub first: Option<String>,
    /// How many changes the design makes.
    pub changes: usize,
}

impl Rehearsal {
    /// Whether nothing went wrong and the outcome is and works as designed.
    pub fn is_same(&self) -> bool {
        self.troubles.is_empty() && self.outcome.is_same() && self.inputs.iter().all(|i| i.same)
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for t in &self.troubles {
            let step = t.step.and_then(|i| Some((i, self.steps.get(i)?)));
            let by = step.map_or(String::new(), |(i, s)| format!("step {} ({}): ", i + 1, s.text()));
            out += &format!("{by}{} at {}\n", t.what, t.at);
            if let Some(why) = &t.why {
                out += &format!("   by {why}\n");
            }
        }
        out += &self.outcome.text(8);
        for i in &self.inputs {
            let end = match (&i.first, i.order_only) {
                (None, _) => format!("works as designed, {} changes", i.changes),
                (Some(f), true) => format!("differs only in the order within a tick: {f}"),
                (Some(f), false) => format!("works differently: {f}"),
            };
            out += &format!("{} at {}: {end}\n", i.block, i.at);
        }
        if !self.waited.is_empty() {
            let some: Vec<String> = self.waited.iter().take(5).map(Pos::to_string).collect();
            out += &format!(
                "{} parts hang on a block that this order has later, and were put right after it: {}{}\n",
                self.waited.len(),
                some.join(", "),
                if self.waited.len() > 5 { ", ..." } else { "" }
            );
        }
        if self.restless > 0 {
            out += &format!("{} blocks never rest and were not compared\n", self.restless);
        }
        if self.stale > 0 {
            out += &format!("{} blocks are drawn with power or a shape they do not keep\n", self.stale);
        }
        if !self.unstable.is_empty() {
            let n = self.unstable.len();
            out += &format!("{n} blocks of the design rest as drawn only until a neighbour changes\n");
        }
        out
    }
}

/// Reads the design and finds which parts of it never rest.
pub(super) fn prepare(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Rc<Goal>> {
    let mut states = BTreeMap::new();
    for (p, s) in design.solid() {
        let id = data.id_of(s).with_context(|| format!("this game does not know {s} at {p}"))?;
        if !role::is_unbuilt(s) {
            states.insert(p, id);
        }
    }
    if states.is_empty() {
        bail!("there is nothing to build in the design");
    }
    let mut design = design.clone();
    design.entities.retain(|e| !in_flight(&e.id));
    let ground = empty(data, design.area, opts);
    let mut sim = put_down(data, &design, &ground)?;
    let mut restless = HashSet::new();
    // A clock may stand still when pasted and start at the first update.
    for _ in 0..2 {
        sim.run(WARM_UP);
        sim.take_changes();
        sim.run(RESTLESS);
        restless.extend(sim.take_changes().into_iter().map(|c| c.pos));
        states.keys().for_each(|&p| sim.nudge(p));
    }
    let (runs, churn) = by_itself(sim, &design, &restless);
    let floor = design.area.min.y - if opts.ground.is_some() { 0 } else { 3 };
    let recipes = recipes(data, &states);
    let around = Access::new(&ground, design.area, floor);
    Ok(Rc::new(Goal { data: data.clone(), design, states, recipes, restless, runs, churn, floor, ground, around }))
}

/// The design put down whole with no updates, as pasting does.
fn put_down(data: &Arc<GameData>, design: &Volume, ground: &Sim) -> Result<Sim> {
    let mut sim = ground.clone();
    for (p, s) in design.solid() {
        sim.put(p, data.id_of(s)?);
    }
    for (p, tag) in &design.block_entities {
        sim.load_block_entity(*p, tag.clone());
        sim.block_entity_changed(*p);
    }
    for e in &design.entities {
        load_entity(&mut sim, e);
    }
    Ok(sim)
}

/// What time or chance makes of a plant or a field, whoever put it there.
const GROWS: [&str; 6] = ["age", "stage", "moisture", "leaves", "hatch", "bloom"];

/// The blocks of an area and what they hold.
fn volume(sim: &Sim, area: Area) -> Volume {
    let mut palette = vec![BlockState::air()];
    let mut ids: BTreeMap<StateId, u32> = BTreeMap::new();
    let mut blocks = Vec::with_capacity(area.volume());
    for p in area.iter() {
        let mut s = sim.get(p);
        if sim.data().block_of(s).id == "minecraft:bamboo_sapling" {
            s = sim.data().id_of(&BlockState::new("bamboo")).unwrap_or(s);
        }
        for key in GROWS {
            if let Some(v) = sim.data().get(sim.data().block_of(s).default_state, key) {
                s = sim.data().with(s, key, v);
            }
        }
        blocks.push(*ids.entry(s).or_insert_with(|| {
            palette.push(sim.data().to_state(s));
            palette.len() as u32 - 1
        }));
    }
    let mut v = Volume::from_parts(area, palette, blocks);
    v.block_entities = area.iter().filter_map(|p| Some((p, sim.block_entity_data(p)?))).collect();
    // Mobs walk about by chance, so only what stays where it is put is told apart.
    let stays = |id: &str| {
        ["minecart", "_boat", "_raft", "item_frame"].iter().any(|t| id.ends_with(t))
            || matches!(id, "armor_stand" | "painting" | "end_crystal")
    };
    for e in sim.entities().iter().filter(|e| e.alive) {
        let Some(tag) = sim.entity_data(e.uid) else { continue };
        let Some(id) = compare::entity_id(&tag).filter(|id| stays(id)) else { continue };
        v.entities.push(Entity { id, pos: e.pos, uuid: None, nbt: Some(tag) });
    }
    v
}

/// Which places change time and again when the machine is left alone for long, and which containers
/// have their items go round: a clock of hoppers takes minutes for a turn.
fn by_itself(mut sim: Sim, design: &Volume, restless: &HashSet<Pos>) -> (HashSet<Pos>, HashSet<Pos>) {
    let tag = |sim: &Sim, p: Pos| sim.block_entity_data(p).map(|t| compare::items(&t)).unwrap_or_default();
    let holds: Vec<Pos> = design.solid().map(|s| s.0).filter(|&p| sim.kind(sim.get(p)) == Kind::Hopper).collect();
    if holds.iter().all(|&p| tag(&sim, p).is_empty()) {
        return Default::default();
    }
    let mut held: Vec<Vec<compare::Held>> = holds.iter().map(|&p| tag(&sim, p)).collect();
    let mut moved: HashMap<Pos, BTreeSet<u64>> = HashMap::new();
    let mut turned = HashSet::new();
    sim.take_changes();
    for _ in 0..TURNS {
        sim.run(TIME_PERIOD);
        for c in sim.take_changes().into_iter().filter(|c| !restless.contains(&c.pos)) {
            moved.entry(c.pos).or_default().insert(c.tick);
        }
        for (p, was) in holds.iter().zip(&mut held) {
            let now = tag(&sim, *p);
            if now != *was {
                turned.insert(*p);
                *was = now;
            }
        }
        // The hoppers of a clock pass something on every 8 ticks.
        if turned.is_empty() {
            return Default::default();
        }
    }
    let runs: HashSet<Pos> = moved.into_iter().filter(|(_, t)| t.len() > 1).map(|(p, _)| p).collect();
    if runs.is_empty() { Default::default() } else { (runs, turned) }
}

/// How often `TIME_PERIOD` fits into a turn of a clock of two full hoppers: 320 items there and
/// back, each taking 8 ticks.
const TURNS: u64 = 22;

/// Runs until nothing but the restless parts changes, and on to where the clocks of two worlds
/// agree.
fn rest(sim: &mut Sim, restless: &HashSet<Pos>, most: u64) {
    let (mut quiet, mut ran) = (0, 0);
    while quiet < 40 && ran < most {
        sim.run(1);
        ran += 1;
        let moved = sim.take_changes().iter().any(|c| !restless.contains(&c.pos));
        quiet = if moved { 0 } else { quiet + 1 };
    }
    sim.run(sim.game_time().next_multiple_of(TIME_PERIOD) - sim.game_time());
    sim.take_changes();
}

/// The design at rest: updated once where that changes nothing else, else as it was pasted.
struct Reference {
    sim: Sim,
    /// How many of its blocks were drawn in a passing state they do not keep.
    stale: usize,
    /// The places that rest as drawn only until a neighbour changes, as one does when the design
    /// is built by hand.
    unstable: Vec<Pos>,
}

fn reference(goal: &Goal) -> Result<Reference> {
    let mut pasted = put_down(&goal.data, &goal.design, &goal.ground)?;
    rest(&mut pasted, &goal.restless, WARM_UP * 2);
    let mut nudged = pasted.clone();
    goal.states.keys().for_each(|&p| nudged.nudge(p));
    rest(&mut nudged, &goal.restless, WARM_UP * 2);
    let (mut stale, mut keeps) = (0, true);
    let mut unstable = Vec::new();
    for p in goal.design.area.iter().filter(|p| !goal.restless.contains(p)) {
        if pasted.get(p) != nudged.get(p) {
            unstable.push(p);
        }
        let (was, now) = (goal.design.get(p), goal.data.to_state(nudged.get(p)));
        match compare::compare_states(was, &now) {
            None => {}
            Some((Fault::Passing, _)) if role::is_unbuilt(was) == role::is_unbuilt(&now) => stale += 1,
            Some(_) => keeps = false,
        }
    }
    if keeps {
        return Ok(Reference { sim: nudged, stale, unstable: Vec::new() });
    }
    Ok(Reference { sim: pasted, stale: 0, unstable })
}

/// Compares the two worlds at rest, then uses each lever and button on both.
fn judge(goal: &Goal, mut design: Sim, mut built: Sim, opts: &Options) -> (Comparison, Vec<InputRun>) {
    let most = WARM_UP * 2;
    let still: HashSet<Pos> = goal.restless.union(&goal.runs).copied().collect();
    rest(&mut design, &still, most);
    rest(&mut built, &still, most);
    // What was pushed out of the design's box counts too.
    let area = goal.design.area.grow(1);
    let look = |sim: &Sim| {
        let mut v = volume(sim, area);
        for p in goal.restless.iter().filter(|p| area.contains(**p)) {
            v.set(*p, BlockState::air());
            v.block_entities.remove(p);
        }
        v
    };
    let how = compare::Options { align: false, passing: true, ..compare::Options::default() };
    let a = look(&design);
    let mut outcome = compare::compare(&a, &look(&built), &how);
    // A machine that runs by itself is met at the same point of its turn.
    let off = |c: &Comparison| c.differences().any(|d| goal.runs.contains(&d.at) && d.fault != Fault::Contents);
    for _ in 0..if off(&outcome) { TURNS } else { 0 } {
        built.run(TIME_PERIOD);
        let now = compare::compare(&a, &look(&built), &how);
        if !off(&now) {
            outcome = now;
            break;
        }
    }
    let all = |sim: &Sim| {
        let mut n: BTreeMap<String, i64> = BTreeMap::new();
        let tags = goal.churn.iter().filter_map(|&p| sim.block_entity_data(p));
        tags.flat_map(|t| compare::items(&t)).for_each(|h| *n.entry(h.item).or_default() += h.count);
        n
    };
    if !goal.churn.is_empty() && all(&design) == all(&built) {
        outcome.leave_out(|d| d.fault == Fault::Contents && goal.churn.contains(&d.at));
    }

    let mut inputs = Vec::new();
    let clicks = |s: StateId| matches!(design.kind(s), Kind::Lever | Kind::Button);
    let all: Vec<(Pos, StateId)> =
        goal.states.iter().filter(|(_, s)| clicks(**s)).map(|(p, s)| (*p, *s)).take(opts.inputs).collect();
    for (at, s) in all {
        let twice = design.kind(s) == Kind::Lever;
        let run = |from: &Sim| {
            let mut sim = from.clone();
            // Both draw the same chances.
            sim.seed(1);
            let start = sim.game_time();
            for _ in 0..if twice { 2 } else { 1 } {
                sim.use_block(at, Dir::North);
                sim.run(opts.watch.into());
            }
            let changes = sim.take_changes().into_iter().filter(|c| !still.contains(&c.pos));
            changes.map(|c| (c.tick, c.pos, c.from, c.to)).map(move |c| (c, start)).collect::<Vec<_>>()
        };
        // Ticks count from the first click on.
        let level = |v: Vec<((u64, Pos, StateId, StateId), u64)>, ran: u64| -> Vec<Change> {
            v.into_iter().map(|((t, p, from, to), _)| (t.saturating_sub(ran), p, from, to)).collect()
        };
        let want = level(run(&design), design.ticks_run());
        let got = level(run(&built), built.ticks_run());
        let first = differ(&goal.data, &want, &got);
        let sorted = |v: &[Change]| {
            let mut v = v.to_vec();
            v.sort();
            v
        };
        inputs.push(InputRun {
            at,
            block: crate::short(&goal.data.block_of(s).id),
            same: first.is_none(),
            order_only: first.is_some() && sorted(&want) == sorted(&got),
            first,
            changes: want.len(),
        });
    }
    (outcome, inputs)
}

/// A change: ticks after the click, where, from what and to what.
type Change = (u64, Pos, StateId, StateId);

fn differ(data: &GameData, want: &[Change], got: &[Change]) -> Option<String> {
    let i = (0..want.len().max(got.len())).find(|&i| want.get(i) != got.get(i))?;
    let tell = |c: Option<&Change>| {
        c.map_or("nothing more".into(), |(t, p, _, to)| {
            format!("{} at {p} after {t} ticks", crate::short(data.name(*to)))
        })
    };
    Some(format!("{}, not {}", tell(got.get(i)), tell(want.get(i))))
}

fn finish(goal: &Goal, mut site: Site, steps: Vec<Step>, troubles: Vec<Trouble>, opts: &Options) -> Result<Rehearsal> {
    site.leave();
    let Reference { sim, stale, unstable } = reference(goal)?;
    let (outcome, inputs) = judge(goal, sim, site.sim, opts);
    Ok(Rehearsal {
        steps,
        troubles,
        outcome,
        inputs,
        waited: Vec::new(),
        restless: goal.restless.len(),
        stale,
        unstable,
    })
}

/// Builds by the steps of a plan, from nothing and exactly as they say.
pub fn replay(data: &Arc<GameData>, design: &Volume, steps: &[Step], opts: &Options) -> Result<Rehearsal> {
    again(&prepare(data, design, opts)?, steps, opts)
}

pub(super) fn again(goal: &Rc<Goal>, steps: &[Step], opts: &Options) -> Result<Rehearsal> {
    let mut site = Site::new(goal.clone(), opts);
    site.sim.trace_causes(true);
    let mut troubles = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        opts.go_on()?;
        if let Err(f) = site.redo(s) {
            let what = f.why().to_string();
            troubles.push(Trouble { at: s.at, kind: TroubleKind::Differs, what, step: Some(i), why: None });
        }
        // Clicks that belong together follow each other sooner.
        let same = steps.get(i + 1).is_some_and(|n| n.at == s.at && !matches!(n.act, Act::Fill { .. }));
        if same {
            site.sim.run(PACE);
        } else {
            troubles.extend(site.settle().into_iter().map(|t| Trouble { step: Some(i), ..t }));
        }
    }
    finish(goal, site, steps.to_vec(), troubles, opts)
}

/// Builds in the order given, whatever it sets off, and goes on. Blocks of the design that `order`
/// leaves out come last, layer by layer, and what hangs on a block still to come waits for it.
pub fn rehearse(data: &Arc<GameData>, design: &Volume, order: &[Pos], opts: &Options) -> Result<Rehearsal> {
    let goal = prepare(data, design, opts)?;
    let mut site = Site::new(goal.clone(), opts);
    site.sim.trace_causes(true);
    let mut left: BTreeMap<Pos, BTreeSet<TaskKind>> = BTreeMap::new();
    for t in Site::tasks(&goal) {
        left.entry(t.at).or_default().insert(t.kind);
    }
    let rest: Vec<Pos> = by_layer(design).into_iter().filter(|p| left.contains_key(p)).collect();
    let (mut steps, mut troubles) = (Vec::new(), Vec::new());
    let mut tasks: VecDeque<Task> = VecDeque::new();
    for at in order.iter().chain(&rest) {
        tasks.extend(left.remove(at).unwrap_or_default().into_iter().map(|kind| Task { kind, at: *at }));
    }
    let (mut waiting, mut waited): (Vec<Task>, Vec<Pos>) = (Vec::new(), Vec::new());
    let cannot = |at: Pos, f: &Fail| {
        let what = format!("{} cannot be put: {}", goal.is(goal.state(at).unwrap_or_default()), f.why());
        Trouble { at, kind: TroubleKind::Unplaced, what, step: None, why: None }
    };
    while let Some(task) = tasks.pop_front() {
        opts.go_on()?;
        if waiting.iter().any(|w| w.at == task.at) {
            waiting.push(task);
            continue;
        }
        let first = steps.len();
        let mut did = site.attempt(task);
        if matches!(did, Err(Fail::NoHand(_))) && task.kind == TaskKind::Block {
            did = site.block_somehow(task.at, &opts.helper);
        }
        match did {
            Ok(did) => steps.extend(did),
            Err(Fail::Hangs) => {
                waiting.push(task);
                continue;
            }
            Err(f) => troubles.push(cannot(task.at, &f)),
        }
        let step = (steps.len() > first).then(|| steps.len() - 1);
        troubles.extend(site.settle().into_iter().map(|t| Trouble { step, ..t }));
        if step.is_some() && task.kind == TaskKind::Block {
            let (now, later): (Vec<Task>, _) = waiting.into_iter().partition(|w| w.at.manhattan(task.at) == 1);
            waiting = later;
            waited.extend(now.iter().map(|t| t.at));
            now.into_iter().rev().for_each(|t| tasks.push_front(t));
        }
    }
    troubles.extend(waiting.iter().filter(|t| t.kind == TaskKind::Block).map(|t| cannot(t.at, &Fail::Hangs)));
    waited.sort_by_key(|p| (p.y, p.z, p.x));
    waited.dedup();
    waited.retain(|p| waiting.iter().all(|t| t.at != *p));
    steps.extend(site.entities());
    Ok(Rehearsal { waited, ..finish(&goal, site, steps, troubles, opts)? })
}

/// Every place of the design from the ground up, row by row, as a layer view shows them.
pub fn by_layer(design: &Volume) -> Vec<Pos> {
    let mut all: Vec<Pos> = design.solid().map(|(p, _)| p).collect();
    all.sort_by_key(|p| (p.y, p.z, p.x));
    all
}

/// Puts the design down with no updates, as a paste does, and tells what then changes: on its own,
/// and once each block hears of its neighbours, as it does when it is built by hand.
pub fn paste(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Rehearsal> {
    let goal = prepare(data, design, opts)?;
    let mut sim = put_down(data, design, &goal.ground)?;
    rest(&mut sim, &goal.restless, WARM_UP * 2);
    let mut troubles = Vec::new();
    let mut told = HashSet::new();
    let mut tell = |sim: &Sim, how: &str| {
        for (p, s) in design.solid().filter(|(p, _)| !goal.restless.contains(p)) {
            let now = data.to_state(sim.get(p));
            let Some((fault, what)) = compare::compare_states(s, &now) else { continue };
            if told.insert(p) {
                let kind = if fault == Fault::Passing { TroubleKind::Fired } else { TroubleKind::Broke };
                troubles.push(Trouble { at: p, kind, what: format!("{how}: {what}"), step: None, why: None });
            }
        }
    };
    tell(&sim, "does not stay as drawn");
    let mut nudged = sim.clone();
    for &p in goal.states.keys() {
        nudged.nudge(p);
    }
    rest(&mut nudged, &goal.restless, WARM_UP * 2);
    tell(&nudged, "stays only until a neighbour changes");
    let (outcome, inputs) = judge(&goal, sim, nudged, opts);
    Ok(Rehearsal {
        steps: Vec::new(),
        troubles,
        outcome,
        inputs,
        waited: Vec::new(),
        restless: goal.restless.len(),
        stale: 0,
        unstable: Vec::new(),
    })
}

//! Two versions of a design side by side, used in the same ways and held against each other after
//! every tick.
//!
//! All blocks must be the same but those that were changed, all entities in the same places and all
//! containers hold the same. That asks more than what is seen of the machine from outside, so what
//! passes does not depend on which of its parts somebody looks at.

use crate::lint::{self, Clock, LONGEST, Machine, QUIET, THREADS, place, runs::Runs};
use crate::{Op, World, container_size, slots_of};
use anyhow::Result;
use rdk_core::data::{GameData, StateId};
use rdk_core::transform::{Mirror, Placement, Rotation, Style, Turn};
use rdk_core::{Area, Pos, Volume};
use rdk_sim::LegacyRandom;
use rdk_sim::blocks::Kind;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Ticks between the two clicks of an input: within its press, as it ends, and later.
const GAPS: [u32; 5] = [2, 7, 13, 27, 60];
/// How many containers are filled one by one, and how many kinds of items are put in.
const CONTAINERS: usize = 16;
const ITEMS: usize = 3;
/// Lists of actions by chance, and how many actions each has.
const CHANCES: usize = 12;
const ACTIONS: usize = 10;

/// A way to use a design.
#[derive(Clone, Debug, Default)]
pub struct Script {
    /// `Tick` with 0 waits for rest.
    pub ops: Vec<Op>,
    /// How the design is turned and moved first.
    pub turn: Turn,
    pub shift: Pos,
    pub seed: u64,
}

const REST: Op = Op::Tick { n: 0 };

fn click(at: Pos) -> Op {
    Op::Use { at, face: None, item: None, sneak: false }
}

fn insert(at: Pos, item: &str, count: u32, slot: Option<u32>) -> Op {
    Op::Insert { at, item: item.into(), count: Some(count), slot }
}

/// Whether each slot of the container has a use of its own, so that a slot has to be named.
fn apart(name: &str) -> bool {
    matches!(name, "brewing_stand" | "furnace" | "blast_furnace" | "smoker")
}

/// The ways a design is used: left alone, each input once and twice, each container filled and
/// emptied, and mixtures, some of them turned and elsewhere.
pub fn scripts(m: &Machine, runs: &Runs) -> Vec<Script> {
    let (sim, o) = (runs.rest.simulator().expect("a simulated world"), runs.rest.origin());
    let (mut clicks, mut plates, mut boxes) = (Vec::new(), Vec::new(), Vec::new());
    for (p, s) in m.design.solid() {
        match sim.kind(sim.get(p + o)) {
            Kind::Button | Kind::Lever => clicks.push(p),
            Kind::PressurePlate => plates.push(p),
            _ if container_size(s.short_name()).is_some() => boxes.push((p, s.short_name())),
            _ => {}
        }
    }
    let mut items: Vec<String> = Vec::new();
    for (p, _) in &boxes {
        let tag = sim.block_entity_data(*p + o);
        for s in tag.iter().flat_map(slots_of) {
            if !items.contains(&s.item) && !s.item.contains('[') {
                items.push(s.item);
            }
        }
    }
    items.truncate(ITEMS - 1);
    items.push("cobblestone".into());
    let step = |p: &Pos| -> Vec<Op> {
        let feet = [p.x as f64 + 0.5, p.y as f64 + 0.1, p.z as f64 + 0.5];
        let on = Op::Summon { entity: "armor_stand".into(), pos: feet, nbt: None };
        vec![on, Op::Tick { n: 25 }, Op::Remove { area: Area::point(*p) }]
    };
    let mut lists: Vec<Vec<Op>> = vec![vec![Op::Tick { n: 200 }]];
    for p in &clicks {
        lists.push(vec![click(*p), REST, click(*p), REST]);
        lists.extend(GAPS.map(|n| vec![click(*p), Op::Tick { n }, click(*p), REST]));
    }
    for p in &plates {
        lists.push(
            step(p)
                .into_iter()
                .chain([REST])
                .chain(step(p))
                .chain([Op::Tick { n: 7 }])
                .chain(step(p))
                .chain([REST])
                .collect(),
        );
    }
    // Spread over the design where there are many.
    let every = boxes.len().div_ceil(CONTAINERS).max(1);
    for (p, name) in boxes.iter().step_by(every) {
        let slot = apart(name).then_some(0);
        let mut list = Vec::new();
        for item in &items {
            list.extend([insert(*p, item, 1, slot), REST, insert(*p, item, 40, slot), REST]);
        }
        list.extend([Op::Take { at: *p, item: None, count: None, slot: None }, REST]);
        lists.push(list);
    }
    let some = |n: u64| -> Vec<Op> {
        let mut random = LegacyRandom::new(n as i64);
        let mut pick = |n: usize| random.next_int(n.max(1) as i32) as usize;
        let mut ops = Vec::new();
        for _ in 0..ACTIONS {
            let kinds = [clicks.len(), clicks.len(), plates.len(), boxes.len()];
            match pick(4) {
                k @ (0 | 1) if kinds[k] > 0 => ops.push(click(clicks[pick(clicks.len())])),
                2 if !plates.is_empty() => ops.extend(step(&plates[pick(plates.len())])),
                3 if !boxes.is_empty() => {
                    let ((at, name), item) = (boxes[pick(boxes.len())], &items[pick(items.len())]);
                    let slot = apart(name).then(|| pick(3) as u32);
                    ops.push(match pick(3) {
                        0 => Op::Take { at, item: None, count: Some(1 + pick(20) as u32), slot: None },
                        _ => insert(at, item, 1 + pick(64) as u32, slot),
                    });
                }
                _ => {}
            }
            let most = [4, 20, 80][pick(3)];
            ops.push(Op::Tick { n: 1 + pick(most) as u32 });
        }
        ops.push(REST);
        ops
    };
    let mut all: Vec<Script> = lists.into_iter().map(|ops| Script { ops, ..Script::default() }).collect();
    if clicks.len() + plates.len() + boxes.len() > 0 {
        all.extend((0..CHANCES as u64).map(|n| Script { ops: some(n), seed: n, ..Script::default() }));
    }
    let turns = [
        (Turn::new(Mirror::None, Rotation::Cw90), Pos::new(3, 0, 11)),
        (Turn::new(Mirror::None, Rotation::Cw180), Pos::new(9, 0, 6)),
        (Turn::new(Mirror::None, Rotation::Ccw90), Pos::new(14, 0, 1)),
        (Turn::new(Mirror::X, Rotation::None), Pos::new(6, 0, 13)),
        (Turn::NONE, Pos::new(8, 0, 8)),
    ];
    let each: Vec<Op> = clicks.iter().take(8).flat_map(|p| [click(*p), REST]).collect();
    for (i, (turn, shift)) in turns.into_iter().enumerate() {
        let ops = each.iter().cloned().chain(some(100 + i as u64)).collect();
        all.push(Script { ops, turn, shift, seed: 50 + i as u64 });
    }
    all
}

/// Which places and states are held to be the same in both designs.
struct Alike {
    /// Emptied places, in the world's positions.
    gone: BTreeSet<Pos>,
    /// Block states that stand for each other, both as the first.
    swapped: Vec<(StateId, StateId)>,
}

impl Alike {
    fn of(data: &GameData, before: &Volume, after: &Volume, by: Pos) -> Result<Alike> {
        let mut out = Alike { gone: BTreeSet::new(), swapped: Vec::new() };
        for (p, s) in before.solid() {
            let t = after.get(p);
            if t.is_air() {
                out.gone.insert(p + by);
            } else if t.name != s.name {
                let pair = (data.id_of(t)?, data.id_of(s)?);
                if !out.swapped.contains(&pair) {
                    out.swapped.push(pair);
                }
            }
        }
        Ok(out)
    }

    /// The state as it is compared: dust by its power alone, as its arms follow what is beside it.
    fn seen(&self, data: &GameData, s: StateId, wire: bool) -> StateId {
        if wire {
            return ["north", "east", "south", "west"].iter().fold(s, |s, d| data.with(s, d, "none"));
        }
        self.swapped.iter().find(|(_, old)| *old == s).map_or(s, |(new, _)| *new)
    }
}

/// Both designs, going through the same.
struct Pair {
    a: World<'static>,
    b: World<'static>,
    alike: Alike,
    boxes: Vec<Pos>,
    ticks: u32,
}

impl Pair {
    fn sims(&mut self) -> (&mut rdk_sim::Sim, &mut rdk_sim::Sim) {
        (self.a.simulator_mut().expect("a simulated world"), self.b.simulator_mut().expect("a simulated world"))
    }

    /// How the blocks at some places differ.
    fn block(&mut self, data: &GameData, places: impl Iterator<Item = Pos>) -> Option<String> {
        let o = self.a.origin();
        let (a, b) = (self.a.simulator()?, self.b.simulator()?);
        for p in places.filter(|p| !self.alike.gone.contains(p)) {
            let see = |sim: &rdk_sim::Sim| {
                let s = sim.get(p);
                self.alike.seen(data, s, sim.kind(s) == Kind::Wire)
            };
            let (x, y) = (see(a), see(b));
            if x != y {
                return Some(format!(
                    "{} ticks into a run {} is {} and was {}",
                    self.ticks,
                    place(p - o),
                    data.to_state(y),
                    data.to_state(x)
                ));
            }
        }
        None
    }

    fn all(&mut self, data: &GameData) -> Option<String> {
        let (a, b) = self.sims();
        let places: BTreeSet<Pos> = a.blocks().chain(b.blocks()).map(|(p, _)| p).collect();
        self.block(data, places.into_iter()).or_else(|| self.held())
    }

    fn held(&mut self) -> Option<String> {
        let (o, boxes, ticks) = (self.a.origin(), std::mem::take(&mut self.boxes), self.ticks);
        let (a, b) = self.sims();
        let other = boxes.iter().find(|p| a.block_entity_data(**p) != b.block_entity_data(**p)).copied();
        self.boxes = boxes;
        other.map(|p| format!("{ticks} ticks into a run {} holds something else", place(p - o)))
    }

    /// Runs both for a tick; whether anything changed.
    fn tick(&mut self, data: &GameData) -> std::result::Result<bool, String> {
        self.ticks += 1;
        let (a, b) = self.sims();
        a.run(1);
        b.run(1);
        let places: BTreeSet<Pos> = a.take_changes().into_iter().chain(b.take_changes()).map(|c| c.pos).collect();
        let there = |sim: &rdk_sim::Sim| -> Vec<[u64; 3]> {
            sim.entities().iter().filter(|e| e.alive).map(|e| e.pos.map(f64::to_bits)).collect()
        };
        let moved = there(a) != there(b);
        let any = !places.is_empty();
        if let Some(why) = self.block(data, places.into_iter()) {
            return Err(why);
        }
        if moved {
            return Err(format!("{} ticks into a run an entity is elsewhere", self.ticks));
        }
        if self.ticks.is_multiple_of(10)
            && let Some(why) = self.held()
        {
            return Err(why);
        }
        Ok(any)
    }

    fn run(&mut self, data: &GameData, ops: &[Op], clock: &Clock, stop: &AtomicBool) -> Result<Option<String>> {
        for op in ops {
            let (n, quiet) = match op {
                Op::Tick { n: 0 } => (LONGEST, QUIET),
                Op::Tick { n } => (*n, u32::MAX),
                op => {
                    let done = |w: &mut World| w.run(op).map(|d| d.failed).map_err(|e| e.to_string());
                    // What cannot be done in either is no use of the machine.
                    if done(&mut self.a) != done(&mut self.b) {
                        return Ok(Some(format!("{} ticks into a run an action does something else", self.ticks)));
                    }
                    continue;
                }
            };
            let mut still = 0;
            for t in 0..n {
                if t % 20 == 0 {
                    clock.go_on()?;
                    if stop.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                }
                match self.tick(data) {
                    Ok(any) => still = if any { 0 } else { still + 1 },
                    Err(why) => return Ok(Some(why)),
                }
                if still == quiet {
                    break;
                }
            }
        }
        Ok(self.all(data))
    }
}

/// Both designs at rest, turned and moved as a script asks.
fn pair(data: &Arc<GameData>, before: &Volume, after: &Volume, script: &Script) -> Result<Pair> {
    let at = before.area.min + script.shift;
    let put = |v: &Volume| match (script.turn, script.shift) {
        (Turn::NONE, Pos::ZERO) => Ok(v.clone()),
        (turn, _) => Placement::new(before.area, turn, at).volume(data, v, Style::default()),
    };
    let (x, y) = (put(before)?, put(after)?);
    let rest = |v: &Volume| -> Result<World<'static>> {
        let mut w = lint::standing(data, v)?;
        w.simulator_mut().expect("a simulated world").seed(script.seed);
        lint::runs::settle(data, v, &mut w)?;
        Ok(w)
    };
    let (a, b) = (rest(&x)?, rest(&y)?);
    let o = a.origin();
    let alike = Alike::of(data, &x, &y, o)?;
    let boxes = x.block_entities.keys().map(|p| *p + o).filter(|p| !alike.gone.contains(p)).collect();
    let mut pair = Pair { a, b, alike, boxes, ticks: 0 };
    let (a, b) = pair.sims();
    a.take_changes();
    b.take_changes();
    Ok(pair)
}

fn placed(before: &Volume, script: &Script) -> Vec<Op> {
    let place = Placement::new(before.area, script.turn, before.area.min + script.shift);
    let mut ops = script.ops.clone();
    for op in &mut ops {
        match op {
            Op::Use { at, .. } | Op::Insert { at, .. } | Op::Take { at, .. } => *at = place.pos(*at),
            Op::Summon { pos, .. } => *pos = place.point(*pos),
            Op::Remove { area } => *area = place.area_of(*area),
            _ => {}
        }
    }
    ops
}

/// How two versions of a design, of which one lacks blocks or has others, first differ in a run of
/// `ops`, in the first one's positions.
pub fn differs(data: &Arc<GameData>, before: &Volume, after: &Volume, script: &Script) -> Result<Option<String>> {
    let clock = Clock::long();
    let mut p = pair(data, before, after, script)?;
    match p.all(data) {
        Some(why) => Ok(Some(why)),
        None => p.run(data, &placed(before, script), &clock, &AtomicBool::new(false)),
    }
}

/// How the machine does otherwise as `after` in one of the scripts, if it does.
pub fn same(m: &Machine, after: &Volume, scripts: &[Script]) -> Result<Option<String>> {
    let next = Mutex::new(scripts.iter());
    let (other, stop) = (Mutex::new(None), AtomicBool::new(false));
    let (data, before, clock) = (m.data, m.design, &m.clock);
    let work = || -> Result<()> {
        loop {
            let Some(script) = next.lock().expect("no thread stopped").next() else { return Ok(()) };
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            clock.go_on()?;
            let mut p = pair(data, before, after, script)?;
            let why = match p.all(data) {
                Some(why) => Some(why),
                None => p.run(data, &placed(before, script), clock, &stop)?,
            };
            if let Some(why) = why {
                stop.store(true, Ordering::Relaxed);
                other.lock().expect("no thread stopped").get_or_insert(why);
            }
        }
    };
    std::thread::scope(|s| {
        let running: Vec<_> = (0..THREADS.min(scripts.len())).map(|_| s.spawn(work)).collect();
        running.into_iter().map(|r| r.join().expect("a run of the machine")).collect::<Result<Vec<()>>>()
    })?;
    Ok(other.into_inner().expect("no thread stopped"))
}

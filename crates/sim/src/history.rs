//! A record of changes and what led to them, the same for the simulator and the real game, and
//! where two such records first part.
//!
//! Two steps are the same when they, and everything that led to them, are the same. So the first
//! step of a chain that the other record lacks is where that chain left what both did.

use crate::causes::{What, describe};
use crate::{Change, Phase, Sim, Step, Via};
use rdk_core::Pos;
use serde::Serialize;
use std::collections::HashMap;
use std::fmt;

/// How many of the steps both sides share a report shows: a clock's reach back through every cycle.
const SHOWN: usize = 3;

/// A step and the one that led to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Linked {
    #[serde(flatten)]
    pub step: Step,
    /// Its place in [`History::steps`], always before this one's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<u32>,
}

/// A block change that was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Made {
    pub tick: u64,
    pub phase: Phase,
    pub pos: Pos,
    pub from: String,
    pub to: String,
    /// The step that made it, in [`History::steps`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
}

/// Block changes in the order they were made, and the steps that led to them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct History {
    pub steps: Vec<Linked>,
    pub changes: Vec<Made>,
    /// The tick the record breaks off in: nothing from it on can be compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<u64>,
}

impl fmt::Display for Made {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let p = self.pos;
        let (tick, phase) = (self.tick, self.phase.name());
        write!(f, "tick {tick} {phase} at {} {} {}: {} -> {}", p.x, p.y, p.z, self.from, self.to)
    }
}

impl Made {
    fn same(&self, o: &Made) -> bool {
        (self.tick, self.phase, self.pos, &self.from, &self.to) == (o.tick, o.phase, o.pos, &o.from, &o.to)
    }

    fn same_but_when(&self, o: &Made) -> bool {
        (self.pos, &self.from, &self.to) == (o.pos, &o.from, &o.to)
    }
}

impl Sim {
    /// The recorded steps behind `changes`, with the scheduled ticks and block events in the
    /// watched areas that came to nothing. Needs [`Sim::trace_causes`].
    pub fn history(&self, changes: &[Change]) -> History {
        // Steps let go of keep their numbers, and what they led to starts a chain.
        let place = |id: Option<u32>| {
            let i = id?.checked_sub(self.forgotten)? as usize;
            (i < self.nodes.len()).then_some(i)
        };
        let mut keep = vec![false; self.nodes.len()];
        for i in changes.iter().filter_map(|c| place(c.cause)) {
            keep[i] = true;
        }
        for (i, n) in self.nodes.iter().enumerate().rev() {
            let queued = matches!(n.what, What::Ticked { .. } | What::FluidTicked | What::Event { .. });
            if queued && n.dimension == self.dimension() && self.watch.iter().any(|a| a.contains(n.pos)) {
                keep[i] = true;
            }
            // A step is always recorded after its parent.
            if let (true, Some(p)) = (keep[i], place(n.parent)) {
                keep[p] = true;
            }
        }
        let mut at = vec![0; self.nodes.len()];
        let mut steps = Vec::new();
        for (i, n) in self.nodes.iter().enumerate().filter(|(i, _)| keep[*i]) {
            at[i] = steps.len() as u32;
            steps.push(Linked { step: self.step(n), parent: place(n.parent).map(|p| at[p]) });
        }
        let name = |s| self.p.data.name(s).trim_start_matches("minecraft:").to_string();
        let changes = changes
            .iter()
            .map(|c| Made {
                tick: c.tick,
                phase: c.phase,
                pos: c.pos,
                from: name(c.from),
                to: name(c.to),
                step: place(c.cause).map(|i| at[i]),
            })
            .collect();
        History { steps, changes, cut: None }
    }
}

impl History {
    /// The chain of causes of step `id`, from it back to where the chain started.
    pub fn chain(&self, id: u32) -> Vec<Step> {
        self.links(Some(id)).map(|i| self.steps[i].step.clone()).collect()
    }

    fn links(&self, id: Option<u32>) -> impl Iterator<Item = usize> + '_ {
        let at = |i: u32| ((i as usize) < self.steps.len()).then_some(i as usize);
        std::iter::successors(id.and_then(at), move |i| self.steps[*i].parent.and_then(at))
    }

    /// Why the block at `pos` last changed, at or before game tick `tick` (any time if `None`).
    pub fn why_changed(&self, pos: Pos, tick: Option<u64>) -> Option<Vec<Step>> {
        let made = self.changes.iter().rev().find(|c| c.pos == pos && tick.is_none_or(|t| c.tick <= t))?;
        Some(made.step.map(|i| self.chain(i)).unwrap_or_default())
    }

    /// The same record with every place moved by `-by`.
    pub fn relative_to(mut self, by: Pos) -> History {
        self.steps.iter_mut().for_each(|s| s.step.pos = s.step.pos - by);
        self.changes.iter_mut().for_each(|c| c.pos = c.pos - by);
        self
    }
}

/// Where a step stands on the other side when it is not the same there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Elsewhere {
    pub step: Step,
    /// Whether the same thing led to it on both sides, so that only it came apart.
    pub same_cause: bool,
}

/// One side of a [`Split`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Side {
    pub change: Made,
    /// Where the other side makes this change too, when it does so later in its record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also: Option<Made>,
    /// The steps only this side has, latest first; the last is where it left what both did.
    pub apart: Vec<Step>,
    /// What led up to that on both sides, latest first.
    pub shared: Vec<Step>,
    /// The other side's nearest to the last of `apart`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearest: Option<Elsewhere>,
}

/// Where two records first part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Split {
    /// The first change that is not the same on both sides, counted from 0.
    pub index: usize,
    /// Both sides make the change, but something else led to it.
    pub same_change: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sim: Option<Side>,
}

/// A step's identity: what it was, and the identity of what led to it.
type Key<'a> = (Option<u32>, u64, Phase, Pos, &'a str, Via, Option<Via>);

/// How a step looks to the steps it led to: its identity, and how it was itself reached if it is
/// passed over.
#[derive(Clone, Copy)]
struct Seen {
    id: Option<u32>,
    passed: Option<Via>,
}

/// Gives every step the same number on both sides exactly when it is the same step.
///
/// The two sides do not tell players, commands and the game's own work alike, so those steps are
/// passed over: what they led to counts as led to by whatever came before them.
fn identify<'a>(h: &'a History, ids: &mut HashMap<Key<'a>, u32>) -> Vec<Seen> {
    let mut out: Vec<Seen> = Vec::with_capacity(h.steps.len());
    for l in &h.steps {
        let s = &l.step;
        let up = l.parent.and_then(|p| out.get(p as usize)).copied().unwrap_or(Seen { id: None, passed: None });
        if matches!(s.via, Via::Player | Via::Command | Via::Work) {
            let passed = if up.id.is_none() { Some(Via::Action) } else { s.after.or(up.passed) };
            out.push(Seen { id: up.id, passed });
            continue;
        }
        let (mut via, mut after) = (s.via, s.after);
        if let Some(passed) = up.passed {
            match via {
                Via::Direct => via = passed,
                Via::Scheduled | Via::Queued | Via::BlockEntity | Via::Entity if after.is_none() && up.id.is_some() => {
                    after = Some(passed);
                }
                _ => {}
            }
        }
        // How a start is told is up to the side too.
        if up.id.is_none() && matches!(via, Via::Direct | Via::Game) {
            via = Via::Action;
        }
        let next = ids.len() as u32;
        let id = *ids.entry((up.id, s.tick, s.phase, s.pos, &s.what, via, after)).or_insert(next);
        out.push(Seen { id: Some(id), passed: None });
    }
    out
}

/// The first place the simulator's record parts from the game's: at a change only one of them
/// makes there, or at one both make for different reasons. Records are compared up to the tick
/// either breaks off in.
pub fn split(game: &History, sim: &History) -> Option<Split> {
    let mut ids = HashMap::new();
    let (g, s) = (identify(game, &mut ids), identify(sim, &mut ids));
    let end = game.cut.into_iter().chain(sim.cut).min().unwrap_or(u64::MAX);
    let within = |h: &History| h.changes.iter().take_while(|c| c.tick < end).count();
    let (gn, sn) = (within(game), within(sim));
    let id = |seen: &[Seen], c: &Made| c.step.and_then(|i| seen.get(i as usize)).and_then(|s| s.id);
    let (mut index, mut same_change) = (0, false);
    while index < gn.max(sn) {
        let (a, b) = (game.changes[..gn].get(index), sim.changes[..sn].get(index));
        same_change = matches!((a, b), (Some(a), Some(b)) if a.same(b));
        if !same_change || id(&g, a?) != id(&s, b?) {
            break;
        }
        index += 1;
    }
    if index >= gn.max(sn) {
        return None;
    }
    Some(Split {
        index,
        same_change,
        game: side((game, &g, gn), (sim, &s, sn), index),
        sim: side((sim, &s, sn), (game, &g, gn), index),
    })
}

/// What `index` is on one side, against the `other`.
fn side(
    (h, seen, n): (&History, &[Seen], usize),
    (other, theirs, other_n): (&History, &[Seen], usize),
    index: usize,
) -> Option<Side> {
    let change = h.changes[..n].get(index)?;
    let at: HashMap<u32, usize> = theirs.iter().enumerate().rev().filter_map(|(i, s)| Some((s.id?, i))).collect();
    let chain: Vec<usize> = h.links(change.step).collect();
    let common = chain.iter().position(|i| seen[*i].id.is_some_and(|id| at.contains_key(&id))).unwrap_or(chain.len());
    // A player or command at the start has nothing on the other side to be compared with.
    let is_known = |i: &usize| !matches!(h.steps[*i].step.via, Via::Player | Via::Command | Via::Work);
    let first = chain[..common].iter().rposition(is_known);
    let cut = first.map_or(0, |i| i + 1);
    let steps = |l: &[usize]| l.iter().map(|i| h.steps[*i].step.clone()).collect::<Vec<_>>();
    let nearest = first.and_then(|i| {
        let i = chain[i];
        let want = &h.steps[i].step;
        let cause = |h: &History, seen: &[Seen], i: usize| h.steps[i].parent.and_then(|p| seen[p as usize].id);
        let from = cause(h, seen, i);
        let alike = |s: &Step| s.pos == want.pos && s.what == want.what;
        (0..other.steps.len())
            .filter(|&j| alike(&other.steps[j].step))
            .map(|j| (cause(other, theirs, j) == from, j))
            .min_by_key(|&(same, j)| (!same, other.steps[j].step.tick.abs_diff(want.tick)))
            .map(|(same_cause, j)| Elsewhere { step: other.steps[j].step.clone(), same_cause })
    });
    Some(Side {
        change: change.clone(),
        also: other.changes[..other_n].iter().skip(index).find(|c| c.same_but_when(change)).cloned(),
        apart: steps(&chain[..cut]),
        shared: steps(&chain[cut..]),
        nearest,
    })
}

impl Split {
    /// The first step that only one side took, by when it was taken, and whether that is the game.
    pub fn first(&self) -> Option<(bool, &Step)> {
        let last = |s: &'_ Option<Side>, game| Some((game, s.as_ref()?.apart.last()?.clone()));
        let (g, s) = (last(&self.game, true), last(&self.sim, false));
        // What is done between ticks comes after the tick it is counted with.
        let when = |s: &Step| (s.tick, s.phase == Phase::Action, s.phase as u8);
        let game = match (&g, &s) {
            (Some((_, a)), Some((_, b))) => when(a) <= when(b),
            (a, _) => a.is_some(),
        };
        let side = if game { &self.game } else { &self.sim };
        side.as_ref()?.apart.last().map(|s| (game, s))
    }
}

impl fmt::Display for Split {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let why = if self.same_change { ", which both make for different reasons" } else { "" };
        writeln!(f, "the causes part at change {}{why}", self.index)?;
        if let Some((game, step)) = self.first() {
            writeln!(f, "first only in the {}: {step}", if game { "game" } else { "simulator" })?;
        }
        for (name, other, side) in [("game", "simulator", &self.game), ("simulator", "game", &self.sim)] {
            let Some(s) = side else {
                writeln!(f, "{name}: nothing more")?;
                continue;
            };
            writeln!(f, "{name}: {}", s.change)?;
            if !self.same_change {
                match &s.also {
                    Some(c) => writeln!(f, "  the {other} makes it at tick {} {}", c.tick, c.phase.name())?,
                    None => writeln!(f, "  the {other} does not make it")?,
                }
            }
            if s.apart.is_empty() && s.shared.is_empty() {
                writeln!(f, "  no cause is recorded")?;
            }
            let mut chain = s.apart.clone();
            chain.extend(s.shared.iter().take(SHOWN).cloned());
            for (i, line) in describe(&chain).lines().enumerate() {
                let mark = if i < s.apart.len() { "only here" } else { "both     " };
                writeln!(f, "  {mark} {line}")?;
            }
            if s.shared.len() > SHOWN {
                writeln!(f, "  both      and {} steps before", s.shared.len() - SHOWN)?;
            }
            if let Some(n) = &s.nearest {
                let cause = if n.same_cause { "from the same cause" } else { "from another cause" };
                writeln!(f, "  nearest in the {other}, {cause}: {}", n.step)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tick: u64, phase: Phase, x: i32, what: &str, via: Via, parent: Option<u32>) -> Linked {
        let after = matches!(via, Via::Scheduled | Via::Queued).then_some(Via::Neighbor);
        let pos = Pos::new(x, 0, 0);
        Linked { step: Step { tick, phase, pos, what: what.into(), via, after, start: None, dimension: None }, parent }
    }

    fn made(tick: u64, phase: Phase, x: i32, step: u32) -> Made {
        let pos = Pos::new(x, 0, 0);
        Made { tick, phase, pos, from: "off".into(), to: "on".into(), step: Some(step) }
    }

    /// A lever, a repeater it wakes, and a lamp the repeater lights `delay` ticks later.
    fn lever(delay: u64) -> History {
        let (a, t) = (Phase::Action, Phase::BlockTick);
        History {
            steps: vec![
                step(0, a, 0, "off -> on", Via::Action, None),
                step(delay, t, 1, "scheduled tick of repeater", Via::Scheduled, Some(0)),
                step(delay, t, 1, "off -> on", Via::Direct, Some(1)),
                step(delay, t, 2, "off -> on", Via::Neighbor, Some(2)),
            ],
            changes: vec![made(0, a, 0, 0), made(delay, t, 1, 2), made(delay, t, 2, 3)],
            cut: None,
        }
    }

    #[test]
    fn equal_records_do_not_part() {
        assert_eq!(split(&lever(2), &lever(2)), None);
        assert_eq!(split(&History::default(), &History::default()), None);
    }

    #[test]
    fn a_split_names_the_first_step_that_differs_and_not_the_change_it_led_to() {
        let s = split(&lever(2), &lever(4)).unwrap();
        assert_eq!((s.index, s.same_change), (1, false));
        let (game, first) = s.first().unwrap();
        assert!(game, "the game's tick comes first");
        assert_eq!((first.tick, first.what.as_str()), (2, "scheduled tick of repeater"));
        let g = s.game.as_ref().unwrap();
        assert_eq!((g.apart.len(), g.shared.len()), (2, 1));
        assert_eq!(g.shared[0].via, Via::Action);
        let near = g.nearest.as_ref().unwrap();
        assert_eq!((near.step.tick, near.same_cause), (4, true));
        assert_eq!(g.also.as_ref().unwrap().tick, 4);
        let text = s.to_string();
        assert!(
            text.contains("first only in the game: tick 2 block_tick at 1 0 0: scheduled tick of repeater"),
            "{text}"
        );
    }

    #[test]
    fn the_same_change_for_another_reason_is_a_split() {
        let mut sim = lever(2);
        sim.steps[3].step.via = Via::Shape;
        let s = split(&lever(2), &sim).unwrap();
        assert_eq!((s.index, s.same_change), (2, true));
        assert_eq!(s.sim.unwrap().apart.len(), 1);
        // A different start makes every step after it different, however alike they look.
        let mut sim = lever(2);
        sim.steps[0].step.pos = Pos::new(9, 0, 0);
        assert_eq!(split(&lever(2), &sim).unwrap().index, 0);
    }

    #[test]
    fn a_change_one_side_lacks_is_a_split() {
        let mut sim = lever(2);
        sim.changes.pop();
        let s = split(&lever(2), &sim).unwrap();
        assert_eq!((s.index, s.sim.is_none()), (2, true));
        let g = s.game.as_ref().unwrap();
        assert!(g.apart.is_empty() && g.also.is_none(), "the step is there, only the change is not: {g:?}");
        // Unless that side's record broke off before it.
        sim.cut = Some(2);
        assert_eq!(split(&lever(2), &sim), None);
    }

    #[test]
    fn players_and_commands_count_as_actions() {
        let mut game = lever(2);
        game.steps.insert(0, step(0, Phase::Action, 0, "a player clicks", Via::Player, None));
        for l in &mut game.steps[1..] {
            l.parent = Some(l.parent.map_or(0, |p| p + 1));
        }
        game.steps[1].step.via = Via::Direct;
        game.changes.iter_mut().for_each(|c| c.step = c.step.map(|i| i + 1));
        assert_eq!(split(&game, &lever(2)), None);
        // A command block's command stands between its tick and what it changes.
        let sim = |via, after| History {
            steps: vec![
                step(1, Phase::BlockTick, 0, "scheduled tick of command_block", Via::Scheduled, None),
                Linked { step: Step { after, ..step(1, Phase::BlockTick, 1, "x", via, None).step }, parent: Some(0) },
            ],
            changes: vec![made(1, Phase::BlockTick, 1, 1)],
            cut: None,
        };
        let mut game = sim(Via::Direct, None);
        game.steps.insert(1, step(1, Phase::BlockTick, 0, "/setblock", Via::Command, Some(0)));
        game.steps[2].parent = Some(1);
        game.changes[0].step = Some(2);
        assert_eq!(split(&game, &sim(Via::Direct, None)), None);
        assert!(split(&game, &sim(Via::Neighbor, None)).is_some());
    }

    #[test]
    fn a_chain_is_found_by_place_and_time() {
        let h = lever(2);
        let why = h.why_changed(Pos::new(2, 0, 0), None).unwrap();
        assert_eq!(why.iter().map(|s| s.pos.x).collect::<Vec<_>>(), [2, 1, 1, 0]);
        assert_eq!(h.why_changed(Pos::new(2, 0, 0), Some(1)), None);
        assert_eq!(h.relative_to(Pos::new(1, 0, 0)).changes[0].pos, Pos::new(-1, 0, 0));
    }
}

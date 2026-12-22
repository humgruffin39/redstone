//! The same steps on both sides, and how what they led to differs.

use crate::{Done, Event, Mismatch, Op, Setup, Start, World, compare, slots_of};
use anyhow::{Context, Result};
use rdk_core::{Difference, Pos, Volume, diff};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// What a list of operations led to on one side.
#[derive(Clone, Debug)]
pub struct Replay {
    /// When it started, for the other side to start alike.
    pub start: Start,
    /// The entity ids the game gave to what was summoned, for the simulator to give out too.
    pub ids: VecDeque<u64>,
    pub done: Vec<Done>,
    pub events: Vec<Event>,
    /// The area of the setup at the end.
    pub end: Volume,
    pub notes: Vec<String>,
}

/// Starts the world as `setup` says and does everything in `ops`.
pub fn replay<'a>(w: &mut World, setup: &Setup, ops: impl IntoIterator<Item = &'a Op>) -> Result<Replay> {
    w.reset(setup)?;
    let start = *w.starts.last().context("the world did not start")?;
    let mut done = Vec::new();
    for (i, op) in ops.into_iter().enumerate() {
        done.push(w.run(op).with_context(|| format!("step {i}"))?);
    }
    Ok(Replay {
        start,
        ids: w.ids.clone(),
        done,
        events: w.changes()?,
        end: w.volume(setup.area)?,
        notes: w.take_notes(),
    })
}

/// How the game's run and the simulator's differ.
#[derive(Clone, Debug, Default)]
pub struct Disagreement {
    /// Where the block changes first part.
    pub changes: Option<Mismatch>,
    /// The steps that came to something else, by number: the game's result, then the simulator's.
    pub steps: Vec<(usize, Done, Done)>,
    /// Blocks that differ at the end, the game's as expected.
    pub blocks: Vec<Difference>,
    /// Containers whose items differ at the end: the game's, then the simulator's.
    pub items: Vec<(Pos, String, String)>,
    /// How many entities of a type there are at the end where that differs, the game's first.
    pub entities: Vec<(String, usize, usize)>,
}

impl Disagreement {
    pub fn between(game: &Replay, sim: &Replay) -> Disagreement {
        let differs = |g: &Done, s: &Done| g.ticks != s.ticks || g.failed != s.failed;
        let steps = game.done.iter().zip(&sim.done).enumerate();
        let held = |v: &Volume, p: &Pos| {
            let slots = v.block_entities.get(p).map(slots_of).unwrap_or_default();
            slots.iter().map(|s| format!("[{}] {} {}", s.slot, s.count, s.item)).collect::<Vec<_>>().join(", ")
        };
        let places: BTreeSet<Pos> =
            game.end.block_entities.keys().chain(sim.end.block_entities.keys()).copied().collect();
        let count = |v: &Volume| {
            let mut n: BTreeMap<String, usize> = BTreeMap::new();
            v.entities.iter().for_each(|e| *n.entry(e.id.clone()).or_default() += 1);
            n
        };
        let (g, s) = (count(&game.end), count(&sim.end));
        let kinds: BTreeSet<&String> = g.keys().chain(s.keys()).collect();
        Disagreement {
            changes: compare(&game.events, &sim.events),
            steps: steps.filter(|(_, (g, s))| differs(g, s)).map(|(i, (g, s))| (i, g.clone(), s.clone())).collect(),
            blocks: diff(&game.end, &sim.end, &[]),
            items: places
                .into_iter()
                .map(|p| (p, held(&game.end, &p), held(&sim.end, &p)))
                .filter(|(_, g, s)| g != s)
                .collect(),
            entities: kinds
                .into_iter()
                .map(|k| (k.clone(), g.get(k).copied().unwrap_or(0), s.get(k).copied().unwrap_or(0)))
                .filter(|(_, g, s)| g != s)
                .collect(),
        }
    }

    pub fn none(&self) -> bool {
        self.changes.is_none()
            && self.steps.is_empty()
            && self.blocks.is_empty()
            && self.items.is_empty()
            && self.entities.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_data;

    fn run(delay: u8, seed: u64) -> Replay {
        let ops: Vec<Op> = serde_json::from_str(&format!(
            r#"[{{"do":"build","at":[0,60,0],"legend":{{"S":"stone","b":"stone_button[face=floor]","r":"repeater[facing=west,delay={delay}]","w":"redstone_wire","D":"dropper[facing=up]"}},
                  "layers":[["SSSS"],["bwrD"]]}},
                {{"do":"insert","at":[3,61,0],"item":"stone","count":3}},
                {{"do":"use","at":[0,61,0]}},
                {{"do":"until","check":{{"at":[3,61,0],"is":"dropper[triggered=true]"}},"max":20}},
                {{"do":"tick","n":10}}]"#
        ))
        .unwrap();
        let setup = Setup { origin: Pos::ZERO, ..Setup::new((-3, 58, -3), (6, 66, 3)) };
        replay(&mut World::sim(game_data("josanism").unwrap(), seed, Vec::new()), &setup, &ops).unwrap()
    }

    #[test]
    fn the_same_steps_agree_with_themselves() {
        let d = Disagreement::between(&run(2, 1), &run(2, 1));
        assert!(d.none(), "{d:?}");
    }

    /// `RepeaterBlock.getDelay` is twice the `delay` property.
    #[test]
    fn a_slower_repeater_is_told_in_the_steps_and_the_changes() {
        let (game, sim) = (run(1, 1), run(3, 1));
        let d = Disagreement::between(&game, &sim);
        assert!(d.changes.is_some());
        let step = d.steps.iter().find(|(i, ..)| *i == 3).expect("the wait differs");
        assert_eq!((step.1.ticks, step.2.ticks), (2, 6));
        assert!(d.blocks.iter().any(|b| b.pos == Pos::new(2, 61, 0)));
    }
}

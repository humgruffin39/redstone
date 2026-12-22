//! The same steps on both sides, and how what they led to differs.

use crate::world::within_height;
use crate::{Done, Event, Mismatch, Op, Setup, Start, World, compare, slots_of};
use anyhow::{Context, Result};
use rdk_core::{Area, Difference, Pos, Volume, diff};
use rdk_sim::Dimension;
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
    /// The changes and the end in the other dimensions of a world that has them.
    pub elsewhere: Vec<(Dimension, Vec<Event>, Volume)>,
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
    let mut elsewhere = Vec::new();
    for d in w.dimensions().to_vec() {
        if d != setup.dimension {
            w.go(d)?;
            let o = setup.origin;
            let area = within_height(Area::new(setup.area.min + o, setup.area.max + o), d);
            let end = area.map(|a| w.volume(Area::new(a.min - o, a.max - o))).transpose()?;
            elsewhere.push((d, w.changes()?, end.unwrap_or_else(|| Volume::new(Area::point(setup.area.min)))));
        }
    }
    // The order the dimensions tick in is no difference between the two sides' ends.
    elsewhere.sort_by_key(|(d, ..)| d.id());
    w.go(setup.dimension)?;
    Ok(Replay {
        start,
        ids: w.ids.clone(),
        done,
        events: w.changes()?,
        end: w.volume(setup.area)?,
        elsewhere,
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
    /// The same for each other dimension of a world that has them, without the steps.
    pub elsewhere: Vec<(Dimension, Disagreement)>,
}

impl Disagreement {
    pub fn between(game: &Replay, sim: &Replay) -> Disagreement {
        let differs = |g: &Done, s: &Done| g.ticks != s.ticks || g.failed != s.failed;
        let steps = game.done.iter().zip(&sim.done).enumerate();
        let mut d = Disagreement::left((&game.events, &game.end), (&sim.events, &sim.end));
        d.steps = steps.filter(|(_, (g, s))| differs(g, s)).map(|(i, (g, s))| (i, g.clone(), s.clone())).collect();
        let others = game.elsewhere.iter().zip(&sim.elsewhere);
        d.elsewhere = others.map(|((d, ge, gv), (_, se, sv))| (*d, Disagreement::left((ge, gv), (se, sv)))).collect();
        d
    }

    /// How the changes and the ends of one dimension differ.
    fn left(game: (&[Event], &Volume), sim: (&[Event], &Volume)) -> Disagreement {
        let held = |v: &Volume, p: &Pos| {
            let slots = v.block_entities.get(p).map(slots_of).unwrap_or_default();
            slots.iter().map(|s| format!("[{}] {} {}", s.slot, s.count, s.item)).collect::<Vec<_>>().join(", ")
        };
        let places: BTreeSet<Pos> = game.1.block_entities.keys().chain(sim.1.block_entities.keys()).copied().collect();
        let count = |v: &Volume| {
            let mut n: BTreeMap<String, usize> = BTreeMap::new();
            v.entities.iter().for_each(|e| *n.entry(e.id.clone()).or_default() += 1);
            n
        };
        let (g, s) = (count(game.1), count(sim.1));
        let kinds: BTreeSet<&String> = g.keys().chain(s.keys()).collect();
        Disagreement {
            changes: compare(game.0, sim.0),
            steps: Vec::new(),
            blocks: diff(game.1, sim.1, &[]),
            items: places
                .into_iter()
                .map(|p| (p, held(game.1, &p), held(sim.1, &p)))
                .filter(|(_, g, s)| g != s)
                .collect(),
            entities: kinds
                .into_iter()
                .map(|k| (k.clone(), g.get(k).copied().unwrap_or(0), s.get(k).copied().unwrap_or(0)))
                .filter(|(_, g, s)| g != s)
                .collect(),
            elsewhere: Vec::new(),
        }
    }

    pub fn none(&self) -> bool {
        self.changes.is_none()
            && self.steps.is_empty()
            && self.blocks.is_empty()
            && self.items.is_empty()
            && self.entities.is_empty()
            && self.elsewhere.iter().all(|(_, d)| d.none())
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

    /// An item thrown into a Nether portal shows in the other dimension's part.
    #[test]
    fn what_goes_through_a_portal_is_compared_there() {
        let run = |count: u32| {
            let portal = r#"{"do":"build","at":[-1,60,0],"strict":true,"legend":{"o":"obsidian","p":"nether_portal[axis=x]"},
                "layers":[["oooo"],["oppo"],["oppo"],["oppo"],["oooo"]]}"#;
            let chest = r#"{"do":"set","at":[5,60,0],"state":"chest"}"#;
            let item = format!(
                r#"{{"do":"summon","entity":"item","pos":[1.0,61.0,0.5],"nbt":"{{Item:{{id:\"minecraft:stone\",count:{count}}}}}"}}"#
            );
            let op = |s: &str| serde_json::from_str::<Op>(s).unwrap();
            let ops = [
                op(portal),
                Op::Enter(Dimension::TheNether),
                op(portal),
                op(chest),
                Op::Enter(Dimension::Overworld),
                op(&item),
                Op::Tick { n: 5 },
            ];
            let setup = Setup { origin: Pos::ZERO, levels: true, ..Setup::new((-3, 58, -3), (6, 66, 3)) };
            replay(&mut World::sim(game_data("josanism").unwrap(), 1, Vec::new()), &setup, &ops).unwrap()
        };
        let one = run(1);
        assert!(one.end.entities.is_empty());
        let [(end, ..), (nether, events, left)] = &one.elsewhere[..] else { panic!("{:?}", one.elsewhere) };
        assert_eq!((*end, *nether), (Dimension::TheEnd, Dimension::TheNether));
        assert_eq!(left.entities.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["item"]);
        assert!(events.iter().any(|e| e.6.starts_with("chest")));
        assert!(Disagreement::between(&one, &run(1)).none());
        let mut gone = one.clone();
        gone.elsewhere[1].2.entities.clear();
        let d = Disagreement::between(&one, &gone);
        assert!(!d.none());
        assert_eq!(d.elsewhere[1].1.entities, [("item".to_string(), 1, 0)]);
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

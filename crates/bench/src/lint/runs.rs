//! Short runs of the design: at rest, and each lever and button used once.

use super::Machine;
use crate::{World, slots_of};
use anyhow::Result;
use rdk_core::data::{GameData, StateId};
use rdk_core::{Dir, Pos, Volume};
use rdk_sim::Change;
use rdk_sim::blocks::Kind;
use std::collections::BTreeMap;

/// How long a design gets to come to rest, and how long nothing may change until it counts as so.
const SETTLE: u32 = 200;
pub const QUIET: u32 = 60;
/// The longest run after an input.
pub const LONGEST: u32 = 1200;
/// Inputs used, and the most blocks and entities of a design that is run.
const INPUTS: usize = 8;
const BLOCKS: usize = 8000;
const ENTITIES: usize = 100;

pub struct Input {
    pub at: Pos,
    pub state: StateId,
    pub kind: Kind,
}

/// What came of using one input.
pub struct Run {
    /// Which of [`Runs::inputs`].
    pub input: usize,
    /// Ticks count from the click on, and positions are the design's.
    pub changes: Vec<Change>,
    /// The world at rest after each click.
    pub rests: Vec<World<'static>>,
}

impl Run {
    pub fn end(&self) -> &World<'static> {
        self.rests.last().expect("at least one click")
    }
}

pub struct Runs {
    /// The design at rest.
    pub rest: World<'static>,
    pub inputs: Vec<Input>,
    /// One for each input after which the design came to rest again.
    pub each: Vec<Run>,
}

/// Runs until nothing has changed for [`QUIET`] ticks; what changed, or `None` if that takes longer
/// than `most`.
pub fn until_quiet(m: &Machine, w: &mut World, most: u32) -> Result<Option<Vec<Change>>> {
    let o = w.origin();
    let sim = w.simulator_mut().expect("a simulated world");
    let (start, mut quiet) = (sim.ticks_run(), 0);
    let mut all = Vec::new();
    let take = |sim: &mut rdk_sim::Sim, all: &mut Vec<Change>| {
        let new = sim.take_changes();
        let any = !new.is_empty();
        all.extend(new.into_iter().map(|c| Change { pos: c.pos - o, tick: c.tick.saturating_sub(start), ..c }));
        any
    };
    take(sim, &mut all);
    for t in 0..most {
        if t % 20 == 0 {
            m.go_on()?;
        }
        sim.run(1);
        quiet = if take(sim, &mut all) { 0 } else { quiet + 1 };
        if quiet == QUIET {
            return Ok(Some(all));
        }
    }
    Ok(None)
}

pub fn click(w: &mut World, at: Pos) {
    let at = at + w.origin();
    w.simulator_mut().expect("a simulated world").use_block(at, Dir::North);
}

/// Clicks an input of a copy of `from` and waits for rest; a lever is turned back after that.
pub fn using(m: &Machine, from: &World, input: &Input) -> Result<Option<(Vec<Change>, Vec<World<'static>>)>> {
    let mut w = from.fork().expect("a simulated world");
    let (mut all, mut rests): (Vec<Change>, Vec<World<'static>>) = Default::default();
    for _ in 0..if input.kind == Kind::Lever { 2 } else { 1 } {
        click(&mut w, input.at);
        let began = all.last().map_or(0, |c| c.tick);
        let Some(new) = until_quiet(m, &mut w, LONGEST)? else { return Ok(None) };
        all.extend(new.into_iter().map(|c| Change { tick: c.tick + began, ..c }));
        rests.push(w.fork().expect("a simulated world"));
    }
    Ok(Some((all, rests)))
}

/// Why a design is not run.
pub fn too_much(m: &Machine) -> Option<String> {
    let (blocks, entities) = (m.design.count_solid(), m.design.entities.len());
    (blocks > BLOCKS || entities > ENTITIES).then(|| {
        format!("it has {blocks} blocks and {entities} entities; more than {BLOCKS} and {ENTITIES} are not run")
    })
}

/// Gives a design that was just pasted the time to come to rest.
pub fn settle(data: &GameData, design: &Volume, w: &mut World) -> Result<()> {
    let o = w.origin();
    let sim = w.simulator_mut().expect("a simulated world");
    // Pasted with power, a detector rail has no tick waiting to look for its cart, so it would keep
    // the power for good. The cart that is there turns it on again.
    for (p, s) in design.solid().filter(|(_, s)| s.short_name() == "detector_rail") {
        sim.put(p + o, data.id_of(&s.clone().with("powered", "false"))?);
    }
    sim.run(SETTLE.into());
    Ok(())
}

/// Nothing if the design never rests.
pub fn runs(m: &Machine) -> Result<Option<Runs>> {
    let mut rest = m.world.fork().expect("a simulated world");
    settle(m.data, m.design, &mut rest)?;
    if until_quiet(m, &mut rest, QUIET + SETTLE)?.is_none() {
        return Ok(None);
    }
    let sim = rest.simulator().expect("a simulated world");
    let mut inputs = Vec::new();
    for (at, _) in m.design.solid() {
        let state = sim.get(at + rest.origin());
        let kind = sim.kind(state);
        if matches!(kind, Kind::Lever | Kind::Button) {
            inputs.push(Input { at, state, kind });
        }
    }
    inputs.truncate(INPUTS);
    let mut each = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        if let Some((changes, rests)) = using(m, &rest, input)? {
            each.push(Run { input: i, changes, rests });
        }
    }
    Ok(Some(Runs { rest, inputs, each }))
}

/// How two worlds of the design at rest differ: the places of blocks, and of containers that hold
/// other numbers of items.
pub fn differ(m: &Machine, a: &World, b: &World) -> Vec<Pos> {
    let blocks = |w: &World| -> BTreeMap<Pos, StateId> {
        let o = w.origin();
        w.simulator().expect("a simulated world").blocks().map(|(p, s)| (p - o, s)).collect()
    };
    let (x, y) = (blocks(a), blocks(b));
    let mut out: Vec<Pos> = x.iter().filter(|(p, s)| y.get(p) != Some(s)).map(|(p, _)| *p).collect();
    out.extend(y.keys().filter(|p| !x.contains_key(p)));
    let held = |w: &World, p: Pos| -> BTreeMap<String, u32> {
        let tag = w.simulator().expect("a simulated world").block_entity_data(p + w.origin());
        let mut n = BTreeMap::new();
        tag.iter().flat_map(slots_of).for_each(|s| *n.entry(s.item).or_default() += s.count);
        n
    };
    out.extend(m.design.block_entities.keys().filter(|p| held(a, **p) != held(b, **p)));
    out.sort();
    out.dedup();
    out
}

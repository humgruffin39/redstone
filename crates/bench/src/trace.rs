//! Block changes as both sides record them, and where two records part ways.

use crate::short;
use anyhow::{Result, anyhow};
use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_sim::Phase;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// One block change: `[tick, phase, x, y, z, from, to]`, the tick counted from the case's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event(pub u64, pub String, pub i32, pub i32, pub i32, pub String, pub String);

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "tick {} {} ({}, {}, {}): {} -> {}", self.0, self.1, self.2, self.3, self.4, self.5, self.6)
    }
}

/// A simulated block change, placed from `origin`.
pub fn event_of(d: &GameData, c: &rdk_sim::Change, origin: Pos) -> Event {
    let p = c.pos - origin;
    Event(c.tick, c.phase.name().into(), p.x, p.y, p.z, short(d.name(c.from)), short(d.name(c.to)))
}

/// The bench's trace, placed from `origin`, its ticks counted from `base`.
pub fn events_of(trace: &Value, base: u64, origin: Pos) -> Result<Vec<Event>> {
    let mut events = Vec::new();
    for e in trace.as_array().ok_or_else(|| anyhow!("the trace is not a list"))? {
        let num = |i: usize| e[i].as_i64().ok_or_else(|| anyhow!("bad trace entry {e}"));
        let text = |i: usize| e[i].as_str().map(short).ok_or_else(|| anyhow!("bad trace entry {e}"));
        events.push(Event(
            (num(0)? as u64).saturating_sub(base),
            text(1)?,
            num(2)? as i32 - origin.x,
            num(3)? as i32 - origin.y,
            num(4)? as i32 - origin.z,
            text(5)?,
            text(6)?,
        ));
    }
    Ok(events)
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

impl Mismatch {
    /// Whether the traces part at a random tick. Where those land is drawn from generators the two
    /// sides do not share, so nothing after it can be compared: run it again without random ticks,
    /// and count that result apart, since it says nothing about what random ticks do.
    pub fn at_random_tick(&self) -> bool {
        [&self.game, &self.sim].into_iter().flatten().any(|e| e.1 == Phase::RandomTick.name())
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

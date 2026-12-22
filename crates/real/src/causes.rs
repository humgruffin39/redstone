//! What led to each block change in the real game, recorded by the bench mod and read into the same
//! [`History`] the simulator gives, so the two can be compared with [`rdk_sim::split`].

use crate::Server;
use anyhow::{Context, Result, anyhow, bail};
use rdk_core::Pos;
use rdk_sim::{Happening, History, Linked, Made, Phase, Start, Step, Via};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// It was asked for.
    Taken,
    /// The game ran more ticks than it was to record.
    Ticks,
    /// It held as many steps as it may.
    Limit,
}

/// What the real game recorded.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CauseRecord {
    /// Ticks count from where the recording started. One that ended early has [`History::cut`] set.
    pub history: History,
    pub ended: Ended,
    /// What the record cannot hold in this game, because of a mod or a hook that did not fit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
}

impl Server {
    /// Starts recording what leads to the block changes inside `areas`, for `ticks` game ticks and
    /// at most `limit` steps (the mod's own limit if `None`). It replaces a recording not yet taken.
    pub fn start_causes(&mut self, areas: &[[Pos; 2]], ticks: u64, limit: Option<u32>) -> Result<()> {
        let mut args = json!({ "areas": areas, "ticks": ticks.min(i32::MAX as u64) });
        if let Some(n) = limit {
            args["limit"] = n.min(i32::MAX as u32).into();
        }
        self.call("causes_start", args).map(drop)
    }

    /// Ends the recording and returns it.
    pub fn take_causes(&mut self) -> Result<CauseRecord> {
        read_causes(&self.call("causes_take", Value::Null)?)
    }
}

#[derive(Deserialize)]
struct Raw {
    from: u64,
    ended: Ended,
    ended_at: u64,
    names: Vec<String>,
    nodes: Vec<RawNode>,
    changes: Vec<RawChange>,
    gaps: Vec<String>,
}

/// `[parent, via, after, tick, phase, kind, x, y, z, a, b, n, m]`, names by their place in the list.
#[derive(Deserialize)]
struct RawNode(i64, i64, i64, u64, i64, i64, i32, i32, i32, i64, i64, i32, i32);

/// `[tick, phase, x, y, z, from, to, node]`.
#[derive(Deserialize)]
struct RawChange(u64, i64, i32, i32, i32, i64, i64, i64);

/// Reads the mod's reply to `causes_take`.
pub fn read_causes(reply: &Value) -> Result<CauseRecord> {
    let raw = Raw::deserialize(reply).context("bad causes from the server")?;
    let name = |i: i64| {
        let found = usize::try_from(i).ok().and_then(|i| raw.names.get(i));
        found.map(String::as_str).ok_or_else(|| anyhow!("the causes have no name {i}"))
    };
    let word = |i: i64| Ok::<_, anyhow::Error>(Value::String(name(i)?.to_string()));
    let via = |i: i64| Ok::<_, anyhow::Error>(serde_json::from_value::<Via>(word(i)?)?);
    let phase = |i: i64| Ok::<_, anyhow::Error>(serde_json::from_value::<Phase>(word(i)?)?);
    let tick = |t: u64| t.saturating_sub(raw.from);
    let short = |i: i64| Ok::<_, anyhow::Error>(name(i)?.trim_start_matches("minecraft:").to_string());

    let mut steps = Vec::with_capacity(raw.nodes.len());
    for (i, n) in raw.nodes.iter().enumerate() {
        let parent = u32::try_from(n.0).ok();
        if parent.is_some_and(|p| p as usize >= i) {
            bail!("step {i} of the causes comes before what led to it");
        }
        let what = match name(n.5)? {
            "change" => Happening::Change { from: name(n.9)?, to: name(n.10)? },
            "tick" => Happening::Tick { block: name(n.9)? },
            "fluid_tick" => Happening::FluidTick,
            "event" => Happening::Event { block: name(n.9)?, a: n.11, b: n.12 },
            "block_entity" => Happening::BlockEntityTick,
            "entity" => Happening::EntityTick { kind: name(n.9)? },
            "random_tick" => Happening::RandomTick { block: name(n.9)? },
            "weather" => Happening::Weather,
            "player" => Happening::Player { did: name(n.9)? },
            "command" => Happening::Command { text: name(n.9)? },
            "work" => Happening::Work { name: name(n.9)? },
            other => bail!("unknown kind of cause {other}"),
        };
        let (via, after, phase) = (via(n.1)?, (n.2 >= 0).then(|| via(n.2)).transpose()?, phase(n.4)?);
        let step = Step {
            tick: tick(n.3),
            phase,
            pos: Pos::new(n.6, n.7, n.8),
            what: what.to_string(),
            via,
            after: after.filter(|_| parent.is_some()),
            start: if parent.is_none() { Start::of(via, after, phase) } else { None },
            dimension: None,
        };
        steps.push(Linked { step, parent });
    }
    let mut changes = Vec::with_capacity(raw.changes.len());
    for c in &raw.changes {
        let step = u32::try_from(c.7).ok();
        if step.is_some_and(|s| s as usize >= steps.len()) {
            bail!("a change names step {} of {}", c.7, steps.len());
        }
        let pos = Pos::new(c.2, c.3, c.4);
        changes.push(Made { tick: tick(c.0), phase: phase(c.1)?, pos, from: short(c.5)?, to: short(c.6)?, step });
    }
    let cut = (raw.ended != Ended::Taken).then(|| tick(raw.ended_at));
    Ok(CauseRecord { history: History { steps, changes, cut }, ended: raw.ended, gaps: raw.gaps })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the mod sends for a lever a player clicks, a repeater it wakes and a command.
    fn reply() -> Value {
        json!({
            "from": 100, "ended": "taken", "ended_at": 104,
            "names": ["player", "action", "clicks", "direct", "change", "minecraft:lever[powered=false]",
                "minecraft:lever[powered=true]", "scheduled", "neighbor", "block_tick", "tick", "minecraft:repeater",
                "queued", "block_event", "event", "minecraft:piston", "command", "/say hi", "shape"],
            "nodes": [
                [-1, 0, -1, 100, 1, 0, 1, 2, 3, 2, -1, 0, 0],
                [0, 3, -1, 100, 1, 4, 1, 2, 3, 5, 6, 0, 0],
                [1, 7, 8, 102, 9, 10, 2, 2, 3, 11, -1, 0, 0],
                [2, 12, 18, 102, 13, 14, 3, 2, 3, 15, -1, 1, 5],
                [-1, 16, -1, 102, 1, 16, 0, 0, 0, 17, -1, 0, 0]
            ],
            "changes": [[100, 1, 1, 2, 3, 5, 6, 1]],
            "gaps": ["a gap"]
        })
    }

    #[test]
    fn a_reply_reads_as_the_simulator_s_steps() {
        let r = read_causes(&reply()).unwrap();
        assert_eq!((r.ended, r.history.cut, r.gaps.len()), (Ended::Taken, None, 1));
        let made = &r.history.changes[0];
        assert_eq!((made.tick, made.phase, made.to.as_str()), (0, Phase::Action, "lever[powered=true]"));
        let chain = r.history.chain(3);
        let what: Vec<&str> = chain.iter().map(|s| s.what.as_str()).collect();
        assert_eq!(
            what,
            [
                "block event 1 5 of piston",
                "scheduled tick of repeater",
                "lever[powered=false] -> lever[powered=true]",
                "a player clicks"
            ]
        );
        assert_eq!(
            chain.iter().map(|s| s.via).collect::<Vec<_>>(),
            [Via::Queued, Via::Scheduled, Via::Direct, Via::Player]
        );
        assert_eq!((chain[0].after, chain[1].after, chain[1].tick), (Some(Via::Shape), Some(Via::Neighbor), 2));
        assert_eq!(r.history.chain(4)[0].what, "/say hi");
    }

    /// A step nothing led to tells why, in the words of the simulator.
    #[test]
    fn the_start_of_a_chain_tells_why_it_is_one() {
        let starts = [
            ("player", "action", None),
            ("work", "direct", None),
            ("action", "", Some(Start::Outside)),
            ("game", "", Some(Start::Game)),
            ("neighbor", "", Some(Start::Outside)),
            ("scheduled", "action", Some(Start::Outside)),
            ("scheduled", "game", Some(Start::Game)),
            ("scheduled", "direct", Some(Start::Before)),
            ("entity", "direct", Some(Start::Before)),
        ];
        for (via, after, start) in starts {
            let mut v = reply();
            v["names"].as_array_mut().unwrap().extend([json!(via), json!(after), json!("work"), json!("raids")]);
            let after = if after.is_empty() { -1 } else { 20 };
            v["nodes"].as_array_mut().unwrap().push(json!([-1, 19, after, 102, 1, 21, 0, 0, 0, 22, -1, 0, 0]));
            let r = read_causes(&v).unwrap();
            let step = &r.history.chain(5)[0];
            assert_eq!((step.start, step.after), (start, None), "{via} {after}");
            assert_eq!(step.what, "the game's own work: raids");
        }
    }

    #[test]
    fn a_record_that_ended_early_says_where() {
        let mut v = reply();
        v["ended"] = "limit".into();
        let r = read_causes(&v).unwrap();
        assert_eq!((r.ended, r.history.cut), (Ended::Limit, Some(4)));
    }

    #[test]
    fn a_reply_that_does_not_hold_together_is_refused() {
        for (at, bad) in
            [("/nodes/1/0", json!(1)), ("/nodes/0/1", json!(99)), ("/changes/0/7", json!(9)), ("/nodes/0/5", json!(1))]
        {
            let mut v = reply();
            *v.pointer_mut(at).unwrap() = bad;
            assert!(read_causes(&v).is_err(), "{at}");
        }
    }
}

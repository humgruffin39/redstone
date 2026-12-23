//! Pistons, dispensers and droppers take power from beside the block above them, but hear of it only
//! when a block next to them is updated.

use super::runs::Runs;
use super::{Finding, Machine, Rule, place};
use crate::World;
use anyhow::Result;
use rdk_core::Pos;
use std::collections::BTreeSet;

pub fn look(m: &Machine, runs: &Runs) -> Result<Vec<Finding>> {
    let hears =
        |s: &rdk_core::BlockState| matches!(s.short_name(), "piston" | "sticky_piston" | "dispenser" | "dropper");
    let parts: Vec<Pos> = m.design.solid().filter(|(_, s)| hears(s)).map(|(p, _)| p).collect();
    let stale = |w: &World| -> BTreeSet<Pos> {
        let mut w = w.fork().expect("a simulated world");
        let o = w.origin();
        let sim = w.simulator_mut().expect("a simulated world");
        parts.iter().filter(|p| sim.out_of_step(**p + o)).copied().collect()
    };
    let before = stale(&runs.rest);
    for (run, end) in runs.each.iter().flat_map(|r| r.rests.iter().map(move |w| (r, w))) {
        let acts = |p: &Pos| {
            let mut w = end.fork().expect("a simulated world");
            let at = *p + w.origin();
            let sim = w.simulator_mut().expect("a simulated world");
            let was = sim.get(at);
            sim.nudge(at);
            sim.run(4);
            sim.get(at) != was
        };
        let new: Vec<Pos> = stale(end).difference(&before).filter(|p| acts(p)).copied().collect();
        let Some(first) = new.first() else { continue };
        let name = m.design.get(*first).short_name();
        return Ok(vec![Finding {
            rule: Rule::MissedUpdate,
            sure: false,
            says: format!(
                "after the input at {} is used, the {name} at {} stays otherwise than its power asks: the power beside \
                 the block above it changed without an update reaching it, and the next update of any neighbour makes it act",
                place(runs.inputs[run.input].at),
                place(*first)
            ),
            check: "`test` using it twice, or place a block beside the part afterwards; where that is not meant, power it directly".into(),
            at: new,
        }]);
    }
    Ok(Vec::new())
}

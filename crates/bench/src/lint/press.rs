//! Buttons whose press lasts longer than the machine was made for.
//!
//! An arrow that sticks in a wooden button holds it down until the arrow is gone. The button is
//! exchanged for a lever, which powers and updates the same places, and held for that long.

use super::runs::{Input, LONGEST, Runs, click, differ, until_quiet};
use super::{Finding, Machine, Rule, places};
use crate::World;
use anyhow::Result;
use rdk_core::{BlockState, Pos};
use rdk_sim::blocks::Kind;

/// How long an arrow stays in a block: `AbstractArrow.tickDespawn`.
const ARROW: u32 = 1200;

fn held(m: &Machine, from: &World, input: &Input, ticks: u32) -> Result<Option<World<'static>>> {
    let mut w = from.fork().expect("a simulated world");
    let o = w.origin();
    let state = m.design.get(input.at);
    let mut lever = BlockState::new("lever");
    for key in ["face", "facing"] {
        if let Some(v) = state.get(key) {
            lever = lever.with(key, v);
        }
    }
    let lever = m.data.id_of(&lever)?;
    w.simulator_mut().expect("a simulated world").put(input.at + o, lever);
    click(&mut w, input.at);
    for _ in 0..ticks / 20 {
        m.go_on()?;
        w.simulator_mut().expect("a simulated world").run(20);
    }
    w.simulator_mut().expect("a simulated world").run((ticks % 20).into());
    click(&mut w, input.at);
    let quiet = until_quiet(m, &mut w, LONGEST)?.is_some();
    w.simulator_mut().expect("a simulated world").put(input.at + o, input.state);
    Ok(quiet.then_some(w))
}

pub fn look(m: &Machine, runs: &Runs) -> Result<Vec<Finding>> {
    let mut at: Vec<Pos> = Vec::new();
    let mut other: Vec<Pos> = Vec::new();
    for run in &runs.each {
        let input = &runs.inputs[run.input];
        if input.kind != Kind::Button || !m.data.block_of(input.state).has_tag("minecraft:wooden_buttons") {
            continue;
        }
        // The exchange must change nothing by itself.
        let ticks = m.data.block_of(input.state).field_i64("ticksToStayPressed").unwrap_or(30) as u32;
        let same = held(m, &runs.rest, input, ticks)?.is_some_and(|w| differ(m, &w, run.end()).is_empty());
        if !same {
            continue;
        }
        let ends = held(m, &runs.rest, input, ARROW)?.map(|w| differ(m, &w, run.end()));
        if ends.as_ref().is_none_or(|d| !d.is_empty()) {
            at.push(input.at);
            other.extend(ends.into_iter().flatten());
        }
    }
    if at.is_empty() {
        return Ok(Vec::new());
    }
    other.sort();
    other.dedup();
    let what = if other.is_empty() {
        "the machine does not come to rest again".to_string()
    } else {
        format!("the machine ends otherwise than after a press, at {}", places(&other))
    };
    Ok(vec![Finding {
        rule: Rule::ButtonHeld,
        sure: true,
        says: format!(
            "an arrow in this wooden button holds it down for up to 60 s, and then {what}; a stone button takes no arrows"
        ),
        check: "`test` with a lever in its place: use it, tick 1200, use it again".into(),
        at,
    }])
}

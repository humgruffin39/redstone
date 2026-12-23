//! Floors that move under somebody who stands where the machine is worked from.

use super::reach::Reach;
use super::runs::{LONGEST, Runs, click, until_quiet};
use super::{Finding, Machine, Rule, place};
use crate::number;
use anyhow::Result;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;
use rdk_sim::blocks::Kind;
use std::collections::{BTreeMap, BTreeSet};

/// How far from an input its room is looked at, in steps, and the most people put into it.
const STEPS: usize = 24;
const PEOPLE: usize = 40;

/// Puts somebody on each spot, uses the input, and tells what became of each.
fn people(m: &Machine, runs: &Runs, input: Option<Pos>, spots: &[Pos]) -> Result<Vec<Option<String>>> {
    let mut w = runs.rest.fork().expect("a simulated world");
    let mut who = Vec::new();
    for p in spots {
        w.summon("mannequin", [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], "{}")?;
        let sim = w.simulator().expect("a simulated world");
        who.push(sim.entities().iter().map(|e| e.uid).max());
    }
    w.tick(5)?;
    match input {
        Some(at) => click(&mut w, at),
        None => w.tick(200)?,
    }
    until_quiet(m, &mut w, LONGEST)?;
    let o = w.origin();
    let sim = w.simulator().expect("a simulated world");
    let become_of = |uid: &Option<u64>| {
        let Some(e) = sim.entities().iter().find(|e| Some(e.uid) == *uid && e.alive) else {
            return Some("is killed".to_string());
        };
        let tag = sim.entity_data(e.uid);
        let health = number(tag.as_ref().and_then(|t| match t {
            Nbt::Compound(m) => m.get("Health"),
            _ => None,
        }));
        let feet = [e.pos[0], e.pos[1] + 0.01, e.pos[2]];
        let cell = Pos::new(feet[0].floor() as i32, feet[1].floor() as i32, feet[2].floor() as i32);
        let at = [feet[0] - cell.x as f64, feet[1] - cell.y as f64, feet[2] - cell.z as f64];
        let inside = m.data.boxes(sim.get(cell)).iter().any(|b| (0..3).all(|i| b[i] <= at[i] && at[i] < b[i + 3]));
        match health {
            Some(h) if h < 20.0 => Some(format!("is hurt, to {h:.0} of 20")),
            _ if sim.in_wall(e.uid) || inside => Some(format!("ends inside the block at {}", place(cell - o))),
            _ => None,
        }
    };
    Ok(who.iter().map(become_of).collect())
}

pub fn look(m: &Machine, runs: &Runs) -> Result<Vec<Finding>> {
    let o = runs.rest.origin();
    let sim = runs.rest.simulator().expect("a simulated world");
    let reach = Reach::new(m, runs);
    // What somebody standing there would set off changes the run.
    let trips = |p: Pos| {
        matches!(sim.kind(sim.get(p + o)), Kind::PressurePlate) || m.design.try_get(p).is_some_and(|s| s.is("tripwire"))
    };
    let mut hurt: BTreeMap<Pos, (Pos, String)> = BTreeMap::new();
    for run in &runs.each {
        let at = runs.inputs[run.input].at;
        let room = reach.room(at, STEPS);
        let moving: BTreeSet<Pos> =
            run.changes.iter().filter(|c| m.kind(c.to) == Kind::MovingPiston).map(|c| c.pos).collect();
        let on = |p: &Pos| [p.below(), *p, p.above()].iter().any(|q| moving.contains(q)) && !trips(*p);
        let spots: Vec<Pos> = room.into_iter().filter(on).take(PEOPLE).collect();
        if spots.is_empty() {
            continue;
        }
        // Each of those by itself, and whether it is the machine and not the place that hurts.
        let after = people(m, runs, Some(at), &spots)?;
        for (p, _) in spots.iter().zip(&after).filter(|(_, w)| w.is_some()).take(super::SHOWN) {
            let alone = people(m, runs, Some(at), &[*p])?.remove(0);
            if let Some(what) = alone
                && people(m, runs, None, &[*p])?[0].is_none()
            {
                hurt.entry(*p).or_insert((at, what));
            }
        }
    }
    let Some((p, (input, what))) = hurt.iter().next() else { return Ok(Vec::new()) };
    Ok(vec![Finding {
        rule: Rule::MovingFloor,
        sure: true,
        says: format!("somebody who stands at {} while the input at {} is used {what}", place(*p), place(*input)),
        check: "`test` with a mannequin summoned there: {entity: \"mannequin\", health: 20, stuck: false}".into(),
        at: hurt.keys().copied().collect(),
    }])
}

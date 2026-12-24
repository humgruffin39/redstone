//! Minecarts at rest that a touch moves away from where the machine expects them.

use super::reach::Reach;
use super::runs::{LONGEST, Runs, differ, until_quiet};
use super::{Finding, Machine, Rule, places};
use anyhow::Result;
use rdk_core::{Dir, Pos};

/// The approximate speed of a cart that a player walks into.
const NUDGE: f64 = 0.3;
/// How far a player walks through the design to reach a cart.
const STEPS: usize = 64;

pub fn look(m: &Machine, runs: &Runs) -> Result<Vec<Finding>> {
    let o = runs.rest.origin();
    let carts: Vec<(u64, [f64; 3])> = {
        let sim = runs.rest.simulator().expect("a simulated world");
        let cart = |uid: u64| sim.entity_type(uid).is_some_and(|t| t.ends_with("minecart"));
        sim.entities().iter().filter(|e| e.alive && cart(e.uid)).map(|e| (e.uid, e.pos)).take(8).collect()
    };
    if carts.is_empty() {
        return Ok(Vec::new());
    }
    let near = Reach::new(m, runs).all(STEPS);
    let mut still = runs.rest.fork().expect("a simulated world");
    if until_quiet(m, &mut still, LONGEST)?.is_none() {
        return Ok(Vec::new());
    }
    let mut at = Vec::new();
    let mut first: Option<String> = None;
    let mut other: Vec<Pos> = Vec::new();
    for (uid, pos) in carts {
        let cell = Pos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32) - o;
        for way in Dir::HORIZONTAL {
            // A player has to come from behind it or from the side, where a rail turns the push
            // along itself.
            let by = Dir::HORIZONTAL.into_iter().filter(|d| *d != way).map(|d| cell.offset(d));
            if !by.chain([cell]).any(|p| near.contains(&p) || near.contains(&p.below())) {
                continue;
            }
            let push = Pos::ZERO.offset(way);
            let mut w = runs.rest.fork().expect("a simulated world");
            let sim = w.simulator_mut().expect("a simulated world");
            if let Some(e) = sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == uid) {
                e.vel = [push.x as f64 * NUDGE, 0.0, push.z as f64 * NUDGE];
            }
            if until_quiet(m, &mut w, LONGEST)?.is_none() {
                continue;
            }
            // A block where the design has air is not part of it, such as the snow a golem leaves.
            let mut new = differ(m, &w, &still);
            new.retain(|p| m.design.try_get(*p).is_some_and(|s| !s.is_air()));
            if !new.is_empty() {
                at.push(cell);
                other.extend(new);
                let end =
                    w.simulator().and_then(|s| s.entities().iter().find(|e| e.uid == uid && e.alive)).map(|e| e.pos);
                first.get_or_insert_with(|| {
                    let there = end.map_or("it is gone".into(), |e| {
                        if e[1] < o.y as f64 {
                            return "it falls out of the machine".into();
                        }
                        format!(
                            "it comes to rest at [{:.2},{:.2},{:.2}]",
                            e[0] - o.x as f64,
                            e[1] - o.y as f64,
                            e[2] - o.z as f64
                        )
                    });
                    format!("pushed {} at {NUDGE} blocks a tick, as by somebody who walks into it, {there}", way.name())
                });
                break;
            }
        }
    }
    if at.is_empty() {
        return Ok(Vec::new());
    }
    other.sort();
    other.dedup();
    Ok(vec![Finding {
        rule: Rule::LooseCart,
        sure: true,
        says: format!(
            "the cart that waits here does not come back when it is touched: {}, and the machine rests otherwise than before, at {}",
            first.unwrap_or_default(),
            places(&other)
        ),
        check: "`test` with `do` a command that gives the cart Motion [0.3,0.0,0.0] or the like, then a normal use"
            .into(),
        at,
    }])
}

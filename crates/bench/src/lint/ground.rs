//! Slime and honey in the lowest layer stick to the ground a design is put on.

use super::runs::{Runs, using};
use super::{Finding, Machine, Rule, place, places};
use crate::World;
use anyhow::Result;
use rdk_core::data::{StateId, flags};
use rdk_core::{BlockState, Pos};
use rdk_sim::Change;
use rdk_sim::blocks::Kind;
use std::collections::BTreeSet;

fn is_sticky(s: &BlockState) -> bool {
    matches!(s.short_name(), "slime_block" | "honey_block")
}

pub fn look(m: &Machine, runs: Option<&Runs>) -> Result<Vec<Finding>> {
    let Some(floor) = m.design.bounds().map(|b| b.min.y) else { return Ok(Vec::new()) };
    let under: Vec<Pos> = m.design.solid().filter(|(p, s)| p.y == floor && is_sticky(s)).map(|(p, _)| p).collect();
    if under.is_empty() {
        return Ok(Vec::new());
    }
    let stone = m.data.id_of(&BlockState::new("stone"))?;
    let on_ground = |w: &World| {
        let mut w = w.fork().expect("a simulated world");
        let o = w.origin();
        let sim = w.simulator_mut().expect("a simulated world");
        under.iter().for_each(|p| sim.put(p.below() + o, stone));
        w
    };

    // What moves, and what of the lowest layer moves only without ground.
    let mut moved: BTreeSet<Pos> = BTreeSet::new();
    let mut held: BTreeSet<Pos> = BTreeSet::new();
    let (mut free, mut bound) = (m.world.fork().expect("a simulated world"), on_ground(&m.world));
    for (p, _) in m.design.solid().filter(|(_, s)| matches!(s.short_name(), "piston" | "sticky_piston")) {
        let would = |w: &mut World| {
            let o = w.origin();
            let all = w.simulator_mut().expect("a simulated world").piston_would_move(p + o)?;
            Some(all.into_iter().map(|q| q - o).collect::<Vec<Pos>>())
        };
        let Some(own) = would(&mut free) else { continue };
        moved.extend(own.iter().copied());
        if own.iter().any(|q| under.contains(q)) && would(&mut bound).as_ref() != Some(&own) {
            held.extend(own.into_iter().filter(|q| under.contains(q)));
        }
    }
    let mut by = None;
    if let Some(runs) = runs {
        let ground = on_ground(&runs.rest);
        for run in &runs.each {
            let input = &runs.inputs[run.input];
            let ends = |c: &[Change]| c.iter().map(|c| (c.pos, c.to)).collect::<BTreeSet<(Pos, StateId)>>();
            let here = ends(&run.changes);
            moved.extend(here.iter().filter(|(_, s)| m.kind(*s) == Kind::MovingPiston).map(|(p, _)| *p));
            let slides: Vec<Pos> = under.iter().filter(|p| moved.contains(p)).copied().collect();
            if slides.is_empty() {
                continue;
            }
            let same = using(m, &ground, input)?.is_some_and(|(changes, _)| ends(&changes) == here);
            if !same {
                held.extend(slides);
                by.get_or_insert(input.at);
            }
        }
    }
    // What flies has no ground under it: next to nothing in its lowest layer stays where it is.
    let stands = |p: &Pos| {
        let full = m.data.id_of(m.design.get(*p)).is_ok_and(|s| {
            m.data.state(s).has(flags::FULL_COLLISION) && !matches!(m.kind(s), Kind::Piston | Kind::Observer)
        });
        p.y == floor && full && !moved.contains(p) && !under.contains(p)
    };
    if held.is_empty() || m.design.area.iter().filter(stands).count() <= under.len() {
        return Ok(Vec::new());
    }
    let at: Vec<Pos> = held.into_iter().collect();
    let below: Vec<Pos> = at.iter().map(|p| p.below()).collect();
    let input = by.map_or("the machine".into(), |p| format!("the input at {}", place(p)));
    Ok(vec![Finding {
        rule: Rule::StickyGround,
        sure: true,
        says:
            "it moves and is in the lowest layer, so it sticks to ground such as stone or dirt right below, and does \
               not move as drawn; obsidian and glazed terracotta do not stick"
                .into(),
        check: format!("`test` {input} with `do` set stone at {} first", places(&below)),
        at,
    }])
}

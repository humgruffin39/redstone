//! Pistons and what they move on two sides of a chunk border: one side can stop without the other.

use super::runs::Runs;
use super::{Finding, Machine, Rule};
use crate::robust::{Against, Away, Condition, Trial};
use crate::{Op, Setup, World};
use anyhow::Result;
use rdk_core::{Area, Dir, Pos};
use rdk_sim::blocks::Kind;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How long the machine is left alone, how many beginnings of movement are looked at and which ticks
/// around them, and the most ticks run for one place.
const AWAY: u32 = 40;
const MOMENTS: usize = 6;
const AROUND_IT: [i32; 4] = [-1, 0, 1, 2];
const TICKS: usize = 40_000;

/// Numbers as ranges, `0..5, 9`.
fn spans_of(list: &[i32]) -> String {
    let mut list = list.to_vec();
    list.sort();
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for n in list {
        match spans.last_mut() {
            Some((_, b)) if *b + 1 == n => *b = n,
            _ => spans.push((n, n)),
        }
    }
    let told = spans.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}..{b}") });
    told.collect::<Vec<_>>().join(", ")
}

/// The offsets along one axis at which no border runs between `low` and `high` of any group.
fn whole(groups: &[(i32, i32)]) -> Vec<i32> {
    (0..16).filter(|o| groups.iter().all(|(a, b)| (a + o).div_euclid(16) == (b + o).div_euclid(16))).collect()
}

/// After which ticks of those conditions the machine was left and did not end as in the plain run.
fn tried(m: &Machine, against: &Against, all: &[Condition]) -> Result<Vec<u32>> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(all.len());
    let (data, clock) = (m.data, &m.clock);
    let work = || -> Result<Vec<u32>> {
        let mut w = World::sim(data.clone(), 0, Vec::new());
        let mut broken = Vec::new();
        while let Some(c) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
            clock.go_on()?;
            if !against.outcome(&mut w, c)?.ok {
                broken.extend(c.away.map(|a| a.after));
            }
        }
        Ok(broken)
    };
    let mut broken = Vec::new();
    std::thread::scope(|s| {
        let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        running.into_iter().try_for_each(|r| {
            broken.extend(r.join().expect("a run of the machine")?);
            Ok::<(), anyhow::Error>(())
        })
    })?;
    broken.sort();
    Ok(broken)
}

pub fn look(m: &Machine, runs: &Runs) -> Result<Vec<Finding>> {
    let mut found = Vec::new();
    let area = m.design.area.grow(super::AROUND);
    for run in &runs.each {
        // Blocks that move at the same time and touch belong together.
        let mut left: BTreeSet<Pos> =
            run.changes.iter().filter(|c| m.kind(c.to) == Kind::MovingPiston).map(|c| c.pos).collect();
        let starts: BTreeSet<u64> =
            run.changes.iter().filter(|c| m.kind(c.to) == Kind::MovingPiston).map(|c| c.tick).collect();
        let mut groups: Vec<Area> = Vec::new();
        while let Some(first) = left.pop_first() {
            let (mut all, mut i) = (vec![first], 0);
            while i < all.len() {
                let here: Pos = all[i];
                all.extend(Dir::ALL.iter().map(|d| here.offset(*d)).filter(|p| left.remove(p)));
                i += 1;
            }
            groups.push(all.iter().skip(1).fold(Area::point(first), |a, p| a.union(&Area::point(*p))));
        }
        if groups.is_empty() || groups.len() > 40 {
            continue;
        }
        let xs: Vec<(i32, i32)> = groups.iter().map(|g| (g.min.x, g.max.x)).collect();
        let zs: Vec<(i32, i32)> = groups.iter().map(|g| (g.min.z, g.max.z)).collect();
        let low = m.design.area.min;
        let from = |list: Vec<i32>, low: i32| -> Vec<i32> { list.iter().map(|o| (o + low).rem_euclid(16)).collect() };
        let (safe_x, safe_z) = (whole(&xs), whole(&zs));
        if safe_x.is_empty() || safe_z.is_empty() {
            continue;
        }
        let input = &runs.inputs[run.input];
        let last = run.changes.last().map_or(0, |c| c.tick) as u32;
        let ops = vec![Op::Use { at: input.at, face: None, item: None, sneak: false }, Op::Tick { n: last + 60 }];
        let mut setup = Setup::new((area.min.x, area.min.y, area.min.z), (area.max.x, area.max.y, area.max.z));
        setup.origin = runs.rest.origin();
        let mut rest = runs.rest.fork().expect("a simulated world");
        let build = Arc::new(rest.volume(m.design.area)?);
        let trial = Trial::new(setup, Some(build), ops, Vec::new());
        let mut w = World::sim(m.data.clone(), 0, Vec::new());
        let against = Against::plain_run(&mut w, &trial)?;
        // Through the middle of the widest group, or as few as it takes.
        let cut = |spans: &[(i32, i32)], safe: &[i32]| -> Option<i32> {
            let (a, b) = *spans.iter().max_by_key(|(a, b)| b - a)?;
            let o = -((a + b + 1).div_euclid(2)).rem_euclid(16);
            (b > a && !safe.contains(&o.rem_euclid(16))).then_some(o.rem_euclid(16))
        };
        let mut begins: Vec<u32> = Vec::new();
        for t in starts.iter().map(|t| *t as u32).filter(|t| *t > 1) {
            if begins.last().is_none_or(|l| t - l > 3) {
                begins.push(t);
            }
        }
        let runs_each = AROUND_IT.len() * 4 * (last + 60 + AWAY) as usize;
        let n = begins.len().min(MOMENTS).min(TICKS / runs_each);
        let moments: Vec<u32> = (0..n).map(|i| begins[i * begins.len() / n]).collect();
        for (axis, spans, safe) in [("x", &xs, &safe_x), ("z", &zs, &safe_z)] {
            let Some(bad) = cut(spans, safe) else { continue };
            if m.placed && safe.contains(&0) {
                continue;
            }
            let good = safe[0];
            let (x, along) = (axis == "x", |n: i32| if axis == "x" { Pos::new(n, 0, 0) } else { Pos::new(0, 0, n) });
            let (a, b) = if x { (area.min.x, area.max.x) } else { (area.min.z, area.max.z) };
            // How many of the moments and sides break it, and the first tick that does.
            let breaks = |o: i32| -> Result<(usize, u32)> {
                let chunk = |p: i32| (p + o).div_euclid(16);
                let wide = chunk(b) - chunk(a) + 1;
                let ticks = moments.iter().flat_map(|t| AROUND_IT.map(|d| (*t as i32 + d) as u32));
                let all: Vec<Condition> = ticks
                    .flat_map(|after| {
                        [-1, -2, wide, wide + 1].map(|side| (after, if x { (side, 0) } else { (0, side) }))
                    })
                    .map(|(after, near)| Away { after, ticks: AWAY, near: Some(near) })
                    .map(|away| Condition { shift: along(o), away: Some(away), ..Condition::default() })
                    .collect();
                let broken = tried(m, &against, &all)?;
                Ok((broken.len(), broken.first().copied().unwrap_or(0)))
            };
            // The place alone must not matter.
            let c =
                Condition { shift: if x { Pos::new(bad, 0, 0) } else { Pos::new(0, 0, bad) }, ..Condition::default() };
            let moved = against.outcome(&mut w, &c)?;
            if !moved.left.is_empty() || moved.parting.is_some_and(|p| !p.meets_again) {
                continue;
            }
            let (many, after) = breaks(bad)?;
            let (few, _) = if many > 0 { breaks(good)? } else { (0, 0) };
            if many < 2 || few * 4 > many {
                continue;
            }
            let places = from(safe.clone(), if x { low.x } else { low.z });
            let list = spans_of(&places);
            found.push(Finding {
                rule: Rule::ChunkBorder,
                sure: true,
                at: vec![input.at],
                says: format!(
                    "with a chunk border across {axis} through what the pistons move, the machine does not end as designed when \
                     somebody leaves so that only one side stays loaded, first {after} ticks after this input is used ({many} of {} \
                     moments and sides, {few} with no border there); put its lowest corner where {axis} mod 16 is in {}",
                    moments.len() * AROUND_IT.len() * 4,
                    list
                ),
                check: format!("`test` with `vary`, `vary_by` [\"unload\"] and `unload` {{at: {{from: {after}, to: {}}}}}", after + 3),
            });
        }
        if !found.is_empty() {
            break;
        }
    }
    Ok(found)
}

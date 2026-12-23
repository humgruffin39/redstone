//! Rails turn toward their neighbours as they are laid, so where a rail can join more than two
//! others its shape depends on the order. The rails of the design are laid again in many orders.

use super::{Finding, Machine, Rule, place};
use anyhow::Result;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::LegacyRandom;
use std::collections::{BTreeMap, BTreeSet};

/// Orders tried for each track, the most rails laid for that, and the most rails of a track.
const ORDERS: usize = 32;
const PLACED: usize = 3000;
const MOST: usize = 400;

fn is_rail(s: &BlockState) -> bool {
    s.short_name() == "rail" || s.short_name().ends_with("_rail")
}

/// The rails that can reach each other: beside, or one up or down.
fn tracks(rails: &BTreeMap<Pos, BlockState>) -> Vec<Vec<Pos>> {
    let mut left: BTreeSet<Pos> = rails.keys().copied().collect();
    let mut out = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut track = vec![first];
        let mut i = 0;
        while i < track.len() {
            track.extend(beside(track[i]).into_iter().filter(|p| left.remove(p)));
            i += 1;
        }
        out.push(track);
    }
    out
}

fn beside(p: Pos) -> Vec<Pos> {
    Dir::HORIZONTAL.iter().map(|d| p.offset(*d)).flat_map(|q| [q, q.above(), q.below()]).collect()
}

/// The two places a rail leads to, as `RailState.updateConnections`.
fn ends(p: Pos, shape: &str) -> [Pos; 2] {
    let side = |d: Dir| p.offset(d);
    match shape.strip_prefix("ascending_").and_then(Dir::parse) {
        Some(up) => [side(up).above(), side(up.opposite())],
        None => {
            let mut parts = shape.split('_').filter_map(Dir::parse);
            [parts.next(), parts.next()].map(|d| d.map_or(p, side))
        }
    }
}

/// The rail as somebody lays it who looks along the track: flat, until its neighbours turn it.
fn in_hand(rail: &BlockState) -> BlockState {
    match rail.get("shape") {
        Some("ascending_east" | "ascending_west") => rail.clone().with("shape", "east_west"),
        Some("ascending_north" | "ascending_south") => rail.clone().with("shape", "north_south"),
        _ => rail.clone(),
    }
}

/// Whether a slope or a curve has no rail where it leads. `RailState.place` only makes one toward
/// a rail, so by hand it cannot come out in any order.
fn leads_nowhere(rails: &BTreeMap<Pos, BlockState>, p: Pos) -> bool {
    let shape = rails[&p].get("shape").unwrap_or_default();
    let [a, b] = ends(p, shape);
    match shape {
        "north_south" | "east_west" => false,
        s if s.starts_with("ascending_") => !rails.contains_key(&a),
        _ => [a, b].iter().any(|e| ![*e, e.above(), e.below()].iter().any(|q| rails.contains_key(q))),
    }
}

/// An order somebody may lay the track in: along it from anywhere, row by row, or by chance.
fn order(track: &[Pos], n: usize) -> Vec<Pos> {
    let mut random = LegacyRandom::new(n as i64);
    let mut out = track.to_vec();
    match n {
        0 => out.sort_by_key(|p| (p.y, p.z, p.x)),
        1 => out.sort_by_key(|p| (p.y, -p.z, -p.x)),
        _ => {
            for i in (1..out.len()).rev() {
                out.swap(i, random.next_int(i as i32 + 1) as usize);
            }
            if !n.is_multiple_of(4) {
                let start = out[0];
                let mut left: BTreeSet<Pos> = out.iter().copied().collect();
                left.remove(&start);
                // Goes along one line until it ends, then takes up the next.
                let (mut way, mut open) = (vec![start], vec![start]);
                while let Some(&here) = open.last() {
                    let mut next: Vec<Pos> = beside(here).into_iter().filter(|p| left.contains(p)).collect();
                    if next.is_empty() {
                        open.pop();
                        continue;
                    }
                    let p = next.swap_remove(random.next_int(next.len() as i32) as usize);
                    left.remove(&p);
                    way.push(p);
                    open.push(p);
                }
                out = way;
            }
        }
    }
    out
}

pub fn look(m: &Machine) -> Result<Vec<Finding>> {
    let rails: BTreeMap<Pos, BlockState> =
        m.design.solid().filter(|(_, s)| is_rail(s)).map(|(p, s)| (p, s.clone())).collect();
    if rails.is_empty() {
        return Ok(Vec::new());
    }
    let mut design = m.design.clone();
    rails.keys().for_each(|p| design.set(*p, BlockState::air()));
    design.entities.clear();
    let bare = super::standing(m.data, &design)?;
    let shape = |s: &BlockState| s.get("shape").unwrap_or_default().to_string();
    let (mut never, mut some): (Vec<Pos>, Vec<Pos>) = Default::default();
    // What came out instead, and in how many of how many orders.
    let mut told: BTreeMap<Pos, (String, usize, usize)> = BTreeMap::new();
    for track in tracks(&rails).into_iter().filter(|t| t.len() <= MOST) {
        // Shape that came out instead, and how often.
        let mut wrong: BTreeMap<Pos, BTreeMap<String, usize>> = BTreeMap::new();
        let mut laid = 0;
        let near = |p: &Pos| beside(*p).iter().filter(|q| rails.contains_key(q)).count();
        let forks = track.iter().any(|p| near(p) > 2);
        let orders = ORDERS.min(PLACED / track.len()).max(4);
        for n in 0..orders {
            // Where no rail has a choice, the order hardly matters.
            if n == 4 && !forks && wrong.is_empty() {
                break;
            }
            m.go_on()?;
            let mut w = bare.fork().expect("a simulated world");
            for p in order(&track, n) {
                w.place(p, &in_hand(&rails[&p]).full())?;
            }
            let mut now = Vec::with_capacity(track.len());
            for p in &track {
                now.push((*p, BlockState::parse(&w.block(*p)?)?));
            }
            // Something the rails need is not in the file, or moves.
            if now.iter().any(|(_, s)| !is_rail(s)) {
                continue;
            }
            laid += 1;
            for (p, s) in now.into_iter().filter(|(p, s)| shape(s) != shape(&rails[p])) {
                *wrong.entry(p).or_default().entry(shape(&s)).or_default() += 1;
            }
        }
        for (p, shapes) in wrong {
            let times = shapes.values().sum::<usize>();
            let most = shapes.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s).unwrap_or_default();
            told.insert(p, (most, times, laid));
            if times == laid && leads_nowhere(&rails, p) { &mut never } else { &mut some }.push(p);
        }
    }
    let mut found = Vec::new();
    if let Some(p) = never.first() {
        let ends = ends(*p, &shape(&rails[p])).map(place).join(" and ");
        found.push(Finding {
            rule: Rule::RailOrder,
            sure: true,
            says: format!(
                "laid by hand in {} orders, the rail never got the shape drawn: {} should be {} and came out {}",
                told[p].2,
                place(*p),
                shape(&rails[p]),
                told[p].0
            ),
            check: format!(
                "lay rails for the time where it leads, for that one {ends}, or change the track; `build` tries it"
            ),
            at: never,
        });
    }
    if let Some(p) = some.iter().max_by_key(|p| told[p].1) {
        let (shape_got, times, laid) = &told[p];
        found.push(Finding {
            rule: Rule::RailOrder,
            sure: true,
            says: format!(
                "the shape depends on the order the rails are laid in: {} should be {} and came out {shape_got} in \
                 {times} of {laid} orders",
                place(*p),
                shape(&rails[p])
            ),
            check: "after building, `compare` with the file; lay a rail that is wrong again, last".into(),
            at: some.clone(),
        });
    }
    Ok(found)
}

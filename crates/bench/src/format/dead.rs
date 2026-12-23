//! Dust, repeaters and comparators that lead nowhere, and the blocks that only held them.
//!
//! One is dead if nothing near enough to feel its power or its updates can react to them. Ends
//! that point out of the design are kept: they may be where the next machine is joined on.

use super::{Unit, deaf};
use crate::World;
use crate::lint::{Machine, runs::Runs};
use anyhow::Result;
use rdk_core::data::flags;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::Sim;
use rdk_sim::blocks::Kind;
use std::collections::{BTreeMap, BTreeSet};

/// How far the updates of dust and of a repeater go, and how far a piston feels power.
const HEARD: i32 = 2;
const FELT: i32 = 3;

/// The places at most so many steps away, without the place itself.
fn within(p: Pos, far: i32) -> impl Iterator<Item = Pos> {
    let side = move || -far..=far;
    side()
        .flat_map(move |x| side().flat_map(move |y| side().map(move |z| Pos::new(x, y, z))))
        .filter(move |d| (1..=far).contains(&(d.x.abs() + d.y.abs() + d.z.abs())))
        .map(move |d| p + d)
}

struct Look<'a> {
    m: &'a Machine<'a>,
    /// Places where a block came, went or became another in some run.
    moved: BTreeSet<Pos>,
}

impl Look<'_> {
    fn sim<'w>(&self, w: &'w World) -> &'w Sim {
        w.simulator().expect("a simulated world")
    }

    fn kind(&self, w: &World, p: Pos) -> Kind {
        let sim = self.sim(w);
        sim.kind(sim.get(p + w.origin()))
    }

    /// Whether the block neither gives power nor hears of any.
    fn mute(&self, w: &World, p: Pos) -> bool {
        let sim = self.sim(w);
        let s = sim.get(p + w.origin());
        let block = self.m.data.block_of(s);
        !self.m.data.state(s).has(flags::SIGNAL_SOURCE)
            && !["neighborChanged", "isSignalSource"].iter().any(|m| block.overrides(m))
            && self.kind(w, p) != Kind::Observer
    }

    /// Whether the block is as its power says at all times, so that one more update does nothing.
    fn steady(&self, w: &World, p: Pos) -> bool {
        let steady =
            [Kind::Wire, Kind::Repeater, Kind::Comparator, Kind::RedstoneTorch, Kind::RedstoneWallTorch, Kind::Lamp];
        self.mute(w, p) || steady.contains(&self.kind(w, p))
    }

    /// The places that power at `p` can come from or go to, straight or through a block.
    fn touching(&self, w: &World, p: Pos) -> BTreeSet<Pos> {
        self.reached(w, p, within(p, 1).collect())
    }

    /// The places that power at `p` can come from. A repeater or comparator takes it from behind and
    /// from its sides.
    fn feeding(&self, w: &World, p: Pos) -> BTreeSet<Pos> {
        match (self.kind(w, p), self.state(w, p).get("facing").and_then(Dir::parse)) {
            (Kind::Repeater | Kind::Comparator, Some(back)) => {
                let sides = Dir::HORIZONTAL.into_iter().filter(|d| *d != back.opposite());
                self.reached(w, p, sides.map(|d| p.offset(d)).collect())
            }
            _ => self.touching(w, p),
        }
    }

    /// The places `beside` and those beside each block among them that passes power on.
    fn reached(&self, w: &World, p: Pos, beside: Vec<Pos>) -> BTreeSet<Pos> {
        let through = beside.iter().filter(|q| self.conducts(w, **q)).flat_map(|q| within(*q, 1));
        beside.iter().copied().chain(through).filter(|q| *q != p).collect()
    }

    fn conducts(&self, w: &World, p: Pos) -> bool {
        self.m.data.state(self.sim(w).get(p + w.origin())).has(flags::CONDUCTOR)
    }

    /// All dust that shares its power with the dust at `p`.
    fn line(&self, w: &World, p: Pos) -> BTreeSet<Pos> {
        let (mut line, mut open) = (BTreeSet::from([p]), vec![p]);
        while let Some(p) = open.pop() {
            open.extend(self.joined(w, p).into_iter().map(|(_, q)| q).filter(|q| line.insert(*q)));
        }
        line
    }

    fn state(&self, w: &World, p: Pos) -> BlockState {
        self.m.data.to_state(self.sim(w).get(p + w.origin()))
    }

    fn air(&self, w: &World, p: Pos) -> bool {
        self.state(w, p).is_air()
    }

    /// Whether only air lies that way to the end of the design.
    fn open(&self, w: &World, p: Pos, way: Dir) -> bool {
        let mut q = p.offset(way);
        while self.m.design.area.contains(q) {
            if !self.air(w, q) {
                return false;
            }
            q = q.offset(way);
        }
        true
    }

    /// Whether updates from `p` do nothing to what is around, and nothing ever moves there.
    fn quiet(&self, w: &World, p: Pos) -> bool {
        let quasi = |q: Pos| matches!(self.kind(w, q), Kind::Piston | Kind::Dispenser);
        within(p, HEARD).all(|q| self.steady(w, q))
            && !within(p, FELT).chain([p]).any(|q| quasi(q) || self.moved.contains(&q))
    }

    /// The dust that `p`, which is dust, may be joined to.
    fn joined(&self, w: &World, p: Pos) -> Vec<(Dir, Pos)> {
        let near = Dir::HORIZONTAL.into_iter().flat_map(|d| {
            let q = p.offset(d);
            [q, q.above(), q.below()].map(|q| (d, q))
        });
        near.filter(|(_, q)| self.kind(w, *q) == Kind::Wire).collect()
    }

    fn dead(&self, w: &World, p: Pos) -> bool {
        let s = self.state(w, p);
        match self.kind(w, p) {
            Kind::Wire => {
                let joined = self.joined(w, p);
                let ways: Vec<Dir> = match joined[..] {
                    [] => Dir::HORIZONTAL.to_vec(),
                    [(d, _)] => vec![d.opposite()],
                    _ => return false,
                };
                if ways.iter().any(|d| self.open(w, p, *d)) || !self.quiet(w, p) {
                    return false;
                }
                // An update from here could come before the line's own to what the line does feed.
                let line = self.line(w, p);
                let fed = |q: Pos| !self.feeding(w, q).is_disjoint(&line);
                // The last dust before a repeater or comparator only takes what that gives.
                let gives = |q: Pos| {
                    let diode = matches!(self.kind(w, q), Kind::Repeater | Kind::Comparator);
                    let back = self.state(w, q).get("facing").and_then(Dir::parse);
                    line.len() == 1 && diode && back.is_some_and(|b| q.offset(b.opposite()) == p)
                };
                let calm = |q: Pos| self.mute(w, q) || self.kind(w, q) == Kind::Wire || gives(q);
                self.touching(w, p).into_iter().all(calm)
                    && within(p, HEARD).all(|q| self.mute(w, q) || self.kind(w, q) == Kind::Wire || !fed(q))
            }
            Kind::Repeater | Kind::Comparator => {
                let Some(front) = s.get("facing").and_then(Dir::parse).map(Dir::opposite) else { return false };
                let to = p.offset(front);
                let conducts = self.conducts(w, to);
                let beyond = |q: Pos| if conducts { self.mute(w, q) } else { self.steady(w, q) };
                !self.open(w, p, front)
                    && self.quiet(w, p)
                    && self.mute(w, to)
                    && within(to, 1).all(|q| q == p || beyond(q))
            }
            _ => false,
        }
    }

    /// Whether the dust around `p` gives its power to nothing new, now that `p` is air.
    fn fits(&self, old: &World, new: &World, p: Pos) -> bool {
        within(p, FELT).filter(|q| self.kind(old, *q) == Kind::Wire && *q != p).all(|q| {
            let (a, b) = (self.state(old, q), self.state(new, q));
            Dir::HORIZONTAL.into_iter().all(|d| {
                let points = |s: &BlockState| s.get(d.name()).is_some_and(|v| v != "none");
                let to = q.offset(d);
                let calm = |c: Pos| c == q || c == p || self.mute(new, c) || self.kind(new, c) == Kind::Wire;
                points(&a) == points(&b)
                    || calm(to)
                        && within(to, 1).all(calm)
                        && !within(to, 2).any(|c| matches!(self.kind(new, c), Kind::Piston | Kind::Dispenser))
            }) && a.get("power") == b.get("power")
        })
    }

    /// Whether the block below a part that went held nothing else and belongs to nothing.
    fn spare(&self, w: &World, p: Pos, held: &BTreeSet<Pos>) -> bool {
        let beside: Vec<Pos> = within(p, 1).filter(|q| !self.air(w, *q)).collect();
        let round = |q: &Pos| (q.x - p.x).abs() <= 1 && (q.y - p.y).abs() <= 1 && (q.z - p.z).abs() <= 1;
        let carries = |q: Pos| {
            matches!(self.kind(w, q.above()), Kind::Wire | Kind::Repeater | Kind::Comparator) || held.contains(&q)
        };
        self.conducts(w, p) && deaf(self.m.data, self.sim(w), p + w.origin())
            && self.quiet(w, p)
            // It may be all that stands between two pieces of dust.
            && !within(p, 3).filter(round).any(|q| self.kind(w, q) == Kind::Wire)
            && match beside[..] {
                [] => true,
                [q] => q.y == p.y && self.mute(w, q) && carries(q),
                _ => false,
            }
    }
}

/// Whether the design has something to start it and something that it does. In a part of a machine
/// that lacks either, dust that seems to end is where the rest is joined on.
fn whole(m: &Machine, runs: &Runs) -> bool {
    let (sim, o) = (runs.rest.simulator().expect("a simulated world"), runs.rest.origin());
    let has = |kinds: &[Kind]| m.design.solid().any(|(p, _)| kinds.contains(&sim.kind(sim.get(p + o))));
    has(&[Kind::Button, Kind::Lever, Kind::PressurePlate, Kind::DetectorRail, Kind::Observer, Kind::DaylightDetector])
        && has(&[
            Kind::Lamp,
            Kind::CopperBulb,
            Kind::Door,
            Kind::Trapdoor,
            Kind::FenceGate,
            Kind::Piston,
            Kind::Dispenser,
            Kind::Crafter,
            Kind::Hopper,
            Kind::PoweredRail,
            Kind::NoteBlock,
            Kind::Tnt,
        ])
}

pub fn find(m: &Machine, runs: &Runs) -> Result<Vec<Unit>> {
    if !whole(m, runs) {
        return Ok(Vec::new());
    }
    let other = |c: &&rdk_sim::Change| m.data.state(c.from).block != m.data.state(c.to).block;
    let moved = runs.each.iter().flat_map(|r| r.changes.iter().filter(other)).map(|c| c.pos).collect();
    let look = Look { m, moved };
    let mut w = runs.rest.fork().expect("a simulated world");
    let mut parts: BTreeSet<Pos> = m
        .design
        .solid()
        .filter(|(_, s)| matches!(s.short_name(), "redstone_wire" | "repeater" | "comparator"))
        .map(|(p, _)| p)
        .collect();
    let mut gone: BTreeSet<Pos> = BTreeSet::new();
    let mut held: BTreeSet<Pos> = BTreeSet::new();
    loop {
        m.go_on()?;
        let mut found = None;
        for p in &parts {
            if !look.dead(&w, *p) {
                continue;
            }
            let mut new = w.fork().expect("a simulated world");
            new.set(*p, "air")?;
            new.tick(4)?;
            if look.fits(&w, &new, *p) {
                found = Some((*p, new));
                break;
            }
        }
        let Some((p, new)) = found else { break };
        w = new;
        parts.remove(&p);
        gone.insert(p);
        held.insert(p.below());
    }
    // From the end inwards, as a row of them goes one after another.
    let next = |w: &World, held: &BTreeSet<Pos>| {
        held.iter().copied().find(|p| m.design.area.contains(*p) && look.spare(w, *p, held))
    };
    while let Some(p) = next(&w, &held) {
        held.remove(&p);
        w.set(p, "air")?;
        w.tick(4)?;
        gone.insert(p);
    }
    let mut to: BTreeMap<Pos, BlockState> = gone.iter().map(|p| (*p, BlockState::air())).collect();
    // Dust beside it may point elsewhere now.
    for (p, s) in m.design.solid().filter(|(p, s)| s.short_name() == "redstone_wire" && !gone.contains(p)) {
        let (a, b) = (look.state(&runs.rest, p), look.state(&w, p));
        if a != b {
            let sides =
                Dir::HORIZONTAL.into_iter().fold(s.clone(), |s, d| s.with(d.name(), b.get(d.name()).unwrap_or("none")));
            to.insert(p, sides);
        }
    }
    Ok(split(to))
}

/// The changes in groups that do not touch each other.
fn split(mut to: BTreeMap<Pos, BlockState>) -> Vec<Unit> {
    let mut units = Vec::new();
    while let Some((p, s)) = to.pop_first() {
        let mut unit = Unit { to: BTreeMap::from([(p, s)]) };
        let mut open = vec![p];
        while let Some(p) = open.pop() {
            for q in within(p, FELT) {
                if let Some(s) = to.remove(&q) {
                    unit.to.insert(q, s);
                    open.push(q);
                }
            }
        }
        units.push(unit);
    }
    units
}

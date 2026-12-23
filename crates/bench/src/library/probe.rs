//! What a design does, found out by running it: whether it rests, what each input changes, where
//! items go and what grows into them.

use super::{Flow, Input, Opening, Run};
use crate::{Op, Setup, World, container_size, slots_of};
use anyhow::{Result, bail};
use rdk_core::data::{GameData, StateId};
use rdk_core::{Area, Axis, Dir, Pos, Volume};
use rdk_sim::blocks::Kind;
use rdk_sim::{Change, NoteKind, Sim};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Larger designs are not run.
pub const MOST_BLOCKS: usize = 40_000;
const MOST_ENTITIES: usize = 400;
const MOST_VOLUME: usize = 12_000_000;
/// How far around a design it is watched.
const AROUND: i32 = 24;
/// Inputs tried.
const INPUTS: usize = 8;
/// Places tried to put power to a design without inputs.
const ENDS: usize = 5;
/// How long a design gets to come to rest, and how long nothing may change until it counts as so.
const SETTLE: u32 = 400;
const QUIET: u32 = 40;
/// The longest a run after an input goes on.
const AFTER: u32 = 600;
/// The longest period of a design that runs by itself.
const LONGEST_PERIOD: usize = 200;
/// The widest opening looked for.
const WIDEST: i32 = 16;

/// What sets a design off.
#[derive(Clone, Copy)]
enum Use {
    Input(Pos, Kind),
    /// A redstone block put into a free place.
    Power(Pos),
}

struct Probe {
    data: Arc<GameData>,
    design: Volume,
    area: Area,
    until: Instant,
}

/// Why a design is not run.
fn too_much(v: &Volume) -> Option<String> {
    let (blocks, entities, tall) = (v.count_solid(), v.entities.len(), v.area.size().y);
    if blocks > MOST_BLOCKS || v.area.volume() > MOST_VOLUME {
        Some(format!("too large to run here ({blocks} blocks)"))
    } else if entities > MOST_ENTITIES {
        Some(format!("too many entities to run here ({entities})"))
    } else if tall > 370 {
        Some(format!("taller than the world ({tall})"))
    } else {
        None
    }
}

/// Runs a design whose lowest corner is `0 0 0`, or tells why not. `most` bounds the time it takes.
pub fn probe(data: &Arc<GameData>, design: &Volume, most: Duration) -> Result<std::result::Result<Run, String>> {
    if let Some(why) = too_much(design) {
        return Ok(Err(why));
    }
    let p = Probe { data: data.clone(), design: design.clone(), area: design.area, until: Instant::now() + most };
    let mut out = Run::default();
    let mut rest = p.world(0)?;
    let first = p.run(&mut rest, SETTLE)?;
    out.rests = first.quiet;
    out.period = if first.quiet { None } else { first.period() };
    p.uncertain(&rest, &mut out.uncertain);
    out.lost = p.lost(&mut rest);
    let inputs = p.inputs(&rest);
    out.all_inputs = inputs.len();
    let uses: Vec<Use> = match inputs.is_empty() {
        true => p.ends(&rest).into_iter().map(Use::Power).collect(),
        false => p.chosen(inputs).into_iter().map(|(at, kind)| Use::Input(at, kind)).collect(),
    };
    for u in uses {
        if p.late() {
            break;
        }
        let done = p.using(&rest, u, &mut out.uncertain)?;
        // Power put where nothing takes it tells nothing.
        if matches!(u, Use::Input(..)) || !done.moves.is_empty() || done.opens.is_some() || done.travels {
            out.inputs.push(done);
        }
    }
    if !p.late() {
        out.fed = p.feed(&rest)?;
    }
    if !p.late() && design.solid().any(|(_, s)| grows(s.short_name())) {
        out.grown = p.grow()?;
    }
    out.cut = p.late();
    Ok(Ok(out))
}

/// Blocks that random ticks make larger.
fn grows(name: &str) -> bool {
    matches!(
        name,
        "sugar_cane" | "cactus" | "bamboo" | "bamboo_sapling" | "kelp" | "kelp_plant" | "wheat" | "carrots" | "potatoes" | "beetroots"
            | "nether_wart" | "melon_stem" | "pumpkin_stem" | "attached_melon_stem" | "attached_pumpkin_stem" | "sweet_berry_bush"
            | "cocoa" | "vine" | "weeping_vines" | "twisting_vines" | "cave_vines" | "chorus_flower"
    )
}

/// What came of letting a world run.
struct Ran {
    changes: Vec<Change>,
    quiet: bool,
    /// One number for what changed in each tick.
    prints: Vec<u64>,
    /// The largest opening that stood for a moment, and the tick it was first seen.
    opening: Option<(Opening, u32)>,
}

impl Ran {
    /// The shortest time after which the last changes repeat.
    fn period(&self) -> Option<u32> {
        let n = self.prints.len();
        (1..=LONGEST_PERIOD.min(n / 3))
            .find(|t| {
                let last = &self.prints[n - 2 * t..];
                last.iter().any(|p| *p != 0) && (0..2 * t).all(|k| self.prints[n - 1 - k] == self.prints[n - 1 - k - t])
            })
            .map(|t| t as u32)
    }
}

fn sim_of<'a>(w: &'a World) -> &'a Sim {
    w.simulator().expect("a simulated world")
}

impl Probe {
    fn late(&self) -> bool {
        Instant::now() > self.until
    }

    fn world(&self, random_ticks: i32) -> Result<World<'static>> {
        let a = self.area.grow(AROUND);
        let corner = |p: Pos| (p.x, p.y, p.z);
        let mut setup = Setup::new(corner(a.min), corner(a.max));
        let tall = self.area.size().y;
        setup.origin.y = if tall > 200 { -60 } else { 100 };
        setup.random_tick_speed = random_ticks;
        let mut w = World::sim(self.data.clone(), 1, Vec::new());
        w.reset(&setup)?;
        w.paste(&self.design)?;
        let o = w.origin();
        let sim = w.simulator_mut().expect("a simulated world");
        // Pasted with power, a detector rail has no tick waiting to look for its cart, so it would
        // keep the power for good. The cart that is there turns it on again.
        for (p, s) in self.design.solid().filter(|(_, s)| s.short_name() == "detector_rail") {
            sim.put(p + o, self.data.id_of(&s.clone().with("powered", "false"))?);
        }
        sim.take_changes();
        sim.take_dropped();
        Ok(w)
    }

    fn run(&self, w: &mut World<'static>, most: u32) -> Result<Ran> {
        self.run_from(w, most, None)
    }

    /// Runs until nothing has changed for [`QUIET`] ticks. With `rest`, looks for ways through that
    /// are open in one and closed in the other.
    fn run_from(&self, w: &mut World<'static>, most: u32, rest: Option<&World>) -> Result<Ran> {
        let o = w.origin();
        let mut out = Ran { changes: Vec::new(), quiet: false, prints: Vec::new(), opening: None };
        let (mut still, mut touched) = (0, HashSet::new());
        for t in 0..most {
            let sim = w.simulator_mut().expect("a simulated world");
            sim.run(1);
            let new = sim.take_changes();
            let mut print = 0;
            if !new.is_empty() {
                let mut h = std::hash::DefaultHasher::new();
                new.iter().for_each(|c| (c.pos.x, c.pos.y, c.pos.z, c.to).hash(&mut h));
                print = h.finish() | 1;
            }
            out.prints.push(print);
            still = if new.is_empty() { still + 1 } else { 0 };
            touched.extend(new.iter().map(|c| c.pos - o));
            if out.changes.len() < 200_000 {
                out.changes.extend(new.into_iter().map(|c| Change { pos: c.pos - o, ..c }));
            }
            // An opening counts once it stands still for a moment.
            if let Some(rest) = rest
                && still == 4
                && let Some(found) = self.opening(rest, w, &touched)
                && out.opening.as_ref().is_none_or(|(b, _)| found.cells() > b.cells())
            {
                out.opening = Some((found, t.saturating_sub(3)));
            }
            if still == QUIET {
                out.quiet = true;
                break;
            }
            if t % 10 == 0 && self.late() {
                break;
            }
        }
        Ok(out)
    }

    /// The levers, buttons and pressure plates.
    fn inputs(&self, w: &World) -> Vec<(Pos, Kind)> {
        let (sim, o) = (sim_of(w), w.origin());
        let kinds = [Kind::Lever, Kind::Button, Kind::PressurePlate];
        let all = self.design.solid().map(|(p, _)| (p, sim.kind(sim.get(p + o))));
        all.filter(|(_, k)| kinds.contains(k)).collect()
    }

    /// Of many inputs some spread over all, levers and buttons first.
    fn chosen(&self, mut all: Vec<(Pos, Kind)>) -> Vec<(Pos, Kind)> {
        all.sort_by_key(|(_, k)| *k == Kind::PressurePlate);
        let step = all.len().div_ceil(INPUTS).max(1);
        all.into_iter().step_by(step).collect()
    }

    /// Whether a block fills its place, or all but a rim of it as honey does.
    fn full(&self, s: StateId) -> bool {
        matches!(self.data.boxes(s), [b] if (0..3).all(|i| b[i + 3] - b[i] > 0.8))
    }

    /// Whether a person can be in a block. What a piston moves is still on its way.
    fn free(&self, sim: &Sim, p: Pos) -> bool {
        let s = sim.get(p);
        self.data.boxes(s).is_empty() && sim.kind(s) != Kind::MovingPiston
    }

    /// Free places beside dust and repeaters at the edge of a design without inputs, where its
    /// maker cut the wire that sets it off.
    fn ends(&self, rest: &World) -> Vec<Pos> {
        let (sim, o, a) = (sim_of(rest), rest.origin(), self.area);
        let out = |p: Pos| (p.x - a.min.x).min(a.max.x - p.x).min(p.z - a.min.z).min(a.max.z - p.z);
        let mut found: Vec<(i32, Pos)> = Vec::new();
        for (p, s) in self.design.solid() {
            let sides: Vec<Dir> = match s.short_name() {
                "redstone_wire" => Dir::HORIZONTAL.into_iter().chain([Dir::Up]).collect(),
                "repeater" => s.get("facing").and_then(Dir::parse).into_iter().collect(),
                _ => continue,
            };
            let free = |q: &Pos| self.data.name(sim.get(*q + o)).ends_with("air");
            // One for each wire is enough, the furthest out.
            found.extend(sides.into_iter().map(|d| p.offset(d)).filter(free).map(|q| (out(q), q)).min());
        }
        found.sort();
        found.dedup();
        found.into_iter().map(|(_, q)| q).take(ENDS).collect()
    }

    /// Sets a design off until all is quiet; a lever is turned back after that, and so on.
    fn using(&self, rest: &World<'static>, with: Use, uncertain: &mut Vec<String>) -> Result<Input> {
        let mut w = rest.fork().expect("a simulated world");
        let o = w.origin();
        let (at, kind) = match with {
            Use::Input(at, kind) => (at, Some(kind)),
            Use::Power(at) => (at, None),
        };
        let block = match kind {
            Some(_) => self.data.to_state(sim_of(&w).get(at + o)).short_name().to_string(),
            None => "power".to_string(),
        };
        let held = self.held(&w);
        let click = |w: &mut World<'static>| w.simulator_mut().expect("a simulated world").use_block(at + o, Dir::North);
        match kind {
            None => w.set(at, "redstone_block")?,
            Some(Kind::PressurePlate) => {
                let on = [f64::from(at.x) + 0.5, f64::from(at.y) + 0.1, f64::from(at.z) + 0.5];
                w.summon("mannequin", on, "{}")?;
            }
            Some(_) => _ = click(&mut w),
        }
        let ran = self.run_from(&mut w, AFTER, Some(rest))?;
        let mut out = Input { at, block, ..Input::default() };
        let last = ran.changes.last().map_or(0, |c| c.tick);
        let begun = ran.changes.first().map_or(0, |c| c.tick);
        out.ticks = last.saturating_sub(begun) as u32;
        out.goes_on = !ran.quiet;
        out.period = if ran.quiet { None } else { ran.period() };
        out.moves = self.moved(&ran.changes, at);
        out.travels = self.travels(&ran.changes);
        (out.items, _) = gains(&held, &self.held(&w));
        let mut way = ran.opening.map(|(w, _)| w);
        if way.is_some() || kind.is_none_or(|k| k == Kind::Lever) {
            let free = |w: &World, way: &Opening| way.places().filter(|p| self.free(sim_of(w), *p + o)).count();
            // A button lets go by itself, a lever is turned back, and who stands on a plate leaves.
            match kind {
                None => w.set(at, "air")?,
                Some(Kind::Lever) => _ = click(&mut w),
                Some(Kind::PressurePlate) => w.remove_entities(Area::point(at))?,
                Some(_) => {}
            }
            if kind != Some(Kind::Button) {
                self.run(&mut w, AFTER)?;
            }
            if let Some(way) = &mut way {
                way.back = free(&w, way) == if way.shuts { way.cells() as usize } else { 0 };
            }
        }
        out.opens = way;
        out.returns = self.same(rest, &w);
        // Many a button turns something on and, pressed again, off.
        if kind == Some(Kind::Button) && !out.returns && ran.quiet {
            let mut again = w.fork().expect("a simulated world");
            click(&mut again);
            self.run(&mut again, AFTER)?;
            out.toggles = self.same(rest, &again);
        }
        self.uncertain(&w, uncertain);
        out.lost = self.lost(&mut w);
        Ok(out)
    }

    /// Whether every block of the design is as in another world.
    fn same(&self, a: &World, b: &World) -> bool {
        let o = a.origin();
        let (a, b) = (sim_of(a), sim_of(b));
        self.design.area.volume() < 400_000 && self.design.area.iter().all(|p| a.get(p + o) == b.get(p + o))
    }

    /// The kinds of block that did something, by how many of them did.
    fn moved(&self, changes: &[Change], but: Pos) -> Vec<(String, usize)> {
        let mut places: BTreeMap<String, BTreeSet<Pos>> = BTreeMap::new();
        for c in changes.iter().filter(|c| c.pos != but) {
            let (from, to) = (self.data.to_state(c.from), self.data.to_state(c.to));
            // Wire and torches only pass on what others do.
            let does = ["extended", "open", "lit", "triggered", "crafting", "note"];
            let telling = from.name == to.name && does.iter().any(|k| from.get(k) != to.get(k));
            let quiet = ["redstone_torch", "redstone_wall_torch"].contains(&to.short_name());
            if telling && !quiet {
                places.entry(to.short_name().to_string()).or_default().insert(c.pos);
            }
        }
        let mut out: Vec<(String, usize)> = places.into_iter().map(|(k, v)| (k, v.len())).collect();
        out.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        out.truncate(5);
        out
    }

    /// Whether blocks went far outside the design.
    fn travels(&self, changes: &[Change]) -> bool {
        let near = self.area.grow(6);
        changes.iter().filter(|c| !near.contains(c.pos) && self.full(c.to)).take(3).count() == 3
    }

    fn uncertain(&self, w: &World, out: &mut Vec<String>) {
        for n in sim_of(w).notes().iter().filter(|n| n.kind == NoteKind::NotCopied) {
            // A field of an entity's tag that is kept and matters to no machine.
            if n.what.contains(" is loaded with ") {
                continue;
            }
            let what = format!("{}: {}", n.block.trim_start_matches("minecraft:"), n.what);
            if out.len() < 4 && !out.contains(&what) {
                out.push(what);
            }
        }
    }

    /// Parts of the machine that broke off.
    fn lost(&self, w: &mut World<'static>) -> Vec<(String, usize)> {
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        for d in w.simulator_mut().expect("a simulated world").take_dropped() {
            let name = d.state.trim_start_matches("minecraft:").split('[').next().unwrap_or_default().to_string();
            if super::is_part(&name) {
                *all.entry(name).or_default() += 1;
            }
        }
        all.into_iter().collect()
    }

    /// How many items each container holds, those of each kind.
    fn held(&self, w: &World) -> BTreeMap<Pos, BTreeMap<String, u32>> {
        let (sim, o) = (sim_of(w), w.origin());
        let mut out = BTreeMap::new();
        for (p, _) in self.design.solid().filter(|(_, s)| container_size(s.short_name()).is_some()).take(4000) {
            let mut n = BTreeMap::new();
            let tag = sim.block_entity_data(p + o);
            tag.iter().flat_map(slots_of).for_each(|s| *n.entry(s.item).or_default() += s.count);
            out.insert(p, n);
        }
        out
    }

    /// Puts items where nothing else puts any, and tells where they come to.
    fn feed(&self, rest: &World<'static>) -> Result<Option<Flow>> {
        let name = |p: Pos| self.design.try_get(p).map_or("air", |s| s.short_name());
        let facing = |p: Pos| self.design.try_get(p).and_then(|s| s.get("facing")).and_then(|f| Dir::parse(f));
        let gives = |p: Pos| ["hopper", "dropper"].contains(&name(p));
        let given = |p: Pos| Dir::ALL.iter().any(|d| gives(p.offset(*d)) && facing(p.offset(*d)) == Some(d.opposite()));
        let holds = |n: &str| n == "chest" || n == "barrel" || n == "trapped_chest";
        let below = |p: Pos| p.offset(Dir::Down);
        let all = self.design.solid().filter(|(p, _)| !given(*p));
        let mut from: Vec<(u8, Pos)> = all
            .filter_map(|(p, s)| match s.short_name() {
                n if holds(n) && name(below(p)) == "hopper" => Some((0, p)),
                "hopper" if !holds(name(p.offset(Dir::Up))) && name(p.offset(Dir::Up)) != "hopper" => Some((1, p)),
                _ => None,
            })
            .collect();
        from.sort_by_key(|(k, p)| (*k, std::cmp::Reverse(p.y)));
        let before = self.held(rest);
        // A filter only lets through what it holds already.
        let mut kinds: BTreeMap<&str, u32> = BTreeMap::new();
        for (p, n) in &before {
            if name(*p) == "hopper" {
                n.iter().filter(|(_, n)| **n > 1).for_each(|(k, n)| *kinds.entry(k).or_default() += n);
            }
        }
        let item = kinds.into_iter().max_by_key(|(_, n)| *n).map_or("cobblestone", |(k, _)| k).to_string();
        let mut best: Option<Flow> = None;
        for (_, at) in from.into_iter().take(3) {
            if self.late() {
                break;
            }
            let mut w = rest.fork().expect("a simulated world");
            let put = Op::Insert { at, item: item.clone(), count: Some(16), slot: None };
            if !w.run(&put).is_ok_and(|d| !d.failed) {
                continue;
            }
            self.run(&mut w, AFTER)?;
            let (_, to) = gains(&before, &self.held(&w));
            let far = |p: &Pos| *p != at && (p.x - at.x).abs() + (p.y - at.y).abs() + (p.z - at.z).abs() > 1;
            let ends = to.into_iter().filter(|(p, _)| far(p) && name(*p) != "hopper").max_by_key(|(_, n)| *n);
            if let Some((to, n)) = ends
                && best.as_ref().is_none_or(|b| n > b.count)
            {
                best = Some(Flow { from: Some(at), to, item: item.clone(), count: n, parted: None });
            }
        }
        if let Some(b) = &mut best {
            b.parted = self.parted(rest, &before, b)?;
        }
        Ok(best)
    }

    fn is_hopper(&self, p: Pos) -> bool {
        self.design.try_get(p).is_some_and(|s| s.short_name() == "hopper")
    }

    /// Whether the way items take depends on what they are: another item, put in with those of
    /// `flow`, must come to a place of its own, and none of it to where they went. In a hopper it may only be stuck.
    fn parted(&self, rest: &World<'static>, before: &Held, flow: &Flow) -> Result<Option<String>> {
        let Some(at) = flow.from else { return Ok(None) };
        // One that stacks and one that does not, as machines part these too.
        for other in ["cobblestone", "diamond_sword"].into_iter().filter(|o| *o != flow.item) {
            if self.late() {
                break;
            }
            let mut w = rest.fork().expect("a simulated world");
            for (item, n) in [(flow.item.as_str(), 8), (other, 1), (flow.item.as_str(), 8), (other, 1)] {
                let put = Op::Insert { at, item: item.into(), count: Some(n), slot: None };
                if !w.run(&put).is_ok_and(|d| !d.failed) {
                    return Ok(None);
                }
            }
            self.run(&mut w, AFTER)?;
            let after = self.held(&w);
            let more = |item: &str| -> BTreeSet<Pos> {
                let n = |h: &Held, p: &Pos| h.get(p).and_then(|k| k.get(item)).copied().unwrap_or(0);
                after.keys().filter(|p| **p != at && n(&after, p) > n(before, p)).copied().collect()
            };
            let (these, those) = (more(&flow.item), more(other));
            if these.contains(&flow.to) && !those.contains(&flow.to) && those.iter().any(|p| !self.is_hopper(*p)) {
                return Ok(Some(other.to_string()));
            }
        }
        Ok(None)
    }

    /// Lets plants grow fast and tells what of it is gathered.
    fn grow(&self) -> Result<Option<Flow>> {
        let mut w = self.world(600)?;
        let before = self.held(&w);
        for _ in 0..12 {
            if self.late() {
                break;
            }
            w.simulator_mut().expect("a simulated world").run(100);
        }
        let after = self.held(&w);
        let mut best: Option<Flow> = None;
        let mut sums: BTreeMap<&str, (u32, Pos)> = BTreeMap::new();
        for (p, now) in &after {
            for (item, n) in now {
                let more = n.saturating_sub(before.get(p).and_then(|b| b.get(item)).copied().unwrap_or(0));
                if more > 0 {
                    let s = sums.entry(item).or_insert((0, *p));
                    s.0 += more;
                    s.1 = *p;
                }
            }
        }
        // What it held already goes round in it, and its own blocks are no harvest.
        let own = |item: &str| {
            before.values().any(|n| n.contains_key(item)) || self.design.solid().any(|(_, s)| s.short_name() == item && !grows(item))
        };
        for (item, (count, to)) in sums.into_iter().filter(|(item, _)| ["melon", "pumpkin"].contains(item) || !own(item)) {
            if best.as_ref().is_none_or(|b| count > b.count) {
                best = Some(Flow { from: None, to, item: item.to_string(), count, parted: None });
            }
        }
        Ok(best)
    }

    fn opening(&self, rest: &World, now: &World, touched: &HashSet<Pos>) -> Option<Opening> {
        let opened = self.way(rest, now, touched);
        // Many a door is saved open.
        let shut = self.way(now, rest, touched).map(|w| Opening { shuts: true, ..w });
        [opened, shut].into_iter().flatten().max_by_key(|w| (w.cells(), !w.shuts))
    }

    /// The largest flat rectangle that is free in `open` and filled in `closed`, that can be gone
    /// through and has a frame.
    fn way(&self, closed: &World, open: &World, touched: &HashSet<Pos>) -> Option<Opening> {
        let o = open.origin();
        let (was, is) = (sim_of(closed), sim_of(open));
        let filled = |p: Pos| self.full(was.get(p + o));
        let cells: HashSet<Pos> =
            touched.iter().copied().filter(|p| self.area.contains(*p) && filled(*p) && self.free(is, *p + o)).collect();
        if cells.is_empty() || cells.len() > 600 {
            return None;
        }
        let mut best: Option<Opening> = None;
        for (axis, through, right, up) in [
            (Axis::Y, Pos::new(0, 1, 0), Pos::new(1, 0, 0), Pos::new(0, 0, 1)),
            (Axis::X, Pos::new(1, 0, 0), Pos::new(0, 0, 1), Pos::new(0, 1, 0)),
            (Axis::Z, Pos::new(0, 0, 1), Pos::new(1, 0, 0), Pos::new(0, 1, 0)),
        ] {
            let along = |p: Pos, a: Pos, n: i32| Pos::new(p.x + a.x * n, p.y + a.y * n, p.z + a.z * n);
            let clear = |p: Pos| {
                let (a, b) = (along(p, through, 1), along(p, through, -1));
                cells.contains(&p) && self.free(is, a + o) && self.free(is, b + o) && (!filled(a) || !filled(b))
            };
            let good: HashSet<Pos> = cells.iter().copied().filter(|p| clear(*p)).collect();
            for &at in &good {
                let mut most = WIDEST;
                for h in 1..=WIDEST {
                    let row = |w: i32| good.contains(&along(along(at, right, w), up, h - 1));
                    most = (0..most).take_while(|w| row(*w)).count() as i32;
                    if most == 0 {
                        break;
                    }
                    let found = Opening { at, width: most as u32, height: h as u32, axis, shuts: false, back: false };
                    let tall = axis == Axis::Y || h >= 2;
                    if tall && found.cells() >= 2 && best.as_ref().is_none_or(|b| found.cells() > b.cells()) {
                        let side = |w: i32, h: i32| self.data.boxes(is.get(along(along(at, right, w), up, h) + o)).is_empty();
                        let edge = (0..most).flat_map(|w| [(w, -1), (w, h)]).chain((0..h).flat_map(|k| [(-1, k), (most, k)]));
                        let (mut all, mut open) = (0, 0);
                        edge.for_each(|(w, h)| {
                            all += 1;
                            open += usize::from(side(w, h));
                        });
                        // A door without its wall has at least what it slides into.
                        if open * 2 <= all {
                            best = Some(found);
                        }
                    }
                }
            }
        }
        best
    }
}

type Held = BTreeMap<Pos, BTreeMap<String, u32>>;

/// How many items came into containers, and into which.
fn gains(before: &Held, after: &Held) -> (u32, Vec<(Pos, u32)>) {
    let sum = |h: &Held, p: &Pos| h.get(p).map_or(0, |n| n.values().sum::<u32>());
    let all: Vec<(Pos, u32)> =
        after.keys().map(|p| (*p, sum(after, p).saturating_sub(sum(before, p)))).filter(|(_, n)| *n > 0).collect();
    (all.iter().map(|(_, n)| n).sum(), all)
}

/// A design brought to this game's version, as it stands once it is loaded.
pub fn settled(data: &Arc<GameData>, s: &mut rdk_schematic::Schematic) -> Result<()> {
    let up = rdk_schematic::upgrade(s)?;
    crate::read_states(data, &mut s.volume);
    let v = &mut s.volume;
    if up.flattened.is_empty() || v.area.size().y > 370 {
        return Ok(());
    }
    // What the flattening could not know from a block alone hangs on what is beside it.
    let corner = |p: Pos| (p.x, p.y, p.z);
    let mut setup = Setup::new(corner(v.area.min), corner(v.area.max));
    setup.origin.y = -60;
    let mut w = World::sim(data.clone(), 1, Vec::new());
    w.reset(&setup)?;
    let mut bare = v.clone();
    bare.entities.clear();
    w.paste(&bare)?;
    let o = w.origin();
    let at: Vec<Pos> = up.flattened.iter().map(|p| *p + o).collect();
    let sim = w.simulator_mut().expect("a simulated world");
    sim.settle_flattened(&at);
    for p in up.flattened {
        v.set(p, data.to_state(sim.get(p + o)));
    }
    Ok(())
}

/// Blocks of a design this game does not have.
pub fn unknown(data: &GameData, v: &Volume) -> Result<()> {
    let bad: BTreeSet<String> =
        v.counts().iter().filter(|(b, _)| data.id_of(b).is_err()).map(|(b, _)| b.short_name().to_string()).collect();
    if !bad.is_empty() {
        let names: Vec<String> = bad.into_iter().take(5).collect();
        bail!("this game does not have {}", names.join(", "));
    }
    Ok(())
}

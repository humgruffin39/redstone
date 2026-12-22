//! What a design costs: its size and blocks, the work it gives the server, and the time that takes.
//!
//! Three things of different worth, kept apart:
//! - [`count`] runs the design on the simulator and counts the work. Counts are exact and the same
//!   on every machine, but one kind of work does not compare with another.
//! - [`time`] measures the design on the real game. That is the time itself, on one machine, with
//!   the mods it has.
//! - [`Rates`] turns counts into time. They come from nothing but designs both counted and timed
//!   ([`Sample`]); work that no sample did has no rate and is reported as such. With no rates there
//!   are only counts.

use crate::{Op, Setup, World, short};
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use rdk_core::{Area, Pos, Volume};
use rdk_real::Server;
use rdk_real::timing::{self, Plan, Rig, Timing};
use rdk_schematic::materials::{Materials, materials};
use rdk_sim::meter::{Counts, Row, Work};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// A design and how to run it, the same way on either side.
#[derive(Clone, Debug)]
pub struct Job {
    /// The world; its area holds the design and all it moves, and is what is measured.
    pub setup: Setup,
    /// Pasted with no updates.
    pub design: Option<Volume>,
    /// Done next, to build it or to set it going.
    pub start: Vec<Op>,
    /// Ticks run before measuring, so that what happens only once is over.
    pub settle: u32,
    /// Ticks measured: a multiple of the machine's cycle, if it has one.
    pub ticks: u32,
}

impl Job {
    pub fn new(setup: Setup) -> Job {
        Job { setup, design: None, start: Vec::new(), settle: 100, ticks: 1000 }
    }

    /// Starts `w` with the design standing in it.
    fn put(&self, w: &mut World) -> Result<()> {
        w.reset(&self.setup)?;
        if let Some(v) = &self.design {
            let failed = w.paste(v)?;
            if !failed.is_empty() {
                bail!("not all of the design could be made: {}", failed.join("; "));
            }
        }
        for op in &self.start {
            w.run(op)?;
        }
        Ok(())
    }
}

/// How big a design is and what it takes to build.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Bulk {
    /// The box around its blocks: east, up, south.
    pub size: [i32; 3],
    /// Blocks other than air.
    pub blocks: usize,
    pub materials: Materials,
    /// By type, most first.
    pub entities: Vec<(String, usize)>,
}

impl Bulk {
    pub fn of(v: &Volume, data: &GameData) -> Bulk {
        let mut entities: BTreeMap<String, usize> = BTreeMap::new();
        for e in &v.entities {
            *entities.entry(short(&e.id)).or_default() += 1;
        }
        let mut entities: Vec<_> = entities.into_iter().collect();
        entities.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let size = v.bounds().map_or(Pos::ZERO, |b| b.size());
        Bulk {
            size: [size.x, size.y, size.z],
            blocks: v.counts().iter().map(|(_, n)| n).sum(),
            materials: materials(v, data),
            entities,
        }
    }
}

/// One kind of work, as a mean over ticks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Amount {
    pub work: Work,
    pub per_tick: f64,
    /// In a tick where the machine waits, and in one where it does something.
    pub idle: f64,
    pub active: f64,
    /// The most in one tick, and which of the ticks measured that was, from 0.
    pub peak: u64,
    pub peak_tick: u64,
}

/// What does a kind of work, and how much of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cause {
    pub work: Work,
    /// A block or entity type; empty where the work belongs to neither.
    pub what: String,
    pub per_tick: f64,
    /// Its part of all the work of this kind.
    pub share: f64,
    /// In how many places it does it, and the one that does the most.
    pub places: usize,
    pub worst: Option<Pos>,
}

/// The work of a design, from the simulator.
#[derive(Clone, Debug, Serialize)]
pub struct Load {
    pub bulk: Bulk,
    pub ticks: u64,
    /// The ticks in which a block changed or an item moved.
    pub active_ticks: u64,
    /// Every kind of work it did.
    pub work: Vec<Amount>,
    /// What the simulator does not copy, so what the counts may lack.
    pub notes: Vec<String>,
    /// By place, in the design's own positions.
    #[serde(skip)]
    pub rows: Vec<Row>,
}

/// Runs a job on the simulator and counts the work done in its area.
pub fn count(w: &mut World, job: &Job) -> Result<Load> {
    if !w.is_sim() {
        bail!("only the simulator counts work; the game can be timed instead");
    }
    if job.ticks == 0 {
        bail!("there are no ticks to count in");
    }
    w.take_notes();
    job.put(w)?;
    let bulk = Bulk::of(&w.volume(job.setup.area)?, &w.data().clone());
    w.tick(job.settle)?;
    counted(w, bulk, Some(job.setup.area), |w| w.tick(job.ticks))
}

/// Counts the work done while `run` goes on in a world that stands already. Its size and blocks are
/// those of `area`; the work is that done there if `only`, and all there is if not.
pub fn measure(
    w: &mut World,
    area: Area,
    only: bool,
    run: impl FnOnce(&mut World) -> Result<()>,
) -> Result<Load> {
    w.take_notes();
    let bulk = Bulk::of(&w.volume(area)?, &w.data().clone());
    counted(w, bulk, only.then_some(area), run)
}

fn counted(
    w: &mut World,
    bulk: Bulk,
    area: Option<Area>,
    run: impl FnOnce(&mut World) -> Result<()>,
) -> Result<Load> {
    let o = w.origin();
    let sim = w.simulator_mut().context("not the simulator")?;
    sim.measure(area.map(|a| Area::new(a.min + o, a.max + o)));
    let ran = run(w);
    let sim = w.simulator_mut().context("not the simulator")?;
    let counts = sim.take_counts();
    sim.stop_measuring();
    ran?;
    if counts.ticks.is_empty() {
        bail!("there are no ticks to count in");
    }
    Ok(Load::new(bulk, counts, o, w.take_notes()))
}

impl Load {
    fn new(bulk: Bulk, counts: Counts, origin: Pos, notes: Vec<String>) -> Load {
        let ticks = counts.ticks.len() as u64;
        let active_ticks = counts.ticks_when(true);
        let first = counts.ticks.first().map_or(0, |t| t.tick);
        let work = Work::ALL
            .into_iter()
            .filter(|&work| counts.total(work) > 0)
            .map(|work| {
                let (peak, at) = counts.peak(work).unwrap_or_default();
                Amount {
                    work,
                    per_tick: ratio(counts.total(work), ticks),
                    idle: ratio(counts.total_when(work, false), ticks - active_ticks),
                    active: ratio(counts.total_when(work, true), active_ticks),
                    peak,
                    peak_tick: at - first,
                }
            })
            .collect();
        let rows = counts.rows.into_iter().map(|r| Row { pos: r.pos.map(|p| p - origin), ..r }).collect();
        Load { bulk, ticks, active_ticks, work, notes, rows }
    }

    /// How often a tick does `work`, on average.
    pub fn per_tick(&self, work: Work) -> f64 {
        self.work.iter().find(|a| a.work == work).map_or(0.0, |a| a.per_tick)
    }

    /// What does each kind of work, the `top` of each that do the most, in the whole design or in
    /// one part of it.
    pub fn causes(&self, part: Option<Area>, top: usize) -> Vec<Cause> {
        /// Of one type: its work, the places it is in, and the most in one of them.
        #[derive(Default)]
        struct Sum {
            n: u64,
            places: usize,
            worst: Option<(u64, Pos)>,
        }
        let mut kinds: BTreeMap<Work, BTreeMap<&str, Sum>> = BTreeMap::new();
        for r in &self.rows {
            if part.is_some_and(|a| !r.pos.is_some_and(|p| a.contains(p))) {
                continue;
            }
            let n = r.idle + r.active;
            let s = kinds.entry(r.work).or_default().entry(&r.what).or_default();
            s.n += n;
            if let Some(p) = r.pos {
                s.places += 1;
                if s.worst.is_none_or(|(most, _)| n > most) {
                    s.worst = Some((n, p));
                }
            }
        }
        let mut out = Vec::new();
        for (work, by_what) in kinds {
            let all: u64 = by_what.values().map(|s| s.n).sum();
            let mut list: Vec<_> = by_what.into_iter().collect();
            list.sort_by(|a, b| b.1.n.cmp(&a.1.n));
            out.extend(list.into_iter().take(top).map(|(what, s)| Cause {
                work,
                what: what.to_string(),
                per_tick: ratio(s.n, self.ticks),
                share: ratio(s.n, all),
                places: s.places,
                worst: s.worst.map(|w| w.1),
            }));
        }
        out
    }
}

fn ratio(a: u64, b: u64) -> f64 {
    if b == 0 { 0.0 } else { a as f64 / b as f64 }
}

/// A number of two designs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Both {
    pub a: f64,
    pub b: f64,
}

/// How the work of one type differs between two designs, per tick.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shift {
    pub work: Work,
    pub what: String,
    pub a: f64,
    pub b: f64,
}

/// Two designs side by side.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    pub size: [[i32; 3]; 2],
    pub blocks: Both,
    /// Items to place that one needs more of than the other: how many each needs.
    pub items: Vec<(String, u64, u64)>,
    pub active_share: Both,
    /// Every kind of work either does, per tick.
    pub work: Vec<(Work, Both)>,
    /// For each kind of work, the types that differ the most.
    pub shifts: Vec<Shift>,
    /// Nanoseconds a tick, where there are rates.
    pub time: Option<[Estimate; 2]>,
}

/// Compares two loads, `top` types for each kind of work.
pub fn compare(a: &Load, b: &Load, rates: Option<&Rates>, top: usize) -> Comparison {
    let mut items: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for n in &a.bulk.materials.blocks {
        items.entry(short(&n.item)).or_default().0 += n.count;
    }
    for n in &b.bulk.materials.blocks {
        items.entry(short(&n.item)).or_default().1 += n.count;
    }
    let mut items: Vec<_> = items.into_iter().filter(|(_, (x, y))| x != y).map(|(i, (x, y))| (i, x, y)).collect();
    items.sort_by_key(|(_, x, y)| std::cmp::Reverse(x.abs_diff(*y)));

    let mut types: BTreeMap<(Work, &str), Both> = BTreeMap::new();
    for r in &a.rows {
        types.entry((r.work, &r.what)).or_insert(Both { a: 0.0, b: 0.0 }).a += ratio(r.idle + r.active, a.ticks);
    }
    for r in &b.rows {
        types.entry((r.work, &r.what)).or_insert(Both { a: 0.0, b: 0.0 }).b += ratio(r.idle + r.active, b.ticks);
    }
    let mut shifts = Vec::new();
    for work in Work::ALL {
        let mut of: Vec<Shift> = types
            .range((work, "")..)
            .take_while(|((w, _), _)| *w == work)
            .filter(|(_, n)| (n.a - n.b).abs() > 1e-9)
            .map(|((_, what), n)| Shift { work, what: what.to_string(), a: n.a, b: n.b })
            .collect();
        of.sort_by(|x, y| (y.a - y.b).abs().total_cmp(&(x.a - x.b).abs()));
        shifts.extend(of.into_iter().take(top));
    }
    Comparison {
        size: [a.bulk.size, b.bulk.size],
        blocks: Both { a: a.bulk.blocks as f64, b: b.bulk.blocks as f64 },
        items,
        active_share: Both { a: ratio(a.active_ticks, a.ticks), b: ratio(b.active_ticks, b.ticks) },
        work: Work::ALL
            .into_iter()
            .map(|w| (w, Both { a: a.per_tick(w), b: b.per_tick(w) }))
            .filter(|(_, n)| n.a > 0.0 || n.b > 0.0)
            .collect(),
        shifts,
        time: rates.map(|r| [r.estimate(a), r.estimate(b)]),
    }
}

/// Runs a job on the real game in turn with an empty world, and tells what it adds to a tick.
pub fn time(server: &mut Server, data: &Arc<GameData>, job: &Job, plan: &Plan) -> Result<Timing> {
    timing::measure(server, &mut Bench { data, job }, plan)
}

/// How carefully to time a job, unless something else is wanted.
pub fn plan(job: &Job) -> Plan {
    let (a, o) = (job.setup.area, job.setup.origin);
    Plan { ticks: job.ticks, settle: job.settle, ..Plan::new(Area::new(a.min + o, a.max + o)) }
}

struct Bench<'a> {
    data: &'a Arc<GameData>,
    job: &'a Job,
}

impl Rig for Bench<'_> {
    fn ready(&mut self, server: &mut Server, design: bool) -> Result<()> {
        let mut w = World::game(server, self.data.clone());
        if design {
            self.job.put(&mut w)?
        } else {
            w.reset(&self.job.setup)?
        }
        // Writing down every change would be timed along with it.
        server.call("watch", json!({ "areas": [] }))?;
        Ok(())
    }
}

/// What a design does in a tick on average, and the time that takes on the real game.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub name: String,
    /// Per tick, by [`term`].
    pub work: BTreeMap<String, f64>,
    /// Nanoseconds a tick, and how far the measurements spread around it.
    pub ns: f64,
    pub spread: f64,
}

impl Sample {
    pub fn new(name: &str, load: &Load, timing: &Timing) -> Sample {
        let added = timing.whole.added;
        let work = terms(load, |r| ratio(r.idle + r.active, load.ticks)).0;
        Sample { name: name.to_string(), work, ns: added.median, spread: (added.high - added.low) / 2.0 }
    }
}

/// What a row's time is reckoned by; `None` for work that is part of what another row says, that
/// the server thread does not do, or that it does only for players, of whom a measurement has none.
fn term(r: &Row) -> Option<String> {
    match r.work {
        Work::HopperTouched
        | Work::LightCheck
        | Work::LightStep
        | Work::BlockSent
        | Work::BlockPacket
        | Work::EventPacket
        | Work::EntityPacket => None,
        // What the hopper did is counted on its own.
        Work::BlockEntityTick if r.what == "hopper" => None,
        Work::BlockEntityTick | Work::EntityTick => Some(format!("{} {}", r.work.name(), r.what)),
        w => Some(w.name().to_string()),
    }
}

/// `f` summed over the rows of each term, and the kinds of work that have no term.
fn terms(load: &Load, f: impl Fn(&Row) -> f64) -> (BTreeMap<String, f64>, BTreeSet<Work>) {
    let (mut sums, mut left) = (BTreeMap::new(), BTreeSet::new());
    for r in &load.rows {
        match term(r) {
            Some(t) => *sums.entry(t).or_insert(0.0) += f(r),
            None if r.work == Work::BlockEntityTick || r.work == Work::HopperTouched => {}
            None => {
                left.insert(r.work);
            }
        }
    }
    (sums, left)
}

/// How far the rates miss samples they were not made from, as a part of the measured time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Miss {
    pub median: f64,
    pub worst: f64,
    /// Of how many samples; the others did work that no other sample did.
    pub samples: usize,
}

/// Nanoseconds for each kind of work, from designs both counted and timed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    pub ns: BTreeMap<String, f64>,
    /// Work the samples only did together with other work, so that how the time divides between
    /// them is a guess, though their sum is not.
    pub entangled: Vec<String>,
    pub miss: Option<Miss>,
    pub samples: Vec<Sample>,
    /// What the samples were timed with; the rates hold for nothing else.
    pub java: String,
    pub mods: BTreeMap<String, String>,
}

/// Time reckoned from counts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Estimate {
    /// Nanoseconds a tick on the server thread.
    pub ns: f64,
    pub idle_ns: f64,
    pub active_ns: f64,
    /// By kind of work, the most first.
    pub by_work: Vec<(String, f64)>,
    /// What the work without a rate comes to, per tick: `ns` lacks it.
    pub unrated: Vec<(String, f64)>,
    /// Work outside the server thread or for players, which no rate covers.
    pub outside: Vec<Work>,
    /// How far such an estimate is off, as [`Rates::miss`].
    pub miss: Option<Miss>,
}

impl Rates {
    /// Finds the rates that fit the samples best; none are below zero. Each sample counts by how
    /// surely it was measured.
    pub fn fit(samples: Vec<(Sample, &Timing)>) -> Result<Rates> {
        let Some((_, first)) = samples.first() else { bail!("no samples to fit rates to") };
        let (java, mods) = (first.java.clone(), first.mods.clone());
        if samples.iter().any(|(_, t)| t.java != java || t.mods != mods) {
            bail!("the samples were timed with different versions of Java or of the mods");
        }
        let samples: Vec<Sample> = samples.into_iter().map(|(s, _)| s).collect();
        let ns = solve(&samples.iter().collect::<Vec<_>>());
        let entangled = entangled(&samples);
        let miss = miss(&samples);
        Ok(Rates { ns, entangled, miss, samples, java, mods })
    }

    /// Where the rates of a profile are kept.
    pub fn path(profile: &str) -> PathBuf {
        rdk_real::home().join(".rdk").join("instances").join(profile).join("rates.json")
    }

    /// The rates measured for a profile, or `None` when nothing has been measured.
    pub fn load(profile: &str) -> Result<Option<Rates>> {
        let path = Rates::path(profile);
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)?;
        Ok(Some(serde_json::from_str(&text).with_context(|| format!("bad rates in {}", path.display()))?))
    }

    pub fn save(&self, profile: &str) -> Result<()> {
        Ok(std::fs::write(Rates::path(profile), serde_json::to_string_pretty(self)?)?)
    }

    /// The time the work of `load` takes, as far as there are rates.
    pub fn estimate(&self, load: &Load) -> Estimate {
        let idle_ticks = load.ticks - load.active_ticks;
        let (all, outside) = terms(load, |r| ratio(r.idle + r.active, load.ticks));
        let sum = |f: &dyn Fn(&Row) -> f64| -> f64 {
            terms(load, f).0.iter().filter_map(|(t, n)| Some(n * self.ns.get(t)?)).sum()
        };
        let mut by_work: Vec<_> = all.iter().filter_map(|(t, n)| Some((t.clone(), n * self.ns.get(t)?))).collect();
        by_work.sort_by(|a, b| b.1.total_cmp(&a.1));
        Estimate {
            ns: by_work.iter().map(|w| w.1).sum(),
            idle_ns: sum(&|r| ratio(r.idle, idle_ticks)),
            active_ns: sum(&|r| ratio(r.active, load.active_ticks)),
            by_work,
            unrated: all.into_iter().filter(|(t, _)| !self.ns.contains_key(t)).collect(),
            outside: outside.into_iter().collect(),
            miss: self.miss,
        }
    }
}

/// The terms of the samples, and each sample as a row of them and a time, both divided by how
/// unsure that time is.
fn weighed<'a>(samples: &[&'a Sample]) -> (Vec<&'a str>, Vec<(Vec<f64>, f64)>) {
    let names: BTreeSet<&str> = samples.iter().flat_map(|s| s.work.keys().map(String::as_str)).collect();
    let names: Vec<&str> = names.into_iter().collect();
    let rows = samples
        .iter()
        .map(|s| {
            // The model itself is no better than a few parts in a hundred, however sure the clock.
            let unsure = s.spread.max(0.05 * s.ns.abs()).max(1.0);
            (names.iter().map(|&n| s.work.get(n).unwrap_or(&0.0) / unsure).collect(), s.ns / unsure)
        })
        .collect();
    (names, rows)
}

/// Least squares with no rate below zero, one rate at a time until none moves.
fn solve(samples: &[&Sample]) -> BTreeMap<String, f64> {
    let (names, rows) = weighed(samples);
    let mut x = vec![0.0; names.len()];
    let mut left: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let norm: Vec<f64> = (0..names.len()).map(|j| rows.iter().map(|r| r.0[j] * r.0[j]).sum()).collect();
    for _ in 0..200_000 {
        let mut moved = 0.0f64;
        for j in 0..names.len() {
            let pull: f64 = rows.iter().zip(&left).map(|(r, l)| r.0[j] * l).sum();
            let new = (x[j] + pull / norm[j]).max(0.0);
            let step = new - x[j];
            if step != 0.0 {
                rows.iter().zip(&mut left).for_each(|(r, l)| *l -= r.0[j] * step);
                x[j] = new;
                moved = moved.max(step.abs() / new.max(1e-3));
            }
        }
        if moved < 1e-10 {
            break;
        }
    }
    names.into_iter().map(str::to_string).zip(x).collect()
}

/// The terms whose amounts over the samples the other terms' amounts add up to, nearly.
fn entangled(samples: &[Sample]) -> Vec<String> {
    let (names, rows) = weighed(&samples.iter().collect::<Vec<_>>());
    let column = |j: usize| rows.iter().map(|r| r.0[j]).collect::<Vec<f64>>();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    /// Less than this part of a column's square is nothing.
    const NOTHING: f64 = 1e-3;
    let on_its_own = |j: usize| {
        // Gram-Schmidt: what is left of the column once the others are taken out of it.
        let mut basis: Vec<Vec<f64>> = Vec::new();
        for k in (0..names.len()).filter(|&k| k != j).chain([j]) {
            let c = column(k);
            let whole = dot(&c, &c);
            let mut rest = c;
            for _ in 0..2 {
                for b in &basis {
                    let d = dot(&rest, b);
                    rest.iter_mut().zip(b).for_each(|(r, b)| *r -= d * b);
                }
            }
            let len = dot(&rest, &rest);
            if k == j {
                return len > NOTHING * whole;
            }
            if len > 1e-12 * whole {
                basis.push(rest.iter().map(|r| r / len.sqrt()).collect());
            }
        }
        false
    };
    (0..names.len()).filter(|&j| !on_its_own(j)).map(|j| names[j].to_string()).collect()
}

/// Reckons each sample from rates made of the others.
fn miss(samples: &[Sample]) -> Option<Miss> {
    let mut off: Vec<f64> = Vec::new();
    for (i, s) in samples.iter().enumerate() {
        let others: Vec<&Sample> = samples.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, s)| s).collect();
        let known: HashSet<&String> = others.iter().flat_map(|s| s.work.keys()).collect();
        if s.ns <= 0.0 || !s.work.keys().all(|w| known.contains(w)) {
            continue;
        }
        let ns = solve(&others);
        let guess: f64 = s.work.iter().map(|(w, n)| n * ns[w]).sum();
        off.push((guess - s.ns).abs() / s.ns);
    }
    off.sort_by(f64::total_cmp);
    Some(Miss { median: *off.get(off.len() / 2)?, worst: *off.last()?, samples: off.len() })
}

/// Designs to fit rates to: each does one kind of work much, so that their times can be told apart.
pub fn rigs() -> Vec<(&'static str, Job)> {
    /// The blocks and entities of a rig, for a square of so many blocks a side.
    type Build = fn(i32) -> Vec<Op>;
    let builds: [(&str, i32, Build); 14] = [
        ("idle hoppers", 16, |n| vec![fill(n, 1, "hopper[facing=down]")]),
        ("idle hoppers under chests", 16, |n| vec![fill(n, 2, "barrel"), fill(n, 1, "hopper[facing=down]")]),
        ("locked hoppers", 16, |n| vec![fill(n, 0, "redstone_block"), fill(n, 1, "hopper[facing=down,enabled=false]")]),
        ("hopper clocks", 16, |n| {
            let mut ops = Vec::new();
            for (x, z) in pairs(n) {
                ops.push(set(x, 1, z, "hopper[facing=east]"));
                ops.push(set(x + 1, 1, z, "hopper[facing=west]"));
                ops.push(Op::Insert { at: Pos::new(x, 1, z), item: "stone".into(), count: Some(1), slot: None });
            }
            ops
        }),
        ("observer clocks", 8, |n| {
            pairs(n)
                .flat_map(|(x, z)| [set(x, 1, z, "observer[facing=east]"), set(x + 1, 1, z, "observer[facing=west]")])
                .collect()
        }),
        ("observer clocks with wire", 16, |n| {
            let row = |z| {
                let wire = (2..n).map(move |x| set(x, 1, z, "redstone_wire"));
                wire.chain([set(0, 1, z, "observer[facing=east]"), set(1, 1, z, "observer[facing=west]")])
            };
            (0..n).step_by(4).flat_map(row).collect()
        }),
        ("observer clocks with pistons", 15, |n| {
            let clock = |(x, z)| {
                [
                    set(x, 1, z, "observer[facing=east]"),
                    set(x + 1, 1, z, "observer[facing=west]"),
                    set(x + 2, 1, z, "piston[facing=up]"),
                ]
            };
            pairs(n).flat_map(clock).collect()
        }),
        ("furnaces", 16, |n| vec![fill(n, 1, "furnace")]),
        ("items at rest", 7, |n| penned(n, "item", r#"{Item:{id:"minecraft:stone",count:1},Age:-32768}"#)),
        ("minecarts", 7, |n| penned(n, "minecart", "{}")),
        ("armor stands", 7, |n| penned(n, "armor_stand", "{}")),
        ("pigs without a mind", 7, |n| penned(n, "pig", "{NoAI:1b}")),
        ("pigs", 7, |n| penned(n, "pig", "{}")),
        ("few pigs", 3, |n| penned(n, "pig", "{}")),
    ];
    let mut out = Vec::new();
    for (name, n, build) in builds {
        let mut job = Job::new(Setup::new((0, 0, 0), (15, 4, 15)));
        job.start = vec![fill(16, 0, "stone")];
        job.start.extend(build(n));
        out.push((name, job));
    }
    out
}

fn fill(n: i32, y: i32, state: &str) -> Op {
    Op::Fill { from: Pos::new(0, y, 0), to: Pos::new(n - 1, y, n - 1), state: state.into(), only: None, strict: false }
}

fn set(x: i32, y: i32, z: i32, state: &str) -> Op {
    Op::Set { at: Pos::new(x, y, z), state: state.into(), strict: false }
}

/// The west ends of pairs of blocks with a block between a pair and the next.
fn pairs(n: i32) -> impl Iterator<Item = (i32, i32)> {
    (0..n).step_by(2).flat_map(move |z| (0..n - 1).step_by(3).map(move |x| (x, z)))
}

/// `n` by `n` entities two blocks apart, inside walls two blocks high.
fn penned(n: i32, entity: &str, nbt: &str) -> Vec<Op> {
    let wall = |x0, z0, x1, z1| Op::Fill {
        from: Pos::new(x0, 1, z0),
        to: Pos::new(x1, 2, z1),
        state: "stone".into(),
        only: None,
        strict: false,
    };
    let mut ops = vec![wall(0, 0, 15, 0), wall(0, 15, 15, 15), wall(0, 1, 0, 14), wall(15, 1, 15, 14)];
    let at = |k: i32| f64::from(2 * k) + 1.5;
    for (x, z) in (0..n).flat_map(|x| (0..n).map(move |z| (x, z))) {
        ops.push(Op::Summon { entity: entity.into(), pos: [at(x), 1.0, at(z)], nbt: Some(nbt.into()) });
    }
    ops
}

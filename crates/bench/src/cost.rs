//! What a design costs: its size and blocks, the work it gives the server, and the time that takes.
//!
//! Three things of different worth, kept apart:
//! - [`count`] runs the design on the simulator and counts the work. Counts are exact and the same
//!   on every machine, but one kind of work does not compare with another.
//! - [`time`] measures the design on the real game. That is the time itself, on one machine, with
//!   the mods it has.
//! - [`Rates`] turns counts into time. They come from nothing but designs both counted and timed
//!   ([`Sample`]); work that no sample did has no rate and is reported as such. Other designs, which
//!   no rate was made from, tell how far they are off ([`Rates::prove`]). They hold for the machine
//!   and the mods they were made with ([`Rates::unfit`]). With no rates there are only counts.
//!
//! Which of two designs is lighter is answered by [`Comparison::verdict`], and only as far as the
//! counts or the rates carry it.

use crate::{Op, Setup, World, short};
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use rdk_core::{Area, Pos, Volume};
use rdk_real::Server;
use rdk_real::timing::{self, Plan, Rig, Timing};
use rdk_schematic::materials::{Materials, materials};
use rdk_sim::meter::{Counts, Row, State, Work};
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
    /// Done as measuring starts, its ticks being measured too: the input of a machine that works
    /// only when used.
    pub during: Vec<Op>,
    /// Ticks measured after that: a multiple of the machine's cycle, if it has one.
    pub ticks: u32,
}

impl Job {
    pub fn new(setup: Setup) -> Job {
        Job { setup, design: None, start: Vec::new(), settle: 100, during: Vec::new(), ticks: 1000 }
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

    /// Runs what is measured, or, where the design is not there to be worked, as many ticks.
    fn work(&self, w: &mut World, design: bool) -> Result<()> {
        for op in &self.during {
            match op {
                Op::Until { .. } => bail!("`until` runs for as long as the design makes it; use `tick`"),
                Op::Tick { n } => w.tick(*n)?,
                _ if design => {
                    let done = w.run(op)?;
                    if done.failed {
                        bail!("{op:?} failed: {}", done.said.unwrap_or_default());
                    }
                }
                _ => {}
            }
        }
        w.tick(self.ticks)
    }

    /// The ticks measured in all.
    pub fn measured(&self) -> u32 {
        let n = |op: &Op| if let Op::Tick { n } = op { *n } else { 0 };
        self.ticks + self.during.iter().map(n).sum::<u32>()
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
    /// In a tick where the machine waits, in one where it is held up with items nothing takes, and
    /// in one where it does something.
    pub idle: f64,
    pub blocked: f64,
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
    /// The ticks in which a block changed or a hopper moved an item, and of the others those in
    /// which a hopper had items that nothing took.
    pub active_ticks: u64,
    pub blocked_ticks: u64,
    /// Every kind of work it did.
    pub work: Vec<Amount>,
    /// What the simulator does not copy, so what the counts may lack.
    pub notes: Vec<String>,
    /// By place, in the design's own positions.
    #[serde(skip)]
    pub rows: Vec<Row>,
    /// Each tick's work, by its place in `kinds`.
    #[serde(skip)]
    pub each: Vec<Vec<(u32, u64)>>,
    #[serde(skip)]
    pub kinds: Vec<(Work, String)>,
    /// The updates that a type hears without doing anything (`BlockBehaviour.neighborChanged` and
    /// `updateShape`).
    #[serde(skip)]
    pub inert: BTreeSet<(Work, String)>,
}

/// Runs a job on the simulator and counts the work done in its area.
pub fn count(w: &mut World, job: &Job) -> Result<Load> {
    if !w.is_sim() {
        bail!("only the simulator counts work; the game can be timed instead");
    }
    w.take_notes();
    job.put(w)?;
    let bulk = Bulk::of(&w.volume(job.setup.area)?, &w.data().clone());
    w.tick(job.settle)?;
    counted(w, bulk, Some(job.setup.area), |w| job.work(w, true))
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
    let mut notes = w.take_notes();
    if w.dimensions().len() > 1 {
        let here = w.simulator().map_or("one dimension", |s| s.dimension().id());
        notes.insert(0, format!("only the work in {here} is counted, not that in the other dimensions"));
    }
    let data = w.data().clone();
    Ok(Load::new(bulk, counts, o, notes, &data))
}

impl Load {
    fn new(bulk: Bulk, counts: Counts, origin: Pos, notes: Vec<String>, data: &GameData) -> Load {
        let ticks = counts.ticks.len() as u64;
        let [idle_ticks, blocked_ticks, active_ticks] =
            [State::Waiting, State::Blocked, State::Active].map(|s| counts.ticks_when(s));
        let first = counts.ticks.first().map_or(0, |t| t.tick);
        let work = Work::ALL
            .into_iter()
            .filter(|&work| counts.total(work) > 0)
            .map(|work| {
                let (peak, at) = counts.peak(work).unwrap_or_default();
                Amount {
                    work,
                    per_tick: ratio(counts.total(work), ticks),
                    idle: ratio(counts.total_when(work, State::Waiting), idle_ticks),
                    blocked: ratio(counts.total_when(work, State::Blocked), blocked_ticks),
                    active: ratio(counts.total_when(work, State::Active), active_ticks),
                    peak,
                    peak_tick: at - first,
                }
            })
            .collect();
        let rows = counts.rows.into_iter().map(|r| Row { pos: r.pos.map(|p| p - origin), ..r }).collect();
        let inert = |(work, what): &&(Work, String)| {
            let method = match work {
                Work::NeighborUpdate => "neighborChanged",
                Work::ShapeUpdate => "updateShape",
                _ => return false,
            };
            data.block(&format!("minecraft:{what}")).is_some_and(|b| b.declarer(method).is_none())
        };
        let inert = counts.kinds.iter().filter(inert).cloned().collect();
        let each = counts.ticks.into_iter().map(|t| t.by).collect();
        Load { bulk, ticks, active_ticks, blocked_ticks, work, notes, rows, each, kinds: counts.kinds, inert }
    }

    /// The ticks in which nothing happened and nothing was held up.
    pub fn idle_ticks(&self) -> u64 {
        self.ticks - self.active_ticks - self.blocked_ticks
    }

    /// The states the design was never seen in, which these counts say nothing of.
    pub fn unseen(&self) -> Vec<&'static str> {
        let holds_items = self.rows.iter().any(|r| r.work == Work::BlockEntityTick && r.what == "hopper");
        let mut out = Vec::new();
        if self.active_ticks == 0 {
            out.push("working");
        }
        if self.idle_ticks() == 0 {
            out.push("waiting");
        }
        if self.blocked_ticks == 0 && holds_items {
            out.push("full");
        }
        out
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
            let n = r.all();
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

/// Which of two designs is lighter on the server thread, and what says so.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Both do the same work.
    Same,
    /// This one, 0 or 1, does no more of anything than the other and less of something, so no
    /// weights could turn it round.
    Less(usize),
    /// This one takes less time by the rates, by more than they are off.
    Quicker(usize),
    /// Neither, and why.
    Open(String),
}

/// Two designs side by side.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    pub size: [[i32; 3]; 2],
    pub blocks: Both,
    /// Items to place that one needs more of than the other: how many each needs.
    pub items: Vec<(String, u64, u64)>,
    pub active_share: Both,
    pub blocked_share: Both,
    /// Every kind of work either does, per tick.
    pub work: Vec<(Work, Both)>,
    /// The most of it either does in one tick.
    pub peaks: Vec<(Work, u64, u64)>,
    /// For each kind of work, the types that differ the most.
    pub shifts: Vec<Shift>,
    /// Nanoseconds a tick, where there are rates.
    pub time: Option<[Estimate; 2]>,
    pub verdict: Verdict,
}

/// The work of the server thread, per tick, by kind and, where one type's costs more than
/// another's, by type as well. An update costs the same to send whoever hears it, and more where
/// that block does something about it; what it then asks for is counted by itself.
///
/// A hopper's tick goes on from its cooldown to its lock and then to its tries
/// (`HopperBlockEntity.pushItemsTick`, `tryMoveItems`), so one that gets further also counts as
/// each shorter one: a locked hopper is then no more than an idle one.
fn weights(l: &Load) -> BTreeMap<(Work, &str), f64> {
    let mut out = BTreeMap::new();
    for r in l.rows.iter().filter(|r| on_thread(r.work)) {
        let as_far_as: &[Work] = match r.work {
            // Every tick of a hopper is a block entity's.
            Work::HopperCooling => &[],
            Work::HopperLocked => &[Work::HopperLocked],
            Work::HopperIdle | Work::HopperBlocked => &[Work::HopperLocked, Work::HopperIdle],
            Work::HopperMoved => &[Work::HopperLocked, Work::HopperIdle, Work::HopperMoved],
            _ => std::slice::from_ref(&r.work),
        };
        use Work::{BlockEntityTick, BlockEvent, BlockTick, EntityCollide, EntityMove, EntityTick};
        use Work::{FluidTick, MobThink, NeighborUpdate, RandomTick, ShapeUpdate};
        let by_type = match r.work {
            NeighborUpdate | ShapeUpdate => !l.inert.contains(&(r.work, r.what.clone())),
            BlockTick | FluidTick | RandomTick | BlockEvent | BlockEntityTick => true,
            EntityTick | EntityMove | EntityCollide | MobThink => true,
            _ => false,
        };
        for &w in as_far_as {
            *out.entry((w, "")).or_insert(0.0) += ratio(r.all(), l.ticks);
            if by_type {
                *out.entry((w, r.what.as_str())).or_insert(0.0) += ratio(r.all(), l.ticks);
            }
        }
    }
    out
}

fn verdict(a: &Load, b: &Load, time: Option<&[Estimate; 2]>) -> Verdict {
    let (x, y) = (weights(a), weights(b));
    let no_more = |x: &BTreeMap<(Work, &str), f64>, y: &BTreeMap<(Work, &str), f64>| {
        x.iter().all(|(k, n)| *n <= y.get(k).unwrap_or(&0.0) + 1e-9)
    };
    match (no_more(&x, &y), no_more(&y, &x)) {
        (true, true) => return Verdict::Same,
        (true, false) => return Verdict::Less(0),
        (false, true) => return Verdict::Less(1),
        _ => {}
    }
    let Some([s, t]) = time else {
        return Verdict::Open("each does more of some work, and without rates no kind weighs against another".into());
    };
    let (light, low, high) = if s.ns <= t.ns { (0, s, t) } else { (1, t, s) };
    let Some(miss) = low.miss else {
        return Verdict::Open("nothing tells how far the rates are off".into());
    };
    if !low.unrated.is_empty() {
        let left: Vec<&str> = low.unrated.iter().map(|w| w.0.as_str()).collect();
        return Verdict::Open(format!("the one that seems lighter also does {}, which has no rate", left.join(", ")));
    }
    // The one as slow and the other as quick as the worst of the proofs was.
    if low.ns * (1.0 + miss.worst) < high.ns * (1.0 - miss.worst) {
        Verdict::Quicker(light)
    } else {
        Verdict::Open("the times are closer than the rates can tell".into())
    }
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
        types.entry((r.work, &r.what)).or_insert(Both { a: 0.0, b: 0.0 }).a += ratio(r.all(), a.ticks);
    }
    for r in &b.rows {
        types.entry((r.work, &r.what)).or_insert(Both { a: 0.0, b: 0.0 }).b += ratio(r.all(), b.ticks);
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
    let time = rates.map(|r| [r.estimate(a), r.estimate(b)]);
    let peak = |l: &Load, w: Work| l.work.iter().find(|a| a.work == w).map_or(0, |a| a.peak);
    Comparison {
        size: [a.bulk.size, b.bulk.size],
        blocks: Both { a: a.bulk.blocks as f64, b: b.bulk.blocks as f64 },
        items,
        active_share: Both { a: ratio(a.active_ticks, a.ticks), b: ratio(b.active_ticks, b.ticks) },
        blocked_share: Both { a: ratio(a.blocked_ticks, a.ticks), b: ratio(b.blocked_ticks, b.ticks) },
        peaks: Work::ALL.map(|w| (w, peak(a, w), peak(b, w))).into_iter().filter(|p| p.1.max(p.2) > 0).collect(),
        work: Work::ALL
            .into_iter()
            .map(|w| (w, Both { a: a.per_tick(w), b: b.per_tick(w) }))
            .filter(|(_, n)| n.a > 0.0 || n.b > 0.0)
            .collect(),
        shifts,
        verdict: verdict(a, b, time.as_ref()),
        time,
    }
}

/// Runs a job on the real game in turn with an empty world, and tells what it adds to a tick.
pub fn time(server: &mut Server, data: &Arc<GameData>, job: &Job, plan: &Plan) -> Result<Timing> {
    timing::measure(server, &mut Bench { data, job, stood: false, design: false, settled: false }, plan)
}

/// How carefully to time a job, unless something else is wanted.
pub fn plan(job: &Job) -> Plan {
    let (a, o) = (job.setup.area, job.setup.origin);
    Plan { ticks: job.measured(), settle: job.settle, ..Plan::new(Area::new(a.min + o, a.max + o)) }
}

struct Bench<'a> {
    data: &'a Arc<GameData>,
    job: &'a Job,
    /// Whether a round has put the world up before, whether the design stands now, and whether it
    /// has settled.
    stood: bool,
    design: bool,
    settled: bool,
}

impl Rig for Bench<'_> {
    fn ready(&mut self, server: &mut Server, design: bool) -> Result<()> {
        // Going on from the round before, `reset` also removes what flew far out of the area.
        let mut w = match self.stood {
            true => World::standing(server, self.data.clone(), &self.job.setup),
            false => World::game(server, self.data.clone()),
        };
        (self.stood, self.design, self.settled) = (true, design, self.job.settle == 0);
        if design {
            self.job.put(&mut w)?
        } else {
            w.reset(&self.job.setup)?
        }
        // Writing down every change would be timed along with it.
        server.call("watch", json!({ "areas": [] }))?;
        Ok(())
    }

    fn run(&mut self, server: &mut Server, ticks: u32) -> Result<()> {
        let mut w = World::standing(server, self.data.clone(), &self.job.setup);
        if !std::mem::replace(&mut self.settled, true) {
            return w.tick(ticks);
        }
        self.job.work(&mut w, self.design)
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
    /// Whether the time is told from noise; where it is not, the work costs next to nothing.
    #[serde(default)]
    pub clear: bool,
    /// Why not to trust the time, from [`Timing::doubts`].
    #[serde(default)]
    pub doubts: Vec<String>,
}

impl Sample {
    pub fn new(name: &str, load: &Load, timing: &Timing) -> Sample {
        let added = timing.whole.added;
        let work = terms(load, |r| ratio(r.all(), load.ticks)).0;
        let spread = (added.high - added.low) / 2.0;
        let (clear, doubts) = (timing.whole.clear, timing.doubts.clone());
        Sample { name: name.to_string(), work, ns: added.median, spread, clear, doubts }
    }
}

/// Whether the server thread does it, with players about or not, and the bench does it too: light
/// has a thread of its own, packets are for players, and the bench never saves.
fn on_thread(w: Work) -> bool {
    use Work::{BlockPacket, BlockSent, ChunkSave, EntityPacket, EventPacket, LightCheck, LightStep};
    !matches!(w, LightCheck | LightStep | BlockSent | BlockPacket | EventPacket | EntityPacket | ChunkSave)
}

/// What the time of `what` doing `work` is reckoned by; `None` for work that is part of what another
/// row says or that [`on_thread`] leaves out.
fn term(work: Work, what: &str) -> Option<String> {
    match work {
        w if !on_thread(w) => None,
        // What the hopper did is counted on its own.
        Work::BlockEntityTick if what == "hopper" => None,
        Work::BlockEntityTick | Work::EntityTick | Work::MobThink => Some(format!("{} {what}", work.name())),
        // `PistonBaseBlock.triggerEvent` looks for all it would move; a note block only plays.
        Work::BlockEvent if what.ends_with("piston") => Some("block_event piston".into()),
        w => Some(w.name().to_string()),
    }
}

/// `f` summed over the rows of each term, and the kinds of work that have no term.
fn terms(load: &Load, f: impl Fn(&Row) -> f64) -> (BTreeMap<String, f64>, BTreeSet<Work>) {
    let (mut sums, mut left) = (BTreeMap::new(), BTreeSet::new());
    for r in &load.rows {
        match term(r.work, &r.what) {
            Some(t) => *sums.entry(t).or_insert(0.0) += f(r),
            None if on_thread(r.work) => {}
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

/// A design no rate was made from, timed and reckoned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proof {
    pub name: String,
    /// Nanoseconds a tick, and how far the measurements spread around it.
    pub timed: f64,
    pub spread: f64,
    pub reckoned: f64,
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
    #[serde(default)]
    pub proofs: Vec<Proof>,
    /// What the samples were timed with, where and when (UTC); the rates hold for nothing else.
    pub java: String,
    pub mods: BTreeMap<String, String>,
    #[serde(default)]
    pub machine: String,
    #[serde(default)]
    pub when: String,
    /// Why not to trust them; empty when nothing speaks against them.
    #[serde(default)]
    pub doubts: Vec<String>,
}

/// Mods that change how long the same work takes, as the bench mod's `Timing.MODS` has them.
pub const QUICKENERS: [&str; 9] = [
    "lithium", "moonrise", "alternate-current", "c2me", "vmp", "noisium", "krypton", "servercore", "letmedespawn",
];

/// Time reckoned from counts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Estimate {
    /// Nanoseconds a tick on the server thread.
    pub ns: f64,
    pub idle_ns: f64,
    pub active_ns: f64,
    /// In a tick where the design is full.
    pub blocked_ns: f64,
    /// The tick with the most, and which of those measured it was, from 0.
    pub peak_ns: f64,
    pub peak_tick: u64,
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
        let Some(&(_, first)) = samples.first() else { bail!("no samples to fit rates to") };
        let (java, mods) = (first.java.clone(), first.mods.clone());
        if samples.iter().any(|(_, t)| t.java != java || t.mods != mods) {
            bail!("the samples were timed with different versions of Java or of the mods");
        }
        let samples: Vec<Sample> = samples.into_iter().map(|(s, _)| s).collect();
        let ns = solve(&samples.iter().collect::<Vec<_>>());
        let entangled = entangled(&samples);
        let miss = miss(&samples);
        let mut doubts: Vec<String> =
            samples.iter().flat_map(|s| s.doubts.iter().map(move |d| format!("{}: {d}", s.name))).collect();
        if !samples.iter().any(|s| s.clear) {
            doubts.push("no sample's time was told from noise".into());
        }
        let (machine, when) = (first.machine.clone(), first.when.clone());
        Ok(Rates { ns, entangled, miss, samples, proofs: Vec::new(), java, mods, machine, when, doubts })
    }

    /// Reckons designs the rates were not made from and keeps how far off that is as
    /// [`Rates::miss`]. One that does work without a rate, or whose time is not told from noise,
    /// proves nothing.
    pub fn prove(&mut self, samples: &[Sample]) {
        let mut off = Vec::new();
        for s in samples {
            self.doubts.extend(s.doubts.iter().map(|d| format!("{}: {d}", s.name)));
            let known: Option<Vec<f64>> = s.work.iter().map(|(w, n)| Some(n * self.ns.get(w)?)).collect();
            let Some(parts) = known.filter(|_| s.clear && s.ns > 0.0) else {
                self.doubts.push(format!("{} proves nothing: its time is not clear or some of its work has no rate", s.name));
                continue;
            };
            let reckoned: f64 = parts.iter().sum();
            off.push((reckoned - s.ns).abs() / s.ns);
            self.proofs.push(Proof { name: s.name.clone(), timed: s.ns, spread: s.spread, reckoned });
        }
        off.sort_by(f64::total_cmp);
        self.miss = off.last().map(|&worst| Miss { median: off[off.len() / 2], worst, samples: off.len() });
        match self.miss {
            None => self.doubts.push("no other design was timed to prove them".into()),
            Some(m) if m.median > 0.3 => {
                self.doubts.push(format!("they are off by {:.0}% as a rule", 100.0 * m.median));
            }
            _ => {}
        }
    }

    /// How the time of each design that both were made from or proven by differs from `before`, as a
    /// part of the time then.
    pub fn against(&self, before: &Rates) -> Vec<(String, f64)> {
        let times = |r: &Rates| -> Vec<(String, f64)> {
            let made = r.samples.iter().map(|s| (s.name.clone(), s.ns));
            made.chain(r.proofs.iter().map(|p| (p.name.clone(), p.timed))).collect()
        };
        let then: BTreeMap<String, f64> = times(before).into_iter().filter(|t| t.1 > 0.0).collect();
        let apart = |(name, now): (String, f64)| then.get(&name).map(|then| (name.clone(), now / then - 1.0));
        times(self).into_iter().filter_map(apart).collect()
    }

    /// Why the rates do not hold for a game with `data`; empty when they do. They are times on the
    /// machine they were measured on, wherever they are used.
    pub fn unfit(&self, data: &GameData) -> Vec<String> {
        let mut out = Vec::new();
        for m in QUICKENERS {
            let now = data.mods.iter().find(|(id, _)| id == m).map(|(_, v)| v.as_str());
            let then = self.mods.get(m).map(String::as_str);
            if now != then {
                let say = |v: Option<&str>| v.map_or("without it".to_string(), |v| format!("with {v}"));
                out.push(format!("{m}: measured {}, the profile is {}", say(then), say(now)));
            }
        }
        out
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
        let (all, outside) = terms(load, |r| ratio(r.all(), load.ticks));
        let sum = |f: &dyn Fn(&Row) -> f64| -> f64 {
            terms(load, f).0.iter().filter_map(|(t, n)| Some(n * self.ns.get(t)?)).sum()
        };
        let mut by_work: Vec<_> = all.iter().filter_map(|(t, n)| Some((t.clone(), n * self.ns.get(t)?))).collect();
        by_work.sort_by(|a, b| b.1.total_cmp(&a.1));
        let rate = |(w, what): &(Work, String)| term(*w, what).and_then(|t| self.ns.get(&t).copied()).unwrap_or(0.0);
        let rates: Vec<f64> = load.kinds.iter().map(rate).collect();
        let ticks = load.each.iter().map(|t| t.iter().map(|&(k, n)| rates[k as usize] * n as f64).sum::<f64>());
        let (peak_tick, peak_ns) =
            ticks.enumerate().fold((0, 0.0), |most, (i, ns)| if ns > most.1 { (i as u64, ns) } else { most });
        Estimate {
            ns: by_work.iter().map(|w| w.1).sum(),
            idle_ns: sum(&|r| ratio(r.idle, load.idle_ticks())),
            blocked_ns: sum(&|r| ratio(r.blocked, load.blocked_ticks)),
            peak_ns,
            peak_tick,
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

/// Least squares with no rate below zero, one rate at a time until none moves. Each round is held
/// slightly to the one before, the first to zero: what the samples tell comes out in full after a few
/// rounds, while kinds of work they can hardly tell apart share their time. Without that one of them
/// would take it all by chance and be wrong wherever they come apart.
fn solve(samples: &[&Sample]) -> BTreeMap<String, f64> {
    const HOLD: f64 = 0.003;
    let (names, rows) = weighed(samples);
    let mut x = vec![0.0; names.len()];
    let mut left: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let norm: Vec<f64> = (0..names.len()).map(|j| rows.iter().map(|r| r.0[j] * r.0[j]).sum()).collect();
    for _ in 0..5 {
        let before = x.clone();
        for _ in 0..50_000 {
            let mut moved = 0.0f64;
            for j in 0..names.len() {
                let pull: f64 = rows.iter().zip(&left).map(|(r, l)| r.0[j] * l).sum();
                let new = ((x[j] + pull / norm[j] + HOLD * before[j]) / (1.0 + HOLD)).max(0.0);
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
    let builds: [(&str, i32, Build); 26] = [
        ("idle hoppers", 16, |n| vec![fill(n, 1, "hopper[facing=down]")]),
        ("idle hoppers under chests", 16, |n| vec![fill(n, 2, "barrel"), fill(n, 1, "hopper[facing=down]")]),
        ("idle hoppers under composters", 16, |n| vec![fill(n, 2, "composter"), fill(n, 1, "hopper[facing=down]")]),
        // A full block above ends the search for items before it begins.
        ("covered hoppers", 16, |n| vec![fill(n, 1, "hopper[facing=down]"), fill(n, 2, "stone")]),
        ("hoppers that pass items on", 16, |n| {
            let store = stocked("barrel", 27, "stone", 64);
            vec![fill(n, 1, "barrel"), fill(n, 2, "hopper[facing=down]"), fill(n, 3, &store)]
        }),
        ("full hoppers", 16, |n| {
            let full = stocked("barrel", 27, "stone", 64);
            vec![fill(n, 1, &full), fill(n, 2, &stocked("hopper[facing=down]", 5, "dirt", 1)), fill(n, 3, "stone")]
        }),
        ("hoppers offered what they do not take", 8, |n| {
            let above = stocked("barrel", 27, "stone", 1);
            vec![fill(n, 1, &stocked("hopper[facing=down]", 5, "dirt", 1)), fill(n, 2, &above)]
        }),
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
        // Two repeaters that pass one pulse round and round.
        ("repeater clocks", 16, |n| {
            let clock = |(x, z)| {
                let wire = [(0, 0), (2, 0), (0, 1), (2, 1)].map(|(a, b)| set(x + a, 1, z + b, "redstone_wire"));
                let there = set(x + 1, 1, z, "repeater[facing=west,delay=4,powered=true]");
                wire.into_iter().chain([set(x + 1, 1, z + 1, "repeater[facing=east,delay=4]"), there])
            };
            cells(n).flat_map(clock).collect()
        }),
        // A comparator that takes its own output from its input.
        ("comparator clocks", 16, |n| {
            let clock = |(x, z)| {
                [
                    set(x + 1, 1, z, "comparator[facing=west,mode=subtract]"),
                    set(x + 2, 1, z, "redstone_wire"),
                    set(x + 2, 1, z + 1, "redstone_wire"),
                    set(x + 1, 1, z + 1, "redstone_wire"),
                    set(x, 1, z, "redstone_block"),
                ]
            };
            cells(n).flat_map(clock).collect()
        }),
        ("observer clocks with wire", 16, |n| {
            let line = |z| {
                let wire = (2..n).map(move |x| set(x, 1, z, "redstone_wire"));
                wire.chain([set(0, 1, z, "observer[facing=east]"), set(1, 1, z, "observer[facing=west]")])
            };
            (0..n).step_by(4).flat_map(line).collect()
        }),
        ("observer clocks with wire between walls", 15, |n| {
            let mut ops: Vec<Op> = (0..n).step_by(2).map(|z| row(z, n, "stone")).collect();
            for z in (1..n).step_by(4) {
                ops.extend((2..n).map(|x| set(x, 1, z, "redstone_wire")));
                ops.extend([set(0, 1, z, "observer[facing=east]"), set(1, 1, z, "observer[facing=west]")]);
            }
            ops
        }),
        ("observer clocks with lamps", 15, |n| {
            let clock = |(x, z)| {
                [
                    set(x, 1, z, "observer[facing=east]"),
                    set(x + 1, 1, z, "observer[facing=west]"),
                    set(x + 2, 1, z, "redstone_lamp"),
                ]
            };
            pairs(n).flat_map(clock).collect()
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
        // Off the ground they move every tick, not every fourth.
        ("items that hover", 7, |n| {
            penned(n, "item", r#"{Item:{id:"minecraft:stone",count:1},Age:-32768,NoGravity:1b}"#)
        }),
        ("items at rest in a crowd", 14, |n| {
            let mut ops = penned(0, "item", "{}");
            let nbt = r#"{Item:{id:"minecraft:stone",count:1},Age:-32768}"#;
            for (x, z) in (0..n).flat_map(|x| (0..n).map(move |z| (x, z))) {
                let pos = [f64::from(x) + 1.5, 1.0, f64::from(z) + 1.5];
                ops.push(Op::Summon { entity: "item".into(), pos, nbt: Some(nbt.into()) });
            }
            ops.push(row_of_hoppers(4));
            ops
        }),
        ("minecarts", 7, |n| penned(n, "minecart", "{}")),
        ("armor stands", 7, |n| penned(n, "armor_stand", "{}")),
        ("pigs without a mind", 7, |n| penned(n, "pig", "{NoAI:1b}")),
        // Four in one place shove one another without end, as they do not walk.
        ("pigs in a crowd", 4, |n| (0..4).flat_map(|_| penned(n, "pig", "{NoAI:1b}")).collect()),
        ("pigs", 7, |n| penned(n, "pig", "{}")),
        ("few pigs", 3, |n| penned(n, "pig", "{}")),
    ];
    jobs(builds)
}

/// Machines of several parts that go on by themselves, to try rates on that were made without them.
/// They do no work that no rig does.
pub fn proofs() -> Vec<(&'static str, Job)> {
    let builds: [(&str, i32, Build); 6] = [
        ("hopper clocks by furnaces", 8, |n| {
            let mut ops = vec![Op::Fill {
                from: Pos::new(0, 1, 8),
                to: Pos::new(15, 1, 15),
                state: "furnace".into(),
                only: None,
                strict: false,
            }];
            for (x, z) in pairs(n) {
                ops.push(set(x, 1, z, &stocked("hopper[facing=east]", 1, "stone", 1)));
                ops.push(set(x + 1, 1, z, "hopper[facing=west]"));
            }
            ops
        }),
        ("a full store beside an empty one", 16, |n| {
            let half = |z0: i32, y: i32, state: &str| Op::Fill {
                from: Pos::new(0, y, z0),
                to: Pos::new(15, y, z0 + 7),
                state: state.into(),
                only: None,
                strict: false,
            };
            let held = stocked("hopper[facing=down]", 5, "stone", 64);
            vec![
                fill(n, 3, "barrel"),
                half(0, 1, &stocked("barrel", 27, "stone", 64)),
                half(0, 2, &held),
                half(8, 1, "barrel"),
                half(8, 2, "hopper[facing=down]"),
            ]
        }),
        ("a clock with wire, lamps and pistons", 15, |n| {
            let mut ops = Vec::new();
            for z in (0..n).step_by(5) {
                ops.extend((2..10).map(|x| set(x, 1, z, "redstone_wire")));
                ops.extend([set(10, 1, z, "redstone_lamp"), set(4, 1, z + 1, "piston[facing=up]")]);
                ops.extend([set(0, 1, z, "observer[facing=east]"), set(1, 1, z, "observer[facing=west]")]);
            }
            ops
        }),
        ("clocks over idle hoppers", 16, |n| {
            let mut ops = vec![fill(n, 1, "hopper[facing=down]"), fill(n, 2, "stone")];
            ops.extend(pairs(8).flat_map(|(x, z)| {
                [set(x, 3, z, "observer[facing=east]"), set(x + 1, 3, z, "observer[facing=west]")]
            }));
            ops
        }),
        ("pigs over hoppers", 4, |n| {
            let mut ops = penned(n, "pig", "{NoAI:1b}");
            ops.insert(0, Op::Fill {
                from: Pos::new(1, 0, 1),
                to: Pos::new(14, 0, 14),
                state: "hopper[facing=down]".into(),
                only: None,
                strict: false,
            });
            ops
        }),
        ("armor stands among minecarts", 5, |n| {
            let mut ops = penned(n, "minecart", "{}");
            ops.extend((0..n).map(|k| Op::Summon {
                entity: "armor_stand".into(),
                pos: [f64::from(2 * k) + 1.5, 1.0, 13.5],
                nbt: None,
            }));
            ops
        }),
    ];
    jobs(builds)
}

/// The blocks and entities of a rig, for a square of so many blocks a side.
type Build = fn(i32) -> Vec<Op>;

fn jobs(builds: impl IntoIterator<Item = (&'static str, i32, Build)>) -> Vec<(&'static str, Job)> {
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

/// A row of `n` blocks along x at `z`.
fn row(z: i32, n: i32, state: &str) -> Op {
    let (from, to) = (Pos::new(0, 1, z), Pos::new(n - 1, 1, z));
    Op::Fill { from, to, state: state.into(), only: None, strict: false }
}

/// Hoppers in the floor's corner, which search among whatever lies around.
fn row_of_hoppers(n: i32) -> Op {
    let (from, to) = (Pos::new(0, 3, 0), Pos::new(n - 1, 3, n - 1));
    Op::Fill { from, to, state: "hopper[facing=down]".into(), only: None, strict: false }
}

/// `block` with its first `slots` slots holding `count` of `item` each.
fn stocked(block: &str, slots: usize, item: &str, count: u32) -> String {
    let one = |i| format!("{{Slot:{i}b,id:\"minecraft:{item}\",count:{count}}}");
    format!("{block}{{Items:[{}]}}", (0..slots).map(one).collect::<Vec<_>>().join(","))
}

/// Where cells of 3 by 2 blocks go that do not touch.
fn cells(n: i32) -> impl Iterator<Item = (i32, i32)> {
    (0..n - 1).step_by(3).flat_map(move |z| (0..n - 2).step_by(4).map(move |x| (x, z)))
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

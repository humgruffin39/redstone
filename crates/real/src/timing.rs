//! How long the game takes over a design, measured on a bench server.
//!
//! A tick's time says little by itself: the server has work without the design, the JVM compiles
//! as it goes and collects garbage when it likes, and the machine does other things. So
//! [`measure`] runs rounds of many ticks, with the design and with nothing in its place in turn,
//! once their times stop falling. A round is worth the mean of its ticks, since a machine may
//! work in one tick of eight; the ticks a collection fell into are left out and told of apart. What
//! the design adds is the median over the pairs of rounds, with its quartiles for the spread.
//!
//! What else the machine does is told as well as it can be: how long the server thread was kept off
//! its processor, and how much of the processors other programs had. A steady neighbour, such as
//! another server, slows both rounds of a pair alike, so the difference stands but may be a little
//! large; one that comes and goes spoils pairs, which are run again. [`Timing::doubts`] holds every
//! reason not to trust the numbers.
//!
//! The times hold for the machine, the JVM and the mods they were measured with, Lithium and
//! Moonrise among them: a hopper Lithium has put to sleep costs next to nothing here.

use crate::Server;
use anyhow::{Context, Result, bail};
use rdk_core::Area;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What to measure, and how carefully.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The design's box, in the world.
    pub area: Area,
    /// Ticks in a round: a multiple of the machine's cycle, if it has one.
    pub ticks: u32,
    /// Ticks run after the world is put up and before the round, for what only happens once.
    pub settle: u32,
    /// Pairs of rounds to judge by.
    pub rounds: u32,
    /// The most rounds to spend on getting the JVM warm.
    pub warm_up: u32,
    /// Pairs of rounds that time every block entity, entity, tick and event by itself; the
    /// clock readings slow these, so the whole is judged by the others.
    pub detail: u32,
}

impl Plan {
    pub fn new(area: Area) -> Plan {
        Plan { area, ticks: 1000, settle: 100, rounds: 10, warm_up: 40, detail: 6 }
    }
}

/// Puts up and works what is measured.
pub trait Rig {
    /// Puts the world as each round starts: with the design, or with nothing in its place.
    fn ready(&mut self, server: &mut Server, design: bool) -> Result<()>;

    /// Runs `ticks` game ticks, working the design the way it is measured. What a click or a
    /// command does between ticks is outside every tick's time; only the neighbour updates it sets
    /// off are timed, as [`Timing::between`].
    fn run(&mut self, server: &mut Server, ticks: u32) -> Result<()> {
        server.call("tick", json!({ "n": ticks }))?;
        Ok(())
    }
}

/// A design that stands in the world already, and is put back as it was before each round.
pub struct Standing {
    area: Area,
    id: Value,
}

impl Standing {
    pub fn new(server: &mut Server, area: Area) -> Result<Standing> {
        let id = server.call("snapshot", json!({ "area": corners(area) }))?["snapshot"].take();
        Ok(Standing { area, id })
    }
}

impl Rig for Standing {
    fn ready(&mut self, server: &mut Server, design: bool) -> Result<()> {
        server.call("clear", json!({ "area": corners(self.area) }))?;
        if design {
            server.call("restore", json!({ "snapshot": self.id }))?;
        }
        Ok(())
    }
}

fn corners(a: Area) -> Value {
    json!([[a.min.x, a.min.y, a.min.z], [a.max.x, a.max.y, a.max.z]])
}

/// One tick's nanoseconds, whole and by part, the bytes it allocated and the collections in it.
#[derive(Clone, Debug, PartialEq)]
struct Tick {
    whole: f64,
    parts: Vec<f64>,
    bytes: f64,
    collections: u64,
}

/// One thing timed by itself over a round.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    kind: String,
    what: String,
    pos: Option<[i32; 3]>,
    n: u64,
    ns: f64,
}

/// What `timing_take` answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    parts: Vec<String>,
    ticks: Vec<Tick>,
    items: Vec<Item>,
    between: f64,
    clock: f64,
    /// From the first tick to the last; the server rests between ticks.
    wall: f64,
    /// What the server thread had of a processor in the ticks.
    cpu: f64,
    gc_ms: f64,
    jit_ms: f64,
    /// The part of all processors other programs had; below 0 where that is not known.
    others: f64,
    processors: u64,
    java: String,
    mods: BTreeMap<String, String>,
    missing: Vec<String>,
}

impl Round {
    pub fn parse(v: &Value) -> Result<Round> {
        let num = |k: &str| v[k].as_f64().with_context(|| format!("no {k} in the timing"));
        let list = |k: &str| v[k].as_array().with_context(|| format!("no {k} in the timing"));
        let text = |v: &Value| v.as_str().unwrap_or_default().trim_start_matches("minecraft:").to_string();
        let parts: Vec<String> = list("parts")?.iter().map(text).collect();
        let ticks = list("ticks")?
            .iter()
            .map(|t| {
                let n: Vec<f64> = t.as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
                if n.len() != parts.len() + 3 {
                    bail!("a tick has {} times for {} parts", n.len(), parts.len());
                }
                let end = parts.len() + 1;
                Ok(Tick { whole: n[0], parts: n[1..end].to_vec(), bytes: n[end], collections: n[end + 1] as u64 })
            })
            .collect::<Result<Vec<_>>>()?;
        if ticks.is_empty() {
            let missing: Vec<String> = list("missing")?.iter().map(text).collect();
            bail!("no tick was timed: {}", if missing.is_empty() { "none ran".into() } else { missing.join("; ") });
        }
        let items = list("items")?
            .iter()
            .map(|i| Item {
                kind: text(&i[0]),
                what: text(&i[1]),
                pos: i[2].as_array().map(|p| std::array::from_fn(|k| p[k].as_i64().unwrap_or(0) as i32)),
                n: i[3].as_u64().unwrap_or(0),
                ns: i[4].as_f64().unwrap_or(0.0),
            })
            .collect();
        Ok(Round {
            parts,
            ticks,
            items,
            between: num("between_ns")?,
            clock: num("clock_ns")?,
            wall: num("wall_ns")?,
            cpu: num("cpu_ns")?,
            gc_ms: num("gc_ms")?,
            jit_ms: num("jit_ms")?,
            others: num("others")?,
            processors: v["processors"].as_u64().unwrap_or(1),
            java: text(&v["java"]),
            mods: v["mods"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), text(v))).collect(),
            missing: list("missing")?.iter().map(text).collect(),
        })
    }

    /// The ticks no collection fell into, or all of them if one fell into each.
    fn quiet(&self) -> Vec<&Tick> {
        let q: Vec<&Tick> = self.ticks.iter().filter(|t| t.collections == 0).collect();
        if q.is_empty() { self.ticks.iter().collect() } else { q }
    }

    fn mean(&self, f: impl Fn(&Tick) -> f64) -> f64 {
        let q = self.quiet();
        q.iter().map(|t| f(t)).sum::<f64>() / q.len() as f64
    }

    fn whole(&self) -> f64 {
        self.mean(|t| t.whole)
    }

    /// The time in the ticks, collections and all.
    fn inside(&self) -> f64 {
        self.ticks.iter().map(|t| t.whole).sum()
    }

    fn disturbed(&self) -> bool {
        kept_waiting(self.cpu, self.inside())
    }
}

/// How far the part of `inside` that a thread's clock puts down to it may be off by chance. The
/// clock steps by 16 ms on Windows, and a step falls to whatever runs just then.
fn chance(inside: f64) -> f64 {
    2.0 * (15.625e6 / inside).sqrt()
}

/// Whether the server thread was kept off the processor in ticks that took `inside` nanoseconds.
fn kept_waiting(cpu: f64, inside: f64) -> bool {
    cpu / inside < 0.9 - chance(inside)
}

/// Other programs with this part of all processors slow the server down, though it is never kept
/// waiting: they share its memory and take from its clock rate.
const BUSY: f64 = 0.25;

/// Whether something else spoilt one round of a pair, or slowed one more than the other.
fn spoilt(a: &Round, b: &Round) -> bool {
    a.disturbed() || b.disturbed() || a.others > BUSY || b.others > BUSY || (a.others - b.others).abs() > 0.1
}

/// A median and the quartiles around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    pub median: f64,
    pub low: f64,
    pub high: f64,
}

impl Spread {
    pub fn of(values: &[f64]) -> Spread {
        let mut v = values.to_vec();
        v.sort_by(f64::total_cmp);
        Spread { median: quantile(&v, 0.5), low: quantile(&v, 0.25), high: quantile(&v, 0.75) }
    }
}

/// The `q` quantile of sorted values, between the two nearest.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let at = q * (sorted.len() - 1) as f64;
    let (lo, hi) = (sorted[at.floor() as usize], sorted[at.ceil() as usize]);
    lo + (hi - lo) * at.fract()
}

/// A mean per tick with the design, without it, and what the design adds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub design: Spread,
    pub empty: Spread,
    pub added: Spread,
    /// Whether a design that adds nothing would come out so far on one side less than once in 20
    /// times; if not, the difference is not told from noise.
    pub clear: bool,
}

/// The sign test: whether so few of the differences lie on the other side of zero that chance does
/// not explain it. It asks nothing of how the noise is spread; fewer than 6 never tell.
fn one_sided(diffs: &[f64]) -> bool {
    let n = diffs.len();
    let few = diffs.iter().filter(|d| **d <= 0.0).count().min(diffs.iter().filter(|d| **d >= 0.0).count());
    let (mut ways, mut sum) = (1.0, 1.0);
    for k in 0..few {
        ways *= (n - k) as f64 / (k + 1) as f64;
        sum += ways;
    }
    n > 0 && 2.0 * sum / 2f64.powi(n as i32) <= 0.05
}

impl Cost {
    fn of(design: &[Round], empty: &[Round], f: impl Fn(&Round) -> f64) -> Cost {
        let values = |r: &[Round]| r.iter().map(&f).collect::<Vec<f64>>();
        let (d, e) = (values(design), values(empty));
        let diffs: Vec<f64> = d.iter().zip(&e).map(|(a, b)| a - b).collect();
        let added = Spread::of(&diffs);
        Cost { design: Spread::of(&d), empty: Spread::of(&e), added, clear: one_sided(&diffs) }
    }
}

/// What one block entity, entity type, scheduled tick or block event took, with all it set off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Single {
    /// `block_entity`, `entity`, `block_tick`, `fluid_tick` or `block_event`.
    pub kind: String,
    pub what: String,
    /// Where it was; `None` for everything outside the design's box.
    pub pos: Option<[i32; 3]>,
    /// How often it ran in a tick, on average.
    pub runs: f64,
    /// Nanoseconds a tick, on average, less what reading the clock took.
    pub ns: f64,
}

/// What [`measure`] found. Times are nanoseconds a tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub whole: Cost,
    /// The whole by part, as the detailed rounds split it. Each leaves out the parts inside it.
    pub parts: BTreeMap<String, Cost>,
    /// The time one design tick in twenty goes over, and the longest, collections left out.
    pub slow: Spread,
    pub longest: f64,
    /// Bytes allocated a tick, which the garbage collector has to deal with later.
    pub bytes: Cost,
    /// Milliseconds of collections in a thousand ticks.
    pub gc: Cost,
    /// Neighbour updates that clicks and commands set off between ticks, spread over the ticks.
    pub between: Cost,
    /// The costliest first.
    pub singles: Vec<Single>,
    pub ticks: u32,
    pub rounds: u32,
    pub java: String,
    /// The mods that change how long things take.
    pub mods: BTreeMap<String, String>,
    /// The part of all processors other programs had in the rounds; `None` where that is not known.
    #[serde(default)]
    pub others: Option<Spread>,
    /// The machine and the day (UTC) it was measured on.
    #[serde(default)]
    pub machine: String,
    #[serde(default)]
    pub when: String,
    /// What to know when reading the numbers.
    pub notes: Vec<String>,
    /// Why not to trust them; empty when nothing speaks against them.
    #[serde(default)]
    pub doubts: Vec<String>,
}

/// This machine, as rates are kept for: its processor and system.
pub fn machine() -> String {
    let run = |cmd: &str, args: &[&str]| {
        let out = std::process::Command::new(cmd).args(args).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let name = match std::env::consts::OS {
        "windows" => {
            run("reg", &["query", r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "/v", "ProcessorNameString"])
                .and_then(|t| Some(t.split("REG_SZ").nth(1)?.to_string()))
        }
        "macos" => run("sysctl", &["-n", "machdep.cpu.brand_string"]),
        _ => std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|t| Some(t.lines().find(|l| l.starts_with("model name"))?.split(':').nth(1)?.to_string())),
    };
    let name = name.map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|n| !n.is_empty());
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    format!("{}, {cores} threads, {}", name.unwrap_or_else(|| std::env::consts::ARCH.into()), std::env::consts::OS)
}

/// The time it is, as `2026-01-31 23:59 UTC`.
fn now() -> String {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    moment(since.map_or(0, |d| d.as_secs() as i64))
}

fn moment(seconds: i64) -> String {
    let of_day = seconds.rem_euclid(86400);
    format!("{} {:02}:{:02} UTC", date(seconds.div_euclid(86400)), of_day / 3600, of_day / 60 % 60)
}

/// The date so many days after 1970 began, by eras of 400 years that start in March.
fn date(days: i64) -> String {
    let z = days + 719_468;
    let (era, of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    format!("{:04}-{month:02}-{day:02}", year + era * 400 + next)
}

/// Whether the JVM compiled for less than 2% of the last pair and the times have stopped falling:
/// the last three rounds of each kind lie within 5% of one another, or, where the times are too
/// noisy for that, the last five are no quicker than the five before by more than 2%.
fn steady(rounds: &[(Round, Round)]) -> bool {
    let Some(last) = rounds.len().checked_sub(3).map(|n| &rounds[n..]) else { return false };
    let level = |f: fn(&(Round, Round)) -> f64| {
        let Some(from) = rounds.len().checked_sub(10) else { return false };
        let median = |r: &[(Round, Round)]| Spread::of(&r.iter().map(f).collect::<Vec<_>>()).median;
        median(&rounds[from + 5..]) >= 0.98 * median(&rounds[from..from + 5])
    };
    let close = |f: fn(&(Round, Round)) -> f64| {
        let v: Vec<f64> = last.iter().map(f).collect();
        let (lo, hi) = (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(0.0, f64::max));
        hi <= lo * 1.05 || level(f)
    };
    let (d, e) = &last[2];
    close(|r| r.0.whole()) && close(|r| r.1.whole()) && (d.jit_ms + e.jit_ms) * 1.0e6 < 0.02 * (d.wall + e.wall)
}

/// Measures what the design of `rig` adds to the server's tick.
pub fn measure(server: &mut Server, rig: &mut dyn Rig, plan: &Plan) -> Result<Timing> {
    let mut round = |design: bool, detail: bool| -> Result<Round> {
        server.go_on()?;
        rig.ready(server, design)?;
        if plan.settle > 0 {
            rig.run(server, plan.settle)?;
        }
        let before = server.load();
        server.call("timing_start", json!({ "area": corners(plan.area), "detail": detail }))?;
        let ran = rig.run(server, plan.ticks);
        let taken = server.call("timing_take", json!({}));
        let after = server.load();
        ran?;
        let mut round = Round::parse(&taken?)?;
        // The JVM asks the system no more than twice a second, which is longer than most rounds.
        if let Some(others) = before.zip(after).and_then(|(b, a)| a.others_since(b)) {
            round.others = others;
        }
        Ok(round)
    };
    judge(plan, &mut round)
}

/// The rounds [`measure`] takes and what it makes of them; `round` runs one, with or without the
/// design and in detail or not.
fn judge(plan: &Plan, round: &mut dyn FnMut(bool, bool) -> Result<Round>) -> Result<Timing> {
    if plan.rounds == 0 || plan.ticks == 0 {
        bail!("nothing to measure: the plan has no rounds or no ticks");
    }
    // Each pair the other way round from the one before, so a slow drift evens out.
    let mut turn = false;
    let mut pair = |detail: bool| -> Result<(Round, Round)> {
        turn = !turn;
        Ok(if turn {
            let d = round(true, detail)?;
            (d, round(false, detail)?)
        } else {
            let e = round(false, detail)?;
            (round(true, detail)?, e)
        })
    };
    let mut warming = Vec::new();
    while warming.len() < plan.warm_up as usize && !steady(&warming) {
        warming.push(pair(false)?);
    }
    let warm = steady(&warming);

    let (mut design, mut empty, mut bad) = (Vec::new(), Vec::new(), Vec::new());
    while design.len() < plan.rounds as usize && design.len() + bad.len() < 2 * plan.rounds as usize {
        let (d, e) = pair(false)?;
        if spoilt(&d, &e) {
            bad.push((d, e));
        } else {
            design.push(d);
            empty.push(e);
        }
    }
    let disturbed = bad.len();
    let lacking = design.len() < plan.rounds as usize;
    for (d, e) in bad.into_iter().take(plan.rounds as usize - design.len()) {
        design.push(d);
        empty.push(e);
    }
    let (mut fine, mut fine_empty) = (Vec::new(), Vec::new());
    for _ in 0..plan.detail {
        let (d, e) = pair(true)?;
        fine.push(d);
        fine_empty.push(e);
    }

    let first = &design[0];
    let parts = match fine.first() {
        Some(r) => r.parts.iter().enumerate().map(|(k, name)| (name.clone(), k)).collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let at = |r: &Round, q: f64| {
        let mut v: Vec<f64> = r.quiet().iter().map(|t| t.whole).collect();
        v.sort_by(f64::total_cmp);
        quantile(&v, q)
    };
    let per_tick = |r: &Round, n: f64| n / r.ticks.len() as f64;
    let whole = Cost::of(&design, &empty, Round::whole);

    let (mut notes, mut doubts) = (Vec::new(), Vec::new());
    let mods: Vec<String> = first.mods.iter().map(|(m, v)| format!("{m} {v}")).collect();
    notes.push(match mods.len() {
        0 => "Measured with none of the mods that change how long work takes, such as Lithium.".to_string(),
        _ => format!("The times include what these mods save or add: {}.", mods.join(", ")),
    });
    notes.extend(first.missing.iter().map(|m| format!("{m}.")));
    if !warm {
        doubts.push(format!("The times had not settled after {} rounds of warming up.", warming.len()));
    }
    if lacking {
        doubts.push(format!("Other programs held up {disturbed} pairs of rounds, too many to run all of them again."));
    } else if disturbed > 0 {
        notes.push(format!("Other programs held up {disturbed} pairs of rounds; they were run again."));
    }
    if !whole.clear {
        notes.push("What the design adds to the whole tick is not told from noise.".to_string());
    }
    let others: Vec<f64> = design.iter().chain(&empty).map(|r| r.others).collect();
    let others = others.iter().all(|o| *o >= 0.0).then(|| Spread::of(&others));
    match &others {
        Some(o) => notes.push(format!(
            "Other programs had {:.0}% of the {} processors meanwhile ({:.0}% to {:.0}%).",
            100.0 * o.median,
            first.processors,
            100.0 * o.low,
            100.0 * o.high
        )),
        None => doubts.push("The system does not tell whether other programs were busy meanwhile.".to_string()),
    }
    // Many rounds tell together what a short one cannot.
    let sum = |f: fn(&Round) -> f64| design.iter().chain(&empty).map(f).sum::<f64>();
    let (cpu, inside) = (sum(|r| r.cpu), sum(Round::inside));
    if chance(inside) > 0.4 {
        notes.push("The ticks were too short to tell whether the server thread was kept waiting.".to_string());
    } else if kept_waiting(cpu, inside) {
        doubts.push(format!("The server thread had a processor for only {:.0}% of its ticks.", 100.0 * cpu / inside));
    }
    // The bench saves nothing, has no players and gives light no time of its own to be seen in.
    notes.push("Saving chunks, light on its own thread and sending to players are not in these times.".to_string());

    Ok(Timing {
        whole,
        parts: parts.into_iter().map(|(n, k)| (n, Cost::of(&fine, &fine_empty, |r| r.mean(|t| t.parts[k])))).collect(),
        slow: Spread::of(&design.iter().map(|r| at(r, 0.95)).collect::<Vec<_>>()),
        longest: design.iter().map(|r| at(r, 1.0)).fold(0.0, f64::max),
        bytes: Cost::of(&design, &empty, |r| r.mean(|t| t.bytes)),
        gc: Cost::of(&design, &empty, |r| per_tick(r, 1000.0 * r.gc_ms)),
        between: Cost::of(&design, &empty, |r| per_tick(r, r.between)),
        singles: singles(&fine),
        ticks: plan.ticks,
        rounds: plan.rounds,
        java: first.java.clone(),
        mods: first.mods.clone(),
        others,
        machine: machine(),
        when: now(),
        notes,
        doubts,
    })
}

/// The single times of the detailed rounds as a mean over them.
fn singles(rounds: &[Round]) -> Vec<Single> {
    let ticks: usize = rounds.iter().map(|r| r.ticks.len()).sum();
    let mut all: BTreeMap<(&str, &str, Option<[i32; 3]>), (u64, f64)> = BTreeMap::new();
    for r in rounds {
        for i in &r.items {
            let s = all.entry((&i.kind, &i.what, i.pos)).or_default();
            s.0 += i.n;
            // Between the two readings around it lies the cost of one.
            s.1 += (i.ns - i.n as f64 * r.clock).max(0.0);
        }
    }
    let mut out: Vec<Single> = all
        .into_iter()
        .map(|((kind, what, pos), (n, ns))| Single {
            kind: kind.to_string(),
            what: what.to_string(),
            pos,
            runs: n as f64 / ticks as f64,
            ns: ns / ticks as f64,
        })
        .collect();
    out.sort_by(|a, b| b.ns.total_cmp(&a.ns));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::Pos;

    fn plan() -> Plan {
        let area = Area::new(Pos::new(0, 0, 0), Pos::new(1, 1, 1));
        Plan { ticks: 8, rounds: 6, detail: 6, ..Plan::new(area) }
    }

    /// A round as the mod answers it, its ticks taking `ns` and the thread always running.
    fn answer(ns: &[u64]) -> Value {
        let ticks: Vec<Value> = ns.iter().map(|&n| json!([n, n - 10, 10, 64, 0])).collect();
        json!({
            "parts": ["other", "block_entities"], "ticks": ticks, "items": [], "between_ns": 0, "clock_ns": 20.0,
            "wall_ns": 1_000_000_000u64, "cpu_ns": ns.iter().sum::<u64>(), "gc_ms": 0, "jit_ms": 0, "others": 0.05,
            "processors": 8, "java": "HotSpot 25", "mods": { "lithium": "0.26" }, "missing": [],
        })
    }

    /// Judges rounds that `f` makes from their number, and whether the design stands.
    fn run(f: impl Fn(usize, bool, bool) -> Value) -> Timing {
        let mut n = 0;
        judge(&plan(), &mut |design, detail| {
            n += 1;
            Round::parse(&f(n, design, detail))
        })
        .unwrap()
    }

    #[test]
    fn a_machine_that_works_one_tick_in_eight_is_worth_its_mean() {
        let t = run(
            |_, design, _| if design { answer(&[100, 100, 100, 100, 100, 100, 100, 900]) } else { answer(&[100; 8]) },
        );
        assert_eq!((t.whole.added.median, t.whole.clear), (100.0, true));
        assert_eq!((t.whole.design.median, t.whole.empty.median, t.longest), (200.0, 100.0, 900.0));
        assert_eq!(t.parts["block_entities"].design.median, 10.0);
        assert_eq!(t.notes[0], "The times include what these mods save or add: lithium 0.26.");
        assert_eq!(t.notes[1], "Other programs had 5% of the 8 processors meanwhile (5% to 5%).");
        assert_eq!((t.notes.len(), t.doubts.len()), (4, 0), "{:?} {:?}", t.notes, t.doubts);
    }

    #[test]
    fn ticks_with_a_collection_are_left_out() {
        let t = run(|_, design, _| {
            let mut v = answer(if design { &[150, 150, 9000] } else { &[100, 100, 100] });
            if design {
                v["ticks"][2][4] = json!(1);
                v["gc_ms"] = json!(3);
            }
            v
        });
        assert_eq!((t.whole.added.median, t.longest), (50.0, 150.0));
        assert_eq!(t.gc.added.median, 1000.0);
    }

    /// A machine that gets slower by the round adds nothing, as the pairs swap their order.
    #[test]
    fn a_drift_is_not_taken_for_the_design() {
        let t = run(|n, _, _| answer(&[10_000 + 10 * n as u64; 8]));
        assert!(!t.whole.clear, "{:?}", t.whole);
        assert!(t.notes.iter().any(|n| n.contains("not told from noise")));
    }

    #[test]
    fn it_measures_only_once_the_jvm_is_warm() {
        // The first twelve rounds fall from ten times the time they settle at.
        let cold = |n: usize| if n <= 12 { 1000 - 75 * n as u64 } else { 100 };
        let t = run(|n, _, _| answer(&[cold(n); 8]));
        assert_eq!((t.whole.design, t.doubts.len()), (Spread { median: 100.0, low: 100.0, high: 100.0 }, 0));
        let never = run(|n, _, _| answer(&[1_000_000 / n as u64; 8]));
        assert!(never.doubts.iter().any(|n| n.contains("had not settled after 40 rounds")), "{:?}", never.doubts);
        // Noise that goes up and down for ever is no warming up.
        let noisy = run(|n, _, _| answer(&[if n.div_ceil(2) % 2 == 0 { 100 } else { 120 }; 8]));
        assert_eq!(noisy.doubts, Vec::<String>::new());
        let compiling = run(|_, _, _| {
            let mut v = answer(&[100; 8]);
            v["jit_ms"] = json!(30);
            v
        });
        assert!(compiling.doubts.iter().any(|n| n.contains("had not settled")));
    }

    #[test]
    fn rounds_held_up_by_other_programs_are_run_again() {
        // The three rounds of warming up take six; the ninth and tenth are the second pair.
        let t = run(|n, design, _| {
            let mut v = answer(&[if design { 150 } else { 100 }; 8]);
            if n == 9 {
                v = answer(&[500_000_000; 8]);
                v["cpu_ns"] = json!(2_000_000_000u64);
            }
            v
        });
        assert_eq!(t.whole.added, Spread { median: 50.0, low: 50.0, high: 50.0 });
        assert!(t.notes.contains(&"Other programs held up 1 pairs of rounds; they were run again.".to_string()));
    }

    /// Another server that is always there does not spoil a round; one that takes a third of the
    /// machine, or comes and goes between the rounds of a pair, does.
    #[test]
    fn a_busy_machine_is_told_of() {
        let with = |others: fn(usize) -> f64| {
            run(move |n, design, _| {
                let mut v = answer(&[if design { 150 } else { 100 }; 8]);
                v["others"] = json!(others(n));
                v
            })
        };
        assert_eq!(with(|_| 0.08).doubts, Vec::<String>::new());
        for t in [with(|_| 0.33), with(|n| if n % 2 == 0 { 0.02 } else { 0.2 })] {
            assert!(t.doubts.iter().any(|d| d.contains("held up 12 pairs of rounds, too many")), "{:?}", t.doubts);
        }
        assert!(with(|_| -1.0).doubts[0].contains("does not tell"));
    }

    /// Rounds too short for the thread's coarse clock tell together that the server was kept waiting,
    /// and the rest between ticks is no waiting.
    #[test]
    fn a_server_kept_waiting_is_told_of_over_short_rounds() {
        // Twelve rounds of 80 ms, in steps of 15.6 ms.
        let with = |steps: fn(usize) -> f64| {
            run(move |n, _, _| {
                let mut v = answer(&[10_000_000; 8]);
                v["cpu_ns"] = json!(steps(n) * 15.625e6);
                v
            })
        };
        let coarse = with(|n| [4.0, 6.0][n % 2]);
        assert_eq!(coarse.doubts, Vec::<String>::new());
        let kept = with(|n| [2.0, 3.0][n % 2]);
        assert!(kept.doubts[0].contains("only 49% of its ticks"), "{:?}", kept.doubts);
        let short = run(|_, _, _| answer(&[1000; 8]));
        assert!(short.notes.iter().any(|n| n.contains("too short to tell")) && short.doubts.is_empty());
    }

    /// Ten throws of a coin fall 9 to 1 or further apart 22 times in 1024, and 8 to 2 or further
    /// 112 times.
    #[test]
    fn a_difference_is_clear_when_chance_does_not_explain_it() {
        let diffs = |below: usize, n: usize| (0..n).map(|i| if i < below { -1.0 } else { 5.0 }).collect::<Vec<f64>>();
        assert!(one_sided(&diffs(1, 10)) && one_sided(&diffs(9, 10)) && one_sided(&diffs(0, 6)));
        assert!(!one_sided(&diffs(2, 10)) && !one_sided(&diffs(0, 5)) && !one_sided(&[0.0; 20]) && !one_sided(&[]));
    }

    #[test]
    fn days_become_dates() {
        let days = [(0, "1970-01-01"), (11_016, "2000-02-29"), (11_017, "2000-03-01"), (20_819, "2027-01-01")];
        for (n, want) in days {
            assert_eq!(date(n), want);
        }
        assert_eq!(moment(86399), "1970-01-01 23:59 UTC");
        assert!(machine().contains("threads"));
    }

    #[test]
    fn a_hook_that_does_not_fit_is_told_of() {
        let t = run(|_, _, _| {
            let mut v = answer(&[100; 8]);
            v["missing"] = json!(["the hook `entity` did not fit this game: single entities are missing"]);
            v
        });
        assert!(t.notes.iter().any(|n| n.starts_with("the hook `entity`")));
        let mut none = answer(&[100]);
        none["ticks"] = json!([]);
        none["missing"] = json!(["the hook `levelStart` did not fit this game: nothing is timed"]);
        assert!(Round::parse(&none).unwrap_err().to_string().contains("levelStart"));
    }

    /// Two readings of the clock lie around each single time, and one falls between them.
    #[test]
    fn single_times_leave_the_clock_out() {
        let t = run(|_, design, detail| {
            let mut v = answer(&[100; 4]);
            if design && detail {
                v["items"] = json!([
                    ["block_entity", "minecraft:hopper", [1, 2, 3], 4, 480],
                    ["entity", "minecraft:pig", null, 4, 4000],
                    ["block_tick", "minecraft:repeater", [0, 0, 0], 1, 15],
                ]);
            }
            v
        });
        let got: Vec<_> = t.singles.iter().map(|s| (s.what.as_str(), s.pos, s.runs, s.ns)).collect();
        assert_eq!(
            got,
            [
                ("pig", None, 1.0, 980.0),
                ("hopper", Some([1, 2, 3]), 1.0, 100.0),
                ("repeater", Some([0, 0, 0]), 0.25, 0.0)
            ]
        );
    }
}

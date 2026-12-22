//! How long the game takes over a design, measured on a bench server.
//!
//! A tick's time says little by itself: the server has work without the design, the JVM compiles
//! as it goes and collects garbage when it likes, and the machine does other things. So
//! [`measure`] runs rounds of many ticks, with the design and with nothing in its place in turn,
//! once their times stop falling. A round is worth the mean of its ticks, since a machine may
//! work in one tick of eight; the ticks a collection fell into are left out and told of apart. What
//! the design adds is the median over the pairs of rounds, with its quartiles for the spread.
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
        Plan { area, ticks: 1000, settle: 100, rounds: 10, warm_up: 40, detail: 4 }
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
        let id = server.call("snapshot", json!({ "area": corners(area) }))?["id"].take();
        Ok(Standing { area, id })
    }
}

impl Rig for Standing {
    fn ready(&mut self, server: &mut Server, design: bool) -> Result<()> {
        server.call("clear", json!({ "area": corners(self.area) }))?;
        if design {
            server.call("restore", json!({ "id": self.id }))?;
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
    wall: f64,
    cpu: f64,
    gc_ms: f64,
    jit_ms: f64,
    load: f64,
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
            load: num("load")?,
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

    /// Whether the server thread was kept off the processor. Its clock is coarse (16 ms on
    /// Windows), so a short round cannot tell.
    fn disturbed(&self) -> bool {
        self.wall >= 250.0e6 && self.cpu < 0.9 * self.wall
    }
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
    /// Whether the quartiles of `added` lie on one side of zero; if not, the difference is not
    /// told from noise.
    pub clear: bool,
}

impl Cost {
    fn of(design: &[Round], empty: &[Round], f: impl Fn(&Round) -> f64) -> Cost {
        let values = |r: &[Round]| r.iter().map(&f).collect::<Vec<f64>>();
        let (d, e) = (values(design), values(empty));
        let diffs: Vec<f64> = d.iter().zip(&e).map(|(a, b)| a - b).collect();
        let added = Spread::of(&diffs);
        Cost { design: Spread::of(&d), empty: Spread::of(&e), added, clear: added.low > 0.0 || added.high < 0.0 }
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
    /// What to know when reading the numbers.
    pub notes: Vec<String>,
}

/// Whether the last three rounds of each kind lie within 5% of one another and the JVM compiled
/// for less than 2% of the last: warm enough to measure.
fn steady(rounds: &[(Round, Round)]) -> bool {
    let Some(last) = rounds.len().checked_sub(3).map(|n| &rounds[n..]) else { return false };
    let close = |f: fn(&(Round, Round)) -> f64| {
        let v: Vec<f64> = last.iter().map(f).collect();
        let (lo, hi) = (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(0.0, f64::max));
        hi <= lo * 1.05
    };
    let (d, e) = &last[2];
    close(|r| r.0.whole()) && close(|r| r.1.whole()) && (d.jit_ms + e.jit_ms) * 1.0e6 < 0.02 * (d.wall + e.wall)
}

/// Measures what the design of `rig` adds to the server's tick.
pub fn measure(server: &mut Server, rig: &mut dyn Rig, plan: &Plan) -> Result<Timing> {
    let mut round = |design: bool, detail: bool| -> Result<Round> {
        rig.ready(server, design)?;
        if plan.settle > 0 {
            rig.run(server, plan.settle)?;
        }
        server.call("timing_start", json!({ "area": corners(plan.area), "detail": detail }))?;
        let ran = rig.run(server, plan.ticks);
        let taken = server.call("timing_take", json!({}));
        ran?;
        Round::parse(&taken?)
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

    let (mut design, mut empty, mut spoilt) = (Vec::new(), Vec::new(), Vec::new());
    while design.len() < plan.rounds as usize && design.len() + spoilt.len() < 2 * plan.rounds as usize {
        let (d, e) = pair(false)?;
        if d.disturbed() || e.disturbed() {
            spoilt.push((d, e));
        } else {
            design.push(d);
            empty.push(e);
        }
    }
    let disturbed = spoilt.len();
    let lacking = design.len() < plan.rounds as usize;
    for (d, e) in spoilt.into_iter().take(plan.rounds as usize - design.len()) {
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

    let mut notes = Vec::new();
    let mods: Vec<String> = first.mods.iter().map(|(m, v)| format!("{m} {v}")).collect();
    notes.push(match mods.len() {
        0 => "Measured with none of the mods that change how long work takes, such as Lithium.".to_string(),
        _ => format!("The times include what these mods save or add: {}.", mods.join(", ")),
    });
    notes.extend(first.missing.iter().map(|m| format!("{m}.")));
    if !warm {
        notes.push(format!("The times had not settled after {} rounds of warming up.", warming.len()));
    }
    if disturbed > 0 {
        let kept = if lacking { "some had to be kept" } else { "they were run again" };
        notes.push(format!("Other programs held up {disturbed} pairs of rounds; {kept}."));
    }
    if !whole.clear {
        notes.push("What the design adds to the whole tick is not told from noise.".to_string());
    }
    let load = design.iter().chain(&empty).map(|r| r.load).fold(-1.0, f64::max);
    if load > 0.75 * first.processors as f64 {
        notes.push(format!("The machine was busy: a load of {load:.1} on {} processors.", first.processors));
    }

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
        notes,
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
        Plan { ticks: 8, rounds: 5, detail: 2, ..Plan::new(area) }
    }

    /// A round as the mod answers it, its ticks taking `ns`.
    fn answer(ns: &[u64]) -> Value {
        let ticks: Vec<Value> = ns.iter().map(|&n| json!([n, n - 10, 10, 64, 0])).collect();
        json!({
            "parts": ["other", "block_entities"], "ticks": ticks, "items": [], "between_ns": 0, "clock_ns": 20.0,
            "wall_ns": 1_000_000_000u64, "cpu_ns": 990_000_000u64, "gc_ms": 0, "jit_ms": 0, "load": 1.0,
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
        assert_eq!(t.notes, ["The times include what these mods save or add: lithium 0.26."]);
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
        assert_eq!((t.whole.design, t.notes.len()), (Spread { median: 100.0, low: 100.0, high: 100.0 }, 2));
        let never = run(|n, _, _| answer(&[if n.div_ceil(2) % 2 == 0 { 100 } else { 200 }; 8]));
        assert!(never.notes.iter().any(|n| n.contains("had not settled after 40 rounds")), "{:?}", never.notes);
        let compiling = run(|_, _, _| {
            let mut v = answer(&[100; 8]);
            v["jit_ms"] = json!(30);
            v
        });
        assert!(compiling.notes.iter().any(|n| n.contains("had not settled")));
    }

    #[test]
    fn rounds_held_up_by_other_programs_are_run_again() {
        // The three rounds of warming up take six; the ninth and tenth are the second pair.
        let t = run(|n, design, _| {
            let mut v = answer(&[if design { 150 } else { 100 }; 8]);
            if n == 9 {
                v = answer(&[5000; 8]);
                v["cpu_ns"] = json!(500_000_000u64);
            }
            v
        });
        assert_eq!(t.whole.added, Spread { median: 50.0, low: 50.0, high: 50.0 });
        assert!(t.notes.contains(&"Other programs held up 1 pairs of rounds; they were run again.".to_string()));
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

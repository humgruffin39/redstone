//! Whether chance spreads what a machine does alike in the game and on the simulator.
//!
//! Where a machine draws too much for any one run to be followed ([`crate::chance`]), both sides
//! run it many times, and every quantity of [`Seen::quantities`] is compared as a distribution. The
//! quantities are the same for every machine, so none has to be chosen for it.
//!
//! There are thousands of them, and some differ by chance. The test is Westfall and Young's: the
//! runs are dealt to the two sides again and again, each time the largest difference of all is
//! kept, and a difference counts only if few of those reach it. That holds however the quantities
//! hang together. What stays below is not shown to be alike, so the verdict says how large a
//! difference would have been seen.

use crate::{Case, Event};
use anyhow::{Context, Result};
use rdk_bench::Seen as Entity;
use rdk_core::data::GameData;
use rdk_core::nbt::Nbt;
use rdk_sim::Faults;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Ticks between two looks at what the containers hold and which entities there are.
const EVERY: u32 = 20;
/// How often two sides that are alike may be told apart.
const LEVEL: f64 = 0.01;
/// How often the runs are dealt again.
const DEALS: usize = 4_999;
/// The runs of the game a comparison waits for, however long they take.
const FEWEST: usize = 10;
/// Standard errors above the limit at which a difference is seen nine times in ten.
const NINE_IN_TEN: f64 = 1.28;
/// How many differences are written out.
const SHOWN: usize = 30;

/// A wait cut where the looks are taken.
pub(crate) fn waits(ticks: u32) -> impl Iterator<Item = u32> {
    (0..ticks).step_by(EVERY as usize).map(move |t| EVERY.min(ticks - t))
}

/// What there is at one time, by kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub tick: u64,
    /// Items in containers.
    pub held: BTreeMap<String, i64>,
    /// Items lying about.
    pub lying: BTreeMap<String, i64>,
    pub entities: BTreeMap<String, i64>,
    /// Their places added up, each counted as the blocks of the case are, and an item's as often as
    /// its stack is high: items lying close become one entity.
    pub places: BTreeMap<String, [f64; 3]>,
    /// Experience in orbs.
    pub experience: i64,
}

fn number(tag: Option<&Nbt>) -> i64 {
    match tag {
        Some(Nbt::Byte(n)) => i64::from(*n),
        Some(Nbt::Short(n)) => i64::from(*n),
        Some(Nbt::Int(n)) => i64::from(*n),
        Some(Nbt::Long(n)) => *n,
        _ => 1,
    }
}

fn count_stack(tag: &Nbt, into: &mut BTreeMap<String, i64>) {
    if let Nbt::Compound(s) = tag
        && let Some(Nbt::String(id)) = s.get("id")
    {
        *into.entry(id.trim_start_matches("minecraft:").to_string()).or_default() += number(s.get("count"));
    }
}

impl Look {
    pub(crate) fn new(tick: u64, tags: impl IntoIterator<Item = Nbt>, entities: Vec<Entity>) -> Look {
        let mut look = Look { tick, ..Look::default() };
        for tag in tags {
            let Nbt::Compound(m) = &tag else { continue };
            if let Some(Nbt::List(items)) = m.get("Items") {
                items.iter().for_each(|t| count_stack(t, &mut look.held));
            }
            ["item", "RecordItem", "Book"]
                .iter()
                .filter_map(|k| m.get(*k))
                .for_each(|t| count_stack(t, &mut look.held));
        }
        for e in entities {
            if let Some(stack) = e.get(&["Item"]).filter(|_| e.id == "item") {
                count_stack(stack, &mut look.lying);
            }
            if e.id == "experience_orb" {
                look.experience += number(e.get(&["Value"])) * number(e.get(&["Count"]));
            }
            let place = look.places.entry(e.id.clone()).or_default();
            let times = if e.id == "item" { number(e.get(&["Item", "count"])) as f64 } else { 1.0 };
            place.iter_mut().zip(e.pos).for_each(|(sum, x)| *sum += x * times);
            *look.entities.entry(e.id).or_default() += 1;
        }
        look
    }
}

/// One run, as far as it is compared.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Seen {
    pub events: Vec<Event>,
    pub looks: Vec<Look>,
}

/// The kinds of quantity, in the words of the verdict.
const FIRST: &str = "ticks until a block first changes";
const LAST: &str = "ticks until a block last changes";
const CHANGES: &str = "changes of a block";
const HELD: &str = "items of a kind in containers";
const LYING: &str = "items of a kind lying about";
const ENTITIES: &str = "entities of a kind";
const PLACES: &str = "blocks along an axis of all entities of a kind";
const EXPERIENCE: &str = "experience in orbs";
const KINDS: [&str; 8] = [FIRST, LAST, CHANGES, HELD, LYING, ENTITIES, PLACES, EXPERIENCE];

/// A kind, and which of it.
type Quantity = (&'static str, String);

impl Seen {
    /// The quantities of the run that are not 0. A block's first change is counted back from
    /// `end`, so that one that never changes has 0 as well.
    fn quantities(&self, end: u64) -> BTreeMap<Quantity, f64> {
        let mut out: BTreeMap<Quantity, f64> = BTreeMap::new();
        for e in &self.events {
            let block = format!("{} {} {}", e.2, e.3, e.4);
            out.entry((FIRST, block.clone())).or_insert((end + 1).saturating_sub(e.0) as f64);
            out.insert((LAST, block.clone()), e.0 as f64);
            *out.entry((CHANGES, block)).or_default() += 1.0;
        }
        for l in &self.looks {
            let mut put = |kind, of: &BTreeMap<String, i64>| {
                out.extend(of.iter().map(|(k, n)| ((kind, format!("{k} at tick {}", l.tick)), *n as f64)));
            };
            put(HELD, &l.held);
            put(LYING, &l.lying);
            put(ENTITIES, &l.entities);
            for (k, place) in &l.places {
                let axes = ["x", "y", "z"].into_iter().zip(place);
                out.extend(axes.map(|(axis, x)| ((PLACES, format!("{axis} of {k} at tick {}", l.tick)), *x)));
            }
            out.insert((EXPERIENCE, format!("at tick {}", l.tick)), l.experience as f64);
        }
        // Over all looks together, a difference that is small at each adds up.
        let whole = out.iter().filter_map(|((kind, what), n)| {
            what.rsplit_once("at tick ").map(|(of, _)| ((*kind, format!("{of}over all looks")), *n))
        });
        for (q, n) in whole.collect::<Vec<_>>() {
            *out.entry(q).or_default() += n;
        }
        out.retain(|_, n| *n != 0.0);
        out
    }
}

/// A case and runs of the game, to compare the simulator with later as well.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Runs {
    pub case: Case,
    pub game: Vec<Seen>,
}

impl Runs {
    /// The case on the simulator with this seed, as the game's runs are kept.
    pub fn on_simulator(case: &Case, data: &Arc<GameData>, seed: u64) -> Result<Seen> {
        case.run_sim_looking(data.clone(), seed, Faults::default())
    }

    /// Runs the case on the game `n` times, or as often as it can `within` that time but no fewer
    /// than [`FEWEST`], and says each minute how far it is.
    pub fn of_game(case: &Case, server: &mut rdk_real::Server, n: usize, within: Duration) -> Result<Runs> {
        let mut out = Runs { case: Case { trace: None, contents: None, ..case.clone() }, game: Vec::new() };
        let (since, mut said) = (Instant::now(), Instant::now());
        for done in 0..n {
            if said.elapsed() >= Duration::from_secs(60) {
                said = Instant::now();
                eprintln!("  {done} of {n} runs of the game in {:.0?}", since.elapsed());
            }
            if done >= FEWEST && since.elapsed() >= within {
                eprintln!("  stopping at {done} of {n} runs of the game, out of time");
                break;
            }
            let mut looks = Vec::new();
            let run = out.case.run_real_looking(server, &mut looks)?;
            out.case.start.get_or_insert(run.start);
            out.game.push(Seen { events: run.events, looks });
        }
        Ok(out)
    }

    /// Writes the runs into a folder as compressed JSON, named after the case, and returns the file.
    pub fn write(&self, folder: &Path) -> Result<PathBuf> {
        let path = crate::record::file_for(folder, &self.case.name, "spread.json.gz")?;
        let file = std::fs::File::create(&path).with_context(|| format!("writing {}", path.display()))?;
        let mut gz = flate2::write::GzEncoder::new(std::io::BufWriter::new(file), flate2::Compression::default());
        serde_json::to_writer(&mut gz, self)?;
        gz.finish()?;
        Ok(path)
    }

    pub fn read(path: &Path) -> Result<Runs> {
        let file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
        let gz = flate2::read::GzDecoder::new(std::io::BufReader::new(file));
        serde_json::from_reader(std::io::BufReader::new(gz)).with_context(|| format!("reading {}", path.display()))
    }

    /// Compares them with `m` runs of the simulator.
    pub fn judge(&self, data: &Arc<GameData>, m: usize) -> Result<Spread> {
        let end = self.case.ticks();
        let game = self.game.iter().map(|s| s.quantities(end)).collect();
        Ok(Spread::new(game, simulated(&self.case, data, 0..m as u64, Faults::default())?))
    }
}

/// The quantities of a run of the simulator for each of these seeds, on several threads.
fn simulated(
    case: &Case,
    data: &Arc<GameData>,
    seeds: std::ops::Range<u64>,
    faults: Faults,
) -> Result<Vec<BTreeMap<Quantity, f64>>> {
    let next = AtomicU64::new(seeds.start);
    let out = Mutex::new(Vec::new());
    let end = case.ticks();
    // Half of them, as the game's server may be at work beside this.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= seeds.end {
                        break;
                    }
                    let run = case.run_sim_looking(data.clone(), seed, faults).map(|s| s.quantities(end));
                    out.lock().expect("the runs").push((seed, run));
                }
            });
        }
    });
    let mut out = out.into_inner().expect("the runs");
    out.sort_by_key(|r| r.0);
    out.into_iter().map(|r| r.1).collect()
}

/// A quantity the two sides differ in.
#[derive(Clone, Debug)]
pub struct Difference {
    pub what: String,
    /// The mean and the standard deviation on the game, then on the simulator.
    pub game: (f64, f64),
    pub sim: (f64, f64),
    /// How often dealing the runs again gives any quantity a difference as large.
    pub chance: f64,
}

/// How two sets of runs compare.
#[derive(Clone, Debug)]
pub struct Spread {
    /// Runs of the game and of the simulator.
    pub runs: (usize, usize),
    /// What differs beyond chance, the clearest first.
    pub differences: Vec<Difference>,
    /// For each kind, how many of its quantities vary, and the shift of the mean that would be seen
    /// nine times in ten for half of them and for nine in ten of them. Infinite with too few runs.
    pub sees: Vec<(&'static str, usize, f64, f64)>,
    /// Quantities the same in every run of both.
    pub constant: usize,
}

fn mean_and_deviation(v: &[f64]) -> (f64, f64) {
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    (mean, (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt())
}

/// Steele, Lea and Flood's SplitMix64, to deal the runs with.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) as u128 * n as u128) >> 64) as usize
    }
}

impl Spread {
    fn new(game: Vec<BTreeMap<Quantity, f64>>, sim: Vec<BTreeMap<Quantity, f64>>) -> Spread {
        let (n, m) = (game.len(), sim.len());
        let all = n + m;
        let mut values: BTreeMap<&Quantity, Vec<f64>> = BTreeMap::new();
        for (i, run) in game.iter().chain(&sim).enumerate() {
            for (q, x) in run {
                values.entry(q).or_insert_with(|| vec![0.0; all])[i] = *x;
            }
        }
        let asked = values.len();
        values.retain(|_, v| v.iter().any(|x| *x != v[0]));
        let constant = asked - values.len();
        // Two columns for each: the quantity, for where it lies, and how far it is from its median,
        // for how wide it spreads. Both in standard deviations of all runs together, which stay as
        // they are however the runs are dealt.
        let mut columns: Vec<(&Quantity, bool, Vec<f32>)> = Vec::new();
        for (q, v) in &values {
            let mut sorted = v.clone();
            sorted.sort_by(f64::total_cmp);
            let median = sorted[all / 2];
            let away: Vec<f64> = v.iter().map(|x| (x - median).abs()).collect();
            for (wide, v) in [(false, v), (true, &away)] {
                let (mean, deviation) = mean_and_deviation(v);
                if deviation > 1e-9 {
                    columns.push((q, wide, v.iter().map(|x| ((x - mean) / deviation) as f32).collect()));
                }
            }
        }
        let rows: Vec<Vec<f32>> = (0..all).map(|i| columns.iter().map(|c| c.2[i]).collect()).collect();
        // The sum over the runs dealt to the game, in its standard errors.
        let error = ((n * m) as f64 / (all as f64 - 1.0)).sqrt() as f32;
        let sums = |dealt: &[usize]| {
            let mut sum = vec![0f32; columns.len()];
            for &i in dealt {
                sum.iter_mut().zip(&rows[i]).for_each(|(s, x)| *s += x);
            }
            sum.iter_mut().for_each(|s| *s = s.abs() / error);
            sum
        };
        let found = sums(&(0..n).collect::<Vec<_>>());
        let mut largest: Vec<f32> = {
            let next = AtomicU64::new(0);
            let out = Mutex::new(Vec::new());
            std::thread::scope(|s| {
                for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)) {
                    s.spawn(|| {
                        let mut mine = Vec::new();
                        loop {
                            let deal = next.fetch_add(1, Ordering::Relaxed);
                            if deal >= DEALS as u64 {
                                break;
                            }
                            let mut dice = Dice(deal << 32);
                            let mut order: Vec<usize> = (0..all).collect();
                            for i in 0..n {
                                let j = i + dice.below(all - i);
                                order.swap(i, j);
                            }
                            mine.push(sums(&order[..n]).into_iter().fold(0.0, f32::max));
                        }
                        out.lock().expect("the deals").extend(mine);
                    });
                }
            });
            out.into_inner().expect("the deals")
        };
        largest.sort_by(f32::total_cmp);
        // A hair less, as the same sum in another order may round to less.
        let chance =
            |t: f32| (1 + DEALS - largest.partition_point(|x| *x < t * (1.0 - 1e-4))) as f64 / (DEALS + 1) as f64;
        let mut order: Vec<usize> = (0..columns.len()).filter(|&j| chance(found[j]) <= LEVEL).collect();
        order.sort_by(|&a, &b| found[b].total_cmp(&found[a]));
        let mut differences: Vec<Difference> = Vec::new();
        let mut told: Vec<&Quantity> = Vec::new();
        for j in order {
            let q = columns[j].0;
            if told.contains(&q) {
                continue;
            }
            told.push(q);
            let (g, s) = values[q].split_at(n);
            let what = format!("{}: {}", q.0, q.1);
            let (game, sim) = (mean_and_deviation(g), mean_and_deviation(s));
            differences.push(Difference { what, game, sim, chance: chance(found[j]) });
        }
        let limit = f64::from(largest[((1.0 - LEVEL) * DEALS as f64) as usize]) + NINE_IN_TEN;
        let part = (n * m) as f64 / all as f64;
        // A shift also widens the runs taken together, so enough of them are needed to see any.
        let factor = limit / (part * (1.0 - limit * limit / all as f64)).max(0.0).sqrt();
        let sees = KINDS.iter().map(|&kind| {
            let mut shifts: Vec<f64> =
                values.iter().filter(|(q, _)| q.0 == kind).map(|(_, v)| mean_and_deviation(v).1 * factor).collect();
            shifts.sort_by(f64::total_cmp);
            let at = |share: f64| shifts.get((shifts.len() as f64 * share) as usize).copied().unwrap_or(0.0);
            (kind, shifts.len(), at(0.5), at(0.9))
        });
        let sees = sees.filter(|s| s.1 > 0).collect();
        Spread { runs: (n, m), differences, sees, constant }
    }

    pub fn same(&self) -> bool {
        self.differences.is_empty()
    }
}

impl fmt::Display for Spread {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (n, m) = self.runs;
        let name = if self.same() { "SAME SPREAD" } else { "OTHER SPREAD" };
        write!(f, "{name} ({n} runs of the game, {m} of the simulator, would show a difference of")?;
        for (i, (kind, count, half, most)) in self.sees.iter().enumerate() {
            let sep = if i == 0 { "" } else { ";" };
            write!(f, "{sep} {half:.2} in the {kind} for half of the {count} that vary, {most:.2} for nine in ten")?;
        }
        if self.sees.is_empty() {
            write!(f, " anything, as nothing varies")?;
        }
        write!(f, "; {} are the same in every run)", self.constant)?;
        for d in self.differences.iter().take(SHOWN) {
            let ((a, b), (c, e)) = (d.game, d.sim);
            let Difference { what, chance, .. } = d;
            write!(
                f,
                "\n  {what}: game {a:.2} (spread {b:.2}), simulator {c:.2} (spread {e:.2}), by chance {chance:.4}"
            )?;
        }
        if self.differences.len() > SHOWN {
            write!(f, "\n  and {} more", self.differences.len() - SHOWN)?;
        }
        Ok(())
    }
}

/// Compares two sets of runs of the simulator, the second with faults put into it: what the
/// comparison itself is checked with.
pub fn between_simulators(
    case: &Case,
    data: &Arc<GameData>,
    runs: [std::ops::Range<u64>; 2],
    faults: Faults,
) -> Result<Spread> {
    let [a, b] = runs;
    Ok(Spread::new(simulated(case, data, a, Faults::default())?, simulated(case, data, b, faults)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encode_nbt, game_data};
    use rdk_core::nbt::from_snbt;

    /// A dropper that throws items along a trough, over a plate, and a hopper beside it.
    fn dropper(items: u32) -> Case {
        let stacks = format!(r#"{{Items:[{{Slot:0b,id:"minecraft:stone",count:{items}}}]}}"#);
        let mut setup = vec![
            serde_json::json!([0, 2, 0, "dropper[facing=east,triggered=false]"]),
            serde_json::json!([0, 3, 0, "lever[face=floor,facing=east,powered=false]"]),
        ];
        for x in 0..=6 {
            for z in [-1, 1] {
                setup.push(serde_json::json!([x, 1, z, "glass"]));
            }
        }
        for x in 0..=6 {
            setup.push(serde_json::json!([x, 0, 0, if x == 2 { "oak_pressure_plate[powered=false]" } else { "air" }]));
            setup.push(serde_json::json!([x, -1, 0, "stone"]));
        }
        // A hopper that hands on swords, each of which a comparator shows.
        for b in [
            serde_json::json!([0, 2, 5, "hopper[enabled=true,facing=down]"]),
            serde_json::json!([0, 1, 5, "dropper[facing=up,triggered=false]"]),
            serde_json::json!([1, 0, 5, "stone"]),
            serde_json::json!([2, 0, 5, "stone"]),
            serde_json::json!([1, 1, 5, "comparator[facing=west,mode=compare,powered=false]"]),
            serde_json::json!([2, 1, 5, "redstone_wire[east=none,north=none,power=0,south=none,west=side]"]),
        ] {
            setup.push(b);
        }
        let mut steps = vec![serde_json::json!({ "do": "wait", "ticks": 5 })];
        for _ in 0..2 * items {
            steps.push(serde_json::json!({ "do": "use", "at": [0, 3, 0] }));
            steps.push(serde_json::json!({ "do": "wait", "ticks": 6 }));
        }
        steps.push(serde_json::json!({ "do": "wait", "ticks": 60 }));
        let mut case: Case = serde_json::from_value(serde_json::json!({
            "name": "dropper", "profile": "josanism", "setup": setup, "steps": steps,
        }))
        .unwrap();
        let swords: Vec<String> =
            (0..5).map(|i| format!(r#"{{Slot:{i}b,id:"minecraft:iron_sword",count:1}}"#)).collect();
        let swords = format!("{{Items:[{}]}}", swords.join(","));
        for (at, tag) in [((0, 2, 0), &stacks), ((0, 2, 5), &swords)] {
            case.block_entities.push((at.0, at.1, at.2, encode_nbt(&from_snbt(tag).unwrap()).unwrap()));
        }
        case
    }

    fn between(faults: Faults) -> Spread {
        let data = game_data("josanism").unwrap();
        between_simulators(&dropper(8), &data, [0..40, 1_000..1_400], faults).unwrap()
    }

    #[test]
    fn the_simulator_spreads_as_itself() {
        let s = between(Faults::default());
        assert!(s.same(), "{s}");
        let said = s.to_string();
        assert!(said.starts_with("SAME SPREAD (40 runs of the game, 400 of the simulator, would show a"), "{said}");
    }

    #[test]
    fn a_throw_a_tenth_faster_is_found() {
        let s = between(Faults { throw: 1.1, ..Faults::default() });
        assert!(s.differences.iter().any(|d| d.what.contains(PLACES)), "{s}");
    }

    #[test]
    fn a_hopper_a_tick_late_is_found() {
        let s = between(Faults { hopper: 1, ..Faults::default() });
        // The fifth sword is handed on after four waits.
        let last = s.differences.iter().find(|d| d.what == format!("{LAST}: 2 1 5")).unwrap_or_else(|| panic!("{s}"));
        assert_eq!(last.sim.0 - last.game.0, 4.0, "{s}");
    }

    /// Runs of made-up quantities: some spread evenly over 16 values, some seldom not 0.
    fn made_up(dice: &mut Dice, runs: usize, shift: f64) -> Vec<BTreeMap<Quantity, f64>> {
        let run = |_| {
            let mut out: BTreeMap<Quantity, f64> = BTreeMap::new();
            for q in 0..60 {
                let x = if q < 30 { dice.below(16) as f64 } else { f64::from(dice.below(40) == 0) };
                out.insert((FIRST, q.to_string()), x + if q == 0 { shift } else { 0.0 });
            }
            out
        };
        (0..runs).map(run).collect()
    }

    /// Among 60 quantities alike the limit is passed once in a hundred times, not once in two; a
    /// shift as large as the verdict names is seen nine times in ten.
    #[test]
    fn chance_is_told_from_a_difference_as_often_as_it_says() {
        let mut dice = Dice(1);
        let mut told = 0;
        let mut shift = 0.0;
        for _ in 0..100 {
            let s = Spread::new(made_up(&mut dice, 20, 0.0), made_up(&mut dice, 100, 0.0));
            told += usize::from(!s.same());
            // A quarter of the quantities reach the shift for the evenly spread half of them.
            shift = s.sees[0].3;
        }
        assert!(told <= 5, "{told} of 100 told apart");
        let seen = (0..60).filter(|_| {
            let s = Spread::new(made_up(&mut dice, 20, shift), made_up(&mut dice, 100, 0.0));
            s.differences.iter().any(|d| d.what == format!("{FIRST}: 0"))
        });
        let seen = seen.count();
        assert!((45..60).contains(&seen), "{seen} of 60 seen at a shift of {shift}");
    }

    /// What never varies on either side and still differs is the clearest of all.
    #[test]
    fn a_constant_that_differs_is_found_and_told() {
        let one = |x: f64| BTreeMap::from([((CHANGES, "1 2 3".to_string()), x), ((HELD, "stone".to_string()), 4.0)]);
        let s = Spread::new(vec![one(2.0); 12], vec![one(3.0); 60]);
        assert_eq!((s.differences.len(), s.constant), (1, 1));
        let said = s.to_string();
        assert!(said.starts_with("OTHER SPREAD (12 runs"), "{said}");
        assert!(said.contains("changes of a block: 1 2 3: game 2.00 (spread 0.00), simulator 3.00"), "{said}");
    }

    #[test]
    fn a_look_counts_what_there_is_by_kind() {
        let tag = |s: &str| from_snbt(s).unwrap();
        let entity = |id: &str, nbt: &str| {
            let (name, pos, nbt) = (String::new(), [1.0, 2.0, 3.0], tag(nbt));
            Entity { id: id.into(), name, pos, nbt, in_wall: false }
        };
        let look = Look::new(
            20,
            [
                tag(r#"{Items:[{Slot:0b,id:"minecraft:stone",count:3},{Slot:1b,id:"minecraft:dirt",count:1}]}"#),
                tag(r#"{RecordItem:{id:"minecraft:music_disc_13",count:1}}"#),
                tag(r#"{Items:[{Slot:4b,id:"minecraft:stone",count:4}]}"#),
            ],
            vec![
                entity("item", r#"{Item:{id:"minecraft:stone",count:5}}"#),
                entity("experience_orb", "{Value:3s,Count:2}"),
                entity("zombie", "{}"),
            ],
        );
        let kinds = |v: &[(&str, i64)]| v.iter().map(|(k, n)| (k.to_string(), *n)).collect::<BTreeMap<_, _>>();
        assert_eq!(look.held, kinds(&[("stone", 7), ("dirt", 1), ("music_disc_13", 1)]));
        assert_eq!(look.lying, kinds(&[("stone", 5)]));
        assert_eq!(look.entities, kinds(&[("item", 1), ("experience_orb", 1), ("zombie", 1)]));
        assert_eq!(look.experience, 6);
        assert_eq!(look.places["zombie"], [1.0, 2.0, 3.0]);
        assert_eq!(look.places["item"], [5.0, 10.0, 15.0]);
        assert_eq!(waits(45).collect::<Vec<_>>(), [20, 20, 5]);
    }
}

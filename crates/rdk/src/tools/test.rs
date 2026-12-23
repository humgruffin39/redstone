use super::act::{Axis, Series, Step, With, all_used, filled, name, read, rounds};
use super::ranges::{self, Row};
use super::world::notes;
use super::{Tool, boolean, check, integer, object, parse, seconds, series, string, with};
use crate::app::{App, Bench, Work};
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::robust::{self, Kind, Options, Report, Trial};
use rdk_bench::{Check, Expect, Op, Setup, Stand, Vigil, bounds};
use rdk_core::{Area, Pos};
use rdk_sim::{Change, ChunkSystem};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TOOL: Tool = Tool {
    name: "test",
    title: "Test a world",
    description: "Runs cases, each on a copy of the world, which itself stays as it is. A case does its `do` list, then every \
        `expect` is watched side by side from that moment: with `within` it must come true in that many ticks (0, at once, \
        without it), with `hold` it must then stay true that many ticks. An `until` in `do` that runs out fails the case; \
        other steps that fail are only told. {\"check\":{\"at\":[4,65,0],\"is\":\"redstone_lamp[lit=true]\"},\
        \"within\":10,\"hold\":20}. `changed` compares with before `do`. \
        `with` makes many cases of one: {\"name\":\"a second press\",\"with\":{\"k\":{\"from\":1,\"to\":40}},\"do\":[...{\"do\":\"tick\",\"n\":\"$k\"}...]} \
        runs it for each k; a list, [3,10,18], does too, and `within`, `hold` and what is asked may hold \"$k\" as well. \
        [{\"k\":{..}},{\"gap\":{..}},{\"at\":[[0,65,0],[0,65,4]]}] tries each with each, such as two presses at every distance; \
        those that fail are told as ranges, k=5..9, gap=2..6. HELD in place of PASS: it was true before `do` already. \
        With `vary`, each case that passes is run again that many ways, on several threads: the machine pasted afresh as from a file and turned, mirrored, moved to \
        other places, with other random numbers, at other game times, with actions some ticks early or late, with the server restarted \
        halfway. It tells which of these break it and where that run first goes another way. This takes the place of loading a saved file \
        elsewhere and testing it there.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    let ticks = |what: &str| json!({ "type": ["integer", "string"], "minimum": 0, "description": what });
    let expect = object(
        &["check"],
        json!({
            "check": { "anyOf": [check(), { "type": "string", "description": "a name from `checks`" }] },
            "within": ticks("ticks until it must hold"),
            "hold": ticks("ticks it must go on holding")
        }),
    );
    let case = object(
        &["name", "expect"],
        json!({
            "name": string("what must be so"),
            "with": with(),
            "do": { "type": "array", "items": { "type": "object" }, "description": "what to do first: the same list as `ops` of the tool `act`" },
            "expect": { "type": "array", "items": expect, "minItems": 1 }
        }),
    );
    object(
        &["world", "cases"],
        json!({
            "world": string("the world's name"),
            "save": string("begin from this save in place of now"),
            "checks": { "type": "object", "additionalProperties": check(), "description": "checks that several cases ask for by name, {\"open\": {...}}, to write them once" },
            "cases": { "type": "array", "items": case, "minItems": 1 },
            "vary": integer("in how many other ways to run each case that passes, 2000 at most; 200 is usual, and it is told when that does not cover every change by itself"),
            "vary_by": { "type": "array", "items": { "type": "string", "enum": ["turn", "move", "seed", "start", "late", "restart", "unload"] }, "description": "which kinds of change `vary` makes; all but unload by default. unload leaves the machine at a few moments for 40 ticks, all or some of its chunks unloaded, both as the game itself saves chunks and as the mod Moonrise does, and tells which breaks it, so give `within` that much more" },
            "unload": object(&[], json!({
                "at": series("after which ticks from the start of `do` it is left: a fault may show in a window of few ticks, which only every tick of the run finds, {from: 0, to: 80}"),
                "ticks": series("for how many ticks; with Moonrise a chunk is unloaded 15 ticks later or more, so within fewer it only stands still")
            })),
            "changes": integer("how many of the last block changes to show for a case that fails; 10 by default"),
            "seconds": seconds(),
            "all_notes": boolean("show notes for cases that pass too")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    world: String,
    save: Option<String>,
    #[serde(default)]
    checks: BTreeMap<String, Value>,
    cases: Vec<Case>,
    vary: Option<usize>,
    #[serde(default)]
    vary_by: Vec<Kind>,
    unload: Option<Unload>,
    changes: Option<usize>,
    #[serde(default)]
    all_notes: bool,
}

/// When and for how long `vary` leaves the machine.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unload {
    at: Option<Series>,
    ticks: Option<Series>,
}

/// What `vary` changes, with the ticks of [`Unload`] written out.
struct Ways {
    by: Vec<Kind>,
    at: Option<Vec<u32>>,
    ticks: Option<Vec<u32>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    with: Option<With>,
    #[serde(default, rename = "do")]
    ops: Vec<Value>,
    expect: Vec<Wanted>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    check: Value,
    #[serde(default)]
    within: Value,
    #[serde(default)]
    hold: Value,
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    if a.cases.is_empty() {
        bail!("`cases` is empty");
    }
    let mut kinds = Ways { by: a.vary_by, at: None, ticks: None };
    if let Some(u) = &a.unload {
        if !kinds.by.contains(&Kind::Unload) || a.vary.unwrap_or(0) == 0 {
            bail!("`unload` goes with `vary` and with `vary_by` that names \"unload\"");
        }
        kinds.at = u.at.as_ref().map(|s| s.ticks("`unload.at`")).transpose()?;
        kinds.ticks = u.ticks.as_ref().map(|s| s.ticks("`unload.ticks`")).transpose()?;
        if [&kinds.at, &kinds.ticks].into_iter().flatten().any(Vec::is_empty)
            || kinds.ticks.iter().flatten().any(|t| *t == 0)
        {
            bail!("`unload`: give at least one tick to leave the machine after, and at least 1 tick for how long");
        }
    }
    let (stop, late, work, begun) = (app.stop.clone(), app.late.clone(), app.work.clone(), Instant::now());
    let b = app.bench(&a.world)?;
    let mut base = b.fork();
    if let Some(save) = &a.save {
        b.restore_into(save, &mut base)?;
    }
    base.told = base.sim().notes().len();
    let empty = base.sim().blocks().next().is_none();
    let mut asked: BTreeSet<String> = BTreeSet::new();
    let varies = a.vary.is_some_and(|n| n > 0);
    let mut plans: Vec<Plan> = Vec::new();
    // Every round of every case, in order.
    let mut jobs: Vec<(usize, usize)> = Vec::new();
    for case in &a.cases {
        if case.expect.is_empty() {
            bail!("case `{}` expects nothing", case.name);
        }
        let axes = case.with.as_ref().map(With::axes).transpose();
        let axes = axes.with_context(|| format!("case `{}`", case.name))?.unwrap_or_default();
        let rounds = rounds(&axes);
        let named: Vec<&str> = case.expect.iter().filter_map(|e| e.check.as_str()).collect();
        asked.extend(named.iter().map(|n| n.to_string()));
        let parts = case.expect.iter().flat_map(|e| [&e.check, &e.within, &e.hold]);
        let parts = case.ops.iter().chain(parts).chain(named.iter().filter_map(|n| a.checks.get(*n)));
        all_used(&rounds[0], parts).with_context(|| format!("case `{}`", case.name))?;
        if jobs.len() + rounds.len() > MOST_CASES {
            bail!("that comes to more than {MOST_CASES} cases");
        }
        // What cannot be read is told of when its turn comes.
        let steps = read(case.ops.iter().map(|v| filled(v, &rounds[0])).collect()).unwrap_or_default();
        let repeats = steps.iter().map(|s| s.round).max().unwrap_or(0);
        jobs.extend((0..rounds.len()).map(|i| (plans.len(), i)));
        plans.push(Plan { case, axes, rounds, steps: steps.len() + 1, repeats, first: AtomicUsize::new(usize::MAX) });
    }
    let steps = |jobs: &[(usize, usize)]| jobs.iter().map(|(c, _)| plans[*c].steps as u64).sum::<u64>();
    work.all_steps.store(steps(&jobs), Ordering::Relaxed);
    work.all_cases.store(jobs.len() as u64, Ordering::Relaxed);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads = cores.min(jobs.len());
    let shared = Mutex::new(&mut base);
    let mut ran = side_by_side(jobs.len(), threads, |j| {
        let plan = &plans[jobs[j].0];
        let (case, axes, i) = (plan.case, &plan.axes, jobs[j].1);
        let values = &plan.rounds[i];
        let name = || match axes.is_empty() {
            false => format!("case `{} with {}`", case.name, ranges::at(axes, i)),
            true => format!("case `{}`", case.name),
        };
        let from = Instant::now();
        let undone = || Ran { row: Row { undone: true, ..Row::default() }, had: from.elapsed(), ..Ran::default() };
        if late.load(Ordering::Relaxed) {
            return Ok(undone());
        }
        let ops = read(case.ops.iter().map(|v| filled(v, values)).collect()).with_context(name)?;
        let expect = |(i, e): (usize, &Wanted)| wanted(e, values, &a.checks).with_context(|| format!("expect[{i}]"));
        let expect: Vec<Expect> =
            case.expect.iter().enumerate().map(expect).collect::<Result<_>>().with_context(name)?;
        let mut b = shared.lock().expect("base").fork();
        let start = (b.log.end(), b.tick());
        let Outcome { good, mut lines, failed, refused, held } = match one(&mut b, &ops, &expect, &work.steps) {
            Err(_) if late.load(Ordering::Relaxed) => return Ok(undone()),
            done => done.with_context(name)?,
        };
        let mut detail = Vec::new();
        let leads = !good && plan.first.fetch_min(i, Ordering::Relaxed) > i;
        if leads {
            detail.extend(last_changes(start, &b, &failed, a.changes.unwrap_or(10)));
        }
        // What chance decided is for those who look into it; what is not copied puts a result in doubt.
        let lacking = notes(&b, b.told, 5, true);
        let mut done = Ran { refused, uncopied: !lacking.is_empty(), ..Ran::default() };
        if leads || a.all_notes {
            let known: Vec<&str> = lacking.lines().collect();
            let new = notes(&b, b.told, 5, false);
            detail.extend(new.lines().filter(|l| !known.contains(l)).map(str::to_string));
        }
        lines.extend(lacking.lines().map(str::to_string));
        if varies && good {
            let ways = Options {
                limit: a.vary.unwrap_or(0).min(2000),
                threads: cores.div_ceil(threads),
                stop: Some(stop.clone()),
                ..Options::default()
            };
            match vary(&shared, &b, &ops, &expect, &ways, &kinds) {
                _ if stop.load(Ordering::Relaxed) && !late.load(Ordering::Relaxed) => bail!("stopped"),
                Ok(v) => {
                    (done.broken, done.cut) = (!v.good, v.cut);
                    lines.extend(v.lines);
                }
                Err(_) if late.load(Ordering::Relaxed) => {
                    done.cut = true;
                    lines.push("varied: NOT RUN, the time was up".into());
                }
                Err(e) => {
                    done.unvaried = true;
                    lines.push(format!("varied: could not be: {e:#}"));
                }
            }
        }
        work.cases.fetch_add(1, Ordering::Relaxed);
        Ok(Ran { row: Row { good, held: good && held, lines, detail, ..Row::default() }, ..done })
    })?;
    let took = begun.elapsed();
    let count = |ran: &[Ran], what: fn(&Ran) -> bool| ran.iter().filter(|r| what(r)).count();
    let passed = count(&ran, |r| r.row.good);
    // Cases in which nothing that is expected had to come about.
    let idle = count(&ran, |r| r.row.held);
    let (broken, unvaried) = (count(&ran, |r| r.broken), count(&ran, |r| r.unvaried));
    let (refused, uncopied) = (count(&ran, |r| r.refused), count(&ran, |r| r.uncopied));
    let (undone, cut) = (count(&ran, |r| r.row.undone), count(&ran, |r| r.cut));
    let all = ran.len() - undone;
    // Time that is up is told with what is left to do.
    let mut stopped = String::new();
    if undone + cut > 0 {
        let left: Vec<(usize, usize)> = jobs.iter().zip(&ran).filter(|(_, r)| r.row.undone).map(|(j, _)| *j).collect();
        let had = ran.iter().map(|r| r.had).max().unwrap_or_default();
        let more = match varies {
            true => Work::guess(took, all as f64, undone as f64, had),
            false => Work::guess(took, work.steps.load(Ordering::Relaxed) as f64, steps(&left) as f64, had),
        };
        stopped = format!("STOPPED after {} s, so this is NOT the whole answer: ", took.as_secs());
        if undone > 0 {
            stopped += &format!("{undone} of {} cases are NOT RUN", ran.len());
            stopped += &more.map_or(String::new(), |t| format!(" and would take {t} more or longer"));
            stopped += "; ask for those again, or give more `seconds`";
        } else {
            stopped += "not every way of `vary` was tried; give more `seconds`, or fewer ways or cases";
        }
        stopped += "\n";
    }
    if undone > 0 || took > SLOW {
        let long = plans.iter().map(|p| p.repeats).max().unwrap_or(0);
        if long >= 8 && (jobs.len() < cores || all == 0) {
            stopped += &format!(
                "a `repeat` in `do` goes on one thread, here {long} rounds; its values given in `with` of the case are cases \
                 of their own, and {cores} run side by side\n"
            );
        }
    }
    let mut out = Vec::new();
    for plan in &plans {
        let ran: Vec<Ran> = ran.drain(..plan.rounds.len()).collect();
        let good = count(&ran, |r| r.row.good);
        let undone = count(&ran, |r| r.row.undone);
        let word = match ran.len() - undone {
            n if n > good => "FAIL",
            _ if undone > 0 => "NOT RUN",
            n if n == count(&ran, |r| r.row.held) => "HELD",
            _ => "PASS",
        };
        let mut rows: Vec<Row> = ran.into_iter().map(|r| r.row).collect();
        if plan.axes.is_empty() {
            out.push(format!("{word} {}", plan.case.name));
            out.extend(rows.iter().flat_map(|r| r.lines.iter().chain(&r.detail)).map(|l| format!("  {l}")));
        } else {
            // A later round may have been the first to fail for a while.
            let first = plan.first.load(Ordering::Relaxed);
            if !a.all_notes {
                rows.iter_mut().enumerate().filter(|(i, _)| *i != first).for_each(|(_, r)| r.detail.clear());
            }
            let left = if undone > 0 { format!(", {undone} NOT RUN") } else { String::new() };
            out.push(format!("{word} {}: {good} of {}{left}", plan.case.name, rows.len() - undone));
            out.extend(ranges::grouped(&plan.axes, &rows));
        }
    }
    let empty =
        if empty && passed < all { "; the world has no blocks, so nothing was built or loaded yet" } else { "" };
    let varied = match (varies, broken, unvaried) {
        (false, ..) | (_, 0, 0) => String::new(),
        (_, b, 0) => format!("; {b} BREAK when varied"),
        (_, b, u) => format!("; {b} BREAK when varied, {u} could not be varied"),
    };
    let mut head = format!("{stopped}{passed} of {all} cases pass");
    if idle > 0 {
        head += &format!(", {idle} only HELD (true before `do` too)");
    }
    head += &format!("{varied}{empty}");
    if refused > 0 {
        head += &format!("; in {refused} a step of `do` FAILED");
    }
    if uncopied > 0 {
        head += &format!("; {uncopied} met what the simulator does not copy, so check on `real`");
    }
    let unasked: Vec<String> = a.checks.into_keys().filter(|c| !asked.contains(c)).collect();
    if !unasked.is_empty() {
        head += &format!("\nno case asks for these `checks`: {}", listed(&unasked));
    }
    let before = notes(&base, 0, 5, true);
    if !before.is_empty() {
        head += &format!("\nthe world met this before the cases began, so check on `real`:\n{before}");
    }
    Ok(format!("{head}\n{}", out.join("\n")))
}

/// A case with its rounds written out.
struct Plan<'a> {
    case: &'a Case,
    axes: Vec<Axis>,
    rounds: Axis,
    /// How many steps its first round has, the wait for what is expected being one.
    steps: usize,
    /// How often something is repeated within `do`.
    repeats: usize,
    /// The first round that failed so far, which stands for the others.
    first: AtomicUsize,
}

/// After how long a call is told how to be quicker.
const SLOW: Duration = Duration::from_secs(60);

/// What one round of a case came to.
#[derive(Default)]
struct Ran {
    row: Row,
    refused: bool,
    uncopied: bool,
    broken: bool,
    unvaried: bool,
    /// Whether the time was up before it was varied in every way.
    cut: bool,
    /// How long it ran when the time was up.
    had: Duration,
}

/// Does `work` for every number below `count`, on so many threads, and returns
/// what each came to, or the error of the first one that has one.
fn side_by_side(count: usize, threads: usize, work: impl Fn(usize) -> Result<Ran> + Sync) -> Result<Vec<Ran>> {
    let next = AtomicUsize::new(0);
    let some = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= count {
                return out;
            }
            let done = work(i);
            if done.is_err() {
                next.store(count, Ordering::Relaxed);
            }
            out.push((i, done));
        }
    };
    let mut all = match threads {
        1 => some(),
        _ => std::thread::scope(|s| {
            let running: Vec<_> = (0..threads).map(|_| s.spawn(some)).collect();
            running.into_iter().flat_map(|t| t.join().expect("a case panicked")).collect()
        }),
    };
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// An expectation with the values of a round put in.
fn wanted(e: &Wanted, values: &[(String, Value)], checks: &BTreeMap<String, Value>) -> Result<Expect> {
    let check = match &e.check {
        Value::String(asked) => checks.get(asked).with_context(|| {
            let there: Vec<&str> = checks.keys().map(String::as_str).collect();
            format!("`checks` has no `{asked}`, but {}", there.join(", "))
        })?,
        c => c,
    };
    let ticks = |v: &Value| match filled(v, values) {
        Value::Null => Ok(0),
        v => u32::deserialize(&v).with_context(|| format!("`{v}` is no number of ticks")),
    };
    Ok(Expect { check: Check::deserialize(filled(check, values))?, within: ticks(&e.within)?, hold: ticks(&e.hold)? })
}

/// Up to eight names.
fn listed(names: &[String]) -> String {
    let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
    names[..names.len().min(8)].join(", ") + &more
}

/// The most cases one call runs, each `with` written out.
const MOST_CASES: usize = 20_000;

/// The last `most` changes a failed case made: those of the blocks that were `asked` about, or of all
/// where they did not change. The power that runs through wire would crowd out the rest.
fn last_changes((start, began): (usize, u64), b: &Bench, asked: &[&Check], most: usize) -> Vec<String> {
    fn about(c: &Check, p: Pos) -> bool {
        c.at == Some(p)
            || c.entity.is_none() && c.area.is_some_and(|a| a.contains(p))
            || c.all.iter().chain(&c.any).any(|c| about(c, p))
    }
    let data = b.sim().data();
    let tell = |c: &Change| {
        let what = show::delta(data, c.from, c.to);
        let line = format!("t+{} {} {}: {what}", c.tick - began, c.phase.name(), c.pos);
        (!what.starts_with("redstone_wire power=")).then_some(line)
    };
    let last = |only: &dyn Fn(Pos) -> bool| {
        let all: Vec<&Change> = b.log.since(start).map(|(_, c)| c).filter(|c| only(c.pos)).collect();
        let mut out: Vec<String> = all.into_iter().rev().filter_map(tell).take(most).collect();
        out.reverse();
        out
    };
    let near = last(&|p| asked.iter().any(|c| about(c, p)));
    let (head, lines) = match near.is_empty() {
        true => ("last changes, wire power left out:", last(&|_| true)),
        false => ("last changes of the blocks that fail:", near),
    };
    if lines.is_empty() { Vec::new() } else { std::iter::once(head.to_string()).chain(lines).collect() }
}

/// What a case came to.
struct Outcome<'a> {
    good: bool,
    lines: Vec<String>,
    /// The checks that failed.
    failed: Vec<&'a Check>,
    /// Whether a step of `do` failed.
    refused: bool,
    /// Whether all that is expected held before `do` already.
    held: bool,
}

/// Runs a case in `b`.
fn one<'a>(b: &mut Bench, ops: &[Step], expect: &'a [Expect], steps: &AtomicU64) -> Result<Outcome<'a>> {
    let mut vigil = Vigil::new(&mut b.world, expect)?;
    let held = !ops.is_empty() && vigil.holds(&mut b.world)?;
    let mut lines = Vec::new();
    let (mut refused, mut ran_out) = (false, false);
    for s in ops {
        let done = b.run(&s.op).with_context(|| format!("do[{}] ({})", s.told(), name(&s.op)))?;
        steps.fetch_add(1, Ordering::Relaxed);
        if done.failed {
            refused = true;
            ran_out |= matches!(s.op, Op::Until { .. });
            lines.push(format!("do[{}] {} FAILED: {}", s.told(), name(&s.op), done.said.unwrap_or_default()));
        }
    }
    let mut t = 0;
    while vigil.look(&mut b.world, t)? {
        b.run(&Op::Tick { n: 1 })?;
        t += 1;
    }
    steps.fetch_add(1, Ordering::Relaxed);
    let mut failed = Vec::new();
    for (i, s) in vigil.stands.iter().enumerate() {
        match s {
            Stand::Met(at) if expect[i].within > 0 => lines.push(format!("expect[{i}] at t+{at}")),
            Stand::Failed(why) => {
                failed.push(&expect[i].check);
                lines.push(format!("expect[{i}] {why}"));
            }
            _ => {}
        }
    }
    let counted = vigil.counted.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_ref()?)));
    lines.extend(counted.map(|(i, c)| format!("expect[{i}] counted {c}")));
    Ok(Outcome { good: vigil.met() && !ran_out, lines, failed, refused, held })
}

/// The most blocks a varied machine and what is around it may span: each way copies them.
const MOST_VARIED: usize = 4_000_000;

/// The most ticks a world that never rests may have run, since each way runs them again.
const MOST_HISTORY: u64 = 20_000;

/// What came of varying a case.
struct Varied {
    good: bool,
    /// Whether the time was up before every way was tried.
    cut: bool,
    lines: Vec<String>,
}

/// Runs a case that passed again in other ways, from what stands in `base`. `done` is the
/// world after it. Returns whether all pass and what to tell.
fn vary(
    shared: &Mutex<&mut Bench>,
    done: &Bench,
    ops: &[Step],
    expect: &[Expect],
    options: &Options,
    kinds: &Ways,
) -> Result<Varied> {
    let Ways { by, at, ticks } = kinds;
    let mut guard = shared.lock().expect("base");
    let base: &mut Bench = &mut guard;
    if base.setup.levels {
        bail!("only one dimension is pasted afresh: make a world without `levels`");
    }
    if base.setup.chunks.is_some() {
        bail!(
            "the chunks that are loaded do not move with the machine: make a world without `chunks`; `unload` leaves it"
        );
    }
    let sim = base.sim();
    // A paste loses the ticks that are scheduled, so what never rests is built again as it was.
    let rests = sim.unsettled().is_empty();
    let history: Vec<Op> = match rests {
        true => around(&base.ops),
        false => base.ops.iter().map(|o| Op::clone(o)).collect(),
    };
    let ran: u64 = history.iter().map(|o| if let Op::Tick { n } = o { *n as u64 } else { 0 }).sum();
    if ran > MOST_HISTORY {
        bail!(
            "it has scheduled ticks, which a paste loses, so all {ran} ticks of the world would run again each time; \
             make the machine in a new world, or let it settle"
        );
    }
    let since = if rests { base.log.end() } else { 0 };
    let built = sim.blocks().map(|(p, _)| Area::point(p));
    let moved = done.log.since(since).map(|(_, c)| Area::point(c.pos));
    let asked = expect.iter().filter_map(|e| e.check.bounds());
    let named = bounds(history.iter().chain(ops.iter().map(|s| &s.op)));
    let area = built.chain(moved).chain(asked).chain(named).reduce(|a, b| a.union(&b));
    let area = area.context("there is nothing to vary")?.grow(1);
    let (low, high) = (sim.min_y(), sim.max_y());
    let area = Area::new(
        Pos::new(area.min.x, area.min.y.max(low), area.min.z),
        Pos::new(area.max.x, area.max.y.min(high), area.max.z),
    );
    if area.volume() > MOST_VARIED {
        bail!("the world's blocks and the case span {}, more than {MOST_VARIED} blocks", show::area(area));
    }
    let before = history.len();
    let list: Vec<Op> = history.into_iter().chain(ops.iter().map(|s| s.op.clone())).collect();
    let sim_clock = sim.clock();
    let clock = if rests { sim_clock } else { base.setup.clock };
    let setup = Setup { area, clock, causes: false, ..base.setup.clone() };
    let mut trial = match rests {
        true => Trial::of(&mut base.world, setup, list, Vec::new())?,
        false => Trial::new(setup, None, list, Vec::new()),
    };
    trial.expects = expect.to_vec();
    trial.same = false;
    trial.seed = base.seed;
    // The ticks before `do`, which run again if the world never rests.
    let ran = (sim_clock - trial.setup.clock).max(0) as u32;
    let data = base.world.data().clone();
    // The others may go on while this one is tried.
    drop(guard);
    let report = robust::check_axes(&data, &trial, options, |axes| {
        axes.late.retain(|l| l.op >= before);
        let keep = |w: Kind| by.is_empty() || by.contains(&w);
        if !keep(Kind::Turn) {
            axes.turns.clear();
        }
        if !keep(Kind::Move) {
            axes.shifts.clear();
        }
        if !keep(Kind::Seed) {
            axes.seeds.clear();
        }
        if !keep(Kind::Start) {
            axes.starts.clear();
        }
        if !keep(Kind::Late) {
            axes.late.clear();
        }
        if !keep(Kind::Restart) {
            axes.restarts.clear();
        }
        // Time stands still for what is unloaded, which fails nearly any `within` that is not made for it.
        if !by.contains(&Kind::Unload) {
            axes.away.clear();
        }
        axes.also.retain(|c| match c.away {
            Some(_) => by.contains(&Kind::Unload),
            None => keep(Kind::Restart),
        });
        if at.is_some() || ticks.is_some() {
            let after = at.as_ref().map(|l| l.iter().map(|t| t.saturating_add(ran)).collect::<Vec<u32>>());
            axes.leave(after.as_deref(), ticks.as_deref());
        }
    })?;
    if let Some(late) = at.iter().flatten().find(|t| t.saturating_add(ran) >= report.ticks && report.plain.ok) {
        bail!("`unload`: the case is over after tick {}, so it cannot be left after tick {late}", report.ticks - ran);
    }
    if report.plain.ok && report.asked == 0 {
        bail!("none of the changes asked for can be made to this case");
    }
    let cut = report.plain.ok && report.tried < report.asked;
    Ok(Varied { good: report.ok, cut, lines: told(&report, ops, before, ran, by) })
}

/// What a paste leaves out of a world at rest: its last bystander, and the commands that set how it goes on.
fn around(ops: &[Arc<Op>]) -> Vec<Op> {
    let rule = |cmd: &str| {
        let word = cmd.trim_start_matches('/').split_whitespace().next();
        word.is_some_and(|w| ["gamerule", "weather", "difficulty"].contains(&w))
    };
    let rules = ops.iter().filter(|o| matches!(&***o, Op::Command { cmd } if rule(cmd)));
    let player = ops.iter().rfind(|o| matches!(***o, Op::Player { .. }));
    rules.chain(player).map(|o| Op::clone(o)).collect()
}

/// Which changes were not tried each by itself, if any.
fn untried(r: &Report, by: &[Kind]) -> String {
    let word = |k: &Kind| serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let wanted = |k: &Kind| if by.is_empty() { *k != Kind::Unload } else { by.contains(k) };
    let kinds: Vec<_> = r.kinds.iter().filter(|(k, ..)| wanted(k)).collect();
    let part: Vec<String> =
        kinds.iter().filter(|(_, n, all)| n < all).map(|(k, n, all)| format!("{} {n} of {all}", word(k))).collect();
    let none: Vec<String> = kinds.iter().filter(|(.., all)| *all == 0).map(|(k, ..)| word(k)).collect();
    let mut out = String::new();
    if !part.is_empty() {
        out += &format!("; only {} were tried, `vary` {} tries each", part.join(", "), r.enough);
    }
    if !none.is_empty() {
        out += &format!("; the case has nothing to vary by {}", none.join(", "));
    }
    out
}

/// When the machine was left alone, counted from the start of `do`, and for how long.
fn left(r: &Report, ran: u32) -> String {
    if r.leaves.is_empty() {
        return String::new();
    }
    let at: BTreeSet<u32> = r.leaves.iter().map(|l| l.0.saturating_sub(ran)).collect();
    let ticks: BTreeSet<u32> = r.leaves.iter().map(|l| l.1).collect();
    let end = r.ticks.saturating_sub(ran);
    let all = if at.len() as u32 >= end { "" } else { "only " };
    format!("; left {all}after tick {} of {end}, for {} ticks (`unload` sets both)", spans(&at), spans(&ticks))
}

/// Numbers with those in a row joined: 0, 4..9.
fn spans(all: &BTreeSet<u32>) -> String {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &n in all {
        match runs.last_mut() {
            Some(r) if r.1 + 1 == n => r.1 = n,
            _ => runs.push((n, n)),
        }
    }
    let one = |&(a, b): &(u32, u32)| if a == b { a.to_string() } else { format!("{a}..{b}") };
    let some: Vec<String> = runs.iter().take(8).map(one).collect();
    match runs.last() {
        Some(last) if runs.len() > 8 => format!("{}, ... {} ({} in all)", some.join(", "), last.1, all.len()),
        _ => some.join(", "),
    }
}

/// What varying came to, in words; `before` operations of the trial come before `ops`.
fn told(r: &Report, ops: &[Step], before: usize, ran: u32, by: &[Kind]) -> Vec<String> {
    // The analysis counts the written-out steps; the reader knows their places in the list.
    let place = |text: &str| {
        // Ticks as well count from the start of `do`.
        let text = match text.split_once("after tick ").map(|(a, b)| (a, b.split_once(' ').unwrap_or((b, "")))) {
            Some((a, (n, b))) if ran > 0 && n.parse::<u32>().is_ok_and(|n| n >= ran) => {
                let n = n.parse::<u32>().unwrap_or_default() - ran;
                format!("{a}after tick {n} {b}").trim_end().to_string()
            }
            _ => text.to_string(),
        };
        (0..ops.len()).rev().fold(text, |t, i| {
            t.replace(&format!("op {} by", before + i), &format!("do[{}] by", ops[i].told()))
                .replace(&format!("operation {} ", before + i), &format!("do[{}] ", ops[i].told()))
        })
    };
    let untried = untried(r, by) + &left(r, ran);
    if !r.plain.ok {
        let why = r.plain.wrong.join("; ");
        return vec![format!(
            "varied: FAILS already when only pasted into an empty world, as from a file, so it leans on something the \
             world went through or has around it: {why}"
        )];
    }
    if r.ok {
        let apart = match r.parted {
            0 => String::new(),
            n => format!(", though in {n} not every block went the same way"),
        };
        return vec![match r.asked.saturating_sub(r.tried) {
            0 => format!("varied: passes in all {} ways{apart}{untried}", r.tried),
            n => format!("varied: passes in {} ways, but {n} more are NOT RUN{apart}{untried}", r.tried),
        }];
    }
    let left = match r.asked.saturating_sub(r.tried) {
        0 => String::new(),
        n => format!(", and {n} more are NOT RUN"),
    };
    let mut out = vec![format!("varied: BREAKS in {} of {} ways{left}{untried}", r.failed, r.tried)];
    for b in &r.breaks {
        let some = b.values.iter().take(6).map(|v| place(v)).collect::<Vec<_>>().join("; ");
        let more = if b.values.len() > 6 { format!(" and {} more", b.values.len() - 6) } else { String::new() };
        let of = if b.tried > 0 { format!(" ({} of {} tried)", b.values.len(), b.tried) } else { String::new() };
        let with = match b.systems[..] {
            [] => "",
            [ChunkSystem::Vanilla] => ", only without Moonrise",
            [ChunkSystem::Moonrise] => ", only with Moonrise",
            _ => ", with or without Moonrise",
        };
        out.push(format!("  {}{with}: {some}{more}{of}", b.change));
        let why = &b.example.wrong;
        out.push(format!(
            "    with {}: {}",
            place(&b.example.condition.to_string()),
            show::cut(&place(&why.join("; ")), 300)
        ));
        if let Some(p) = &b.example.parting {
            out.push(format!("    it first goes another way at {p}"));
        }
    }
    if r.breaks.iter().any(|b| b.systems.len() == 1) {
        out.push(match r.system {
            ChunkSystem::Vanilla => "  this profile does not have Moonrise".into(),
            ChunkSystem::Moonrise => "  this profile has Moonrise".into(),
        });
    }
    out
}

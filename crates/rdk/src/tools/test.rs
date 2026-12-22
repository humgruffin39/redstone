use super::act::{Step, With, all_used, filled, name, read};
use super::world::notes;
use super::{Tool, boolean, check, integer, object, parse, string, with};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::robust::{self, Kind, Options, Report, Trial};
use rdk_bench::{Check, Expect, Op, Setup, Stand, Vigil, bounds};
use rdk_core::{Area, Pos};
use rdk_sim::Change;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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
            "vary_by": { "type": "array", "items": { "type": "string", "enum": ["turn", "move", "seed", "start", "late", "restart", "unload"] }, "description": "which kinds of change `vary` makes; all but unload by default. unload leaves the machine for 40 ticks, all or some of its chunks unloaded, so give `within` that much more" },
            "changes": integer("how many of the last block changes to show for a case that fails; 10 by default"),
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
    changes: Option<usize>,
    #[serde(default)]
    all_notes: bool,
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
    let stop = app.stop.clone();
    let b = app.bench(&a.world)?;
    let mut base = b.fork();
    if let Some(save) = &a.save {
        b.restore_into(save, &mut base)?;
    }
    base.told = base.sim().notes().len();
    let empty = base.sim().blocks().next().is_none();
    let (mut out, mut passed, mut all) = (Vec::new(), 0, 0);
    let (mut broken, mut unvaried, mut refused, mut uncopied) = (0, 0, 0, 0);
    let mut asked: BTreeSet<String> = BTreeSet::new();
    // Cases in which nothing that is expected had to come about.
    let mut idle: Vec<String> = Vec::new();
    for case in a.cases {
        if case.expect.is_empty() {
            bail!("case `{}` expects nothing", case.name);
        }
        let rounds = case.with.as_ref().map(With::rounds).transpose();
        let rounds = rounds.with_context(|| format!("case `{}`", case.name))?;
        let several = rounds.is_some();
        let named: Vec<&str> = case.expect.iter().filter_map(|e| e.check.as_str()).collect();
        asked.extend(named.iter().map(|n| n.to_string()));
        if let Some(first) = rounds.iter().flatten().next() {
            let expect = case.expect.iter().flat_map(|e| [&e.check, &e.within, &e.hold]);
            let checks = named.iter().filter_map(|n| a.checks.get(*n));
            all_used(first, case.ops.iter().chain(expect).chain(checks))
                .with_context(|| format!("case `{}`", case.name))?;
        }
        let rounds = rounds.unwrap_or_else(|| vec![Vec::new()]);
        if all + rounds.len() > MOST_CASES {
            bail!("that comes to more than {MOST_CASES} cases");
        }
        let (mut good_ones, mut held_ones, mut told) = (0, 0, Vec::new());
        for values in &rounds {
            let mut with: Vec<String> = values.iter().map(|(k, v)| format!("{k}={v}")).collect();
            with.sort();
            let with = with.join(", ");
            let name = if several { format!("{} with {with}", case.name) } else { case.name.clone() };
            let ops = case.ops.iter().map(|v| filled(v, values)).collect();
            let ops = read(ops).with_context(|| format!("case `{name}`"))?;
            let expect = |(i, e): (usize, &Wanted)| {
                let check = match &e.check {
                    Value::String(asked) => a.checks.get(asked).with_context(|| {
                        let there: Vec<&str> = a.checks.keys().map(String::as_str).collect();
                        format!("case `{name}`: `checks` has no `{asked}`, but {}", there.join(", "))
                    })?,
                    c => c,
                };
                let check =
                    Check::deserialize(filled(check, values)).with_context(|| format!("case `{name}`: expect[{i}]"))?;
                let ticks = |v: &Value| match filled(v, values) {
                    Value::Null => Ok(0),
                    v => u32::deserialize(&v)
                        .with_context(|| format!("case `{name}`: expect[{i}]: `{v}` is no number of ticks")),
                };
                Ok(Expect { check, within: ticks(&e.within)?, hold: ticks(&e.hold)? })
            };
            let expect: Vec<Expect> = case.expect.iter().enumerate().map(expect).collect::<Result<_>>()?;
            let mut b = base.fork();
            let Outcome { good, mut lines, failed, refused: some, held } =
                one(&mut b, &ops, &expect).with_context(|| format!("case `{name}`"))?;
            // The first of several that fails stands for the others.
            let first = told.len() == good_ones;
            if !good && first {
                lines.extend(last_changes(&base, &b, &failed, a.changes.unwrap_or(10)));
            }
            refused += some as usize;
            held_ones += (good && held) as usize;
            // What chance decided is for those who look into it; what is not copied puts a result in doubt.
            let lacking = notes(&b, b.told, 5, true);
            uncopied += !lacking.is_empty() as usize;
            let new = if !good && first || a.all_notes { notes(&b, b.told, 5, false) } else { lacking };
            lines.extend(new.lines().map(str::to_string));
            if let Some(ways) = a.vary.filter(|n| *n > 0 && good) {
                match vary(&mut base, &b, &ops, &expect, ways.min(2000), &a.vary_by, &stop) {
                    Ok((all, told)) => {
                        broken += !all as usize;
                        lines.extend(told);
                    }
                    Err(e) => {
                        unvaried += 1;
                        lines.push(format!("varied: could not be: {e:#}"));
                    }
                }
            }
            good_ones += good as usize;
            told.push((good, with, lines));
        }
        passed += good_ones;
        if held_ones == rounds.len() {
            idle.push(case.name.clone());
        }
        all += rounds.len();
        let word = |good: bool| if good { "PASS" } else { "FAIL" };
        let count = if several { format!(": {good_ones} of {}", rounds.len()) } else { String::new() };
        out.push(format!("{} {}{count}", word(good_ones == rounds.len()), case.name));
        let mut next = 0;
        while let Some((good, with, lines)) = told.get(next) {
            let alike = told[next..].iter().take_while(|t| *good && t.0 && t.2 == *lines).count();
            next += 1;
            let with = match alike {
                3.. => {
                    next += alike - 1;
                    format!("{with} to {} ({alike} cases)", told[next - 1].1)
                }
                _ => with.clone(),
            };
            if !several {
                out.extend(lines.iter().map(|l| format!("  {l}")));
            } else if let [] | [_] = lines[..] {
                let line = lines.first().map_or(String::new(), |l| format!(": {l}"));
                out.push(format!("  {} {with}{line}", word(*good)));
            } else {
                out.push(format!("  {} {with}", word(*good)));
                out.extend(lines.iter().map(|l| format!("    {l}")));
            }
        }
    }
    let empty =
        if empty && passed < all { "; the world has no blocks, so nothing was built or loaded yet" } else { "" };
    let varied = match (a.vary.unwrap_or(0) > 0, broken, unvaried) {
        (false, ..) | (_, 0, 0) => String::new(),
        (_, b, 0) => format!("; {b} BREAK when varied"),
        (_, b, u) => format!("; {b} BREAK when varied, {u} could not be varied"),
    };
    let mut head = format!("{passed} of {all} cases pass{varied}{empty}");
    if refused > 0 {
        head += &format!("; in {refused} a step of `do` FAILED");
    }
    if uncopied > 0 {
        head += &format!("; {uncopied} met what the simulator does not copy, so check on `real`");
    }
    if !idle.is_empty() {
        head += &format!("\nheld before `do` as well, so these only tell that nothing broke it: {}", listed(&idle));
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

/// Up to eight names.
fn listed(names: &[String]) -> String {
    let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
    names[..names.len().min(8)].join(", ") + &more
}

/// The most cases one call runs, each `with` written out.
const MOST_CASES: usize = 2000;

/// The last `most` changes a failed case made: those of the blocks that were `asked` about, or of all
/// where they did not change. The power that runs through wire would crowd out the rest.
fn last_changes(base: &Bench, b: &Bench, asked: &[&Check], most: usize) -> Vec<String> {
    fn about(c: &Check, p: Pos) -> bool {
        c.at == Some(p)
            || c.entity.is_none() && c.area.is_some_and(|a| a.contains(p))
            || c.all.iter().chain(&c.any).any(|c| about(c, p))
    }
    let data = b.sim().data();
    let tell = |c: &Change| {
        let what = show::delta(data, c.from, c.to);
        let line = format!("t+{} {} {}: {what}", c.tick - base.tick(), c.phase.name(), c.pos);
        (!what.starts_with("redstone_wire power=")).then_some(line)
    };
    let last = |only: &dyn Fn(Pos) -> bool| {
        let begin = base.log.end();
        let all: Vec<&Change> = b.log.since(begin).map(|(_, c)| c).filter(|c| only(c.pos)).collect();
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
fn one<'a>(b: &mut Bench, ops: &[Step], expect: &'a [Expect]) -> Result<Outcome<'a>> {
    let mut vigil = Vigil::new(&mut b.world, expect)?;
    let held = !ops.is_empty() && vigil.holds(&mut b.world)?;
    let mut lines = Vec::new();
    let (mut refused, mut ran_out) = (false, false);
    for s in ops {
        let done = b.run(&s.op).with_context(|| format!("do[{}] ({})", s.told(), name(&s.op)))?;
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
    Ok(Outcome { good: vigil.met() && !ran_out, lines, failed, refused, held })
}

/// The most blocks a varied machine and what is around it may span: each way copies them.
const MOST_VARIED: usize = 4_000_000;

/// The most ticks a world that never rests may have run, since each way runs them again.
const MOST_HISTORY: u64 = 20_000;

/// Runs a case that passed again in `ways` other ways, from what stands in `base`. `done` is the
/// world after it. Returns whether all pass and what to tell.
fn vary(
    base: &mut Bench,
    done: &Bench,
    ops: &[Step],
    expect: &[Expect],
    ways: usize,
    by: &[Kind],
    stop: &Arc<AtomicBool>,
) -> Result<(bool, Vec<String>)> {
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
    let clock = if rests { sim.clock() } else { base.setup.clock };
    let setup = Setup { area, clock, causes: false, ..base.setup.clone() };
    let mut trial = match rests {
        true => Trial::of(&mut base.world, setup, list, Vec::new())?,
        false => Trial::new(setup, None, list, Vec::new()),
    };
    trial.expects = expect.to_vec();
    trial.same = false;
    trial.seed = base.seed;
    let options = Options { limit: ways, stop: Some(stop.clone()), ..Options::default() };
    let report = robust::check_axes(base.world.data(), &trial, &options, |axes| {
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
    })?;
    if report.plain.ok && report.tried == 0 {
        bail!("none of the changes asked for can be made to this case");
    }
    Ok((report.ok, told(&report, ops, before, by)))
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

/// What varying came to, in words; `before` operations of the trial come before `ops`.
fn told(r: &Report, ops: &[Step], before: usize, by: &[Kind]) -> Vec<String> {
    // The analysis counts the written-out steps; the reader knows their places in the list.
    let place = |text: &str| {
        (0..ops.len()).rev().fold(text.to_string(), |t, i| {
            t.replace(&format!("op {} by", before + i), &format!("do[{}] by", ops[i].told()))
                .replace(&format!("operation {} ", before + i), &format!("do[{}] ", ops[i].told()))
        })
    };
    let untried = untried(r, by);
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
        return vec![format!("varied: passes in all {} ways{apart}{untried}", r.tried)];
    }
    let mut out = vec![format!("varied: BREAKS in {} of {} ways{untried}", r.failed, r.tried)];
    for b in &r.breaks {
        let some = b.values.iter().take(6).map(|v| place(v)).collect::<Vec<_>>().join("; ");
        let more = if b.values.len() > 6 { format!(" and {} more", b.values.len() - 6) } else { String::new() };
        let of = if b.tried > 0 { format!(" ({} of {} tried)", b.values.len(), b.tried) } else { String::new() };
        out.push(format!("  {}: {some}{more}{of}", b.change));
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
    out
}

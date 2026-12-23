use super::world::notes;
use super::{Tool, integer, object, ops, parse, seconds, string};
use crate::app::{App, Bench, Work};
use crate::show;
use anyhow::{Context, Result, anyhow, bail};
use rdk_bench::Op;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const TOOL: Tool = Tool {
    name: "act",
    title: "Act on a world",
    description: "Does a list of things to a world, in order, and tells what changed. Each is {\"do\": ...}:\n\
        - build {at, legend, layers, strict?}: a drawing. layers go up, each a list of rows going south, characters go east; \
        `.` and space leave what is there. Whole blocks are set before what hangs on them, and plain redstone_wire connects.\n\
        - set {at, state, strict?}: /setblock; `state` may end in a tag: chest{Items:[...]}. `strict` sends no updates.\n\
        - fill {from, to, state, only?, strict?}: /fill.\n\
        - place {at, state}: a player places it, choosing where to click, then clicks it until it matches.\n\
        - use {at, face?, item?, sneak?}: right-click with an empty hand or an item: buttons, levers, doors, buckets. Fails if nothing reacts.\n\
        - interact {entity, in, item?, sneak?} / attack {entity, in, item?}: right-click or hit, at full strength, the entity of \
        that type nearest to the middle of `in`. Nobody stays there, so nothing is ridden, led or traded with.\n\
        - mine {at, tool?}: a survival player breaks it.\n\
        - insert {at, item, count?, slot?} / take {at, item?, count?, slot?}: items in a container; a double chest is one, whichever half `at` is.\n\
        - open {at} / close {at}: a container's lid, as a player looking inside.\n\
        - summon {entity, pos, nbt?}; remove {in}: entities but players.\n\
        - player {pos, creative?}: the one bystander mobs and spawners look for; it stands still, unhurt. A summoned mannequin falls, is pushed and hurt as a person is.\n\
        - command {cmd}: with absolute places only.\n\
        - tick {n}; until {check, max}: lets the game run.\n\
        - repeat {times, ops}: does a list of these again and again, such as presses with ticks between. With `with` in place \
        of `times` a value changes each round: {\"with\":{\"k\":{\"from\":5,\"to\":9}},\"ops\":[...{\"do\":\"tick\",\"n\":\"$k\"}]}; \
        it may be a list, [5,7,20]; several names go side by side, or each with each when written [{\"k\":..},{\"j\":..}].\n\
        A thing the game refuses is told as failed and the rest goes on; one that makes no sense ends the list, and what came \
        before it stays done.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["world", "ops"],
        json!({
            "world": string("the world's name"),
            "ops": ops(),
            "seconds": seconds(),
            "changes": integer("how many of the block changes to show, the first ones; 20 by default, 0 for none")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    world: String,
    ops: Vec<Value>,
    changes: Option<usize>,
}

/// How many different things are told about.
const TOLD: usize = 40;

/// The most steps a list may come to with everything repeated.
const MOST_STEPS: usize = 200_000;

/// One operation of a list, with everything repeated written out.
pub struct Step {
    /// Its place in the list, `3.1` being the second of those the fourth repeats.
    pub place: String,
    /// Which time it is done, from 1; 0 where nothing repeats it.
    pub round: usize,
    pub op: Op,
}

impl Step {
    /// Its place, with the round where it has one.
    pub fn told(&self) -> String {
        if self.round == 0 { self.place.clone() } else { format!("{} in round {}", self.place, self.round) }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repeat {
    #[serde(rename = "do")]
    _do: String,
    times: Option<usize>,
    with: Option<With>,
    ops: Vec<Value>,
}

/// Values that names stand for, another one of each every round. The names of one group go side by
/// side; of several groups, each round of one meets each of the others.
#[derive(Clone, Deserialize)]
#[serde(untagged, expecting = "expected {name: values}, or a list of these to try each with each")]
pub enum With {
    One(Group),
    Each(Vec<Group>),
}

type Group = BTreeMap<String, Series>;

/// What the names of one group stand for in each of its rounds.
pub type Axis = Vec<Vec<(String, Value)>>;

#[derive(Clone, Deserialize)]
#[serde(untagged, expecting = "expected a list of values, or {from, to, step} of whole numbers")]
pub enum Series {
    List(Vec<Value>),
    Range(Range),
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    from: i64,
    to: i64,
    step: Option<i64>,
}

impl Range {
    fn values(&self, name: &str) -> Result<Vec<i64>> {
        let step = self.step.unwrap_or(if self.to < self.from { -1 } else { 1 });
        let count = (step != 0).then(|| (self.to as i128 - self.from as i128) / step as i128 + 1);
        let Some(count) = count.filter(|n| (1..=MOST_STEPS as i128).contains(n)) else {
            bail!("{name} does not get from {} to {} by {step} in 1 to {MOST_STEPS} steps", self.from, self.to);
        };
        Ok((0..count as i64).map(|n| self.from + n * step).collect())
    }
}

impl Series {
    /// The values as ticks, each once and in order.
    pub fn ticks(&self, name: &str) -> Result<Vec<u32>> {
        let all: Vec<Value> = match self {
            Series::List(l) => l.clone(),
            Series::Range(r) => r.values(name)?.into_iter().map(Value::from).collect(),
        };
        let tick = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
        let mut out: Vec<u32> = all
            .iter()
            .map(|v| tick(v).with_context(|| format!("{name}: {v} is no number of ticks")))
            .collect::<Result<_>>()?;
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
}

impl With {
    /// What the names stand for in each round, those of the last group changing fastest.
    pub fn rounds(&self) -> Result<Vec<Vec<(String, Value)>>> {
        Ok(rounds(&self.axes()?))
    }

    pub fn axes(&self) -> Result<Vec<Axis>> {
        let groups = match self {
            With::One(g) => std::slice::from_ref(g),
            With::Each(l) => l,
        };
        let axes: Vec<Axis> = groups.iter().map(axis).collect::<Result<_>>()?;
        if axes.is_empty() {
            bail!(NAMES_NOTHING);
        }
        let mut names: Vec<&String> = groups.iter().flat_map(|g| g.keys()).collect();
        names.sort();
        if let Some(two) = names.windows(2).find(|w| w[0] == w[1]) {
            bail!("`with` gives `{}` values twice", two[0]);
        }
        if axes.iter().try_fold(1usize, |n, a| n.checked_mul(a.len())).is_none_or(|n| n > MOST_STEPS) {
            bail!("`with`: each with each comes to more than {MOST_STEPS} rounds");
        }
        Ok(axes)
    }
}

/// Each round of each axis with each of the others.
pub fn rounds(axes: &[Axis]) -> Axis {
    let mut out: Axis = vec![Vec::new()];
    for axis in axes {
        out = out.iter().flat_map(|before| axis.iter().map(move |now| [&before[..], now].concat())).collect();
    }
    // A name that begins with another one goes first.
    out.iter_mut().for_each(|r| r.sort_by_key(|(name, _)| std::cmp::Reverse(name.len())));
    out
}

const NAMES_NOTHING: &str = "`with` names nothing: give it like {\"k\": [1, 2, 5]} or {\"k\": {\"from\": 1, \"to\": 9}}, \
    or [{\"k\": ...}, {\"gap\": ...}] to try each with each";

fn axis(group: &Group) -> Result<Axis> {
    let mut out: Axis = Vec::new();
    for (i, (name, series)) in group.iter().enumerate() {
        let values = match series {
            Series::List(l) => l.clone(),
            Series::Range(r) => r.values(&format!("`with`: `{name}`"))?.into_iter().map(Value::from).collect(),
        };
        if values.is_empty() {
            bail!("`with`: `{name}` has no values");
        }
        if i == 0 {
            out.resize(values.len(), Vec::new());
        }
        if values.len() != out.len() {
            bail!(
                "`with`: `{name}` has {} values and the names before it {}; they go side by side, so give each as many, or write [{{..}}, {{..}}] to try each with each",
                values.len(),
                out.len()
            );
        }
        out.iter_mut().zip(values).for_each(|(round, v)| round.push((name.clone(), v)));
    }
    if out.is_empty() {
        bail!(NAMES_NOTHING);
    }
    Ok(out)
}

/// `v` with the values put where `"$name"` stands, or `$name` in a longer text.
pub fn filled(v: &Value, values: &[(String, Value)]) -> Value {
    match v {
        Value::String(s) if s.contains('$') => {
            if let Some((_, v)) = s.strip_prefix('$').and_then(|s| values.iter().find(|(name, _)| name == s)) {
                return v.clone();
            }
            let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
            values.iter().fold(s.clone(), |s, (name, v)| s.replace(&format!("${name}"), &text(v))).into()
        }
        Value::Array(l) => l.iter().map(|v| filled(v, values)).collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), filled(v, values))).collect(),
        other => other.clone(),
    }
}

/// Refuses names of `with` that stand nowhere in `parts`: every round would be the same.
pub fn all_used<'a>(values: &[(String, Value)], parts: impl IntoIterator<Item = &'a Value>) -> Result<()> {
    fn named(v: &Value, name: &str) -> bool {
        match v {
            Value::String(s) => s.contains(name),
            Value::Array(l) => l.iter().any(|v| named(v, name)),
            Value::Object(m) => m.values().any(|v| named(v, name)),
            _ => false,
        }
    }
    let parts: Vec<&Value> = parts.into_iter().collect();
    match values.iter().find(|(name, _)| !parts.iter().any(|v| named(v, &format!("${name}")))) {
        Some((name, _)) => bail!("`with` gives values for `{name}`, but \"${name}\" stands nowhere"),
        None => Ok(()),
    }
}

/// The operations in a list, with the place of the one that is not right.
pub fn read(ops: Vec<Value>) -> Result<Vec<Step>> {
    let mut out = Vec::new();
    write_out(ops, "", &mut out)?;
    Ok(out)
}

fn write_out(ops: Vec<Value>, above: &str, out: &mut Vec<Step>) -> Result<()> {
    for (i, v) in ops.into_iter().enumerate() {
        let place = format!("{above}{i}");
        let what = v["do"].as_str().unwrap_or("?").to_string();
        let wrong = |e: serde_json::Error| anyhow!("ops[{place}] ({what}): {e}. Nothing was done");
        if what != "repeat" {
            out.push(Step { op: serde_json::from_value(v).map_err(wrong)?, place, round: 0 });
            continue;
        }
        let r: Repeat = serde_json::from_value(v).map_err(wrong)?;
        let why = |e: anyhow::Error| anyhow!("ops[{place}] (repeat): {e:#}. Nothing was done");
        let rounds = r.with.as_ref().map(With::rounds).transpose().map_err(why)?;
        if let Some(first) = rounds.iter().flatten().next() {
            all_used(first, &r.ops).map_err(why)?;
        }
        let times = match (r.times, &rounds) {
            (Some(n), Some(r)) if n != r.len() => {
                return Err(why(anyhow!(
                    "`with` has values for {} rounds and `times` is {n}; leave `times` out",
                    r.len()
                )));
            }
            (Some(n), _) => n,
            (None, Some(r)) => r.len(),
            (None, None) => return Err(why(anyhow!("say how many `times`, or give `with`"))),
        };
        let mut before = 0;
        let mut once = Vec::new();
        for time in 0..times {
            if time == 0 || rounds.is_some() {
                let ops = match &rounds {
                    Some(rounds) => r.ops.iter().map(|v| filled(v, &rounds[time])).collect(),
                    None => r.ops.clone(),
                };
                once.clear();
                write_out(ops, &format!("{place}."), &mut once)?;
                if out.len() + once.len().saturating_mul(times - time) > MOST_STEPS {
                    return Err(why(anyhow!("that comes to more than {MOST_STEPS} steps")));
                }
            }
            if once.is_empty() {
                break;
            }
            out.extend(once.iter().map(|s| Step {
                place: s.place.clone(),
                round: before + s.round.max(1),
                op: s.op.clone(),
            }));
            before += once.iter().map(|s| s.round).max().unwrap_or(0).max(1);
        }
    }
    Ok(())
}

/// What some steps came to, those that came to the same told once.
#[derive(Default)]
struct Told {
    lines: Vec<Line>,
    known: HashMap<(String, String), usize>,
}

struct Line {
    /// The places of the steps, each once.
    places: Vec<String>,
    times: usize,
    /// Where the first of them stands, with its round.
    first: String,
    failed: bool,
}

impl Told {
    fn add(&mut self, step: &Step, said: String, failed: bool) {
        // What a `set` that went well says is the same for any place, which its number tells.
        let what = if matches!(step.op, Op::Set { .. }) && !failed { "set".into() } else { name(&step.op) };
        let key = (what, said);
        if let Some(i) = self.known.get(&key) {
            let line = &mut self.lines[*i];
            line.times += 1;
            if line.places.last() != Some(&step.place) && !line.places.contains(&step.place) {
                line.places.push(step.place.clone());
            }
            return;
        }
        self.known.insert(key, self.lines.len());
        self.lines.push(Line { places: vec![step.place.clone()], times: 1, first: step.told(), failed });
    }

    /// The first `most` lines, and as many more of those that failed.
    fn text(&self, most: usize) -> Vec<String> {
        let mut by_line: Vec<_> = self.known.iter().collect();
        by_line.sort_by_key(|(_, i)| **i);
        let (mut out, mut hidden) = (Vec::new(), 0);
        for ((what, said), i) in by_line {
            let l = &self.lines[*i];
            if out.len() >= most && !(l.failed && out.len() < 2 * most) {
                hidden += 1;
                continue;
            }
            let places = match &l.places[..] {
                [first, second, .., last] if l.places.len() > 8 => format!("{first},{second}..{last}"),
                all => all.join(","),
            };
            let times = match l.times {
                1 if l.first != l.places[0] => {
                    out.push(format!("ops[{}] {what}: {said}", l.first));
                    continue;
                }
                1 => String::new(),
                n if l.failed => format!(" ({n} times, first ops[{}])", l.first),
                n => format!(" ({n} times)"),
            };
            out.push(format!("ops[{places}]{times} {what}: {said}"));
        }
        if hidden > 0 {
            out.push(format!("... and {hidden} more"));
        }
        out
    }
}

/// An operation in a few words.
pub fn name(op: &Op) -> String {
    match op {
        Op::Build { at, .. } => format!("build {at}"),
        Op::Set { at, .. } => format!("set {at}"),
        Op::Fill { from, to, .. } => format!("fill {from} to {to}"),
        Op::Place { at, .. } => format!("place {at}"),
        Op::Use { at, .. } => format!("use {at}"),
        Op::Interact { entity, .. } => format!("interact {entity}"),
        Op::Attack { entity, .. } => format!("attack {entity}"),
        Op::Mine { at, .. } => format!("mine {at}"),
        Op::Insert { at, .. } => format!("insert {at}"),
        Op::Take { at, .. } => format!("take {at}"),
        Op::Open { at } => format!("open {at}"),
        Op::Close { at } => format!("close {at}"),
        Op::Summon { entity, .. } => format!("summon {entity}"),
        Op::Remove { .. } => "remove".into(),
        Op::Player { .. } => "player".into(),
        Op::Command { cmd } => format!("command `{}`", show::cut(cmd, 60)),
        Op::Tick { n } => format!("tick {n}"),
        Op::Until { .. } => "until".into(),
        Op::Paste(_) => "paste".into(),
        Op::Enter(d) => format!("enter {}", d.id()),
    }
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let ops = read(a.ops)?;
    let (late, work, begun) = (app.late.clone(), app.work.clone(), Instant::now());
    work.all_steps.store(ops.len() as u64, Ordering::Relaxed);
    let b = app.bench(&a.world)?;
    let (start, first) = (b.tick(), b.log.end());
    let elsewhere: Vec<usize> = b.others.iter().map(|o| o.log.end()).collect();
    let (mut told, mut failed) = (Told::default(), 0);
    let mut end = Ok(());
    let mut stopped = None;
    // What a drawing or a fill itself sets is known already and would crowd out the rest.
    let mut drawn = Vec::new();
    for (i, step) in ops.iter().enumerate() {
        let op = &step.op;
        let (from, tick) = (b.log.end(), b.tick());
        let done = b.run(op);
        work.steps.store(i as u64 + 1, Ordering::Relaxed);
        if matches!(op, Op::Build { .. } | Op::Fill { .. }) {
            drawn.push(from..b.log.end());
        }
        match done {
            Ok(done) => {
                failed += done.failed as usize;
                let Some(mut said) = done.said.or(done.failed.then(String::new)) else { continue };
                if done.failed {
                    said = format!("FAILED: {said}");
                }
                if matches!(op, Op::Until { .. }) && !done.failed {
                    said = format!("after {} ticks: {said}", done.ticks);
                }
                told.add(step, said, done.failed);
            }
            Err(_) if late.load(Ordering::Relaxed) => {
                let (took, left) = (begun.elapsed(), ops.len() - i);
                let more = Work::guess(took, i as f64, left as f64, Duration::ZERO)
                    .map_or(String::new(), |t| format!(" ({t} at this pace)"));
                stopped = Some(format!(
                    "STOPPED after {} s, NOT all done: {i} of {} steps are, and {} ticks of ops[{}] ({}) ran. The world stays there. Go on \
                     with what is left{more}, or give more `seconds`",
                    took.as_secs(),
                    ops.len(),
                    b.tick() - tick,
                    step.told(),
                    name(op),
                ));
                break;
            }
            Err(e) => {
                end = Err(e).with_context(|| {
                    format!(
                        "ops[{}] ({}) could not be done; the {i} before it stay done, the {} after it were not tried",
                        step.told(),
                        name(op),
                        ops.len() - i - 1
                    )
                });
                break;
            }
        }
    }
    let mut after = summary(b, start, first, &drawn, a.changes.unwrap_or(20), &told.text(TOLD));
    for (o, from) in b.others.iter().zip(elsewhere).filter(|(o, from)| o.log.end() > *from) {
        after += &format!("\n{} block changes in {}; `world` `enter` goes there", o.log.end() - from, o.dimension.id());
    }
    match end {
        Ok(()) if stopped.is_some() => Ok(format!("{}\n{after}", stopped.unwrap_or_default())),
        Ok(()) => {
            let head =
                if failed == 0 { format!("{} done", ops.len()) } else { format!("{failed} of {} FAILED", ops.len()) };
            Ok(format!("{head}; {after}"))
        }
        Err(e) => Err(anyhow!("{e:#}\n{after}")),
    }
}

/// What a world went through since tick `start` and change `first`, those `drawn` only counted.
fn summary(
    b: &mut Bench,
    start: u64,
    first: usize,
    drawn: &[std::ops::Range<usize>],
    most: usize,
    lines: &[String],
) -> String {
    let count = b.log.end() - first;
    let mut out = format!("tick {start} -> {}; {count} block changes", b.tick());
    for l in lines {
        out += &format!("\n{l}");
    }
    let left = count - drawn.iter().map(|r| r.len()).sum::<usize>();
    if left > 0 && most > 0 {
        let data = b.sim().data();
        out += if left < count { "\nchanges besides the build and fill:" } else { "\nchanges:" };
        let mut rest = b.log.since(first).filter(|(n, _)| !drawn.iter().any(|r| r.contains(n)));
        for (n, c) in rest.by_ref().take(most) {
            out += &format!("\n{}", show::change(data, n, c));
        }
        if let Some((next, _)) = rest.next() {
            out += &format!("\n{most} of {left} shown; the tool `trace` has the rest from offset {next}");
        }
    }
    if b.log.dropped > first {
        out += &format!("\nthe changes before #{} were thrown away to save memory", b.log.dropped);
    }
    let new = notes(b, b.told, 8, false);
    b.told = b.sim().notes().len();
    if !new.is_empty() {
        out += &format!("\n{new}");
    }
    out
}

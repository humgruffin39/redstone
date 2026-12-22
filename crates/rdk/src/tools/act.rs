use super::world::notes;
use super::{Tool, integer, object, ops, parse, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, anyhow, bail};
use rdk_bench::Op;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub const TOOL: Tool = Tool {
    name: "act",
    title: "Act on a world",
    description: "Does a list of things to a world, in order, and tells what changed. Each is {\"do\": ...}:\n\
        - build {at, legend, layers, strict?}: a drawing. layers go up, each a list of rows going south, characters go east; \
        `.` and space leave what is there. Whole blocks are set before what hangs on them, and plain redstone_wire connects.\n\
        - set {at, state, strict?}: /setblock; `state` may end in a tag: chest{Items:[...]}. `strict` sends no updates.\n\
        - fill {from, to, state, only?, strict?}: /fill.\n\
        - place {at, state}: a player places it, choosing where to click, then clicks it until it matches.\n\
        - use {at, face?, item?}: right-click with an empty hand or an item: buttons, levers, doors, buckets.\n\
        - mine {at, tool?}: a survival player breaks it.\n\
        - insert {at, item, count?, slot?} / take {at, item?, count?, slot?}: items in one container block (each half of a double chest is its own).\n\
        - open {at} / close {at}: a container's lid, as a player looking inside.\n\
        - summon {entity, pos, nbt?}; remove {in}: entities but players.\n\
        - player {pos, creative?}: the one bystander mobs and spawners look for.\n\
        - command {cmd}: with absolute places only.\n\
        - tick {n}; until {check, max}: lets the game run.\n\
        - repeat {times, ops}: does a list of these again and again, such as presses with ticks between.\n\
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
    times: usize,
    ops: Vec<Value>,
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
        let mut once = Vec::new();
        write_out(r.ops, &format!("{place}."), &mut once)?;
        if out.len() + once.len().saturating_mul(r.times) > MOST_STEPS {
            bail!("ops[{place}] (repeat): that comes to more than {MOST_STEPS} steps. Nothing was done");
        }
        let rounds = once.iter().map(|s| s.round).max().unwrap_or(0).max(1);
        for time in 0..r.times {
            out.extend(once.iter().map(|s| Step {
                place: s.place.clone(),
                round: time * rounds + s.round.max(1),
                op: s.op.clone(),
            }));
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
        let key = (name(&step.op), said);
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
    let b = app.bench(&a.world)?;
    let (start, first) = (b.tick(), b.log.end());
    let elsewhere: Vec<usize> = b.others.iter().map(|o| o.log.end()).collect();
    let (mut told, mut failed) = (Told::default(), 0);
    let mut end = Ok(());
    // What a drawing or a fill itself sets is known already and would crowd out the rest.
    let mut drawn = Vec::new();
    for (i, step) in ops.iter().enumerate() {
        let op = &step.op;
        let from = b.log.end();
        let done = b.run(op);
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
    let new = notes(b, b.told, 8);
    b.told = b.sim().notes().len();
    if !new.is_empty() {
        out += &format!("\n{new}");
    }
    out
}

use super::world::notes;
use super::{Tool, integer, object, ops, parse, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, anyhow};
use rdk_bench::Op;
use serde::Deserialize;
use serde_json::{Value, json};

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

/// How many things are told about one by one.
const TOLD: usize = 40;

/// The operations in a list, with the number of the one that is not right.
pub fn read(ops: Vec<Value>) -> Result<Vec<Op>> {
    let one = |(i, v): (usize, Value)| {
        let what = v["do"].as_str().unwrap_or("?").to_string();
        serde_json::from_value(v).map_err(|e| anyhow!("ops[{i}] ({what}): {e}. Nothing was done"))
    };
    ops.into_iter().enumerate().map(one).collect()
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
    let (mut lines, mut failed, mut hidden) = (Vec::new(), 0, 0);
    let mut end = Ok(());
    // What a drawing or a fill itself sets is known already and would crowd out the rest.
    let mut drawn = Vec::new();
    for (i, op) in ops.iter().enumerate() {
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
                if lines.len() < TOLD || done.failed && lines.len() < 2 * TOLD {
                    lines.push(format!("ops[{i}] {}: {said}", name(op)));
                } else {
                    hidden += 1;
                }
            }
            Err(e) => {
                end = Err(e).with_context(|| {
                    format!(
                        "ops[{i}] ({}) could not be done; the {i} before it stay done, the {} after it were not tried",
                        name(op),
                        ops.len() - i - 1
                    )
                });
                break;
            }
        }
    }
    if hidden > 0 {
        lines.push(format!("... and {hidden} more"));
    }
    let mut after = summary(b, start, first, &drawn, a.changes.unwrap_or(20), &lines);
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

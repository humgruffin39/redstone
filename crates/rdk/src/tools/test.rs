use super::act::{Step, name, read};
use super::world::notes;
use super::{Tool, boolean, check, integer, object, parse, string};
use crate::app::{App, Bench};
use crate::show;
use anyhow::{Context, Result, anyhow, bail};
use rdk_bench::{Check, Op, Watch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const TOOL: Tool = Tool {
    name: "test",
    title: "Test a world",
    description: "Runs cases, each on a copy of the world, which itself stays as it is. A case does its `do` list, then every \
        `expect` is watched side by side from that moment: with `within` it must come true in that many ticks (0, at once, \
        without it), with `hold` it must then stay true that many ticks. {\"check\":{\"at\":[4,65,0],\"is\":\"redstone_lamp[lit=true]\"},\
        \"within\":10,\"hold\":20}. `changed` compares with before the case began.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    let expect = object(
        &["check"],
        json!({
            "check": { "anyOf": [check(), { "type": "string", "description": "a name from `checks`" }] },
            "within": integer("ticks until it must hold"),
            "hold": integer("ticks it must go on holding")
        }),
    );
    let case = object(
        &["name", "expect"],
        json!({
            "name": string("what must be so"),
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
    checks: BTreeMap<String, Check>,
    cases: Vec<Case>,
    changes: Option<usize>,
    #[serde(default)]
    all_notes: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    #[serde(default, rename = "do")]
    ops: Vec<Value>,
    expect: Vec<Expect>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    check: Value,
    #[serde(default)]
    within: u32,
    #[serde(default)]
    hold: u32,
}

/// How an expectation stands.
enum Stand {
    Waiting,
    /// It holds since this tick.
    Since(u32),
    /// It held at this tick, for as long as asked.
    Met(u32),
    Failed(String),
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    if a.cases.is_empty() {
        bail!("`cases` is empty");
    }
    let b = app.bench(&a.world)?;
    let mut base = b.fork();
    if let Some(save) = &a.save {
        b.restore_into(save, &mut base)?;
    }
    base.told = base.sim().notes().len();
    let empty = base.sim().blocks().next().is_none();
    let (mut out, mut passed, all) = (Vec::new(), 0, a.cases.len());
    for case in a.cases {
        let ops = read(case.ops).with_context(|| format!("case `{}`", case.name))?;
        if case.expect.is_empty() {
            bail!("case `{}` expects nothing", case.name);
        }
        let named = |(i, e): (usize, &Expect)| match &e.check {
            Value::String(name) => a.checks.get(name).cloned().with_context(|| {
                let there: Vec<&str> = a.checks.keys().map(String::as_str).collect();
                format!("case `{}`: `checks` has no `{name}`, but {}", case.name, there.join(", "))
            }),
            c => Check::deserialize(c).with_context(|| format!("case `{}`: expect[{i}]", case.name)),
        };
        let checks: Vec<Check> = case.expect.iter().enumerate().map(named).collect::<Result<_>>()?;
        let mut b = base.fork();
        let (good, mut lines) =
            one(&mut b, &ops, &case.expect, &checks).with_context(|| format!("case `{}`", case.name))?;
        passed += good as usize;
        if !good {
            let (first, most) = (base.log.end(), a.changes.unwrap_or(10));
            let begin = first.max(b.log.end().saturating_sub(most));
            if begin < b.log.end() {
                lines.push("last changes:".into());
                let data = b.sim().data();
                lines.extend(b.log.since(begin).map(|(_, c)| {
                    format!(
                        "t+{} {} {}: {}",
                        c.tick - base.tick(),
                        c.phase.name(),
                        c.pos,
                        show::delta(data, c.from, c.to)
                    )
                }));
            }
        }
        if !good || a.all_notes {
            let new = notes(&b, b.told, 5);
            lines.extend(new.lines().map(str::to_string));
        }
        out.push(format!("{} {}", if good { "PASS" } else { "FAIL" }, case.name));
        out.extend(lines.iter().map(|l| format!("  {l}")));
    }
    let empty =
        if empty && passed < all { "; the world has no blocks, so nothing was built or loaded yet" } else { "" };
    Ok(format!("{passed} of {all} cases pass{empty}\n{}", out.join("\n")))
}

fn one(b: &mut Bench, ops: &[Step], expect: &[Expect], checks: &[Check]) -> Result<(bool, Vec<String>)> {
    let watches: Vec<Watch> = checks
        .iter()
        .enumerate()
        .map(|(i, c)| c.watch(&mut b.world).map_err(|e| anyhow!("expect[{i}]: {e:#}")))
        .collect::<Result<_>>()?;
    let mut lines = Vec::new();
    for s in ops {
        let done = b.run(&s.op).with_context(|| format!("do[{}] ({})", s.told(), name(&s.op)))?;
        if done.failed {
            lines.push(format!("do[{}] {} FAILED: {}", s.told(), name(&s.op), done.said.unwrap_or_default()));
        }
    }
    let mut stands: Vec<Stand> = expect.iter().map(|_| Stand::Waiting).collect();
    let mut t = 0;
    loop {
        for ((e, w), stand) in expect.iter().zip(&watches).zip(&mut stands) {
            let since = match stand {
                Stand::Waiting => None,
                Stand::Since(s) => Some(*s),
                _ => continue,
            };
            *stand = match (w.holds(&mut b.world)?, since) {
                (true, s) if t - s.unwrap_or(t) >= e.hold => Stand::Met(s.unwrap_or(t)),
                (true, s) => Stand::Since(s.unwrap_or(t)),
                (false, Some(s)) => {
                    Stand::Failed(format!("held at t+{s} but not at t+{t}: {}", w.found(&mut b.world)?))
                }
                (false, None) if t >= e.within => Stand::Failed(format!("not by t+{t}: {}", w.found(&mut b.world)?)),
                (false, None) => Stand::Waiting,
            };
        }
        if !stands.iter().any(|s| matches!(s, Stand::Waiting | Stand::Since(_))) {
            break;
        }
        b.run(&Op::Tick { n: 1 })?;
        t += 1;
    }
    let good = stands.iter().all(|s| matches!(s, Stand::Met(_)));
    for (i, s) in stands.iter().enumerate() {
        match s {
            Stand::Met(at) if expect[i].within > 0 => lines.push(format!("expect[{i}] at t+{at}")),
            Stand::Failed(why) => lines.push(format!("expect[{i}] {why}")),
            _ => {}
        }
    }
    Ok((good, lines))
}

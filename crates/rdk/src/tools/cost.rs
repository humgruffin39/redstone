use super::act::{Step, name, read};
use super::{Tool, area, integer, object, parse, string};
use crate::app::App;
use anyhow::{Context, Result};
use rdk_bench::Done;
use rdk_bench::cost::{self, Estimate, Load, Rates};
use rdk_core::Area;
use rdk_sim::meter::Work;
use serde::Deserialize;
use serde_json::{Value, json};

pub const TOOL: Tool = Tool {
    name: "cost",
    title: "Cost to the server",
    description: "Counts the work a machine gives the server: neighbour updates, scheduled ticks, block events, hopper looks, \
        entities and the like, per tick, and which blocks do the most of it. Runs on a copy: `do` first, then `settle` ticks, then \
        `ticks` that are counted; choose a multiple of the machine's cycle, and repeat its input in `do` with `tick`s if it works only when used. With `with`, the \
        same is done to a second world and both are set side by side. The counts are exact, but one kind of work does not weigh the same as \
        another; milliseconds come only from `real` with `time`, or as an estimate here once this server was measured.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    object(
        &["world"],
        json!({
            "world": string("the world's name"),
            "with": string("a second world to compare with"),
            "do": { "type": "array", "items": { "type": "object" }, "description": "what to do before: the same list as `ops` of the tool `act`" },
            "during": { "type": "array", "items": { "type": "object" }, "description": "what to do while it is counted, `tick`s included; `ticks` more follow, 0 by default then" },
            "settle": integer("ticks run before counting; 100 by default"),
            "ticks": integer("ticks counted; 1000 by default"),
            "in": area("count only the work done here; everywhere without it"),
            "top": integer("how many blocks or entities to name for each kind of work; 3 by default")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    world: String,
    with: Option<String>,
    #[serde(default, rename = "do")]
    first: Vec<Value>,
    #[serde(default)]
    during: Vec<Value>,
    settle: Option<u32>,
    ticks: Option<u32>,
    #[serde(rename = "in")]
    area: Option<Area>,
    top: Option<usize>,
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let (first, during) = (read(a.first).context("do")?, read(a.during).context("during")?);
    let ticks = a.ticks.unwrap_or(if during.is_empty() { 1000 } else { 0 });
    let top = a.top.unwrap_or(3).clamp(1, 50);
    let mut failed = Vec::new();
    let mut count = |world: &str| -> Result<Load> {
        let mut b = app.bench(world)?.fork();
        for s in &first {
            let done = b.run(&s.op).with_context(|| format!("do[{}] in `{world}`", s.told()))?;
            failed.extend(refused(&done, "do", s, world));
        }
        let blocks = b.sim().blocks().map(|(p, _)| Area::point(p)).reduce(|a, b| a.union(&b));
        let whole = a.area.or(blocks).with_context(|| format!("`{world}` has no blocks"))?;
        b.world.tick(a.settle.unwrap_or(100))?;
        cost::measure(&mut b.world, whole, a.area.is_some(), |w| {
            for s in &during {
                let done = w.run(&s.op).with_context(|| format!("during[{}] in `{world}`", s.told()))?;
                failed.extend(refused(&done, "during", s, world));
            }
            w.tick(ticks)
        })
    };
    let one = count(&a.world)?;
    let two = a.with.as_deref().map(count).transpose()?;
    let rates = Rates::load(&app.profile()?)?;
    let mut out = match two {
        None => alone(&one, rates.as_ref(), top),
        Some(two) => beside(&one, &two, rates.as_ref(), top),
    };
    for f in failed.iter().take(5) {
        out += &format!("\n{f}");
    }
    if failed.len() > 5 {
        out += &format!("\nand {} more steps FAILED", failed.len() - 5);
    }
    Ok(out)
}

/// What to tell of a step that did not go as asked: what is counted is then not what was meant.
fn refused(done: &Done, list: &str, s: &Step, world: &str) -> Option<String> {
    let said = done.said.as_deref().unwrap_or_default();
    done.failed.then(|| format!("{list}[{}] {} in `{world}` FAILED: {said}", s.told(), name(&s.op)))
}

/// A number with as many places as tell something.
fn num(n: f64) -> String {
    match n {
        0.0 => "0".into(),
        n if n.abs() >= 100.0 => format!("{n:.0}"),
        n if n.abs() >= 1.0 => format!("{n:.1}"),
        n => format!("{n:.3}"),
    }
}

fn size(s: [i32; 3]) -> String {
    format!("{} x {} x {}", s[0], s[1], s[2])
}

fn alone(l: &Load, rates: Option<&Rates>, top: usize) -> String {
    let mut out = format!(
        "{} blocks in {}; {} ticks counted, in {} of them something changed\nper tick:",
        l.bulk.blocks,
        size(l.bulk.size),
        l.ticks,
        l.active_ticks
    );
    if l.work.is_empty() {
        out += " no work at all";
    }
    let causes = l.causes(None, top);
    for w in &l.work {
        out += &format!(
            "\n{} {} (waiting {}, active {}, most {} at +{})",
            w.work.name(),
            num(w.per_tick),
            num(w.idle),
            num(w.active),
            w.peak,
            w.peak_tick
        );
        let by: Vec<String> = causes
            .iter()
            .filter(|c| c.work == w.work && !c.what.is_empty())
            .map(|c| {
                let place = match c.worst {
                    Some(p) if c.places > 1 => format!(" in {} places, most at {p}", c.places),
                    Some(p) => format!(" at {p}"),
                    None => String::new(),
                };
                format!("{} {:.0}%{place}", c.what, 100.0 * c.share)
            })
            .collect();
        if !by.is_empty() {
            out += &format!(": {}", by.join("; "));
        }
    }
    match rates {
        Some(r) => out += &format!("\n{}", estimated(&r.estimate(l))),
        None => out += NO_RATES,
    }
    for n in l.notes.iter().take(5) {
        out += &format!("\nnote: {n}");
    }
    out
}

const NO_RATES: &str =
    "\nno estimate in milliseconds: this server was not measured yet; `real` with `time` measures one machine";

fn estimated(e: &Estimate) -> String {
    let mut out = format!(
        "about {} microseconds a tick on the real server by its measured rates ({} waiting, {} active)",
        num(e.ns / 1e3),
        num(e.idle_ns / 1e3),
        num(e.active_ns / 1e3)
    );
    if let Some(m) = e.miss {
        out += &format!(", which are off by {:.0}% as a rule and {:.0}% at worst", 100.0 * m.median, 100.0 * m.worst);
    }
    if !e.unrated.is_empty() {
        let left: Vec<&str> = e.unrated.iter().map(|(w, _)| w.as_str()).collect();
        out += &format!("; without {}, which no rate covers", left.join(", "));
    }
    out
}

fn beside(a: &Load, b: &Load, rates: Option<&Rates>, top: usize) -> String {
    let c = cost::compare(a, b, rates, top);
    let mut out = format!(
        "first / second: {} / {}; {} / {} blocks; active in {:.0}% / {:.0}% of the ticks\nper tick:",
        size(c.size[0]),
        size(c.size[1]),
        c.blocks.a,
        c.blocks.b,
        100.0 * c.active_share.a,
        100.0 * c.active_share.b
    );
    let by = |work: Work| {
        let of = c.shifts.iter().filter(|s| s.work == work && !s.what.is_empty());
        of.map(|s| format!("{} {} / {}", s.what, num(s.a), num(s.b))).collect::<Vec<_>>().join("; ")
    };
    for (work, n) in &c.work {
        out += &format!("\n{} {} / {}", work.name(), num(n.a), num(n.b));
        let by = by(*work);
        if !by.is_empty() {
            out += &format!(": {by}");
        }
    }
    if !c.items.is_empty() {
        let items: Vec<String> = c.items.iter().take(15).map(|(i, x, y)| format!("{i} {x} / {y}")).collect();
        out += &format!("\nitems to build them where they differ: {}", items.join(", "));
    }
    match &c.time {
        Some([x, y]) => out += &format!("\nfirst: {}\nsecond: {}", estimated(x), estimated(y)),
        None => out += NO_RATES,
    }
    out
}

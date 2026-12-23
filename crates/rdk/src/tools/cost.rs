use super::act::{Step, name, read};
use super::{Tool, area, integer, object, parse, seconds, string};
use crate::app::App;
use anyhow::{Context, Result};
use rdk_bench::Done;
use rdk_bench::cost::{self, Estimate, Load, QUICKENERS, Rates, Verdict};
use rdk_core::Area;
use rdk_core::data::GameData;
use rdk_sim::meter::Work;
use serde::Deserialize;
use serde_json::{Value, json};

pub const TOOL: Tool = Tool {
    name: "cost",
    title: "Cost to the server",
    description: "Counts the work a machine gives the server: neighbour updates, scheduled ticks, block events, hopper looks, \
        entities and the like, per tick, and which blocks do the most of it. Runs on a copy: `do` first, then `settle` ticks, then \
        `ticks` that are counted; choose a multiple of the machine's cycle, and give its input in `during` if it works only when used. \
        A machine costs differently as it works, as it waits and as it is full with hoppers that find no room: each is told apart, and \
        what was not seen is named, so count it in each state it will be in. With `with`, the same is done to a second world, and it says \
        which is lighter where the counts settle that. One kind of work does not weigh the same as another; milliseconds come only from \
        `real` with `time`, or as an estimate here once this machine was measured.",
    schema,
    reads: true,
    run,
};

fn schema() -> Value {
    object(
        &["world"],
        json!({
            "seconds": seconds(),
            "world": string("the world's name"),
            "with": string("a second world to compare with"),
            "do": { "type": "array", "items": { "type": "object" }, "description": "what to do before: the same list as `ops` of the tool `act`" },
            "during": { "type": "array", "items": { "type": "object" }, "description": "what to do while it is counted, `tick`s included; `ticks` more follow, 0 by default then" },
            "settle": integer("ticks run before counting; 100 by default"),
            "ticks": integer("ticks counted; 1000 by default"),
            "in": area("count only the work done here; everywhere without it"),
            "copies": integer("how many of the machine are to stand; the estimate is told for all of them"),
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
    copies: Option<u32>,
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
    let data = app.data()?;
    let clock =
        Clock::of(Rates::load(&app.profile()?)?, &data, &rdk_real::timing::machine(), a.copies.unwrap_or(1).max(1));
    let mut out = match two {
        None => alone(&one, &clock, top),
        Some(two) => beside(&one, &two, &clock, top),
    };
    out += &quickened(&data);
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
        // What three places would round to 1 is written as 1.0 too.
        n if n.abs() >= 0.9995 => format!("{n:.1}"),
        n => format!("{n:.3}"),
    }
}

fn size(s: [i32; 3]) -> String {
    format!("{} x {} x {}", s[0], s[1], s[2])
}

/// What turns counts into time: the rates, if they hold here, and why there are none if not.
struct Clock {
    rates: Option<Rates>,
    why: String,
    /// The machine this runs on.
    machine: String,
    copies: u32,
}

impl Clock {
    fn of(rates: Option<Rates>, data: &GameData, machine: &str, copies: u32) -> Clock {
        let machine = machine.to_string();
        const INSTEAD: &str = "`real` with `time` measures one machine";
        let Some(r) = rates else {
            let why = format!("\nno estimate in milliseconds: this server was not measured yet; {INSTEAD}");
            return Clock { rates: None, why, machine, copies };
        };
        let unfit = r.unfit(data);
        if unfit.is_empty() {
            return Clock { rates: Some(r), why: String::new(), machine, copies };
        }
        let why = format!(
            "\nno estimate in milliseconds: the rates of {} do not hold here ({}); {INSTEAD}",
            r.when,
            unfit.join("; ")
        );
        Clock { rates: None, why, machine, copies }
    }

    /// Where the rates come from and how far to trust them.
    fn source(&self) -> String {
        let Some(r) = &self.rates else { return self.why.clone() };
        let mods: Vec<String> = r.mods.iter().map(|(m, v)| format!("{m} {v}")).collect();
        let with = if mods.is_empty() { "no mods that quicken it".into() } else { mods.join(", ") };
        let mut out = format!("\nrates measured {} on {}, {}, with {with}", r.when, r.machine, r.java);
        if r.machine != self.machine {
            out += &format!(", so they tell the time there and not on this one ({})", self.machine);
        }
        match &r.miss {
            Some(m) => {
                let tried = if r.proofs.is_empty() { "samples" } else { "other machines" };
                out += &format!(
                    "; on {} {tried} they were off by {:.0}% as a rule and {:.0}% at worst",
                    m.samples,
                    100.0 * m.median,
                    100.0 * m.worst
                );
            }
            None => out += "; how far they are off is not known",
        }
        if !r.entangled.is_empty() {
            out += &format!(
                "; how the time divides between {} is a guess, so a machine that does far more of one of them \
                 than of the rest can be off by more",
                r.entangled.join(", ")
            );
        }
        if !r.doubts.is_empty() {
            out += &format!(
                "\nDOUBTFUL, so go by the counts and measure again: {}",
                r.doubts[..r.doubts.len().min(3)].join("; ")
            );
        }
        out
    }
}

/// What the counts leave out in a game whose mods save work.
fn quickened(data: &GameData) -> String {
    let there = data.mods.iter().filter(|(m, _)| QUICKENERS.contains(&m.as_str()));
    let there: Vec<String> = there.map(|(m, v)| format!("{m} {v}")).collect();
    if there.is_empty() {
        return String::new();
    }
    format!(
        "\nthe counts are of the game's own steps; {} may do some of them for less, as Lithium does not tick hoppers it put to sleep",
        there.join(", ")
    )
}

/// How the ticks counted divide into what the machine was at.
fn states(l: &Load) -> String {
    format!("working in {}, waiting in {}, full in {}", l.active_ticks, l.idle_ticks(), l.blocked_ticks)
}

/// The states a count says nothing of.
fn unseen(l: &Load) -> String {
    let unseen = l.unseen();
    if unseen.is_empty() {
        return String::new();
    }
    format!("\nnot seen {}: these counts do not tell what it costs then", unseen.join(" or "))
}

fn alone(l: &Load, clock: &Clock, top: usize) -> String {
    let mut out = format!(
        "{} blocks in {}; {} ticks counted: {}{}\nper tick:",
        l.bulk.blocks,
        size(l.bulk.size),
        l.ticks,
        states(l),
        unseen(l)
    );
    if l.work.is_empty() {
        out += " no work at all";
    }
    let causes = l.causes(None, top);
    for w in &l.work {
        out += &format!(
            "\n{} {} (working {}, waiting {}, full {}; most {} at +{})",
            w.work.name(),
            num(w.per_tick),
            seen(w.active, l.active_ticks),
            seen(w.idle, l.idle_ticks()),
            seen(w.blocked, l.blocked_ticks),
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
    if let Some(r) = &clock.rates {
        out += &format!("\n{}", estimated(&r.estimate(l), l, clock.copies));
    }
    out += &clock.source();
    for n in l.notes.iter().take(5) {
        out += &format!("\nnote: {n}");
    }
    out
}

/// A mean over the ticks of a state, or a dash where there was none.
fn seen(n: f64, ticks: u64) -> String {
    if ticks == 0 { "-".into() } else { num(n) }
}

/// The nanoseconds a server has for a tick.
const TICK: f64 = 50.0e6;

fn estimated(e: &Estimate, l: &Load, copies: u32) -> String {
    let us = |ns: f64| num(ns / 1e3);
    let state = |ns: f64, ticks: u64| if ticks == 0 { "-".into() } else { us(ns) };
    let mut out = format!(
        "about {} microseconds a tick (working {}, waiting {}, full {}), {} in the worst at +{}",
        us(e.ns),
        state(e.active_ns, l.active_ticks),
        state(e.idle_ns, l.idle_ticks()),
        state(e.blocked_ns, l.blocked_ticks),
        us(e.peak_ns),
        e.peak_tick
    );
    let n = f64::from(copies);
    let share = |ns: f64| format!("{}%", num(100.0 * n * ns / TICK));
    let of = if copies == 1 { "that is".to_string() } else { format!("{copies} of it take") };
    out += &format!(
        "; {of} {} of the 50 ms a tick has, and {} if every worst tick falls together",
        share(e.ns),
        share(e.peak_ns)
    );
    if !e.unrated.is_empty() {
        let left: Vec<String> = e.unrated.iter().map(|(w, n)| format!("{w} ({} a tick)", num(*n))).collect();
        out += &format!("; MORE THAN THAT, as nothing is reckoned for {}, which no rate covers", left.join(", "));
    }
    if !e.outside.is_empty() {
        let left: Vec<&str> = e.outside.iter().map(|w| w.name()).collect();
        out += &format!("; besides, off the server thread, for players or for saving: {}", left.join(", "));
    }
    out
}

/// Which of the two is lighter, as far as that can be told.
fn told(v: &Verdict) -> String {
    let which = |i: &usize| ["first", "second"][*i];
    match v {
        Verdict::Same => "both do the same work on the server thread".into(),
        Verdict::Less(i) => {
            format!("the {} is LIGHTER: it does no more of anything on the server thread, and less of some", which(i))
        }
        Verdict::Quicker(i) => format!("the {} is LIGHTER by the measured rates, by more than they are off", which(i)),
        Verdict::Open(why) => format!("which is lighter is NOT SETTLED: {why}; `real` with `time` on each settles it"),
    }
}

fn beside(a: &Load, b: &Load, clock: &Clock, top: usize) -> String {
    let c = cost::compare(a, b, clock.rates.as_ref(), top);
    let mut out = format!(
        "{}\nfirst / second: {} / {}; {} / {} blocks; working in {:.0}% / {:.0}% and full in {:.0}% / {:.0}% of the ticks",
        told(&c.verdict),
        size(c.size[0]),
        size(c.size[1]),
        c.blocks.a,
        c.blocks.b,
        100.0 * c.active_share.a,
        100.0 * c.active_share.b,
        100.0 * c.blocked_share.a,
        100.0 * c.blocked_share.b
    );
    if a.unseen() != b.unseen() {
        out += "\nthe two were not in the same states, so this may compare one at work with one at rest";
    }
    for (which, l) in [("first", a), ("second", b)] {
        if let left @ [_, ..] = l.unseen().as_slice() {
            out += &format!("\nthe {which} was not seen {}", left.join(" or "));
        }
    }
    out += "\nper tick, and the most in one:";
    let by = |work: Work| {
        let of = c.shifts.iter().filter(|s| s.work == work && !s.what.is_empty());
        of.map(|s| format!("{} {} / {}", s.what, num(s.a), num(s.b))).collect::<Vec<_>>().join("; ")
    };
    for (work, n) in &c.work {
        let most = c.peaks.iter().find(|p| p.0 == *work).map_or((0, 0), |p| (p.1, p.2));
        out += &format!("\n{} {} / {}, most {} / {}", work.name(), num(n.a), num(n.b), most.0, most.1);
        let by = by(*work);
        if !by.is_empty() {
            out += &format!(": {by}");
        }
    }
    if !c.items.is_empty() {
        let items: Vec<String> = c.items.iter().take(15).map(|(i, x, y)| format!("{i} {x} / {y}")).collect();
        out += &format!("\nitems to build them where they differ: {}", items.join(", "));
    }
    if let Some([x, y]) = &c.time {
        out += &format!("\nfirst: {}\nsecond: {}", estimated(x, a, clock.copies), estimated(y, b, clock.copies));
    }
    out += &clock.source();
    for (which, l) in [("first", a), ("second", b)] {
        for n in l.notes.iter().take(3) {
            out += &format!("\nnote on the {which}: {n}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_bench::cost::{Bulk, Sample};
    use rdk_real::timing::{Spread, Timing};
    use rdk_sim::meter::Row;

    /// Ten ticks, half of them full, with `n` block ticks in each.
    fn load(n: u64) -> Load {
        let row =
            Row { work: Work::BlockTick, what: "observer".into(), pos: None, idle: 0, blocked: 5 * n, active: 5 * n };
        Load {
            bulk: Bulk::default(),
            ticks: 10,
            active_ticks: 5,
            blocked_ticks: 5,
            work: Vec::new(),
            notes: Vec::new(),
            rows: vec![row],
            each: vec![vec![(0, n)]; 10],
            kinds: vec![(Work::BlockTick, "observer".into())],
            inert: Default::default(),
        }
    }

    /// Rates of 1 microsecond a block tick, measured on `here` with the mods of the profile.
    fn rates(data: &GameData, doubts: &[&str]) -> Rates {
        let mut t =
            Timing { machine: "here".into(), when: "2026-12-23".into(), java: "Java 25".into(), ..Timing::default() };
        t.whole.added = Spread { median: 10_000.0, low: 9_999.0, high: 10_001.0 };
        t.whole.clear = true;
        t.mods = data.mods.iter().filter(|(m, _)| QUICKENERS.contains(&m.as_str())).cloned().collect();
        t.doubts = doubts.iter().map(|d| d.to_string()).collect();
        let mut r = Rates::fit(vec![(Sample::new("clocks", &load(10), &t), &t)]).unwrap();
        r.prove(&[Sample::new("other", &load(8), &t)]);
        r
    }

    fn data() -> std::sync::Arc<GameData> {
        rdk_bench::game_data("josanism").expect("game data")
    }

    /// An estimate says when, where and with what its rates were measured, how far off they are, and
    /// what part of a tick so many machines take.
    #[test]
    fn an_estimate_tells_where_it_comes_from() {
        let data = data();
        let clock = Clock::of(Some(rates(&data, &[])), &data, "here", 10);
        let out = alone(&load(50), &clock, 3);
        for want in [
            "working in 5, waiting in 0, full in 5",
            "about 50.0 microseconds a tick (working 50.0, waiting -, full 50.0), 50.0 in the worst at +0",
            "10 of it take 1.0% of the 50 ms",
            "rates measured 2026-12-23 on here, Java 25, with ",
            "; on 1 other machines they were off by 20% as a rule",
        ] {
            assert!(out.contains(want), "no `{want}` in:\n{out}");
        }
        assert!(!out.contains("DOUBTFUL") && !out.contains("is a guess"));
        let mut rates = rates(&data, &[]);
        rates.entangled = vec!["block_change".into(), "block_tick".into()];
        let tied = Clock::of(Some(rates), &data, "here", 1);
        assert!(alone(&load(50), &tied, 3).contains("divides between block_change, block_tick is a guess"));
        let doubtful = Clock::of(Some(self::rates(&data, &["Other programs were busy."])), &data, "here", 1);
        assert!(alone(&load(50), &doubtful, 3).contains("DOUBTFUL"));
    }

    /// Rates of other mods give no time at all, and those of another machine say whose time it is.
    #[test]
    fn rates_say_where_they_hold() {
        let data = data();
        let there = alone(&load(50), &Clock::of(Some(rates(&data, &[])), &data, "there", 1), 3);
        assert!(there.contains("so they tell the time there and not on this one (there)"), "{there}");
        let mut older = rates(&data, &[]);
        older.mods.insert("lithium".into(), "0.1".into());
        let out = alone(&load(50), &Clock::of(Some(older), &data, "here", 1), 3);
        assert!(out.contains("the rates of 2026-12-23 do not hold here") && !out.contains("microseconds"), "{out}");
    }
}

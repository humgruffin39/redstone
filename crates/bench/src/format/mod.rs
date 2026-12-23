//! Tidies a design without changing what it does: parts that do nothing go, dear blocks give way to
//! cheap ones, and the empty space around it is cut off.
//!
//! What may change is decided by the blocks alone, narrowly enough that it can matter in no state
//! of the machine. Then the design before and after is run side by side ([`trial`]), which must do
//! the same in every tick, and [`crate::lint`] must have nothing new to say.

mod dead;
mod stuff;
mod trial;

pub use trial::{Script, differs};

use crate::lint::{self, Clock, Finding, Late, Machine, Rule, runs};
use anyhow::{Result, bail};
use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_sim::blocks::Kind;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Options {
    /// Set from another thread to give up.
    pub stop: Option<Arc<AtomicBool>>,
    /// How long the runs before and after may take; without an answer by then nothing that could
    /// matter is changed.
    pub time: Duration,
}

impl Default for Options {
    fn default() -> Options {
        Options { stop: None, time: Duration::from_secs(90) }
    }
}

/// Changes that stand or fall together.
#[derive(Clone, Debug, Default)]
struct Unit {
    /// What each place becomes.
    to: BTreeMap<Pos, BlockState>,
}

/// What was done to a design.
#[derive(Clone, Debug, Default)]
pub struct Formatted {
    /// What each changed place holds now.
    pub changed: BTreeMap<Pos, BlockState>,
    /// The part of the design that is left.
    pub area: Option<Area>,
    /// The changes that were tried and left out as the machine did otherwise with them, and why.
    pub refused: Vec<String>,
    /// What was not looked at, and why.
    pub skipped: Vec<String>,
    /// How many ways to use the machine were run before and after.
    pub tried: usize,
}

impl Formatted {
    /// The design with the changes, block entities without a block left out.
    pub fn apply(&self, data: &GameData, design: &Volume) -> Volume {
        let mut v = design.clone();
        for (p, s) in &self.changed {
            v.set(*p, s.clone());
        }
        // This also leaves only what is used in the palette, in the order it is met.
        let mut v = v.crop(self.area.unwrap_or(design.area));
        // Some files place entities outside of their blocks.
        v.entities.clone_from(&design.entities);
        let holds = |s: &BlockState| {
            data.block(&s.name).is_none_or(|_| {
                data.id_of(s).map_or(true, |id| data.state(id).has(rdk_core::data::flags::BLOCK_ENTITY))
            })
        };
        let empty: Vec<Pos> = v.block_entities.keys().filter(|p| !holds(v.get(**p))).copied().collect();
        empty.iter().for_each(|p| _ = v.block_entities.remove(p));
        v
    }

    /// How many blocks went, and how many of each kind became which other.
    pub fn counts(&self, design: &Volume) -> (BTreeMap<String, usize>, BTreeMap<(String, String), usize>) {
        let (mut gone, mut swapped) = (BTreeMap::new(), BTreeMap::new());
        for (p, s) in &self.changed {
            let was = design.get(*p);
            if s.is_air() {
                *gone.entry(was.short_name().to_string()).or_default() += 1;
            } else if s.name != was.name {
                *swapped.entry((was.short_name().to_string(), s.short_name().to_string())).or_default() += 1;
            }
        }
        (gone, swapped)
    }
}

fn joined(units: &[&Unit]) -> BTreeMap<Pos, BlockState> {
    units.iter().flat_map(|u| u.to.clone()).collect()
}

/// `design` with blocks exchanged and nothing cut.
fn with(design: &Volume, to: &BTreeMap<Pos, BlockState>) -> Volume {
    let mut v = design.clone();
    for (p, s) in to {
        v.set(*p, s.clone());
        if s.is_air() {
            v.block_entities.remove(p);
        }
    }
    v
}

/// What the lint says after that it did not say before, positions moved back by `by`.
fn worse(before: &[Finding], after: &[Finding], by: Pos) -> Option<Rule> {
    let places = |all: &[Finding], by: Pos| -> BTreeSet<(Rule, Pos)> {
        all.iter().flat_map(|f| f.at.iter().map(move |p| (f.rule, *p + by))).collect()
    };
    let known = places(before, Pos::ZERO);
    places(after, by).into_iter().find(|f| !known.contains(f)).map(|f| f.0)
}

/// Works out what can be tidied in a design. The positions are the design's own.
///
/// What was refused may do no harm once the rest is tidy, so that is tried until it changes nothing
/// more; the outcome is then left alone the next time.
pub fn format(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Formatted> {
    let end = Instant::now() + opts.time;
    let mut out = once(data, design, opts)?;
    for _ in 0..2 {
        let time = end.saturating_duration_since(Instant::now());
        if out.refused.is_empty() || out.changed.is_empty() && out.area.is_none() || time.is_zero() {
            break;
        }
        let more = once(data, &out.apply(data, design), &Options { stop: opts.stop.clone(), time })?;
        if !more.skipped.is_empty() || more.changed.is_empty() && more.area.is_none() {
            break;
        }
        out.changed.extend(more.changed);
        out.area = more.area.or(out.area);
        out.refused = more.refused;
        out.tried += more.tried;
    }
    Ok(out)
}

fn once(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Formatted> {
    if design.count_solid() == 0 {
        bail!("there is nothing in the design");
    }
    let clock = Clock { stop: opts.stop.clone(), end: Instant::now() + opts.time };
    let mut out = Formatted::default();
    let world = lint::standing(data, design)?;
    let m = Machine { data, design, world, clock: clock.clone(), placed: false };
    let ran = match runs::too_much(&m) {
        Some(why) => Err(why),
        None => match runs::runs(&m) {
            Ok(Some(runs)) => Ok(runs),
            Ok(None) => Err("it never rests by itself".into()),
            Err(e) if e.is::<Late>() => Err("running it took too long".into()),
            Err(e) => return Err(e),
        },
    };
    let runs = match ran {
        Ok(runs) => runs,
        Err(why) => {
            out.skipped.push(format!("no block was changed, as what the machine does could not be compared: {why}"));
            let moves = design.solid().any(|(_, s)| s.short_name().ends_with("piston")) || !design.entities.is_empty();
            if !moves {
                out.area = design.bounds();
            }
            return Ok(out);
        }
    };
    let options =
        || lint::Options { stop: opts.stop.clone(), time: (opts.time / 2).max(Duration::from_secs(20)), placed: false };
    let units: Vec<Unit> = dead::find(&m, &runs)?.into_iter().chain(stuff::find(&m, &runs)).collect();
    let before = lint::lint(data, design, &options())?;
    if !units.is_empty() {
        let scripts = trial::scripts(&m, &runs);
        out.tried = scripts.len();
        match keep(&m, &units, &scripts, &mut out.refused) {
            Ok(kept) => {
                let to = joined(&kept);
                let after = if to.is_empty() { None } else { Some(lint::lint(data, &with(design, &to), &options())?) };
                match after {
                    Some(a) if a.skipped != before.skipped => {
                        out.skipped.push("no block was changed: the lint had no time to look at the outcome".into())
                    }
                    Some(a) => match worse(&before.findings, &a.findings, Pos::ZERO) {
                        Some(rule) => out.refused.push(format!("every change: the lint then finds {}", rule.name())),
                        None => out.changed = to,
                    },
                    None => {}
                }
            }
            Err(e) if e.is::<Late>() => out
                .skipped
                .push("no block was changed: there was no time to compare the machine before and after".into()),
            Err(e) => return Err(e),
        }
    }
    // Room that something moves through belongs to the design.
    let tidy = with(design, &out.changed);
    let mut area = tidy.bounds();
    let mut take = |p: Pos| {
        if design.area.contains(p) {
            area = Some(area.map_or(Area::point(p), |a| a.union(&Area::point(p))));
        }
    };
    let gone = |p: &Pos| out.changed.get(p).is_some_and(BlockState::is_air);
    runs.each.iter().flat_map(|r| &r.changes).map(|c| c.pos).filter(|p| !gone(p)).for_each(&mut take);
    for e in &design.entities {
        take(Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32));
    }
    if let Some(area) = area.filter(|a| *a != design.area) {
        let cut = tidy.crop(area);
        let after = lint::lint(data, &cut.moved_to(Pos::ZERO), &options())?;
        match worse(&before.findings, &after.findings, area.min) {
            _ if after.skipped != before.skipped => {
                out.skipped.push("the space around it was left: the lint had no time to look at the outcome".into())
            }
            Some(rule) => out.refused.push(format!("cutting the space around it: the lint then finds {}", rule.name())),
            None => out.area = Some(area),
        }
    }
    Ok(out)
}

/// The units with which the machine does the same, halving those with which it does not.
fn keep<'u>(
    m: &Machine,
    units: &'u [Unit],
    scripts: &[trial::Script],
    refused: &mut Vec<String>,
) -> Result<Vec<&'u Unit>> {
    let mut good: Vec<&Unit> = Vec::new();
    let mut left: Vec<Vec<&Unit>> = vec![units.iter().collect()];
    while let Some(part) = left.pop() {
        let all: Vec<&Unit> = good.iter().chain(&part).copied().collect();
        match trial::same(m, &with(m.design, &joined(&all)), scripts)? {
            None => good = all,
            Some(why) if part.len() == 1 => {
                let p = part[0].to.keys().next().copied().unwrap_or_default();
                refused.push(format!("the change at {}: {why}", lint::place(p)));
            }
            Some(_) => {
                let (a, b) = part.split_at(part.len() / 2);
                left.extend([b.to_vec(), a.to_vec()]);
            }
        }
    }
    Ok(good)
}

/// Whether nothing happens to or because of a block: air, or a block with no behaviour of its own.
fn deaf(data: &GameData, sim: &rdk_sim::Sim, p: Pos) -> bool {
    use rdk_core::data::flags;
    let s = sim.get(p);
    let (state, block) = (data.state(s), data.block_of(s));
    let speaks = flags::SIGNAL_SOURCE | flags::ANALOG | flags::BLOCK_ENTITY | flags::FLUID | flags::RANDOM_TICKS;
    state.has(flags::AIR)
        || sim.kind(s) == Kind::Plain && !state.has(speaks) && state.fluid.is_empty() && block.overrides.is_empty()
}

//! Finds places in a design that are likely to fail. The rules do not know what the design is for,
//! so each reports only what the game's code or a short simulator run shows can fail.

mod border;
mod carts;
mod floor;
mod ground;
mod missed;
mod press;
mod rails;
mod reach;
mod reading;
pub(crate) mod runs;

pub(crate) use runs::{LONGEST, QUIET};

use crate::{Setup, World};
use anyhow::{Result, bail};
use rdk_core::data::{GameData, StateId};
use rdk_core::{Pos, Volume};
use rdk_sim::blocks::Kind;
use serde::Serialize;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    /// Slime or honey that a piston moves lies on the ground.
    StickyGround,
    /// A comparator reads a container through a block that other parts power.
    CoveredReading,
    /// A person standing by an input is hurt or ends inside a block.
    MovingFloor,
    /// A piston or dispenser does not match its power.
    MissedUpdate,
    /// A chunk border through what the pistons move breaks the machine.
    ChunkBorder,
    /// A press that lasts longer ends differently.
    ButtonHeld,
    /// A touch moves a waiting cart away for good.
    LooseCart,
    /// The shape of a rail depends on the order the rails are laid in.
    RailOrder,
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::StickyGround => "sticky-ground",
            Rule::CoveredReading => "covered-reading",
            Rule::MovingFloor => "moving-floor",
            Rule::MissedUpdate => "missed-update",
            Rule::ChunkBorder => "chunk-border",
            Rule::ButtonHeld => "button-held",
            Rule::LooseCart => "loose-cart",
            Rule::RailOrder => "rail-order",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule: Rule,
    /// Whether it always fails in the described situation; otherwise it is only a place to check.
    pub sure: bool,
    pub at: Vec<Pos>,
    pub says: String,
    /// How to confirm it.
    pub check: String,
}

pub(crate) const THREADS: usize = 8;

const SHOWN: usize = 6;

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let sure = if self.sure { "" } else { " (to check)" };
        write!(f, "{}{sure} at {}: {}\n  {}", self.rule.name(), places(&self.at), self.says, self.check)
    }
}

/// The format the tools accept.
pub(crate) fn place(p: Pos) -> String {
    format!("[{},{},{}]", p.x, p.y, p.z)
}

fn places(at: &[Pos]) -> String {
    let mut out = at.iter().take(SHOWN).map(|p| place(*p)).collect::<Vec<_>>().join(" ");
    if at.len() > SHOWN {
        out += &format!(" and {} more", at.len() - SHOWN);
    }
    out
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Set from another thread to give up.
    pub stop: Option<Arc<AtomicBool>>,
    /// The time limit for all rules; those left without time are reported as skipped.
    pub time: Duration,
    /// Whether its positions are final; otherwise it may be placed anywhere.
    pub placed: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options { stop: None, time: Duration::from_secs(45), placed: false }
    }
}

#[derive(Debug)]
pub(crate) struct Late;

impl fmt::Display for Late {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("out of time")
    }
}

impl std::error::Error for Late {}

pub(crate) struct Machine<'a> {
    pub(crate) data: &'a Arc<GameData>,
    pub(crate) design: &'a Volume,
    pub(crate) world: World<'static>,
    pub(crate) clock: Clock,
    pub(crate) placed: bool,
}

#[derive(Clone)]
pub(crate) struct Clock {
    pub(crate) stop: Option<Arc<AtomicBool>>,
    pub(crate) end: Instant,
}

impl Clock {
    pub(crate) fn long() -> Clock {
        Clock { stop: None, end: Instant::now() + Duration::from_secs(86_400) }
    }

    pub(crate) fn go_on(&self) -> Result<()> {
        if self.stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)) {
            bail!("stopped");
        }
        if Instant::now() > self.end { Err(Late.into()) } else { Ok(()) }
    }
}

/// How far around the design changes are watched.
const AROUND: i32 = 2;

impl Machine<'_> {
    pub(crate) fn kind(&self, s: StateId) -> Kind {
        self.world.simulator().expect("a simulated world").kind(s)
    }

    pub(crate) fn go_on(&self) -> Result<()> {
        self.clock.go_on()
    }
}

pub(crate) fn standing(data: &Arc<GameData>, design: &Volume) -> Result<World<'static>> {
    let (low, high) = (design.area.min, design.area.max);
    let mut setup = Setup::new((low.x, low.y, low.z), (high.x, high.y, high.z));
    setup.area = design.area.grow(AROUND);
    // Keeps the chunks of the design's own positions, and moves its lowest layer to y 0.
    setup.origin = Pos::new(0, -low.y, 0);
    let mut world = World::sim(data.clone(), 0, Vec::new());
    world.reset(&setup)?;
    world.paste(design)?;
    Ok(world)
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub skipped: Vec<String>,
}

pub fn lint(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Report> {
    if design.count_solid() == 0 {
        bail!("there is nothing in the design");
    }
    let world = standing(data, design)?;
    let clock = Clock { stop: opts.stop.clone(), end: Instant::now() + opts.time };
    let m = Machine { data, design, world, clock, placed: opts.placed };
    let mut out = Report::default();
    let mut told = |what: &str, found: Result<Vec<Finding>>| -> Result<()> {
        match found {
            Ok(f) => out.findings.extend(f),
            Err(e) if e.is::<Late>() => out.skipped.push(format!("no time was left for {what}")),
            Err(e) => return Err(e),
        }
        Ok(())
    };
    told("covered-reading", reading::look(&m))?;
    told("rail-order", rails::look(&m))?;
    let (runs, why) = match runs::too_much(&m) {
        Some(why) => (None, Some(format!("the machine was not run: {why}"))),
        None => match runs::runs(&m) {
            Ok(Some(runs)) => (Some(runs), None),
            Ok(None) => (None, Some("the machine was not used: it never rests by itself".into())),
            Err(e) if e.is::<Late>() => (None, Some("the machine was not used: no time was left".into())),
            Err(e) => return Err(e),
        },
    };
    told("sticky-ground", ground::look(&m, runs.as_ref()))?;
    if let Some(runs) = &runs {
        told("missed-update", missed::look(&m, runs))?;
        told("moving-floor", floor::look(&m, runs))?;
        told("loose-cart", carts::look(&m, runs))?;
        told("button-held", press::look(&m, runs))?;
        told("chunk-border", border::look(&m, runs))?;
    }
    out.skipped.extend(why);
    out.findings.sort_by_key(|f| (!f.sure, f.rule));
    Ok(out)
}

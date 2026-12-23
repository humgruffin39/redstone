//! Points at the places of a design that are likely to fail, before it is tried or where trying it
//! rarely shows them, each with its position and a way to make sure.
//!
//! Whether a design does what it should is for tests and [`crate::robust`] to find. The rules here
//! know nothing of what it is for, so each speaks only where the game's own code, or a short run
//! of the simulator, shows that the place can fail.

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

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    /// Slime or honey that a piston moves lies on the ground.
    StickyGround,
    /// A comparator reads a container through a block that other parts power.
    CoveredReading,
    /// Somebody standing by an input is hurt or shut in a block.
    MovingFloor,
    /// A piston or dispenser stays otherwise than its power asks.
    MissedUpdate,
    /// A chunk border through what the pistons move breaks it.
    ChunkBorder,
    /// A press that lasts longer ends otherwise.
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

/// One weak point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub rule: Rule,
    /// Whether it fails whenever what it tells of happens; else it is a place to look at.
    pub sure: bool,
    pub at: Vec<Pos>,
    pub says: String,
    /// How to make sure.
    pub check: String,
}

/// The most threads that run a design at a time.
pub(crate) const THREADS: usize = 8;

/// The most positions a finding lists.
const SHOWN: usize = 6;

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let sure = if self.sure { "" } else { " (to check)" };
        write!(f, "{}{sure} at {}: {}\n  {}", self.rule.name(), places(&self.at), self.says, self.check)
    }
}

/// Positions as `[x,y,z]`, the way the tools take them.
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
    /// How long it may take in all; the rules that had no time are told as skipped.
    pub time: Duration,
    /// Whether its positions are those it will stand at; else it may be put anywhere.
    pub placed: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options { stop: None, time: Duration::from_secs(45), placed: false }
    }
}

/// No time was left for a rule.
#[derive(Debug)]
pub(crate) struct Late;

impl fmt::Display for Late {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("out of time")
    }
}

impl std::error::Error for Late {}

/// The design standing in the simulator, as pasted.
pub(crate) struct Machine<'a> {
    pub(crate) data: &'a Arc<GameData>,
    pub(crate) design: &'a Volume,
    pub(crate) world: World<'static>,
    pub(crate) clock: Clock,
    pub(crate) placed: bool,
}

/// When to give up.
#[derive(Clone)]
pub(crate) struct Clock {
    pub(crate) stop: Option<Arc<AtomicBool>>,
    pub(crate) end: Instant,
}

impl Clock {
    /// One that lets a run take as long as it does.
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

/// The design in a world of its own, as pasted.
pub(crate) fn standing(data: &Arc<GameData>, design: &Volume) -> Result<World<'static>> {
    let (low, high) = (design.area.min, design.area.max);
    let mut setup = Setup::new((low.x, low.y, low.z), (high.x, high.y, high.z));
    setup.area = design.area.grow(AROUND);
    // The same chunks as in the design's own positions, and as low as it goes.
    setup.origin = Pos::new(0, -low.y, 0);
    let mut world = World::sim(data.clone(), 0, Vec::new());
    world.reset(&setup)?;
    world.paste(design)?;
    Ok(world)
}

/// What was found, and which rules could not be asked.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub skipped: Vec<String>,
}

/// Looks a design over. Its positions are those of the findings.
pub fn lint(data: &Arc<GameData>, design: &Volume, opts: &Options) -> Result<Report> {
    if design.count_solid() == 0 {
        bail!("there is nothing in the design");
    }
    let world = standing(data, design)?;
    let clock = Clock { stop: opts.stop.clone(), end: Instant::now() + opts.time };
    let m = Machine { data, design, world, clock, placed: opts.placed };
    let mut out = Report::default();
    // What is found, or that there was no time to look.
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

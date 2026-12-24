//! Building a design by hand, so that nothing starts, breaks or ends up different on the way.

mod hand;
mod ops;
mod plan;
mod rehearse;
mod site;

pub use hand::Hand;
pub use ops::ops;
pub use plan::plan;
pub use rehearse::{InputRun, Rehearsal, by_layer, paste, rehearse, replay};

use anyhow::{Result, bail};
use rdk_core::Pos;
use rdk_schematic::compare::Comparison;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct Options {
    /// The block the ground under the design is made of; `None` for a build in the air.
    pub ground: Option<String>,
    /// The most ticks to wait after each block for the world to come to rest.
    pub settle: u32,
    /// How many times to build again with what was learnt.
    pub passes: usize,
    /// The temporary block to click against. Glass does not conduct power, and it drops nothing
    /// when broken, which a hopper below could collect.
    pub helper: String,
    /// The most levers and buttons to try on the finished build.
    pub inputs: usize,
    /// Ticks to watch after each input.
    pub watch: u32,
    /// Set from another thread to give up.
    pub stop: Option<Arc<AtomicBool>>,
}

impl Options {
    fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed))
    }

    fn go_on(&self) -> Result<()> {
        if self.stopped() { bail!("stopped") } else { Ok(()) }
    }
}

impl Default for Options {
    fn default() -> Options {
        Options {
            ground: Some("stone".into()),
            settle: 60,
            passes: 6,
            helper: "minecraft:glass".into(),
            inputs: 12,
            watch: 80,
            stop: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Right-clicks with the item that places the block.
    Place { item: String },
    /// Right-clicks the block itself, with an item or an empty hand.
    Use { item: Option<String>, times: u32 },
    /// Empties a bucket.
    Pour { item: String },
    /// Puts items into the container, by slot.
    Fill { items: Vec<(i64, String)> },
    /// Breaks the block.
    Remove,
    /// Puts a minecart, a frame or the like.
    Entity { id: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub at: Pos,
    #[serde(flatten)]
    pub act: Act,
    /// `None` where the position and click do not matter.
    pub hand: Option<Hand>,
    /// The state the block has right after the step.
    pub makes: String,
    /// Whether the block is temporary.
    pub helper: bool,
    pub note: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TroubleKind {
    /// It cannot be placed there.
    Unplaced,
    /// What stood there broke, dropped or turned into something else.
    Broke,
    /// A block got where none belongs yet.
    Pushed,
    /// A piston moved or a container ejected something, but everything stands as before.
    Fired,
    /// It does not come to rest.
    Running,
    /// A step gave a different result than planned.
    Differs,
}

#[derive(Clone, Debug, Serialize)]
pub struct Trouble {
    pub at: Pos,
    pub kind: TroubleKind,
    pub what: String,
    /// The step that set it off, from 0.
    pub step: Option<usize>,
    /// How the step led to it, when that was traced.
    pub why: Option<String>,
}

/// A part that must wait, and what happens otherwise.
#[derive(Clone, Debug, Serialize)]
pub struct Care {
    pub at: Pos,
    pub block: String,
    pub after: Pos,
    pub after_block: String,
    pub why: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub cares: Vec<Care>,
    pub troubles: Vec<Trouble>,
    /// How often the design was built to find the order.
    pub passes: usize,
    /// How a build by these steps alone differs from the design at rest. Every difference is also
    /// in `troubles`.
    pub outcome: Option<Comparison>,
    pub inputs: Vec<InputRun>,
    /// Blocks that never rest, which were not compared.
    pub restless: usize,
    /// Blocks drawn with power or a shape they do not keep.
    pub stale: usize,
}

impl Plan {
    pub fn is_clean(&self) -> bool {
        self.troubles.is_empty()
    }

    pub fn text(&self) -> String {
        let mut out = format!("{} steps", self.steps.len());
        let helpers = self.steps.iter().filter(|s| s.helper && s.act != Act::Remove).count();
        if helpers > 0 {
            write!(out, ", {helpers} blocks put only for a moment").unwrap();
        }
        out.push('\n');
        if self.is_clean() {
            out.push_str("built again by these steps, it comes out as designed");
            if !self.inputs.is_empty() {
                write!(out, ", and {} levers and buttons work as designed", self.inputs.len()).unwrap();
            }
            out.push('\n');
        }
        if self.restless > 0 {
            writeln!(out, "{} blocks never rest and could not be compared", self.restless).unwrap();
        }
        if self.stale > 0 {
            writeln!(out, "{} blocks are drawn with power or a shape they do not keep", self.stale).unwrap();
        }
        for t in &self.troubles {
            let step = t.step.map_or(String::new(), |s| format!(" in step {}", s + 1));
            writeln!(out, "TROUBLE{step} at {}: {}", t.at, t.what).unwrap();
        }
        if !self.cares.is_empty() {
            out.push_str("the order matters for:\n");
        }
        for c in &self.cares {
            writeln!(out, "  {} at {}: only after {} at {} ({})", c.block, c.at, c.after_block, c.after, c.why)
                .unwrap();
        }
        let mut i = 0;
        while i < self.steps.len() {
            let plain =
                |s: &Step| matches!(s.act, Act::Place { .. }) && !s.helper && s.note.is_none() && !turned(&s.makes);
            let s = &self.steps[i];
            let mut j = i + 1;
            if plain(s) {
                while self.steps.get(j).is_some_and(|t| plain(t) && t.makes == s.makes && t.at.y == s.at.y) {
                    j += 1;
                }
            }
            if j - i > 1 {
                let at = self.steps[i..j].iter().map(|s| s.at.to_string()).collect::<Vec<_>>().join(", ");
                writeln!(out, "{}-{}. put {} x {} at {at}", i + 1, j, j - i, s.makes).unwrap();
            } else {
                writeln!(out, "{}. {}", i + 1, s.text()).unwrap();
            }
            i = j;
        }
        out
    }

    pub fn items(&self) -> BTreeMap<&str, usize> {
        let mut out = BTreeMap::new();
        for s in &self.steps {
            if let Act::Place { item } | Act::Pour { item } = &s.act {
                *out.entry(item.as_str()).or_default() += 1;
            }
        }
        out
    }
}

/// Whether the orientation matters, so that the click has to be described.
fn turned(state: &str) -> bool {
    ["facing=", "axis=", "half=", "type=", "rotation=", "orientation=", "face=", "shape=", "hanging=", "hinge="]
        .iter()
        .any(|k| state.contains(k))
}

impl Step {
    pub fn text(&self) -> String {
        let short = |i: &str| i.trim_start_matches("minecraft:").to_string();
        let mut out = match &self.act {
            Act::Place { .. } if self.helper => format!("put {} at {} for a moment", self.makes, self.at),
            Act::Place { .. } => format!("put {} at {}", self.makes, self.at),
            Act::Use { item, times } => {
                let with = item.as_ref().map_or("an empty hand".into(), |i| short(i));
                let n = if *times > 1 { format!(" {times} times") } else { String::new() };
                format!("right-click {} with {with}{n}: {}", self.at, self.makes)
            }
            Act::Pour { item } => format!("empty {} into {}", short(item), self.at),
            Act::Fill { items } if items.is_empty() => format!("set up the block at {}", self.at),
            Act::Fill { items } => {
                let list = items.iter().map(|(slot, i)| format!("slot {slot}: {i}")).collect::<Vec<_>>().join(", ");
                format!("fill the block at {} with {list}", self.at)
            }
            Act::Remove => format!("break the block at {}", self.at),
            Act::Entity { id } => format!("put {} at {}", short(id), self.at),
        };
        if let Some(h) = &self.hand
            && (turned(&self.makes) || !matches!(self.act, Act::Place { .. }))
        {
            let [x, y, z] = h.feet;
            write!(
                out,
                "; stand at {x} {y} {z} looking {}, click {}the {} side of {}",
                h.look(),
                h.spot(),
                h.face,
                h.block
            )
            .unwrap();
            // Signs, banners and heads turn by sixteenths.
            if self.makes.contains("rotation=") {
                write!(out, ", yaw {:.0}", h.yaw).unwrap();
            }
            if h.sneak {
                out.push_str(", sneaking");
            }
            if h.scaffold {
                out.push_str(", on scaffolding");
            }
        }
        if let Some(n) = &self.note {
            write!(out, " ({n})").unwrap();
        }
        out
    }
}

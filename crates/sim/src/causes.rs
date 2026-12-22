//! Why something happened: every change, scheduled tick, block event and block entity tick is
//! linked to what led to it, so a change can be traced back through the updates that caused it to
//! the action or the block that started the chain.

use crate::{Phase, Sim};
use rdk_core::Pos;
use rdk_core::data::StateId;
use serde::{Deserialize, Serialize};
use std::fmt;

/// How a step was reached from the one before it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// A player's action, or the setup before the run: the start of a chain.
    Action,
    /// Done directly by the step before, as part of its own work.
    Direct,
    /// A neighbour update sent by the step before.
    Neighbor,
    /// A shape update sent by the step before.
    Shape,
    /// A tick the step before scheduled.
    Scheduled,
    /// A block event the step before queued.
    Queued,
    /// The tick of a block entity the step before made.
    BlockEntity,
    /// The tick of an entity the step before made.
    Entity,
    /// A random tick: the start of a chain.
    Random,
    /// Rain, snow or cold on a random column: the start of a chain.
    Weather,
    /// Something a player did, told apart from [`Via::Action`] only by the real game.
    Player,
    /// A command or function the step before ran, or one sent from outside, told apart from
    /// [`Via::Action`] and [`Via::Direct`] only by the real game.
    Command,
}

/// What a step was, written the same way for the simulator and the real game.
#[derive(Clone, Copy, Debug)]
pub enum Happening<'a> {
    Change {
        from: &'a str,
        to: &'a str,
    },
    Tick {
        block: &'a str,
    },
    FluidTick,
    Event {
        block: &'a str,
        a: i32,
        b: i32,
    },
    BlockEntityTick,
    EntityTick {
        kind: &'a str,
    },
    RandomTick {
        block: &'a str,
    },
    Weather,
    /// What a player did, such as `breaks the block`.
    Player {
        did: &'a str,
    },
    /// A command with its slash, or `function` and its name.
    Command {
        text: &'a str,
    },
}

impl fmt::Display for Happening<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let short = |s: &'_ str| s.trim_start_matches("minecraft:").to_string();
        match *self {
            Happening::Change { from, to } => write!(f, "{} -> {}", short(from), short(to)),
            Happening::Tick { block } => write!(f, "scheduled tick of {}", short(block)),
            Happening::FluidTick => write!(f, "fluid tick"),
            Happening::Event { block, a, b } => write!(f, "block event {a} {b} of {}", short(block)),
            Happening::BlockEntityTick => write!(f, "block entity tick"),
            Happening::EntityTick { kind } => write!(f, "tick of the entity {}", short(kind)),
            Happening::RandomTick { block } => write!(f, "random tick of {}", short(block)),
            Happening::Weather => write!(f, "weather"),
            Happening::Player { did } => write!(f, "a player {did}"),
            Happening::Command { text } => write!(f, "{text}"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum What {
    Changed { from: StateId, to: StateId },
    Ticked { block: u32 },
    FluidTicked,
    Event { block: u32, a: i32, b: i32 },
    BlockEntityTicked,
    EntityTicked { kind: Box<str> },
    RandomTicked { block: u32 },
    Weather,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) parent: Option<u32>,
    via: Via,
    after: Option<Via>,
    tick: u64,
    phase: Phase,
    pub(crate) pos: Pos,
    pub(crate) what: What,
}

/// The current cause: the step that work now being done belongs to, and how new work links to it.
pub(crate) type Ctx = (Option<u32>, Via);

/// One step in a chain of causes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    pub tick: u64,
    pub phase: Phase,
    pub pos: Pos,
    /// What happened, such as `repeater[...] -> repeater[...]` or `scheduled tick of observer`.
    pub what: String,
    /// How it was reached from the next step in the list.
    pub via: Via,
    /// For a tick, event or block entity: how the next step reached the block that queued it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Via>,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let p = self.pos;
        write!(f, "tick {} {} at {} {} {}: {}", self.tick, self.phase.name(), p.x, p.y, p.z, self.what)
    }
}

impl Sim {
    /// Starts linking causes; off until asked for, as it keeps a record of every step.
    pub fn trace_causes(&mut self, on: bool) {
        self.tracing = on;
        if !on {
            self.forget_causes(0);
        }
    }

    /// How many steps are kept.
    pub fn causes_kept(&self) -> usize {
        self.nodes.len()
    }

    /// Lets go of all but the latest `keep` steps; chains then end where the rest began.
    pub fn forget_causes(&mut self, keep: usize) {
        let gone = self.nodes.len().saturating_sub(keep);
        self.nodes.drain(..gone);
        // Steps keep their numbers, so a cause that is gone is not taken for another.
        self.forgotten += gone as u32;
    }

    /// Adds a step caused by the current one, if causes are being traced.
    pub(crate) fn node(&mut self, parent: Option<u32>, via: Via, pos: Pos, what: What) -> Option<u32> {
        if !self.tracing {
            return None;
        }
        let tick = if self.phase == Phase::Action { self.ran } else { self.ran + 1 };
        self.nodes.push(Node { parent, via, after: None, tick, phase: self.phase, pos, what });
        Some(self.forgotten + self.nodes.len() as u32 - 1)
    }

    /// Adds a step for queued work (a tick, event or block entity tick) when it runs.
    pub(crate) fn queued_node(&mut self, cause: Ctx, via: Via, pos: Pos, what: What) -> Option<u32> {
        let id = self.node(cause.0, via, pos, what)?;
        if cause.0.is_some() && cause.1 != Via::Direct {
            self.nodes.last_mut()?.after = Some(cause.1);
        }
        Some(id)
    }

    /// A change made in the current context.
    pub(crate) fn change_node(&mut self, pos: Pos, from: StateId, to: StateId) -> Option<u32> {
        let (parent, via) = self.ctx;
        self.node(parent, via, pos, What::Changed { from, to })
    }

    /// Makes `ctx` current and returns the one it replaces.
    pub(crate) fn enter(&mut self, ctx: Ctx) -> Ctx {
        std::mem::replace(&mut self.ctx, ctx)
    }

    /// The chain of causes of step `id`, from it back to where the chain started.
    pub fn why(&self, id: u32) -> Vec<Step> {
        self.why_upto(id, usize::MAX)
    }

    /// The first `max` steps of [`Sim::why`]; a clock's chain reaches back through every cycle.
    pub fn why_upto(&self, id: u32, max: usize) -> Vec<Step> {
        let mut out = Vec::new();
        let mut at = Some(id);
        while let Some(i) = at.filter(|_| out.len() < max) {
            let Some(n) = i.checked_sub(self.forgotten).and_then(|i| self.nodes.get(i as usize)) else { break };
            out.push(self.step(n));
            at = n.parent;
        }
        out
    }

    /// A recorded step, in words.
    pub(crate) fn step(&self, n: &Node) -> Step {
        let block = |b: u32| self.p.data.blocks[b as usize].id.as_str();
        let what = match &n.what {
            What::Changed { from, to } => {
                Happening::Change { from: self.p.data.name(*from), to: self.p.data.name(*to) }
            }
            What::Ticked { block: b } => Happening::Tick { block: block(*b) },
            What::FluidTicked => Happening::FluidTick,
            What::Event { block: of, a, b } => Happening::Event { block: block(*of), a: *a, b: *b },
            What::BlockEntityTicked => Happening::BlockEntityTick,
            What::EntityTicked { kind } => Happening::EntityTick { kind },
            What::RandomTicked { block: b } => Happening::RandomTick { block: block(*b) },
            What::Weather => Happening::Weather,
        };
        Step { tick: n.tick, phase: n.phase, pos: n.pos, what: what.to_string(), via: n.via, after: n.after }
    }

    /// Runs `f` as the work of a step nothing led to, such as a random tick.
    pub(crate) fn as_start(&mut self, via: Via, pos: Pos, what: What, f: impl FnOnce(&mut Sim)) {
        let id = self.node(None, via, pos, what);
        let saved = self.enter((id, if id.is_some() { Via::Direct } else { Via::Action }));
        f(self);
        self.ctx = saved;
    }

    /// Why the block at `pos` last changed, at or before game tick `tick` (any time if `None`).
    pub fn why_changed(&self, pos: Pos, tick: Option<u64>) -> Option<Vec<Step>> {
        let i = self.nodes.iter().rposition(|n| {
            n.pos == pos && matches!(n.what, What::Changed { .. }) && tick.is_none_or(|t| n.tick <= t)
        })?;
        Some(self.why(self.forgotten + i as u32))
    }
}

/// Writes a chain from [`Sim::why`] as lines a person or agent can read, latest first.
pub fn describe(chain: &[Step]) -> String {
    let mut out = String::new();
    for (i, s) in chain.iter().enumerate() {
        out.push_str(&s.to_string());
        if i + 1 < chain.len() {
            let on = match s.after {
                Some(Via::Neighbor) => " on a neighbour update from",
                Some(Via::Shape) => " on a shape update from",
                _ => " by",
            };
            let how = match s.via {
                Via::Action => String::new(),
                Via::Direct => ", done by".to_string(),
                Via::Neighbor => ", on a neighbour update from".to_string(),
                Via::Shape => ", on a shape update from".to_string(),
                Via::Scheduled => format!(", scheduled{on}"),
                Via::Queued => format!(", queued{on}"),
                Via::BlockEntity => format!(", a block entity made{on}"),
                Via::Entity => format!(", an entity made{on}"),
                Via::Random | Via::Weather => String::new(),
                Via::Player => format!(", done{on}"),
                Via::Command => format!(", run{on}"),
            };
            out.push_str(&how);
        } else if s.via == Via::Action {
            out.push_str(" (an action or the setup)");
        } else if !matches!(s.via, Via::Random | Via::Weather | Via::Player | Via::Command) {
            out.push_str(" (what led to it is not recorded)");
        }
        out.push('\n');
    }
    out
}

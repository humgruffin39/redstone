//! Why something happened: every change, scheduled tick, block event and block entity tick is
//! linked to what led to it, so a change can be traced back through the updates that caused it to
//! the action or the block that started the chain.

use crate::{Phase, Sim};
use rdk_core::Pos;
use rdk_core::data::StateId;
use serde::Serialize;

/// How a step was reached from the one before it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum What {
    Changed { from: StateId, to: StateId },
    Ticked { block: u32 },
    FluidTicked,
    Event { block: u32, a: i32, b: i32 },
    EntityTicked,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    parent: Option<u32>,
    via: Via,
    after: Option<Via>,
    tick: u64,
    phase: Phase,
    pos: Pos,
    what: What,
}

/// The current cause: the step that work now being done belongs to, and how new work links to it.
pub(crate) type Ctx = (Option<u32>, Via);

/// One step in a chain of causes.
#[derive(Clone, Debug, PartialEq, Serialize)]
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
            let name = |s: StateId| self.p.data.name(s).trim_start_matches("minecraft:").to_string();
            let block = |b: u32| self.p.data.blocks[b as usize].id.trim_start_matches("minecraft:").to_string();
            let what = match n.what {
                What::Changed { from, to } => format!("{} -> {}", name(from), name(to)),
                What::Ticked { block: b } => format!("scheduled tick of {}", block(b)),
                What::FluidTicked => "fluid tick".to_string(),
                What::Event { block: b, a, b: c } => format!("block event {a} {c} of {}", block(b)),
                What::EntityTicked => "block entity tick".to_string(),
            };
            out.push(Step { tick: n.tick, phase: n.phase, pos: n.pos, what, via: n.via, after: n.after });
            at = n.parent;
        }
        out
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
        let p = s.pos;
        out.push_str(&format!("tick {} {} at {} {} {}: {}", s.tick, s.phase.name(), p.x, p.y, p.z, s.what));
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
            };
            out.push_str(&how);
        } else if s.via == Via::Action {
            out.push_str(" (an action or the setup)");
        }
        out.push('\n');
    }
    out
}

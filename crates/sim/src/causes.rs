use crate::{Dimension, Phase, Sim};
use rdk_core::Pos;
use rdk_core::data::StateId;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// An action from outside or the setup before the run; starts a chain.
    Action,
    /// Done by the step before as part of its own work.
    Direct,
    Neighbor,
    Shape,
    Scheduled,
    Queued,
    /// The tick of a block entity the step before made.
    BlockEntity,
    /// The tick of an entity the step before made.
    Entity,
    Random,
    Weather,
    Player,
    Command,
    /// Done in the tick, but in no recorded step; starts a chain.
    Game,
    /// A part of the tick that belongs to no block or entity, such as raids.
    Work,
}

/// Where a chain starts, when its first step does not say so itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// An action or the setup.
    Outside,
    /// The game's tick, in no recorded step.
    Game,
    /// Something before causes were recorded, or before a restart or a chunk's loading.
    Before,
    /// A step thrown away to save memory.
    Forgotten,
}

/// Written the same way for the simulator and the real game.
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
    /// Such as `breaks the block`.
    Player {
        did: &'a str,
    },
    /// A command with its slash, or `function` and its name.
    Command {
        text: &'a str,
    },
    /// Such as `raids`.
    Work {
        name: &'a str,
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
            Happening::Work { name } => write!(f, "the game's own work: {name}"),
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
    Player { did: Box<str> },
    Command { text: Box<str> },
    Work { name: &'static str },
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) parent: Option<u32>,
    via: Via,
    after: Option<Via>,
    tick: u64,
    phase: Phase,
    pub(crate) dimension: Dimension,
    pub(crate) pos: Pos,
    pub(crate) what: What,
}

/// The current step and how new work links to it. Without a step, [`Via::Action`] and [`Via::Game`]
/// say what began the chain, and [`Via::Direct`] that it was not recorded.
pub(crate) type Ctx = (Option<u32>, Via);

/// The cause of what was there before causes were recorded, or was loaded from a save.
pub(crate) const UNKNOWN: Ctx = (None, Via::Direct);

/// How many of a step's latest changes are searched for the one that sends an update.
const LOOKED_AT: usize = 512;

/// The changes the current step made itself. A block often changes first and tells its neighbours
/// after, so its updates are linked to the change through this.
#[derive(Clone, Debug, Default)]
pub(crate) struct Made {
    /// The innermost step's changes come last.
    list: Vec<(Dimension, Pos, u32)>,
    /// Where the current step's changes begin in `list`.
    from: usize,
    /// One past the change found last, as changes send their updates in the order they were made.
    next: usize,
    /// The block now telling its neighbours, where the place of the update does not show it.
    speaker: Option<Pos>,
    /// The latest step that queued work or updates go back to, which must not be dropped.
    held: Option<u32>,
}

#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct Left {
    ctx: Ctx,
    from: usize,
    speaker: Option<Pos>,
}

#[derive(Clone, Copy)]
pub(crate) enum From {
    /// The sender is at this place or beside it.
    Around(Pos),
    At(Pos),
    /// The update reaches this place alone.
    To(Pos),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    pub tick: u64,
    pub phase: Phase,
    pub pos: Pos,
    /// Such as `repeater[...] -> repeater[...]` or `scheduled tick of observer`.
    pub what: String,
    /// How it was reached from the next step in the list.
    pub via: Via,
    /// For queued work: how the next step reached the block that queued it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Via>,
    /// Why nothing led to it; `None` for a start by its own nature, such as a random tick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// Set when it is not the dimension asked about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<Dimension>,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let p = self.pos;
        write!(f, "tick {} {} at {} {} {}", self.tick, self.phase.name(), p.x, p.y, p.z)?;
        if let Some(d) = self.dimension {
            write!(f, " in {}", d.id())?;
        }
        write!(f, ": {}", self.what)
    }
}

impl Start {
    /// `after` is how what queued the step was linked.
    pub fn of(via: Via, after: Option<Via>, phase: Phase) -> Option<Start> {
        match via {
            Via::Random | Via::Weather | Via::Player | Via::Command | Via::Work => None,
            Via::Action => Some(Start::Outside),
            Via::Game => Some(Start::Game),
            Via::Direct => Some(Start::Before),
            // Updates do not wait, so they come from what is being done.
            Via::Neighbor | Via::Shape if phase == Phase::Action => Some(Start::Outside),
            Via::Neighbor | Via::Shape => Some(Start::Game),
            _ => after.map_or(Some(Start::Before), |a| Start::of(a, None, phase)),
        }
    }
}

impl Sim {
    /// Off by default, as it keeps a record of every step.
    pub fn trace_causes(&mut self, on: bool) {
        self.tracing = on;
        if !on {
            self.forget_causes(0);
        }
    }

    /// Recording causes must not draw from these generators.
    #[doc(hidden)]
    pub fn draws_for_tests(&self) -> String {
        format!("{:?} {:?} {:?}", self.random, self.tick_positions, self.entity_seeds)
    }

    pub fn causes_kept(&self) -> usize {
        self.nodes.len()
    }

    /// Chains then end at the oldest step kept.
    pub fn forget_causes(&mut self, keep: usize) {
        let gone = self.nodes.len().saturating_sub(keep);
        self.nodes.drain(..gone);
        // Steps keep their numbers, so a cause that is gone is not taken for another.
        self.forgotten += gone as u32;
    }

    pub(crate) fn node(&mut self, parent: Option<u32>, via: Via, pos: Pos, what: What) -> Option<u32> {
        if !self.tracing {
            return None;
        }
        let tick = if self.phase == Phase::Action { self.ran } else { self.ran + 1 };
        let (phase, dimension) = (self.phase, self.dimension());
        self.nodes.push(Node { parent, via, after: None, tick, phase, dimension, pos, what });
        Some(self.forgotten + self.nodes.len() as u32 - 1)
    }

    pub(crate) fn queued_node(&mut self, cause: Ctx, via: Via, pos: Pos, what: What) -> Option<u32> {
        let id = self.node(cause.0, via, pos, what)?;
        if cause.0.is_none() || cause.1 != Via::Direct {
            self.nodes.last_mut()?.after = Some(cause.1);
        }
        Some(id)
    }

    pub(crate) fn change_node(&mut self, pos: Pos, from: StateId, to: StateId) -> Option<u32> {
        let (parent, via) = self.ctx;
        self.node(parent, via, pos, What::Changed { from, to })
    }

    pub(crate) fn enter(&mut self, ctx: Ctx) -> Left {
        if !self.tracing {
            return Left { ctx: self.ctx, from: 0, speaker: None };
        }
        let made = &mut self.made;
        let left = Left { ctx: self.ctx, from: made.from, speaker: made.speaker.take() };
        made.from = made.list.len();
        self.ctx = ctx;
        left
    }

    pub(crate) fn leave(&mut self, left: Left) {
        if !self.tracing {
            return;
        }
        self.made.list.truncate(self.made.from);
        (self.ctx, self.made.from, self.made.speaker) = (left.ctx, left.from, left.speaker);
    }

    /// For queued work; it keeps the current step from being dropped.
    pub(crate) fn cause(&mut self) -> Ctx {
        if !self.tracing {
            return UNKNOWN;
        }
        self.made.held = self.made.held.max(self.ctx.0);
        match self.ctx {
            // Nothing recorded led to this update, so queued work keeps when it came.
            (None, Via::Neighbor | Via::Shape) if self.phase == Phase::Action => (None, Via::Action),
            (None, Via::Neighbor | Via::Shape) => (None, Via::Game),
            ctx => ctx,
        }
    }

    pub(crate) fn made(&mut self, pos: Pos, id: Option<u32>) {
        if let Some(id) = id {
            let d = self.dimension();
            self.made.list.push((d, pos, id));
        }
    }

    /// The block at `pos` sends the updates made in `f`.
    pub(crate) fn speaking<R>(&mut self, pos: Pos, f: impl FnOnce(&mut Sim) -> R) -> R {
        if !self.tracing {
            return f(self);
        }
        let before = self.made.speaker.replace(pos);
        let out = f(self);
        self.made.speaker = before;
        out
    }

    /// The change that sent the update when the current step made it, otherwise the current step.
    /// With several candidates it is the step, so that no wrong block is named.
    pub(crate) fn sender(&mut self, update: From) -> Ctx {
        let (here, from) = (self.dimension(), self.made.from);
        if self.made.list.len() > from {
            let made = &self.made.list[from..];
            let looked = made.len().saturating_sub(LOOKED_AT);
            let at = |p: Pos| {
                let is = |m: &(Dimension, Pos, u32)| (m.0, m.1) == (here, p);
                let next = self.made.next.wrapping_sub(from);
                (looked..made.len()).rev().chain(Some(next)).find(|&i| made.get(i).is_some_and(is))
            };
            let beside = |p: Pos| {
                let mut near = (looked..made.len()).rev().filter(|&i| made[i].0 == here && beside(made[i].1, p));
                let first = near.next()?;
                near.all(|i| made[i].1 == made[first].1).then_some(first)
            };
            let found = match (self.made.speaker, update) {
                (Some(p), _) | (None, From::At(p)) => at(p),
                (None, From::Around(p) | From::To(p)) => at(p).or_else(|| beside(p)),
            };
            if let Some(i) = found {
                let id = made[i].2;
                self.made.next = from + i + 1;
                return (Some(id), Via::Direct);
            }
        }
        self.cause()
    }

    pub(crate) fn sent_by(&mut self, pos: Pos) -> Option<u32> {
        if self.tracing { self.sender(From::At(pos)).0 } else { None }
    }

    /// The step is only kept when something came of it.
    pub(crate) fn as_step(&mut self, cause: Ctx, via: Via, pos: Pos, what: What, f: impl FnOnce(&mut Sim)) {
        let id = self.queued_node(cause, via, pos, what);
        let left = self.enter((id, Via::Direct));
        f(self);
        self.leave(left);
        self.drop_unused(id);
    }

    pub(crate) fn drop_unused(&mut self, id: Option<u32>) {
        let last = (self.forgotten + self.nodes.len() as u32).checked_sub(1);
        if id.is_some() && id == last && self.made.held < id {
            self.nodes.pop();
        }
    }

    pub(crate) fn as_work(&mut self, name: &'static str, f: impl FnOnce(&mut Sim)) {
        self.as_step(UNKNOWN, Via::Work, Pos::default(), What::Work { name }, f);
    }

    pub(crate) fn as_command<R>(
        &mut self,
        pos: Pos,
        text: impl FnOnce() -> String,
        f: impl FnOnce(&mut Sim) -> R,
    ) -> R {
        if !self.tracing {
            return f(self);
        }
        let cause = self.cause();
        let id = self.queued_node(cause, Via::Command, pos, What::Command { text: text().into() });
        let left = self.enter((id, Via::Direct));
        let out = f(self);
        self.leave(left);
        self.drop_unused(id);
        out
    }

    /// Lasts until [`Sim::end_action`] or the next tick.
    pub fn begin_action(&mut self, player: Option<(Pos, &str)>) {
        self.end_action();
        if let Some((pos, did)) = player {
            let id = self.node(None, Via::Player, pos, What::Player { did: did.into() });
            if id.is_some() {
                self.ctx = (id, Via::Direct);
            }
        }
    }

    pub fn end_action(&mut self) {
        let id = self.ctx.0;
        self.idle(Via::Action);
        self.drop_unused(id);
    }

    pub(crate) fn idle(&mut self, via: Via) {
        self.made.list.clear();
        (self.made.from, self.made.next, self.made.speaker) = (0, 0, None);
        self.ctx = (None, via);
    }

    /// From the step back to where the chain started.
    pub fn why(&self, id: u32) -> Vec<Step> {
        self.why_upto(id, usize::MAX)
    }

    /// Stops after `max` steps, as a clock's chain reaches back through every cycle.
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
            What::Player { did } => Happening::Player { did },
            What::Command { text } => Happening::Command { text },
            What::Work { name } => Happening::Work { name },
        };
        let start = match n.parent {
            Some(p) => (p < self.forgotten).then_some(Start::Forgotten),
            None => Start::of(n.via, n.after, n.phase),
        };
        Step {
            tick: n.tick,
            phase: n.phase,
            pos: n.pos,
            what: what.to_string(),
            via: n.via,
            after: n.after.filter(|_| n.parent.is_some()),
            start,
            dimension: (n.dimension != self.dimension()).then_some(n.dimension),
        }
    }

    pub(crate) fn as_start(&mut self, via: Via, pos: Pos, what: What, f: impl FnOnce(&mut Sim)) {
        self.as_step(UNKNOWN, via, pos, what, f);
    }

    /// `tick` limits the search to changes at or before it.
    pub fn why_changed(&self, pos: Pos, tick: Option<u64>) -> Option<Vec<Step>> {
        let here = self.dimension();
        let i = self.nodes.iter().rposition(|n| {
            n.pos == pos
                && n.dimension == here
                && matches!(n.what, What::Changed { .. })
                && tick.is_none_or(|t| n.tick <= t)
        })?;
        Some(self.why(self.forgotten + i as u32))
    }
}

fn beside(a: Pos, b: Pos) -> bool {
    a.x.abs_diff(b.x) + a.y.abs_diff(b.y) + a.z.abs_diff(b.z) == 1
}

/// The latest step comes first; a chain that was cut says so in its last line.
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
                Via::Action | Via::Random | Via::Weather | Via::Game | Via::Work => String::new(),
                Via::Direct => ", done by".to_string(),
                Via::Neighbor => ", on a neighbour update from".to_string(),
                Via::Shape => ", on a shape update from".to_string(),
                Via::Scheduled => format!(", scheduled{on}"),
                Via::Queued => format!(", queued{on}"),
                Via::BlockEntity => format!(", a block entity made{on}"),
                Via::Entity => format!(", an entity made{on}"),
                Via::Player => format!(", done{on}"),
                Via::Command => format!(", run{on}"),
            };
            out.push_str(&how);
        } else {
            out.push_str(match s.start {
                Some(Start::Outside) => " (from an action or the setup)",
                Some(Start::Game) => " (from the game's own tick, in no block's or entity's work)",
                Some(Start::Before) => {
                    " (what led to it came before causes were recorded, or before a restart or its chunk was loaded)"
                }
                Some(Start::Forgotten) => " (what led to it was recorded, but thrown away to save memory)",
                None if matches!(s.via, Via::Random | Via::Weather | Via::Player | Via::Command | Via::Work) => "",
                None => " (it goes further back than is shown)",
            });
        }
        out.push('\n');
    }
    out
}

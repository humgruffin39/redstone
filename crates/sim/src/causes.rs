//! Why something happened: every change, scheduled tick, block event and block entity tick is
//! linked to what led to it, so a change can be traced back through the updates that caused it to
//! the action or the block that started the chain.

use crate::{Dimension, Phase, Sim};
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
    /// Something a player did.
    Player,
    /// A command or function the step before ran, or one sent from outside.
    Command,
    /// Done by the game in its tick, but in no step that is told: the start of a chain.
    Game,
    /// A part of the tick that belongs to no block or entity, such as raids: the start of a chain.
    Work,
}

/// Where a chain starts, when its first step does not say so itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// An action or the setup.
    Outside,
    /// The game's tick, in no step that is told.
    Game,
    /// Something before causes were recorded, or before a restart or a chunk's loading.
    Before,
    /// A step that was let go of.
    Forgotten,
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
    /// A part of the tick, such as `raids`.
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

/// The current cause: the step that work now being done belongs to, and how new work links to it.
///
/// Without a step the link says why there is none: [`Via::Action`] and [`Via::Game`] for what
/// began there, and [`Via::Direct`] for what was not recorded.
pub(crate) type Ctx = (Option<u32>, Via);

/// The cause of what was there before causes were recorded, or was read from what was saved.
pub(crate) const UNKNOWN: Ctx = (None, Via::Direct);

/// How many of a step's latest changes are looked through for the one that sends an update.
const LOOKED_AT: usize = 512;

/// The block changes the current step has made itself. A block often changes first and tells its
/// neighbours after, when that change is over; its updates are linked to the change through this.
#[derive(Clone, Debug, Default)]
pub(crate) struct Made {
    /// Those of the steps being worked on, the innermost step's last.
    list: Vec<(Dimension, Pos, u32)>,
    /// Where the current step's begin.
    from: usize,
    /// One past the last one found, as a long list is told in the order it was made.
    next: usize,
    /// The block now telling its neighbours, where the place of the update does not show it.
    speaker: Option<Pos>,
    /// The latest step that queued work or updates go back to.
    held: Option<u32>,
}

/// What [`Sim::enter`] leaves and [`Sim::leave`] goes back to.
#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct Left {
    ctx: Ctx,
    from: usize,
    speaker: Option<Pos>,
}

/// Where an update comes from, as far as the update tells.
#[derive(Clone, Copy)]
pub(crate) enum From {
    /// Around this place: the block that sends it, or one beside that.
    Around(Pos),
    /// From this place.
    At(Pos),
    /// To this place alone.
    To(Pos),
}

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
    /// Why nothing led to it, unless it is a start by its own nature such as a random tick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// The dimension it was in, when that is not the one asked about.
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
    /// Why a step reached by `via` in `phase` has none before it; `after` is how what queued it was
    /// linked.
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
    /// Starts linking causes; off until asked for, as it keeps a record of every step.
    pub fn trace_causes(&mut self, on: bool) {
        self.tracing = on;
        if !on {
            self.forget_causes(0);
        }
    }

    /// The state of the level's generators, which recording causes must not draw from.
    #[doc(hidden)]
    pub fn draws_for_tests(&self) -> String {
        format!("{:?} {:?} {:?}", self.random, self.tick_positions, self.entity_seeds)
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
        let (phase, dimension) = (self.phase, self.dimension());
        self.nodes.push(Node { parent, via, after: None, tick, phase, dimension, pos, what });
        Some(self.forgotten + self.nodes.len() as u32 - 1)
    }

    /// Adds a step for queued work (a tick, event or block entity tick) when it runs.
    pub(crate) fn queued_node(&mut self, cause: Ctx, via: Via, pos: Pos, what: What) -> Option<u32> {
        let id = self.node(cause.0, via, pos, what)?;
        if cause.0.is_none() || cause.1 != Via::Direct {
            self.nodes.last_mut()?.after = Some(cause.1);
        }
        Some(id)
    }

    /// A change made in the current context.
    pub(crate) fn change_node(&mut self, pos: Pos, from: StateId, to: StateId) -> Option<u32> {
        let (parent, via) = self.ctx;
        self.node(parent, via, pos, What::Changed { from, to })
    }

    /// Makes `ctx` current and returns what [`Sim::leave`] needs to go back.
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

    /// The current cause, for work that waits.
    pub(crate) fn cause(&mut self) -> Ctx {
        if !self.tracing {
            return UNKNOWN;
        }
        self.made.held = self.made.held.max(self.ctx.0);
        match self.ctx {
            // An update nothing recorded led to: what waits has to keep when that was.
            (None, Via::Neighbor | Via::Shape) if self.phase == Phase::Action => (None, Via::Action),
            (None, Via::Neighbor | Via::Shape) => (None, Via::Game),
            ctx => ctx,
        }
    }

    /// Notes that the current step made change `id` itself.
    pub(crate) fn made(&mut self, pos: Pos, id: Option<u32>) {
        if let Some(id) = id {
            let d = self.dimension();
            self.made.list.push((d, pos, id));
        }
    }

    /// Runs `f`, in which the block at `pos` tells its neighbours something.
    pub(crate) fn speaking<R>(&mut self, pos: Pos, f: impl FnOnce(&mut Sim) -> R) -> R {
        if !self.tracing {
            return f(self);
        }
        let before = self.made.speaker.replace(pos);
        let out = f(self);
        self.made.speaker = before;
        out
    }

    /// The cause of an update: the change of the block that sends it, when the current step made
    /// that change, and the current step otherwise. With several changes that may be the
    /// sender's it is the step that made them, so that no wrong block is named.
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

    /// The step an update sent at once by the block at `pos` goes back to.
    pub(crate) fn sent_by(&mut self, pos: Pos) -> Option<u32> {
        if self.tracing { self.sender(From::At(pos)).0 } else { None }
    }

    /// Runs `f` as the work of a step that is only kept when something came of it.
    pub(crate) fn as_step(&mut self, cause: Ctx, via: Via, pos: Pos, what: What, f: impl FnOnce(&mut Sim)) {
        let id = self.queued_node(cause, via, pos, what);
        let left = self.enter((id, Via::Direct));
        f(self);
        self.leave(left);
        self.drop_unused(id);
    }

    /// Takes back step `id` if it is the last one and nothing goes back to it.
    pub(crate) fn drop_unused(&mut self, id: Option<u32>) {
        let last = (self.forgotten + self.nodes.len() as u32).checked_sub(1);
        if id.is_some() && id == last && self.made.held < id {
            self.nodes.pop();
        }
    }

    /// Runs `f` as a part of the tick that belongs to no block or entity.
    pub(crate) fn as_work(&mut self, name: &'static str, f: impl FnOnce(&mut Sim)) {
        self.as_step(UNKNOWN, Via::Work, Pos::default(), What::Work { name }, f);
    }

    /// Runs `f` as a command or function, as part of what runs it.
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

    /// Begins something done from outside: what a player `did` at `pos`, or an action that is not
    /// told further. It lasts until [`Sim::end_action`] or the next tick.
    pub fn begin_action(&mut self, player: Option<(Pos, &str)>) {
        self.end_action();
        if let Some((pos, did)) = player {
            let id = self.node(None, Via::Player, pos, What::Player { did: did.into() });
            if id.is_some() {
                self.ctx = (id, Via::Direct);
            }
        }
    }

    /// Ends what [`Sim::begin_action`] began.
    pub fn end_action(&mut self) {
        let id = self.ctx.0;
        self.idle(Via::Action);
        self.drop_unused(id);
    }

    /// Nothing is being worked on; what is done now begins as `via` says.
    pub(crate) fn idle(&mut self, via: Via) {
        self.made.list.clear();
        (self.made.from, self.made.next, self.made.speaker) = (0, 0, None);
        self.ctx = (None, via);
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

    /// Runs `f` as the work of a step nothing led to, such as a random tick.
    pub(crate) fn as_start(&mut self, via: Via, pos: Pos, what: What, f: impl FnOnce(&mut Sim)) {
        self.as_step(UNKNOWN, via, pos, what, f);
    }

    /// Why the block at `pos` of this dimension last changed, at or before game tick `tick` (any time if `None`).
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

/// Writes a chain from [`Sim::why`] as lines a person or agent can read, latest first. A chain
/// that was cut before its start says so in its last line.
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

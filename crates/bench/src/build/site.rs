//! A build going up: the simulator, the person building in it, and what has been put where.

use super::hand::{self, Access, Aim, Hand};
use super::{Act, Options, Step, Trouble, TroubleKind};
use crate::NOON;
use rdk_core::data::{GameData, StateId, flags};
use rdk_core::nbt::Nbt;
use rdk_core::role::{self, Role};
use rdk_core::{Area, BlockState, Dir, Pos, Volume};
use rdk_schematic::compare::{Fault, Held, compare_states, held, items};
use rdk_schematic::materials::{Recipe, recipe};
use rdk_sim::blocks::Kind;
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, Phase, PlayerOptions, PlayerPose, Rules, Sim, Slot, UseResult};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// `DetectorRailBlock` and `BasePressurePlateBlock` look for what weighs on them every 20 ticks.
const WEIGHED: u64 = 20;
/// Ticks between two clicks of a person who does not hurry: the client's own delay.
pub(super) const PACE: u64 = 4;
/// How long nothing has to change, once fluids flow, for them to have come to rest: lava in the
/// overworld takes 30 ticks a block.
const STILL: u64 = 35;

/// The design, looked up by place.
pub(super) struct Goal {
    pub data: Arc<GameData>,
    pub design: Volume,
    pub states: BTreeMap<Pos, StateId>,
    pub recipes: HashMap<Pos, Recipe>,
    /// The places that never rest in the finished machine, such as a clock's.
    pub restless: HashSet<Pos>,
    /// The places where blocks change time and again as the finished machine runs by itself, too
    /// slowly to call restless, and the containers whose items go round then.
    pub runs: HashSet<Pos>,
    pub churn: HashSet<Pos>,
    /// The height a person walks at around the build.
    pub floor: i32,
    /// The world before anything is built, and where a person can stand in it.
    pub ground: Sim,
    pub around: Access,
}

impl Goal {
    pub fn state(&self, p: Pos) -> Option<StateId> {
        self.states.get(&p).copied()
    }

    pub fn is(&self, s: StateId) -> BlockState {
        self.data.to_state(s)
    }

    /// How full the design has the composter at `p`, if there is one with anything in it.
    fn compost(&self, p: Pos) -> Option<u32> {
        let s = self.state(p).filter(|s| self.data.block_of(*s).id == "minecraft:composter")?;
        self.data.get(s, "level")?.parse().ok().filter(|l| *l > 0)
    }

    /// Whether `now` is the end of a plant that turns into what the design has at `p` once more of it
    /// stands on it, as kelp does.
    fn grows_on(&self, p: Pos, now: &BlockState) -> bool {
        let first = self.recipes.get(&p).and_then(|r| r.first.as_ref());
        self.state(p).is_some_and(|s| self.data.block_of(s).id.ends_with("_plant"))
            && first.is_some_and(|f| f.name == now.name)
    }

    /// Whether the bamboo at `p` is the lowest of its stalk, which goes in as a sapling and turns into
    /// bamboo once there is more on it (`BambooStalkBlock.getStateForPlacement`).
    fn sprouts(&self, p: Pos) -> bool {
        is_lowest_bamboo(&self.data, &self.states, p)
    }

    /// Whether what stands at `p` can only be put where there is water beside or under it.
    pub fn drinks(&self, p: Pos) -> bool {
        self.state(p)
            .is_some_and(|s| matches!(self.data.block_of(s).id.as_str(), "minecraft:sugar_cane" | "minecraft:lily_pad"))
    }

    /// Where the water is that the plant at `p` needs (`SugarCaneBlock.canSurvive`).
    pub fn drinks_from(&self, p: Pos) -> Vec<Pos> {
        if self.state(p).is_some_and(|s| self.is(s).is("lily_pad")) {
            return vec![p.below()];
        }
        let mut soil = p.below();
        while self.drinks(soil) {
            soil = soil.below();
        }
        [Dir::North, Dir::East, Dir::South, Dir::West].map(|d| soil.offset(d)).to_vec()
    }

    /// The places the fluid of the source at `p` fills in the design, its own first.
    pub fn flow(&self, p: Pos) -> BTreeSet<Pos> {
        let mut out = BTreeSet::from([p]);
        let mut queue = vec![p];
        while let Some(q) = queue.pop() {
            for d in [Dir::Down, Dir::North, Dir::East, Dir::South, Dir::West] {
                let r = q.offset(d);
                let runs = self.design.try_get(r).is_some_and(|s| s.is("water") || s.is("lava"));
                if runs && self.state(r).is_none() && out.insert(r) {
                    queue.push(r);
                }
            }
        }
        out
    }

    /// Whether the hopper at `p` is not held by power in the design.
    pub fn pushes(&self, p: Pos) -> bool {
        self.state(p).is_some_and(|s| self.data.get(s, "enabled") != Some("false"))
    }

    /// Whether the block at `p` has to go into water that is there already: a click with a bucket
    /// opens a chest or a trapdoor instead, and kelp grows in water only.
    pub fn wet_first(&self, p: Pos) -> bool {
        let Some(s) = self.state(p).filter(|_| self.recipes[&p].water && self.recipes[&p].item.is_some()) else {
            return false;
        };
        let id = self.data.block_of(s).id.trim_start_matches("minecraft:");
        matches!(id, "kelp" | "kelp_plant" | "seagrass") || self.ground.state_answers_clicks(s)
    }

    /// What of `now` is not as designed at `p`, power and the like aside.
    pub fn fault(&self, p: Pos, now: StateId) -> Option<(Fault, String)> {
        let want = self.state(p).map_or_else(BlockState::air, |s| self.is(s));
        if self.sprouts(p) && self.is(now).is("bamboo_sapling") {
            return None;
        }
        compare_states(&want, &self.is(now)).filter(|f| f.0 != Fault::Passing)
    }
}

/// An empty world with ground under the design, at noon, where nothing happens by chance.
pub(super) fn empty(data: &Arc<GameData>, area: Area, opts: &Options) -> Sim {
    let mut rules = Rules::detect(data);
    rules.random_tick_speed = 0;
    rules.advance_time = false;
    rules.advance_weather = false;
    let mut sim = Sim::new(data.clone(), rules);
    sim.start_at(crate::TIME_PERIOD, NOON);
    if let Some(id) = opts.ground.as_ref().and_then(|g| data.id_of(&BlockState::parse(g).ok()?).ok()) {
        let a = area.grow(GROUND);
        let low = Pos::new(a.min.x, area.min.y - DEEP, a.min.z);
        for p in Area::new(low, Pos::new(a.max.x, area.min.y - 1, a.max.z)).iter() {
            sim.put(p, id);
        }
    }
    sim.watch(vec![area.grow(GROUND)]);
    sim
}

/// How far the ground reaches beyond the design; pushed blocks and water stay on it.
const GROUND: i32 = 9;
/// How thick the ground is.
const DEEP: i32 = 3;

/// One thing to do: usually a block to put.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(super) struct Task {
    pub kind: TaskKind,
    pub at: Pos,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(super) enum TaskKind {
    Block,
    /// Water or lava poured from a bucket.
    Fluid,
    /// Items put into a container, or other data a block entity keeps.
    Fill,
    /// A lever that is on in the design.
    Switch,
}

/// Why a block that hangs in the air cannot be put.
pub(super) const NOTHING_NEAR: &str = "there is no block to click it against";

/// Why something cannot be done now.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Fail {
    /// There is nothing to click, no place to stand or no line of sight.
    NoHand(String),
    /// The click did something else.
    Refused(String),
    /// It hangs on a block that is not there yet and falls with the helper that stood in for it.
    Hangs,
}

impl Fail {
    pub fn why(&self) -> &str {
        match self {
            Fail::NoHand(s) | Fail::Refused(s) => s,
            Fail::Hangs => "the block it hangs on is not there",
        }
    }
}

pub(super) struct Site {
    pub sim: Sim,
    pub player: u64,
    pub feet: [f64; 3],
    pub goal: Rc<Goal>,
    pub access: Access,
    /// Where the design's blocks have been put.
    pub done: HashSet<Pos>,
    pub filled: HashSet<Pos>,
    /// Blocks standing in for a moment, to click against.
    pub helpers: HashSet<Pos>,
    /// Which of the design's entities a replay has put.
    brought: HashSet<usize>,
    /// A bucket has been emptied since the world last rested.
    poured: bool,
    settle: u64,
}

/// What a site was before something was tried on it.
pub(super) struct Before {
    sim: Sim,
    access: Access,
    feet: [f64; 3],
    done: HashSet<Pos>,
    filled: HashSet<Pos>,
    helpers: HashSet<Pos>,
}

fn flat(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

impl Site {
    pub fn new(goal: Rc<Goal>, opts: &Options) -> Site {
        let area = goal.design.area;
        let mut sim = goal.ground.clone();
        let feet = flat(Pos::new(area.min.x - 2, goal.floor, area.min.z - 2));
        let player = sim.add_player(feet, &PlayerOptions::default());
        let access = goal.around.clone();
        let none = HashSet::new;
        Site {
            sim,
            player,
            feet,
            goal,
            access,
            done: none(),
            filled: none(),
            helpers: none(),
            brought: HashSet::new(),
            poured: false,
            settle: opts.settle.into(),
        }
    }

    pub fn save(&self) -> Before {
        Before {
            sim: self.sim.clone(),
            access: self.access.clone(),
            feet: self.feet,
            done: self.done.clone(),
            filled: self.filled.clone(),
            helpers: self.helpers.clone(),
        }
    }

    pub fn restore(&mut self, b: Before) {
        (self.sim, self.access, self.feet) = (b.sim, b.access, b.feet);
        (self.done, self.filled, self.helpers) = (b.done, b.filled, b.helpers);
        self.poured = false;
    }

    /// Everything there is to do for the design, blocks first.
    pub fn tasks(goal: &Goal) -> Vec<Task> {
        let mut out = Vec::new();
        for (&at, &s) in &goal.states {
            let r = &goal.recipes[&at];
            let mut add = |kind| out.push(Task { kind, at });
            let lava = goal.data.block_of(s).id == "minecraft:lava";
            if (r.item.is_some() || !r.then.is_empty()) && !lava {
                add(TaskKind::Block);
            }
            if (r.water || lava) && !goal.wet_first(at) {
                add(TaskKind::Fluid);
            }
            if goal.design.block_entities.get(&at).is_some_and(holds_something) || goal.compost(at).is_some() {
                add(TaskKind::Fill);
            }
            if goal.data.block_of(s).is_a("LeverBlock") && goal.data.get(s, "powered") == Some("true") {
                add(TaskKind::Switch);
            }
        }
        out.sort();
        out
    }

    /// Whether the block at `at` comes with another one, as the upper half of a door does.
    fn comes_with(&self, at: Pos) -> Option<Pos> {
        let s = self.goal.state(at)?;
        let get = |k| self.goal.data.get(s, k);
        if get("half") == Some("upper") {
            return Some(at.below());
        }
        if get("part") == Some("head") {
            return Some(at.offset(Dir::parse(get("facing")?)?.opposite()));
        }
        None
    }

    /// Whether what belongs at `p` has been put there.
    pub fn is_done(&self, p: Pos) -> bool {
        self.done.contains(&p) || self.comes_with(p).is_some_and(|q| self.done.contains(&q))
    }

    /// Does `task`; what it did is in the steps, and the world has not yet run on.
    pub fn attempt(&mut self, task: Task) -> Result<Vec<Step>, Fail> {
        match task.kind {
            TaskKind::Block => self.block(task.at),
            TaskKind::Fluid => self.pour(task.at),
            TaskKind::Fill => self.fill(task.at),
            TaskKind::Switch => {
                let hand = self.reach(task.at, &Dir::ALL, None)?;
                self.click(&hand, None)?;
                let on = self.goal.data.get(self.sim.get(task.at), "powered") == Some("true");
                let step = self.step(task.at, Act::Use { item: None, times: 1 }, Some(hand));
                if on { Ok(vec![step]) } else { Err(Fail::Refused("the lever does not turn on".into())) }
            }
        }
    }

    fn step(&self, at: Pos, act: Act, hand: Option<Hand>) -> Step {
        let makes = self.goal.is(self.sim.get(at)).to_string();
        Step { at, act, hand, makes, helper: false, note: None }
    }

    /// Does again a step that was written down, exactly as it says.
    pub fn redo(&mut self, step: &Step) -> Result<(), Fail> {
        match &step.act {
            Act::Fill { .. } => {
                self.fill(step.at)?;
            }
            Act::Remove => {
                self.sim.mine(step.at);
                self.sim.take_dropped();
                self.helpers.remove(&step.at);
                self.done.remove(&step.at);
            }
            Act::Place { item } | Act::Pour { item } => {
                let Some(hand) = &step.hand else { return Err(Fail::Refused("the step has no click".into())) };
                self.click(hand, Some(item))?;
                self.poured |= matches!(step.act, Act::Pour { .. });
                if step.helper {
                    self.helpers.insert(step.at);
                } else {
                    self.done.insert(step.at);
                }
            }
            Act::Use { item, times } => {
                let Some(hand) = &step.hand else { return Err(Fail::Refused("the step has no click".into())) };
                for i in 0..*times {
                    if i > 0 {
                        self.sim.run(PACE);
                    }
                    self.click(hand, item.as_deref())?;
                }
                self.done.insert(step.at);
            }
            Act::Entity { id } => {
                let goal = self.goal.clone();
                let mut all = goal.design.entities.iter().enumerate();
                let next = all.find(|(i, e)| !self.brought.contains(i) && e.id == *id && cell_of(e.pos) == step.at);
                if let Some((i, e)) = next {
                    self.brought.insert(i);
                    load_entity(&mut self.sim, e);
                }
            }
        }
        let now = self.goal.is(self.sim.get(step.at));
        self.access.refresh(&self.sim, [step.at]);
        // Power may come a tick sooner or later.
        let planned = BlockState::parse(&step.makes).map_err(|e| Fail::Refused(e.to_string()))?;
        if compare_states(&planned, &now).is_some_and(|f| f.0 != Fault::Passing) {
            return Err(Fail::Refused(format!("it gives {now} this time, not {}", step.makes)));
        }
        Ok(())
    }

    // Hands.

    /// Goes to where `hand` says, holds `item`, looks and clicks.
    fn click(&mut self, hand: &Hand, item: Option<&str>) -> Result<(), Fail> {
        self.feet = hand.feet;
        self.sim.move_player(self.player, hand.feet);
        self.sim.set_player_rotation(self.player, hand.yaw, hand.pitch);
        if let Some(p) = self.sim.player_by_id_mut(self.player) {
            p.crouching = hand.sneak;
            p.pose = if hand.sneak { PlayerPose::Crouching } else { PlayerPose::Standing };
        }
        let stack = item.map(|i| self.sim.held(i)).map(|s| Stack { count: s.max.max(1), ..s });
        self.sim.set_player_inventory_slot(self.player, 0, stack);
        let bucket = item.is_some_and(|i| i.ends_with("water_bucket") || i.ends_with("lava_bucket"));
        let used = self.sim.player_use_item_on(self.player, Slot::MainHand, hand.block, hand.face, hand.hit);
        let used = if used == UseResult::Pass && bucket {
            self.sim.player_use_item(self.player, Slot::MainHand)
        } else {
            used
        };
        self.sim.set_player_inventory_slot(self.player, 0, None);
        if used.consumes_action() { Ok(()) } else { Err(Fail::Refused("the click does nothing".into())) }
    }

    /// A click on the block at `at` itself.
    fn reach(&self, at: Pos, faces: &[Dir], item: Option<&str>) -> Result<Hand, Fail> {
        hand::find(&self.sim, &self.access, self.feet, &Aim::Use { at, faces, item })
            .ok_or_else(|| Fail::NoHand("no place to stand from which it can be seen and reached".into()))
    }

    /// Puts the item for `block` at `at` with a click that gives a state that `fits`, and takes what
    /// its neighbours then make of it when that is one to `accept`.
    fn put(
        &mut self,
        at: Pos,
        block: u32,
        item: &str,
        fits: &dyn Fn(StateId) -> bool,
        accept: &dyn Fn(StateId) -> bool,
    ) -> Result<Hand, Fail> {
        let aim = Aim::Place { at, block, item, fits };
        let Some(hand) = hand::find(&self.sim, &self.access, self.feet, &aim) else {
            return Err(Fail::NoHand(self.why_no_hand(at, block, item)));
        };
        self.click(&hand, Some(item))?;
        if !accept(self.sim.get(at)) {
            let now = self.goal.is(self.sim.get(at));
            return Err(Fail::Refused(format!("the click gives {now}")));
        }
        Ok(hand)
    }

    /// What keeps the item for `block` from being put at `at`.
    fn why_no_hand(&self, at: Pos, block: u32, item: &str) -> String {
        if Dir::ALL.iter().all(|d| self.is_free(at.offset(*d))) && self.is_free(at) {
            return NOTHING_NEAR.into();
        }
        let any = Aim::Place { at, block, item, fits: &|_| true };
        if hand::find(&self.sim, &self.access, self.feet, &any).is_some() {
            return "it can be put there, but from no place that can be stood at does it turn the right way".into();
        }
        "no place to stand from which a click puts it there".into()
    }

    /// Whether nothing solid is at `p`.
    pub fn is_free(&self, p: Pos) -> bool {
        let s = self.sim.get(p);
        self.goal.data.state(s).has(flags::AIR) || self.sim.kind(s) == Kind::Liquid
    }

    /// Puts the block of the design at `at` and sets it as designed.
    fn block(&mut self, at: Pos) -> Result<Vec<Step>, Fail> {
        let goal = self.goal.clone();
        let data = &goal.data;
        let r = &goal.recipes[&at];
        let want = goal.state(at).expect("a task is for a block");
        let mut steps = Vec::new();
        if goal.wet_first(at) {
            steps.extend(self.pour(at)?);
            // The water does not spread before the block is in it.
            self.sim.run(PACE);
        }
        if let Some((item, count)) = &r.item {
            let first = r.first.as_ref().and_then(|f| data.id_of(f).ok()).unwrap_or(want);
            // Bamboo turns into a sapling by itself where it is the first.
            let block = data.state(if goal.sprouts(at) { want } else { first }).block;
            for i in 0..*count {
                if i > 0 {
                    self.sim.run(PACE);
                }
                let before = self.sim.get(at);
                let last = i + 1 == *count;
                let strict = |s: StateId| s != before && fits(data, first, s, last, false);
                let loose = |s: StateId| s != before && fits(data, first, s, last, true);
                // A chest whose other half is still to come is single for now.
                let hand = match self.put(at, block, item, &strict, &loose) {
                    Err(Fail::NoHand(_)) => self.put(at, block, item, &loose, &loose)?,
                    other => other?,
                };
                steps.push(self.step(at, Act::Place { item: item.clone() }, Some(hand)));
            }
        }
        for (item, times) in &r.then {
            // Fire goes on top of the block under it.
            let on = if r.item.is_none() { at.below() } else { at };
            for _ in 0..*times {
                self.sim.run(PACE);
                let hand = self.reach(on, &[Dir::Up, Dir::North, Dir::East, Dir::South, Dir::West], Some(item))?;
                self.click(&hand, Some(item))?;
                steps.push(self.step(at, Act::Use { item: Some(item.clone()), times: 1 }, Some(hand)));
            }
        }
        steps.extend(self.adjust(at, want)?);
        self.done.insert(at);
        self.access.refresh(&self.sim, [at, at.above()].into_iter().chain(Dir::HORIZONTAL.map(|d| at.offset(d))));
        Ok(steps)
    }

    /// Right-clicks the block with an empty hand until it is set as designed: a repeater's delay.
    fn adjust(&mut self, at: Pos, want: StateId) -> Result<Option<Step>, Fail> {
        let goal = self.goal.clone();
        let adjusts = match self.sim.kind(want) {
            Kind::Repeater
            | Kind::Comparator
            | Kind::NoteBlock
            | Kind::DaylightDetector
            | Kind::Wire
            | Kind::FenceGate => true,
            Kind::Door | Kind::Trapdoor => !goal.data.block_of(want).id.starts_with("minecraft:iron_"),
            _ => false,
        };
        let wrong = |sim: &Sim| matches!(goal.fault(at, sim.get(at)), Some((Fault::Set, _)));
        if !adjusts || !wrong(&self.sim) {
            return Ok(None);
        }
        // A wire that will yet be joined to others is no dot in the design, so this is one alone.
        let hand = self.reach(at, &Dir::ALL, None)?;
        let mut times = 0;
        while wrong(&self.sim) {
            let before = self.sim.get(at);
            if times == 25 {
                return Err(Fail::Refused("clicking it does not set it as designed".into()));
            }
            self.sim.run(PACE);
            self.click(&hand, None)?;
            times += 1;
            if self.sim.get(at) == before {
                return Err(Fail::Refused("clicking it changes nothing".into()));
            }
        }
        Ok(Some(self.step(at, Act::Use { item: None, times }, Some(hand))))
    }

    fn pour(&mut self, at: Pos) -> Result<Vec<Step>, Fail> {
        let lava = self.goal.state(at).is_some_and(|s| self.goal.data.block_of(s).id == "minecraft:lava");
        let item = if lava { "minecraft:lava_bucket" } else { "minecraft:water_bucket" };
        let Some(hand) = hand::find(&self.sim, &self.access, self.feet, &Aim::Pour { at, lava }) else {
            return Err(Fail::NoHand("no place to stand from which a bucket empties into it".into()));
        };
        self.click(&hand, Some(item))?;
        let now = self.sim.get(at);
        let wet =
            self.goal.data.get(now, "waterlogged") == Some("true") || self.goal.data.get(now, "level") == Some("0");
        if !wet {
            let on = self.goal.is(self.sim.get(hand.block));
            let what = format!("the bucket empties elsewhere, used on {} at {}", on.short_name(), hand.block);
            return Err(Fail::Refused(what));
        }
        self.done.insert(at);
        self.poured = true;
        self.access.refresh(&self.sim, [at]);
        Ok(vec![self.step(at, Act::Pour { item: item.into() }, Some(hand))])
    }

    /// Puts the design's items into the block at `at`, slot by slot, and gives it its other data.
    fn fill(&mut self, at: Pos) -> Result<Vec<Step>, Fail> {
        let goal = self.goal.clone();
        if let Some(level) = goal.compost(at) {
            let hand = self.reach(at, &Dir::ALL, None)?;
            // How much it takes is up to chance, one level at a time.
            for l in 1..=level {
                let now = self.sim.get(at);
                self.sim.set(at, goal.data.with(now, "level", &l.to_string()));
            }
            self.filled.insert(at);
            let mut step = self.step(at, Act::Fill { items: Vec::new() }, Some(hand));
            step.note = Some(format!("use what composts on it until it is at level {level}"));
            return Ok(vec![step]);
        }
        let Some(tag) = goal.design.block_entities.get(&at) else { return Ok(Vec::new()) };
        if self.sim.block_entity(at).is_none() {
            return Err(Fail::Refused("nothing is there to fill".into()));
        }
        let hand = self.reach(at, &Dir::ALL, None)?;
        let all = match tag {
            Nbt::Compound(m) => match m.get("Items") {
                Some(Nbt::List(l)) => l.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let churns = goal.churn.contains(&at);
        for n in 1..=all.len().max(1) {
            let mut part = tag.clone();
            if let Nbt::Compound(m) = &mut part
                && !all.is_empty()
            {
                m.insert("Items".into(), Nbt::List(all[..n.min(all.len())].to_vec()));
            }
            // In a clock some items are on their way already, and the others join them.
            if churns
                && let Some(tag) = self.sim.block_entity_data(at)
                && let Nbt::Compound(m) = &mut part
            {
                m.insert("Items".into(), Nbt::List(joined(&tag, &all[n - 1])));
            }
            self.sim.load_block_entity(at, part);
            // A book or a record put in shows on the block.
            let now = self.sim.get(at);
            let full = goal.state(at).map_or(now, |want| with_contents(&goal.data, want, now));
            if n >= all.len() && full != now {
                self.sim.set(at, full);
            }
            self.sim.block_entity_changed(at);
            if n < all.len() {
                self.sim.run(PACE);
            }
        }
        self.filled.insert(at);
        let list: Vec<(i64, String)> = inside(tag).iter().map(|h| (h.slot, h.to_string())).collect();
        let bare = list.is_empty();
        let mut step = self.step(at, Act::Fill { items: list }, Some(hand));
        if churns && goal.pushes(at) && self.complete() {
            step.note = Some("this starts the machine, which then runs by itself".into());
        } else if bare {
            step.note = Some("give it the text or other data the design has".into());
        }
        Ok(vec![step])
    }

    // Helpers.

    /// Does the block at `at` with what it takes: a helper block, a hole in the ground to look up
    /// from, or both.
    pub fn block_somehow(&mut self, at: Pos, item: &str) -> Result<Vec<Step>, Fail> {
        let mut fail = match self.block_with_help(at, item) {
            Err(f) => f,
            did => return did,
        };
        if fail == Fail::Hangs || at.y > self.goal.floor + 1 || self.goal.floor != self.goal.design.area.min.y {
            return Err(fail);
        }
        // The nearest holes first, a few.
        let around = Area::new(at - Pos::new(2, 0, 2), at + Pos::new(2, 0, 2));
        let mut holes: Vec<Pos> = around.iter().map(|p| Pos::new(p.x, self.goal.floor - 1, p.z)).collect();
        holes.retain(|p| {
            (p.x, p.z) != (at.x, at.z) && self.access.open(p.above()) && self.is_free(p.above()) && !self.is_free(*p)
        });
        holes.sort_by_key(|p| (p.x - at.x).abs() + (p.z - at.z).abs());
        for hole in holes.into_iter().take(4) {
            let before = self.save();
            let did = self.dig(hole).and_then(|(mut steps, ground)| {
                steps.extend(self.block(at).or_else(|_| self.block_with_help(at, item))?);
                steps.extend(self.fill_hole(hole, ground)?);
                Ok(steps)
            });
            match did {
                Ok(steps) => return Ok(steps),
                Err(f) => fail = f,
            }
            self.restore(before);
        }
        Err(fail)
    }

    fn dig(&mut self, hole: Pos) -> Result<(Vec<Step>, u32), Fail> {
        let hand = self.reach(hole, &Dir::ALL, None)?;
        let ground = self.goal.data.state(self.sim.get(hole)).block;
        self.sim.mine(hole);
        self.sim.take_dropped();
        self.access.refresh(&self.sim, [hole]);
        let mut step = self.step(hole, Act::Remove, Some(hand));
        step.helper = true;
        step.note = Some("a hole to stand in".into());
        self.sim.run(PACE);
        Ok((vec![step], ground))
    }

    fn fill_hole(&mut self, hole: Pos, ground: u32) -> Result<Vec<Step>, Fail> {
        self.sim.run(PACE);
        let item = self.goal.data.blocks[ground as usize].id.clone();
        let hand = self.put(hole, ground, &item, &|_| true, &|_| true)?;
        self.helpers.insert(hole);
        self.access.refresh(&self.sim, [hole]);
        let mut step = self.step(hole, Act::Place { item }, Some(hand));
        step.helper = true;
        step.note = Some("the hole again".into());
        Ok(vec![step])
    }

    /// Breaks a part that did not come out as designed.
    pub fn take_out(&mut self, at: Pos) -> Step {
        self.sim.run(PACE);
        self.sim.mine(at);
        self.sim.take_dropped();
        self.done.remove(&at);
        self.access.refresh(&self.sim, [at]);
        let mut step = self.step(at, Act::Remove, None);
        step.note = Some("to put it once more, now that its neighbours stand".into());
        step
    }

    /// Does the block at `at` with helper blocks beside it to click against, on the side that takes
    /// the fewest, and takes them away again.
    fn block_with_help(&mut self, at: Pos, item: &str) -> Result<Vec<Step>, Fail> {
        let mut ways: Vec<Vec<Pos>> = Dir::ALL.iter().filter_map(|d| self.way(at, at.offset(*d))).collect();
        ways.sort_by_key(Vec::len);
        let mut fail = Fail::NoHand("no way to put a block next to it".into());
        for way in ways {
            let before = self.save();
            let did = self.help(&way, item).and_then(|mut steps| {
                let helpers = steps.clone();
                steps.extend(self.block(at)?);
                let stood = !self.is_free(at);
                steps.extend(self.unhelp(&helpers));
                // Sand falls whatever stands beside it, and is told of when it does.
                let falls = self.goal.data.block_of(self.goal.state(at).unwrap_or_default()).is_a("FallingBlock");
                if stood && self.is_free(at) && !falls { Err(Fail::Hangs) } else { Ok(steps) }
            });
            match did {
                Ok(steps) => return Ok(steps),
                Err(f) if fail != Fail::Hangs => fail = f,
                Err(_) => {}
            }
            self.restore(before);
        }
        Err(fail)
    }

    /// The shortest row of free places from one that touches something to `to`, beside `at`.
    fn way(&self, at: Pos, to: Pos) -> Option<Vec<Pos>> {
        const LONGEST: i32 = 64;
        let free = |p: Pos| self.is_free(p) && p.y >= self.goal.floor;
        let mut from: HashMap<Pos, Option<Pos>> = HashMap::from([(to, None)]);
        let mut queue = std::collections::VecDeque::from([to]);
        while let Some(p) = queue.pop_front() {
            if !free(p) || p.manhattan(at) > LONGEST {
                continue;
            }
            if Dir::ALL.iter().any(|d| p.offset(*d) != at && !self.is_free(p.offset(*d))) {
                return Some(std::iter::successors(Some(p), |p| from[p]).collect());
            }
            for q in Dir::ALL.map(|d| p.offset(d)) {
                if q != at && !from.contains_key(&q) {
                    from.insert(q, Some(p));
                    queue.push_back(q);
                }
            }
        }
        None
    }

    fn help(&mut self, way: &[Pos], item: &str) -> Result<Vec<Step>, Fail> {
        let block = self.goal.data.block_index(item).ok_or_else(|| Fail::Refused(format!("{item} is no block")))?;
        let mut steps = Vec::new();
        for &p in way {
            let hand = self.put(p, block, item, &|_| true, &|_| true)?;
            self.helpers.insert(p);
            self.access.refresh(&self.sim, [p]);
            let mut step = self.step(p, Act::Place { item: item.into() }, Some(hand));
            step.helper = true;
            steps.push(step);
            self.sim.run(PACE);
        }
        Ok(steps)
    }

    /// Takes the helper blocks away again, the last first.
    fn unhelp(&mut self, steps: &[Step]) -> Vec<Step> {
        let mut out = Vec::new();
        for s in steps.iter().rev() {
            self.sim.run(PACE);
            self.sim.mine(s.at);
            self.sim.take_dropped();
            self.helpers.remove(&s.at);
            self.access.refresh(&self.sim, [s.at]);
            let mut step = self.step(s.at, Act::Remove, None);
            step.helper = true;
            out.push(step);
        }
        out
    }

    /// The person steps back to where it started.
    pub fn leave(&mut self) {
        let min = self.goal.design.area.min;
        self.feet = flat(Pos::new(min.x - 2, self.goal.floor, min.z - 2));
        self.sim.move_player(self.player, self.feet);
        self.sim.take_changes();
    }

    // Watching.

    /// Whether every block of the design stands.
    fn complete(&self) -> bool {
        self.goal.states.keys().all(|&p| self.is_done(p))
    }

    /// Lets the world run until it rests, and tells what went wrong meanwhile with what stands.
    pub fn settle(&mut self) -> Vec<Trouble> {
        let mut changes = Vec::new();
        let (mut ran, mut last, mut flows) = (0, 0, std::mem::take(&mut self.poured));
        let mut moving: HashSet<Pos> = HashSet::new();
        let goal = self.goal.clone();
        // A finished machine may do what it does by itself.
        let runs = !goal.runs.is_empty() && self.complete();
        let restless = |p: &Pos| goal.restless.contains(p) || runs && goal.runs.contains(p);
        let moving_id = goal.data.block_index("minecraft:moving_piston");
        let quiet = loop {
            let new = self.sim.take_changes();
            if new.iter().any(|c| !restless(&c.pos)) {
                last = ran;
            }
            for c in &new {
                flows |= c.phase == Phase::FluidTick;
                if Some(goal.data.state(c.to).block) == moving_id {
                    moving.insert(c.pos);
                } else {
                    moving.remove(&c.pos);
                }
            }
            changes.extend(new);
            // A rail or a plate that something rests on looks again every so often, for ever.
            let held = |p: Pos| {
                let s = self.sim.get(p);
                let weighs = matches!(self.sim.kind(s), Kind::DetectorRail | Kind::PressurePlate);
                weighs && ran - last > WEIGHED && !matches!(goal.data.get(s, "powered"), Some("false"))
            };
            let waits = self.sim.scheduled().iter().any(|t| !restless(&t.pos) && !held(t.pos));
            let still = ran - last >= if flows { STILL } else { 2 };
            if ran >= PACE && !waits && moving.is_empty() && still {
                break true;
            }
            if ran >= if flows { self.settle * 4 } else { self.settle } {
                break false;
            }
            self.sim.run(1);
            ran += 1;
        };
        let mut out = Vec::new();
        let mut add = |at: Pos, kind, what: String| out.push(Trouble { at, kind, what, step: None, why: None });
        if !quiet {
            let at = changes.iter().rev().find(|c| !restless(&c.pos)).map(|c| c.pos);
            add(at.unwrap_or(goal.design.area.min), TroubleKind::Running, "it does not come to rest".into());
        }
        let touched: std::collections::BTreeSet<Pos> = changes.iter().map(|c| c.pos).collect();
        for &p in touched.iter().filter(|p| !restless(p)) {
            let now = self.sim.get(p);
            let state = goal.is(now);
            if self.is_done(p) && goal.grows_on(p, &state) {
                continue;
            }
            if self.is_done(p) {
                match goal.fault(p, now) {
                    // Rails bend, chests join and gates move as their neighbours come.
                    None | Some((Fault::Turned | Fault::Set, _)) => {}
                    Some((Fault::Missing, what)) => add(p, TroubleKind::Broke, format!("{what} is gone")),
                    Some((_, what)) => add(p, TroubleKind::Broke, what),
                }
            } else if !role::is_unbuilt(&state) && !self.helpers.contains(&p) && goal.fault(p, now).is_some() {
                add(p, TroubleKind::Pushed, format!("{state} has got here"));
            }
        }
        // A piston that ends as designed may still have thrown something about on the way.
        for c in &changes {
            let (was, now) = (goal.data.get(c.from, "extended"), goal.data.get(c.to, "extended"));
            let designed = goal.state(c.pos).and_then(|s| goal.data.get(s, "extended"));
            if was.is_some() && now.is_some() && was != now && now != designed && !restless(&c.pos) {
                add(
                    c.pos,
                    TroubleKind::Fired,
                    format!("{} moves", goal.data.block_of(c.to).id.trim_start_matches("minecraft:")),
                );
            }
            let fires =
                goal.data.get(c.from, "triggered") == Some("false") && goal.data.get(c.to, "triggered") == Some("true");
            if fires && self.filled.contains(&c.pos) && !restless(&c.pos) {
                add(c.pos, TroubleKind::Fired, "it throws out what is in it".into());
            }
        }
        for e in self.sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::PrimedTnt { .. })) {
            let at = Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32);
            add(at, TroubleKind::Broke, "TNT is lit".into());
        }
        for d in self.sim.take_dropped() {
            if !restless(&d.pos) && !self.helpers.contains(&d.pos) && goal.state(d.pos).is_some() {
                add(
                    d.pos,
                    TroubleKind::Broke,
                    format!("{} breaks and drops", d.state.trim_start_matches("minecraft:")),
                );
            }
        }
        let mut seen = HashSet::new();
        out.retain(|t| seen.insert((t.at, t.kind)));
        for t in &mut out {
            // When causes are traced, tell how it came to this.
            let Some(id) = changes.iter().find(|c| c.pos == t.at).and_then(|c| c.cause) else { continue };
            let chain = self.sim.why_upto(id, 5);
            t.why = Some(chain.iter().map(|s| format!("{} at {}", s.what, s.pos)).collect::<Vec<_>>().join(", from "));
        }
        self.access.refresh(&self.sim, touched);
        out
    }

    /// Puts the design's minecarts, frames and other entities.
    pub fn entities(&mut self) -> Vec<Step> {
        let goal = self.goal.clone();
        let mut out = Vec::new();
        for e in &goal.design.entities {
            let made = load_entity(&mut self.sim, e);
            let at = cell_of(e.pos);
            let mut step = self.step(at, Act::Entity { id: e.id.clone() }, None);
            step.note = (!made).then(|| "the simulator cannot make it".to_string());
            out.push(step);
        }
        out
    }
}

fn cell_of(p: [f64; 3]) -> Pos {
    Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
}

/// Makes an entity of a design; whether the simulator can.
pub(super) fn load_entity(sim: &mut Sim, e: &rdk_core::Entity) -> bool {
    let mut m = match &e.nbt {
        Some(Nbt::Compound(m)) => m.clone(),
        _ => HashMap::new(),
    };
    m.insert("id".into(), Nbt::String(rdk_core::full_name(&e.id)));
    // A copy is an entity of its own, and hangs on the block where it is put.
    m.remove("UUID");
    if m.contains_key("block_pos") {
        let q = e.pos.map(|v| v.floor() as i32);
        m.insert("block_pos".into(), Nbt::IntArray(rdk_core::nbt::IntArray::new(q.to_vec())));
    }
    sim.load_entity(&Nbt::Compound(m), Some(e.pos)).is_some()
}

/// The items of the container `tag` with the stack `more` put in, into its own slot if that is free.
fn joined(tag: &Nbt, more: &Nbt) -> Vec<Nbt> {
    let mut all = match tag {
        Nbt::Compound(m) => match m.get("Items") {
            Some(Nbt::List(l)) => l.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let taken: Vec<i64> = items(tag).iter().map(|h| h.slot).collect();
    let own = held(more).map_or(0, |h| h.slot);
    if let Some(slot) = std::iter::once(own).chain(0..5).find(|s| !taken.contains(s))
        && let Nbt::Compound(m) = more
    {
        let mut m = m.clone();
        m.insert("Slot".into(), Nbt::Byte(slot as i8));
        all.push(Nbt::Compound(m));
    }
    all
}

/// What a tag holds: items by slot, or the one item of a lectern, a jukebox or a pot.
fn inside(tag: &Nbt) -> Vec<Held> {
    let mut out = items(tag);
    if let Nbt::Compound(m) = tag {
        out.extend(["Book", "RecordItem", "item"].iter().filter_map(|k| m.get(*k)).filter_map(held));
    }
    out
}

/// `now` with what the design's state `want` shows of its contents.
fn with_contents(data: &GameData, want: StateId, now: StateId) -> StateId {
    if data.state(want).block != data.state(now).block {
        return now;
    }
    let shows = |k: &str| matches!(k, "has_book" | "has_record") || k.starts_with("slot_") && k.ends_with("_occupied");
    data.to_state(want).props.iter().filter(|(k, _)| shows(k)).fold(now, |s, (k, v)| data.with(s, k, v))
}

/// Whether a block entity's tag has anything a person must put there.
fn holds_something(tag: &Nbt) -> bool {
    if !items(tag).is_empty() {
        return true;
    }
    let Nbt::Compound(m) = tag else { return false };
    ["RecordItem", "Book", "item", "CustomName", "Command", "disabled_slots", "patterns", "front_text", "back_text"]
        .iter()
        .filter_map(|k| m.get(*k))
        .any(|v| !blank(v))
}

fn blank(v: &Nbt) -> bool {
    match v {
        Nbt::String(s) => matches!(s.as_str(), "" | "\"\"" | "black"),
        Nbt::List(l) => l.iter().all(blank),
        Nbt::Compound(m) => m.values().all(blank),
        Nbt::IntArray(a) => a.is_empty(),
        Nbt::Byte(0) => true,
        _ => false,
    }
}

/// Whether a block just put is what the design has there, as far as the click decides it.
///
/// `last` is false while more of the same item is to go there, and `loose` lets a chest be single
/// that will find its other half.
fn fits(data: &GameData, want: StateId, got: StateId, last: bool, loose: bool) -> bool {
    if data.state(want).block != data.state(got).block {
        // A wall torch and a standing one come from the same item, but are not the same.
        return false;
    }
    let (w, g) = (data.to_state(want), data.to_state(got));
    if g.get("waterlogged") == Some("true") && w.get("waterlogged") == Some("false") {
        return false;
    }
    w.props.iter().all(|(k, v)| {
        let Some(have) = g.get(k) else { return true };
        if have == v {
            return true;
        }
        match (role::role(&w, k), k.as_str()) {
            // A rail takes its shape from the rails beside it, once they are there.
            (Role::Turned, "shape") => loose,
            // Vines and the like grow a side at a time, and only on sides the design has.
            (Role::Turned, "north" | "east" | "south" | "west" | "up" | "down") => !last && have == "false",
            (Role::Turned, "type") => !last,
            (Role::Turned, _) => false,
            (Role::Set, "type") => loose && have == "single",
            _ => true,
        }
    })
}

/// See [`Goal::sprouts`].
fn is_lowest_bamboo(data: &GameData, states: &BTreeMap<Pos, StateId>, p: Pos) -> bool {
    let id = |p: Pos| states.get(&p).map_or("", |s| data.block_of(*s).id.as_str());
    id(p) == "minecraft:bamboo" && !id(p.below()).starts_with("minecraft:bamboo")
}

/// Works out how each block of the design is made.
pub(super) fn recipes(data: &GameData, states: &BTreeMap<Pos, StateId>) -> HashMap<Pos, Recipe> {
    let mut known: HashMap<StateId, Recipe> = HashMap::new();
    let mut of = |p: Pos, s: StateId| {
        let mut r = known.entry(s).or_insert_with(|| recipe(data, &data.to_state(s))).clone();
        if is_lowest_bamboo(data, states, p) {
            r.first = Some(BlockState::new("bamboo_sapling"));
        }
        r
    };
    states.iter().map(|(&p, &s)| (p, of(p, s))).collect()
}

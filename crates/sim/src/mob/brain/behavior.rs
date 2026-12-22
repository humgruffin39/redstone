//! `BehaviorControl` and its shapes: `Behavior` (entry conditions, a drawn duration, start,
//! tick, stop), `OneShot` (a trigger the builder DSL makes), `GateBehavior` and `RunOne`
//! (behaviors run in a drawn order), and `DoNothing`.

use super::memory::{Memory, MemoryStatus};
use crate::Sim;
use crate::random::LegacyRandom;
use std::fmt::Debug;

/// `Behavior.Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Running,
}

/// `BehaviorControl`. Methods get the mob as an index and the game time.
pub trait BehaviorControl: Send + Debug + BehaviorClone {
    /// The class name, for debugging and tests.
    fn name(&self) -> &'static str;

    /// `getStatus`.
    fn status(&self) -> Status;

    /// `getRequiredMemories`: the memories it reads, which the brain registers.
    fn required_memories(&self) -> Vec<Memory>;

    /// `tryStart`.
    fn try_start(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool;

    /// `tickOrStop`.
    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64);

    /// `doStop`.
    fn do_stop(&mut self, sim: &mut Sim, me: usize, time: i64);
}

pub trait BehaviorClone {
    fn box_clone(&self) -> Box<dyn BehaviorControl>;
}

impl<T: BehaviorControl + Clone + 'static> BehaviorClone for T {
    fn box_clone(&self) -> Box<dyn BehaviorControl> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn BehaviorControl> {
    fn clone(&self) -> Box<dyn BehaviorControl> {
        self.box_clone()
    }
}

/// What a `Behavior` subclass overrides; [`Behavior`] wraps it with the status, the drawn
/// duration and the entry conditions.
pub trait Task: Send + Debug + Clone + 'static {
    /// The class name.
    fn name(&self) -> &'static str;

    /// `checkExtraStartConditions`.
    fn check_extra_start_conditions(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        true
    }

    /// `canStillUse`.
    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        false
    }

    /// Whether `timedOut` is `Behavior`'s; false for a subclass that never times out.
    fn times_out(&self) -> bool {
        true
    }

    /// `start`.
    fn start(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    /// `tick`.
    fn tick(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    /// `stop`.
    fn stop(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    /// `stop` for a subclass that asks `timedOut(time)` in it: given whether it has.
    fn stop_timed(&mut self, sim: &mut Sim, me: usize, time: i64, _timed_out: bool) {
        self.stop(sim, me, time);
    }
}

/// `Behavior`: a [`Task`] with its entry conditions and its duration range.
#[derive(Clone, Debug)]
pub struct Behavior<T: Task> {
    pub task: T,
    /// `entryCondition`.
    pub entry: Vec<(Memory, MemoryStatus)>,
    pub min_duration: i32,
    pub max_duration: i32,
    status: Status,
    end_timestamp: i64,
}

impl<T: Task> Behavior<T> {
    /// `new Behavior(entryCondition, minDuration, maxDuration)`.
    pub fn new(task: T, entry: Vec<(Memory, MemoryStatus)>, min_duration: i32, max_duration: i32) -> Behavior<T> {
        Behavior { task, entry, min_duration, max_duration, status: Status::Stopped, end_timestamp: 0 }
    }

    /// `new Behavior(entryCondition)`: `DEFAULT_DURATION`, 60 ticks.
    pub fn with_default_duration(task: T, entry: Vec<(Memory, MemoryStatus)>) -> Behavior<T> {
        Behavior::new(task, entry, 60, 60)
    }

    /// Boxed, for a brain.
    pub fn boxed(self) -> Box<dyn BehaviorControl> {
        Box::new(self)
    }

    /// The behavior as an anonymous subclass whose `start` does `before` first, then the
    /// behavior's own (a sniffer that stops sniffing to panic).
    pub fn start_first(self, before: fn(&mut Sim, usize)) -> Box<dyn BehaviorControl> {
        let Behavior { task, entry, min_duration, max_duration, .. } = self;
        Behavior::new(StartFirst { inner: task, before }, entry, min_duration, max_duration).boxed()
    }
}

/// A [`Task`] whose `start` runs a function before the task's own.
#[derive(Clone)]
pub struct StartFirst<T: Task> {
    pub inner: T,
    pub before: fn(&mut Sim, usize),
}

impl<T: Task> Debug for StartFirst<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(f)
    }
}

impl<T: Task> Task for StartFirst<T> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.inner.check_extra_start_conditions(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        self.inner.can_still_use(sim, me, time)
    }

    fn times_out(&self) -> bool {
        self.inner.times_out()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        (self.before)(sim, me);
        self.inner.start(sim, me, time);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.inner.tick(sim, me, time);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.inner.stop(sim, me, time);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, time: i64, timed_out: bool) {
        self.inner.stop_timed(sim, me, time, timed_out);
    }
}

impl<T: Task> BehaviorControl for Behavior<T> {
    fn name(&self) -> &'static str {
        self.task.name()
    }

    fn status(&self) -> Status {
        self.status
    }

    fn required_memories(&self) -> Vec<Memory> {
        self.entry.iter().map(|(m, _)| *m).collect()
    }

    fn try_start(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !sim.brain(me).check_all(&self.entry) || !self.task.check_extra_start_conditions(sim, me) {
            return false;
        }
        self.status = Status::Running;
        // RANDOM: `this.minDuration + level.getRandom().nextInt(this.maxDuration + 1 -
        // this.minDuration)`, drawn even when the two are equal.
        let duration = self.min_duration + sim.random.next_int(self.max_duration + 1 - self.min_duration);
        self.end_timestamp = time + duration as i64;
        self.task.start(sim, me, time);
        true
    }

    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let timed_out = self.task.times_out() && time > self.end_timestamp;
        if !timed_out && self.task.can_still_use(sim, me, time) {
            self.task.tick(sim, me, time);
        } else {
            self.do_stop(sim, me, time);
        }
    }

    fn do_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.status = Status::Stopped;
        // `timedOut(time)`: `time > this.endTimestamp`.
        let timed_out = time > self.end_timestamp;
        self.task.stop_timed(sim, me, time, timed_out);
    }
}

/// A trigger the behavior builder makes (`BehaviorBuilder.create`): it checks its memory
/// conditions (each `present`, `absent` or `registered`, failing for an unregistered memory),
/// then runs.
pub trait Trigger: Send + Debug + Clone + 'static {
    /// A name, for debugging.
    fn name(&self) -> &'static str;

    /// The memories its conditions name.
    fn memories(&self) -> Vec<Memory>;

    /// `trigger`: the conditions, then the body; whether it fired.
    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool;
}

/// `OneShot`: runs its trigger when started, and stops when next ticked.
#[derive(Clone, Debug)]
pub struct OneShot<T: Trigger> {
    pub trigger: T,
    status: Status,
}

impl<T: Trigger> OneShot<T> {
    pub fn new(trigger: T) -> OneShot<T> {
        OneShot { trigger, status: Status::Stopped }
    }

    /// Boxed, for a brain.
    pub fn boxed(trigger: T) -> Box<dyn BehaviorControl> {
        Box::new(OneShot::new(trigger))
    }
}

impl<T: Trigger> BehaviorControl for OneShot<T> {
    fn name(&self) -> &'static str {
        self.trigger.name()
    }

    fn status(&self) -> Status {
        self.status
    }

    fn required_memories(&self) -> Vec<Memory> {
        self.trigger.memories()
    }

    fn try_start(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if self.trigger.trigger(sim, me, time) {
            self.status = Status::Running;
            true
        } else {
            false
        }
    }

    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.do_stop(sim, me, time);
    }

    fn do_stop(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {
        self.status = Status::Stopped;
    }
}

/// `GateBehavior.OrderPolicy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderPolicy {
    Ordered,
    Shuffled,
}

/// `GateBehavior.RunningPolicy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunningPolicy {
    RunOne,
    TryAll,
}

/// A `ShufflingList.WeightedEntry`.
#[derive(Clone, Debug)]
struct Weighted {
    behavior: Box<dyn BehaviorControl>,
    weight: i32,
    rand_weight: f64,
}

/// `GateBehavior`: starts its behaviors (all, or the first that will, in a weighted shuffled
/// order or as given), runs while any of them does.
///
/// Its `ShufflingList` draws from its own `RandomSource.create()`, seeded uniquely in the game:
/// the simulator seeds it as it seeds entities, so the order it draws is not the game's.
#[derive(Clone, Debug)]
pub struct GateBehavior {
    pub name: &'static str,
    pub entry: Vec<(Memory, MemoryStatus)>,
    pub exit_erased: Vec<Memory>,
    pub order: OrderPolicy,
    pub running: RunningPolicy,
    entries: Vec<Weighted>,
    /// `ShufflingList.random`.
    random: LegacyRandom,
    status: Status,
}

impl GateBehavior {
    /// `new GateBehavior(...)`; takes the shuffling list's seed from the simulator.
    pub fn new(
        sim: &mut Sim,
        entry: Vec<(Memory, MemoryStatus)>,
        exit_erased: Vec<Memory>,
        order: OrderPolicy,
        running: RunningPolicy,
        behaviors: Vec<(Box<dyn BehaviorControl>, i32)>,
    ) -> GateBehavior {
        // `RandomSource.create()`: `RandomSupport.generateUniqueSeed()`, which the game takes from
        // the clock; the simulator takes it where it takes entities' seeds.
        let random = LegacyRandom::new(sim.entity_seeds.next_long());
        let entries =
            behaviors.into_iter().map(|(behavior, weight)| Weighted { behavior, weight, rand_weight: 0.0 }).collect();
        GateBehavior {
            name: "GateBehavior",
            entry,
            exit_erased,
            order,
            running,
            entries,
            random,
            status: Status::Stopped,
        }
    }

    /// `ShufflingList.shuffle`: each entry draws `-(random ^ (1 / weight))`, then a stable
    /// sort by it.
    fn shuffle(&mut self) {
        for e in &mut self.entries {
            // RANDOM: `this.random.nextFloat()` on the list's own generator, which the game
            // seeds uniquely: the simulator cannot know it.
            let r = self.random.next_float();
            e.rand_weight = -(r as f64).powf((1.0f32 / e.weight as f32) as f64);
        }
        self.entries.sort_by(|a, b| a.rand_weight.total_cmp(&b.rand_weight));
    }

    /// The behaviors' names in the list's order now, for tests.
    pub fn order_now(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.behavior.name()).collect()
    }

    /// Boxed, for a brain.
    pub fn boxed(self) -> Box<dyn BehaviorControl> {
        Box::new(self)
    }
}

impl BehaviorControl for GateBehavior {
    fn name(&self) -> &'static str {
        self.name
    }

    fn status(&self) -> Status {
        self.status
    }

    fn required_memories(&self) -> Vec<Memory> {
        let mut out: Vec<Memory> = self.entry.iter().map(|(m, _)| *m).collect();
        for e in &self.entries {
            out.extend(e.behavior.required_memories());
        }
        out
    }

    fn try_start(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        if !sim.brain(me).check_all(&self.entry) {
            return false;
        }
        self.status = Status::Running;
        if self.order == OrderPolicy::Shuffled {
            self.shuffle();
        }
        for e in &mut self.entries {
            if e.behavior.status() == Status::Stopped
                && e.behavior.try_start(sim, me, time)
                && self.running == RunningPolicy::RunOne
            {
                break;
            }
        }
        true
    }

    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        for e in &mut self.entries {
            if e.behavior.status() == Status::Running {
                e.behavior.tick_or_stop(sim, me, time);
            }
        }
        if self.entries.iter().all(|e| e.behavior.status() != Status::Running) {
            self.do_stop(sim, me, time);
        }
    }

    fn do_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.status = Status::Stopped;
        for e in &mut self.entries {
            if e.behavior.status() == Status::Running {
                e.behavior.do_stop(sim, me, time);
            }
        }
        for &m in &self.exit_erased {
            sim.brain_mut(me).erase(m);
        }
    }
}

/// `new RunOne(entryCondition, weightedBehaviors)`: a shuffled gate that starts the first
/// behavior that will.
pub fn run_one(
    sim: &mut Sim,
    entry: Vec<(Memory, MemoryStatus)>,
    behaviors: Vec<(Box<dyn BehaviorControl>, i32)>,
) -> GateBehavior {
    let mut g = GateBehavior::new(sim, entry, Vec::new(), OrderPolicy::Shuffled, RunningPolicy::RunOne, behaviors);
    g.name = "RunOne";
    g
}

/// `DoNothing`: runs for a drawn time.
#[derive(Clone, Debug)]
pub struct DoNothing {
    pub min_duration: i32,
    pub max_duration: i32,
    status: Status,
    end_timestamp: i64,
}

impl DoNothing {
    pub fn new(min_duration: i32, max_duration: i32) -> DoNothing {
        DoNothing { min_duration, max_duration, status: Status::Stopped, end_timestamp: 0 }
    }

    /// Boxed, for a brain.
    pub fn boxed(min_duration: i32, max_duration: i32) -> Box<dyn BehaviorControl> {
        Box::new(DoNothing::new(min_duration, max_duration))
    }
}

impl BehaviorControl for DoNothing {
    fn name(&self) -> &'static str {
        "DoNothing"
    }

    fn status(&self) -> Status {
        self.status
    }

    fn required_memories(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn try_start(&mut self, sim: &mut Sim, _me: usize, time: i64) -> bool {
        self.status = Status::Running;
        // RANDOM: `this.minDuration + level.getRandom().nextInt(this.maxDuration + 1 -
        // this.minDuration)`.
        let duration = self.min_duration + sim.random.next_int(self.max_duration + 1 - self.min_duration);
        self.end_timestamp = time + duration as i64;
        true
    }

    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if time > self.end_timestamp {
            self.do_stop(sim, me, time);
        }
    }

    fn do_stop(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {
        self.status = Status::Stopped;
    }
}

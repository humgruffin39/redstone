use super::memory::{Memory, MemoryStatus};
use crate::Sim;
use crate::random::LegacyRandom;
use std::fmt::Debug;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Running,
}

pub trait BehaviorControl: Send + Debug + BehaviorClone {
    /// The Java class name, for debugging and tests.
    fn name(&self) -> &'static str;

    fn status(&self) -> Status;

    /// The memories that the brain must register.
    fn required_memories(&self) -> Vec<Memory>;

    fn try_start(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool;

    fn tick_or_stop(&mut self, sim: &mut Sim, me: usize, time: i64);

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

/// What a subclass of `Behavior` overrides.
pub trait Task: Send + Debug + Clone + 'static {
    fn name(&self) -> &'static str;

    fn check_extra_start_conditions(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        true
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        false
    }

    /// False for a subclass whose `timedOut` is always false.
    fn times_out(&self) -> bool {
        true
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    fn tick(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    fn stop(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {}

    /// For a subclass whose `stop` asks `timedOut(time)`.
    fn stop_timed(&mut self, sim: &mut Sim, me: usize, time: i64, _timed_out: bool) {
        self.stop(sim, me, time);
    }
}

#[derive(Clone, Debug)]
pub struct Behavior<T: Task> {
    pub task: T,
    pub entry: Vec<(Memory, MemoryStatus)>,
    pub min_duration: i32,
    pub max_duration: i32,
    status: Status,
    end_timestamp: i64,
}

impl<T: Task> Behavior<T> {
    pub fn new(task: T, entry: Vec<(Memory, MemoryStatus)>, min_duration: i32, max_duration: i32) -> Behavior<T> {
        Behavior { task, entry, min_duration, max_duration, status: Status::Stopped, end_timestamp: 0 }
    }

    /// `DEFAULT_DURATION` is 60 ticks.
    pub fn with_default_duration(task: T, entry: Vec<(Memory, MemoryStatus)>) -> Behavior<T> {
        Behavior::new(task, entry, 60, 60)
    }

    pub fn boxed(self) -> Box<dyn BehaviorControl> {
        Box::new(self)
    }

    /// Runs `before` ahead of the behaviour's own `start`, as an anonymous subclass does in Java.
    pub fn start_first(self, before: fn(&mut Sim, usize)) -> Box<dyn BehaviorControl> {
        let Behavior { task, entry, min_duration, max_duration, .. } = self;
        Behavior::new(StartFirst { inner: task, before }, entry, min_duration, max_duration).boxed()
    }
}

/// A [`Task`] with a function that runs before its `start`.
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
        // The draw happens even when the two durations are equal.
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
        // `timedOut(time)` ignores `times_out` here.
        let timed_out = time > self.end_timestamp;
        self.task.stop_timed(sim, me, time, timed_out);
    }
}

/// A trigger of `BehaviorBuilder.create`. Its conditions fail for a memory that is not registered.
pub trait Trigger: Send + Debug + Clone + 'static {
    fn name(&self) -> &'static str;

    fn memories(&self) -> Vec<Memory>;

    /// Checks the conditions, then runs the body. Returns whether it fired.
    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool;
}

/// Stops when next ticked.
#[derive(Clone, Debug)]
pub struct OneShot<T: Trigger> {
    pub trigger: T,
    status: Status,
}

impl<T: Trigger> OneShot<T> {
    pub fn new(trigger: T) -> OneShot<T> {
        OneShot { trigger, status: Status::Stopped }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderPolicy {
    Ordered,
    Shuffled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunningPolicy {
    RunOne,
    TryAll,
}

#[derive(Clone, Debug)]
struct Weighted {
    behavior: Box<dyn BehaviorControl>,
    weight: i32,
    rand_weight: f64,
}

/// The game's `ShufflingList` has a generator of its own with a unique seed. The simulator seeds it
/// as it seeds entities, so the shuffled order is not the game's.
#[derive(Clone, Debug)]
pub struct GateBehavior {
    pub name: &'static str,
    pub entry: Vec<(Memory, MemoryStatus)>,
    pub exit_erased: Vec<Memory>,
    pub order: OrderPolicy,
    pub running: RunningPolicy,
    entries: Vec<Weighted>,
    random: LegacyRandom,
    status: Status,
}

impl GateBehavior {
    /// Takes a seed from `sim`.
    pub fn new(
        sim: &mut Sim,
        entry: Vec<(Memory, MemoryStatus)>,
        exit_erased: Vec<Memory>,
        order: OrderPolicy,
        running: RunningPolicy,
        behaviors: Vec<(Box<dyn BehaviorControl>, i32)>,
    ) -> GateBehavior {
        // Stands in for `RandomSupport.generateUniqueSeed()`, which depends on the clock.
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

    /// `ShufflingList.shuffle`; the sort must be stable.
    fn shuffle(&mut self) {
        for e in &mut self.entries {
            // The game's weight is `-(random ^ (1 / weight))`, with the exponent computed as a
            // float.
            let r = self.random.next_float();
            e.rand_weight = -(r as f64).powf((1.0f32 / e.weight as f32) as f64);
        }
        self.entries.sort_by(|a, b| a.rand_weight.total_cmp(&b.rand_weight));
    }

    /// The names in the current order, for tests.
    pub fn order_now(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.behavior.name()).collect()
    }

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

/// Starts the first behaviour that will, in a shuffled order.
pub fn run_one(
    sim: &mut Sim,
    entry: Vec<(Memory, MemoryStatus)>,
    behaviors: Vec<(Box<dyn BehaviorControl>, i32)>,
) -> GateBehavior {
    let mut g = GateBehavior::new(sim, entry, Vec::new(), OrderPolicy::Shuffled, RunningPolicy::RunOne, behaviors);
    g.name = "RunOne";
    g
}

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

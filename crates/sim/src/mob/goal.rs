//! A goal keeps other entities by id, never by index. A running selector is taken out of its mob
//! (see [`Sim::run_goal_selector`]), so a goal must not expect to find its own selector there.

use crate::Sim;
use std::any::Any;
use std::fmt::Debug;

/// `Goal.Flag`, one bit each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Flags(pub u8);

impl Flags {
    pub const NONE: Flags = Flags(0);
    pub const MOVE: Flags = Flags(1);
    pub const LOOK: Flags = Flags(2);
    pub const JUMP: Flags = Flags(4);
    pub const TARGET: Flags = Flags(8);
    /// In `EnumSet` order.
    pub const ALL: [Flags; 4] = [Flags::MOVE, Flags::LOOK, Flags::JUMP, Flags::TARGET];

    pub fn contains(self, f: Flags) -> bool {
        self.0 & f.0 == f.0 && f.0 != 0
    }

    pub fn intersects(self, f: Flags) -> bool {
        self.0 & f.0 != 0
    }

    /// In `EnumSet` order.
    pub fn iter(self) -> impl Iterator<Item = Flags> {
        Flags::ALL.into_iter().filter(move |f| self.contains(*f))
    }

    fn index(self) -> usize {
        self.0.trailing_zeros() as usize
    }
}

impl std::ops::BitOr for Flags {
    type Output = Flags;
    fn bitor(self, o: Flags) -> Flags {
        Flags(self.0 | o.0)
    }
}

/// Every method gets the simulator and the index of the goal's own mob.
pub trait Goal: Send + GoalClone + Debug + Any {
    /// The class name, as `Goal.toString` gives it; tests and other goals find the goal by it.
    fn name(&self) -> &'static str;
    fn flags(&self) -> Flags;
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool;
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_use(sim, me)
    }
    fn is_interruptable(&self) -> bool {
        true
    }
    fn start(&mut self, _sim: &mut Sim, _me: usize) {}
    fn stop(&mut self, _sim: &mut Sim, _me: usize) {}
    /// True if the goal also ticks on the off ticks of the selector.
    fn requires_update_every_tick(&self) -> bool {
        false
    }
    fn tick(&mut self, _sim: &mut Sim, _me: usize) {}
    /// `instanceof PanicGoal`, which `PathfinderMob.isPanicking` looks for among the running goals.
    fn is_panic(&self) -> bool {
        false
    }
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub trait GoalClone {
    fn box_clone(&self) -> Box<dyn Goal>;
}

impl<T: Goal + Clone> GoalClone for T {
    fn box_clone(&self) -> Box<dyn Goal> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn Goal> {
    fn clone(&self) -> Box<dyn Goal> {
        self.box_clone()
    }
}

#[macro_export]
macro_rules! goal_basics {
    ($name:expr) => {
        fn name(&self) -> &'static str {
            $name
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    };
}

#[derive(Clone, Debug)]
pub struct WrappedGoal {
    pub priority: i32,
    pub goal: Box<dyn Goal>,
    pub running: bool,
}

impl WrappedGoal {
    fn can_be_replaced_by(&self, other_priority: i32) -> bool {
        self.goal.is_interruptable() && other_priority < self.priority
    }
}

/// The goals stay in the order they were added (`ObjectLinkedOpenHashSet`).
#[derive(Clone, Debug, Default)]
pub struct GoalSelector {
    pub goals: Vec<WrappedGoal>,
    /// The index of the goal holding each flag, in `EnumSet` order.
    locked: [Option<usize>; 4],
    pub disabled: Flags,
}

impl GoalSelector {
    pub fn add(&mut self, priority: i32, goal: impl Goal) {
        self.goals.push(WrappedGoal { priority, goal: Box::new(goal), running: false });
    }

    pub fn add_boxed(&mut self, priority: i32, goal: Box<dyn Goal>) {
        self.goals.push(WrappedGoal { priority, goal, running: false });
    }

    pub fn find<T: Goal>(&self) -> Option<&T> {
        self.goals.iter().find_map(|g| g.goal.as_any().downcast_ref::<T>())
    }

    pub fn find_mut<T: Goal>(&mut self) -> Option<&mut T> {
        self.goals.iter_mut().find_map(|g| g.goal.as_any_mut().downcast_mut::<T>())
    }

    pub fn running(&self) -> Vec<&'static str> {
        self.goals.iter().filter(|g| g.running).map(|g| g.goal.name()).collect()
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.goals.iter().any(|g| g.running && g.goal.name() == name)
    }

    pub fn holder(&self, flag: Flags) -> Option<&'static str> {
        let i = self.locked[flag.index()]?;
        self.goals.get(i).filter(|g| g.running).map(|g| g.goal.name())
    }

    pub fn set_control_flag(&mut self, flag: Flags, enabled: bool) {
        if enabled {
            self.disabled.0 &= !flag.0;
        } else {
            self.disabled.0 |= flag.0;
        }
    }

    fn contains_any_disabled(&self, g: &WrappedGoal) -> bool {
        g.goal.flags().intersects(self.disabled)
    }

    /// A flag nobody holds counts as held by `NO_GOAL`, priority `Integer.MAX_VALUE`. A goal
    /// stopped earlier in the same update still holds the flags that the goal replacing it did not
    /// take, as in the game.
    fn can_replace_all(&self, g: &WrappedGoal) -> bool {
        g.goal.flags().iter().all(|f| match self.locked[f.index()] {
            Some(h) => self.goals[h].can_be_replaced_by(g.priority),
            None => g.priority < i32::MAX,
        })
    }
}

impl Sim {
    pub(crate) fn with_selector<R>(
        &mut self,
        i: usize,
        which: Selector,
        f: impl FnOnce(&mut Sim, &mut GoalSelector) -> R,
    ) -> R {
        let mut sel = {
            let m = self.mob_mut(i);
            std::mem::take(match which {
                Selector::Goals => &mut m.goals,
                Selector::Targets => &mut m.targets,
            })
        };
        let r = f(self, &mut sel);
        let m = self.mob_mut(i);
        let slot = match which {
            Selector::Goals => &mut m.goals,
            Selector::Targets => &mut m.targets,
        };
        // Goals added while it was out go after the others.
        let added = std::mem::take(&mut slot.goals);
        sel.goals.extend(added);
        sel.disabled = Flags(sel.disabled.0 | slot.disabled.0);
        *slot = sel;
        r
    }

    pub fn run_goal_selector(&mut self, i: usize, which: Selector) {
        self.with_selector(i, which, |sim, sel| {
            // `goalCleanup`.
            for k in 0..sel.goals.len() {
                if sel.goals[k].running {
                    let disabled = sel.contains_any_disabled(&sel.goals[k]);
                    if disabled || !sel.goals[k].goal.can_continue_to_use(sim, i) {
                        stop_goal(sim, i, sel, k);
                    }
                }
            }
            for l in &mut sel.locked {
                if l.is_some_and(|k| !sel.goals[k].running) {
                    *l = None;
                }
            }
            // `goalUpdate`.
            for k in 0..sel.goals.len() {
                let g = &sel.goals[k];
                if g.running || sel.contains_any_disabled(g) || !sel.can_replace_all(g) {
                    continue;
                }
                if !sel.goals[k].goal.can_use(sim, i) {
                    continue;
                }
                for f in sel.goals[k].goal.flags().iter() {
                    if let Some(h) = sel.locked[f.index()] {
                        stop_goal(sim, i, sel, h);
                    }
                    sel.locked[f.index()] = Some(k);
                }
                start_goal(sim, i, sel, k);
            }
            tick_running(sim, i, sel, true);
        });
    }

    pub(crate) fn tick_running_goals(&mut self, i: usize, which: Selector, force: bool) {
        self.with_selector(i, which, |sim, sel| tick_running(sim, i, sel, force));
    }

    /// `GoalSelector.removeAllGoals`: all the picked goals stop before any is removed.
    pub fn remove_goals(&mut self, i: usize, which: Selector, pick: impl Fn(&dyn Goal) -> bool) {
        self.with_selector(i, which, |sim, sel| {
            for k in 0..sel.goals.len() {
                if pick(&*sel.goals[k].goal) && sel.goals[k].running {
                    stop_goal(sim, i, sel, k);
                }
            }
            let keep: Vec<bool> = sel.goals.iter().map(|g| !pick(&*g.goal)).collect();
            let mut map = vec![None; sel.goals.len()];
            let mut n = 0;
            for (k, &kept) in keep.iter().enumerate() {
                if kept {
                    map[k] = Some(n);
                    n += 1;
                }
            }
            let mut k = 0;
            sel.goals.retain(|_| {
                k += 1;
                keep[k - 1]
            });
            for l in &mut sel.locked {
                *l = l.and_then(|h| map[h]);
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selector {
    Goals,
    Targets,
}

fn start_goal(sim: &mut Sim, i: usize, sel: &mut GoalSelector, k: usize) {
    if !sel.goals[k].running {
        sel.goals[k].running = true;
        if sel.goals[k].goal.is_panic() {
            sim.mob_mut(i).panic_goals += 1;
        }
        sel.goals[k].goal.start(sim, i);
    }
}

fn stop_goal(sim: &mut Sim, i: usize, sel: &mut GoalSelector, k: usize) {
    if sel.goals[k].running {
        sel.goals[k].running = false;
        if sel.goals[k].goal.is_panic() {
            let m = sim.mob_mut(i);
            m.panic_goals = m.panic_goals.saturating_sub(1);
        }
        sel.goals[k].goal.stop(sim, i);
    }
}

fn tick_running(sim: &mut Sim, i: usize, sel: &mut GoalSelector, force: bool) {
    for k in 0..sel.goals.len() {
        if sel.goals[k].running && (force || sel.goals[k].goal.requires_update_every_tick()) {
            sel.goals[k].goal.tick(sim, i);
        }
    }
}

//! Behaviors most brains run in their core activity: `Swim`, `AnimalPanic`, `LookAtTargetSink`,
//! `MoveToTargetSink`, `CountDownCooldownTicks`.

use crate::Sim;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, Task};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, WalkTarget};
use crate::mob::goals::PanicGoal;
use crate::path::Path;
use rdk_core::Pos;

/// `Swim`: jumps, mostly, while in water deeper than it can stand in, or in lava.
#[derive(Clone, Debug)]
pub struct Swim {
    pub chance: f32,
}

/// `new Swim(chance)`, with `FluidTags.ENTITY_FLOATABLE`.
pub fn swim(chance: f32) -> Box<dyn BehaviorControl> {
    Behavior::with_default_duration(Swim { chance }, Vec::new()).boxed()
}

impl Swim {
    fn in_fluid(sim: &Sim, me: usize) -> bool {
        // `isInFluidDeeperThan(getFluidJumpThreshold(), ENTITY_FLOATABLE) || isInLava()`.
        let e = &sim.entities[me];
        let lava = !e.first_tick && e.in_lava > 0.0;
        e.in_water.max(e.in_lava) > sim.fluid_jump_threshold(me) || lava
    }
}

impl Task for Swim {
    fn name(&self) -> &'static str {
        "Swim"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        Swim::in_fluid(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        Swim::in_fluid(sim, me)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        // RANDOM: `body.getRandom().nextFloat() < this.chance`.
        if sim.entities[me].random.next_float() < self.chance {
            sim.mob_jump(me);
        }
    }
}

/// `AnimalPanic`: when hurt by a damage type of a tag, or while `IS_PANICKING`, runs to places
/// `LandRandomPos.getPos(mob, 5, 4)` picks (or to water when burning) for 100 to 120 ticks.
#[derive(Clone, Debug)]
pub struct AnimalPanic {
    pub name: &'static str,
    pub speed: f32,
    /// The damage type tag (`panicCausingDamageTypes`).
    pub causes: &'static str,
    /// What a subclass's `start` does before `AnimalPanic.start` (`ArmadilloPanic` rolls out).
    pub before_start: Option<fn(&mut Sim, usize)>,
    /// A subclass's `checkExtraStartConditions` beyond `AnimalPanic`'s (`CamelPanic`: not
    /// steered by a mob).
    pub extra_start: Option<fn(&Sim, usize) -> bool>,
    /// `new AnimalPanic(speedMultiplier, flyHeight)`: where it runs is
    /// `AirAndWaterRandomPos.getPos(mob, 5, 4, flyHeight, ...)` the way it looks, not
    /// `LandRandomPos`.
    pub fly_height: Option<i32>,
}

/// `new AnimalPanic(speedMultiplier, panicCausingDamageTypes)`.
pub fn animal_panic(speed: f32, causes: &'static str) -> Behavior<AnimalPanic> {
    let entry = vec![(Memory::IsPanicking, MemoryStatus::Registered), (Memory::HurtBy, MemoryStatus::Registered)];
    let t = AnimalPanic { name: "AnimalPanic", speed, causes, before_start: None, extra_start: None, fly_height: None };
    Behavior::new(t, entry, 100, 120)
}

/// `new AnimalPanic(speedMultiplier, flyHeight)`: `#panic_causes`, fleeing through the air.
pub fn animal_panic_flying(speed: f32, fly_height: i32) -> Behavior<AnimalPanic> {
    let mut b = animal_panic(speed, "minecraft:panic_causes");
    b.task.fly_height = Some(fly_height);
    b
}

impl AnimalPanic {
    /// `getPanicPos`.
    fn panic_pos(&self, sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
        if sim.on_fire(me)
            && let Some(w) = PanicGoal::look_for_water(sim, me, 5)
        {
            // `Vec3.atBottomCenterOf`.
            return Some([w.x as f64 + 0.5, w.y as f64, w.z as f64 + 0.5]);
        }
        if let Some(h) = self.fly_height {
            // RANDOM: `AirAndWaterRandomPos.getPos(mob, 5, 4, flyHeight, view.x, view.z, PI / 2)`,
            // from the mob's generator.
            let d = crate::mob::goals::view_vector_old(sim, me);
            let dir = [d[0], d[2]];
            return sim.with_nav(me, |s, nav, pm, r| {
                crate::path::air_and_water_pos(s, pm, nav, r, 5, 4, h, dir, std::f32::consts::FRAC_PI_2 as f64, &mut |p| {
                    s.walk_target_value(me, p) as f64
                })
            });
        }
        // RANDOM: `LandRandomPos.getPos(mob, 5, 4)`, from the mob's generator.
        sim.mob_land_random_pos(me, 5, 4)
    }
}

impl Task for AnimalPanic {
    fn name(&self) -> &'static str {
        self.name
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let b = sim.brain(me);
        let hurt = matches!(b.get(Memory::HurtBy), Some(MemoryValue::HurtBy(h)) if crate::living::damage_in_tag(&h.kind, self.causes));
        (hurt || b.has_memory(Memory::IsPanicking)) && self.extra_start.is_none_or(|f| f(sim, me))
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(f) = self.before_start {
            f(sim, me);
        }
        let b = sim.brain_mut(me);
        b.set(Memory::IsPanicking, MemoryValue::Bool(true));
        b.erase(Memory::WalkTarget);
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::IsPanicking);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if sim.mob_nav_done(me)
            && let Some(p) = self.panic_pos(sim, me)
        {
            let w = WalkTarget::to_point(p, self.speed, 0);
            sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(w));
        }
    }
}

/// `LookAtTargetSink`: looks at `LOOK_TARGET` while it is visible.
#[derive(Clone, Debug)]
pub struct LookAtTargetSink;

/// `new LookAtTargetSink(minDuration, maxDuration)`.
pub fn look_at_target_sink(min: i32, max: i32) -> Box<dyn BehaviorControl> {
    Behavior::new(LookAtTargetSink, vec![(Memory::LookTarget, MemoryStatus::ValuePresent)], min, max).boxed()
}

impl Task for LookAtTargetSink {
    fn name(&self) -> &'static str {
        "LookAtTargetSink"
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        match sim.brain(me).look_target().cloned() {
            Some(t) => t.is_visible_by(sim, me),
            None => false,
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::LookTarget);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(t) = sim.brain(me).look_target().cloned() {
            let at = t.current_position(sim);
            sim.mob_look_at(me, at);
        }
    }
}

/// `MoveToTargetSink`: paths to `WALK_TARGET` and follows the path.
#[derive(Clone, Debug)]
pub struct MoveToTargetSink {
    remaining_cooldown: i32,
    path: Option<Path>,
    last_target_pos: Option<Pos>,
    speed_modifier: f32,
    /// A subclass's `checkExtraStartConditions` that refuses before `MoveToTargetSink`'s.
    pub refuse: Option<fn(&Sim, usize) -> bool>,
}

/// `new MoveToTargetSink()`: 150 to 250 ticks.
pub fn move_to_target_sink(refuse: Option<fn(&Sim, usize) -> bool>) -> Box<dyn BehaviorControl> {
    move_to_target_sink_timed(150, 250, refuse)
}

impl MoveToTargetSink {
    /// The task of a `MoveToTargetSink`, for a subclass to wrap.
    pub fn new(refuse: Option<fn(&Sim, usize) -> bool>) -> MoveToTargetSink {
        MoveToTargetSink { remaining_cooldown: 0, path: None, last_target_pos: None, speed_modifier: 0.0, refuse }
    }

    /// Its entry conditions.
    pub fn entry() -> Vec<(Memory, MemoryStatus)> {
        vec![
            (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
            (Memory::Path, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValuePresent),
        ]
    }
}

/// `new MoveToTargetSink(minTimeout, maxTimeout)`.
pub fn move_to_target_sink_timed(
    min: i32,
    max: i32,
    refuse: Option<fn(&Sim, usize) -> bool>,
) -> Box<dyn BehaviorControl> {
    Behavior::new(MoveToTargetSink::new(refuse), MoveToTargetSink::entry(), min, max).boxed()
}

impl MoveToTargetSink {
    /// `reachedTarget`.
    fn reached_target(sim: &Sim, me: usize, w: &WalkTarget) -> bool {
        let t = w.target.current_block_position(sim);
        let b = sim.entities[me].block_pos();
        (t.x - b.x).abs() + (t.y - b.y).abs() + (t.z - b.z).abs() <= w.close_enough
    }

    /// `isWalkTargetSpectator`.
    fn walk_target_spectator(sim: &Sim, w: &WalkTarget) -> bool {
        w.target.entity_uid().and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_spectator(j))
    }

    /// `tryComputePath`.
    fn try_compute_path(&mut self, sim: &mut Sim, me: usize, w: &WalkTarget, time: i64) -> bool {
        let target = w.target.current_block_position(sim);
        self.path = sim.with_nav(me, |s, nav, pm, r| nav.create_path(s, pm, r, target, 0));
        self.speed_modifier = w.speed;
        if MoveToTargetSink::reached_target(sim, me, w) {
            sim.brain_mut(me).erase(Memory::CantReachWalkTargetSince);
        } else {
            let can_reach = self.path.as_ref().is_some_and(|p| p.can_reach());
            let b = sim.brain_mut(me);
            if can_reach {
                b.erase(Memory::CantReachWalkTargetSince);
            } else if !b.has_memory(Memory::CantReachWalkTargetSince) {
                b.set(Memory::CantReachWalkTargetSince, MemoryValue::Long(time));
            }
            if self.path.is_some() {
                return true;
            }
            let towards = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
            let max = std::f32::consts::FRAC_PI_2 as f64;
            // RANDOM: `DefaultRandomPos.getPosTowards(body, 10, 7, ...)`, from the mob's generator.
            if let Some(p) = sim.mob_default_random_pos_towards(me, 10, 7, towards, max) {
                self.path = sim.with_nav(me, |s, nav, pm, r| nav.create_path_xyz(s, pm, r, p, 0));
                return self.path.is_some();
            }
        }
        false
    }

    /// Whether two paths are the same object; the simulator compares their nodes.
    fn same_path(a: Option<&Path>, b: Option<&Path>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), b) => a.same_as(b),
            _ => false,
        }
    }
}

impl Task for MoveToTargetSink {
    fn name(&self) -> &'static str {
        "MoveToTargetSink"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        if let Some(f) = self.refuse
            && f(sim, me)
        {
            return false;
        }
        if self.remaining_cooldown > 0 {
            self.remaining_cooldown -= 1;
            return false;
        }
        let Some(w) = sim.brain(me).walk_target().cloned() else { return false };
        let reached = MoveToTargetSink::reached_target(sim, me, &w);
        let time = sim.time as i64;
        if !reached && self.try_compute_path(sim, me, &w, time) {
            self.last_target_pos = Some(w.target.current_block_position(sim));
            return true;
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        if reached {
            b.erase(Memory::CantReachWalkTargetSince);
        }
        false
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if self.path.is_none() || self.last_target_pos.is_none() {
            return false;
        }
        let Some(w) = sim.brain(me).walk_target().cloned() else { return false };
        let spectator = MoveToTargetSink::walk_target_spectator(sim, &w);
        !sim.mob_nav_done(me) && !MoveToTargetSink::reached_target(sim, me, &w) && !spectator
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(w) = sim.brain(me).walk_target().cloned()
            && !MoveToTargetSink::reached_target(sim, me, &w)
            && sim.mob(me).nav.as_ref().is_some_and(|n| n.is_stuck())
        {
            // RANDOM: `level.getRandom().nextInt(40)`.
            self.remaining_cooldown = sim.random.next_int(40);
        }
        sim.mob_nav_stop(me);
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::Path);
        self.path = None;
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let v = self.path.as_ref().map(|_| MemoryValue::Path);
        sim.brain_mut(me).set_opt(Memory::Path, v);
        let followed = |sim: &Sim| sim.mob(me).nav.as_ref().and_then(|n| n.path()).map(|p| p.next_node_index());
        let new = self.path.as_ref().map(|p| p.next_node_index());
        sim.mob_move_to_path(me, self.path.clone(), self.speed_modifier as f64);
        // `moveTo` goes on along its own path when the new one has the same nodes, while the
        // memory holds the new one.
        let held = self.path.clone().filter(|_| followed(sim).is_some() && followed(sim) != new);
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.hold_path(held);
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        let new_path = sim.mob(me).nav.as_ref().and_then(|n| n.path().cloned());
        if !MoveToTargetSink::same_path(self.path.as_ref(), new_path.as_ref()) {
            let v = new_path.as_ref().map(|_| MemoryValue::Path);
            self.path = new_path.clone();
            sim.brain_mut(me).set_opt(Memory::Path, v);
        }
        if let Some(n) = sim.mob_mut(me).nav.as_mut() {
            n.hold_path(None);
        }
        if new_path.is_some()
            && let Some(last) = self.last_target_pos
            && let Some(w) = sim.brain(me).walk_target().cloned()
        {
            let t = w.target.current_block_position(sim);
            let (dx, dy, dz) = ((t.x - last.x) as f64, (t.y - last.y) as f64, (t.z - last.z) as f64);
            if dx * dx + dy * dy + dz * dz > 4.0 && self.try_compute_path(sim, me, &w, sim.time as i64) {
                self.last_target_pos = Some(w.target.current_block_position(sim));
                self.start(sim, me, time);
            }
        }
    }
}

/// `CountDownCooldownTicks`: counts a memory down to zero, then erases it.
#[derive(Clone, Debug)]
pub struct CountDownCooldownTicks {
    pub memory: Memory,
}

/// `new CountDownCooldownTicks(memory)`.
pub fn count_down_cooldown_ticks(memory: Memory) -> Box<dyn BehaviorControl> {
    Behavior::with_default_duration(CountDownCooldownTicks { memory }, vec![(memory, MemoryStatus::ValuePresent)])
        .boxed()
}

impl Task for CountDownCooldownTicks {
    fn name(&self) -> &'static str {
        "CountDownCooldownTicks"
    }

    fn times_out(&self) -> bool {
        false
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain(me).get_int(self.memory).is_some_and(|v| v > 0)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(v) = sim.brain(me).get_int(self.memory) {
            sim.brain_mut(me).set(self.memory, MemoryValue::Int(v - 1));
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(self.memory);
    }
}

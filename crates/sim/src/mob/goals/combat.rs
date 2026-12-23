//! Goals of fighting: `MeleeAttackGoal` (and `ZombieAttackGoal`), `LeapAtTargetGoal`,
//! `MoveTowardsTargetGoal`, `OcelotAttackGoal`.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::util::{adjusted_tick_delay, dist_sqr, reduced_tick_delay};
use crate::path::Path;

impl Sim {
    /// `navigation.createPath(entity, reach)`.
    pub fn mob_create_path_to(&mut self, i: usize, j: usize, reach: i32) -> Option<Path> {
        let target = self.entities[j].block_pos();
        let i = self.mob_steered(i);
        self.with_nav(i, |sim, nav, pm, r| nav.create_path_to_entity(sim, pm, r, target, reach))
    }

    /// `navigation.moveTo(path, speed)`.
    pub fn mob_move_to_path(&mut self, i: usize, path: Option<Path>, speed: f64) -> bool {
        let i = self.mob_steered(i);
        self.with_nav(i, |sim, nav, pm, _| nav.move_to_path(sim, pm, path, speed))
    }

    /// `navigation.moveTo(entity, reach, speed)`.
    pub fn mob_move_to_entity_within(&mut self, i: usize, j: usize, reach: i32, speed: f64) -> bool {
        let target = self.entities[j].block_pos();
        let i = self.mob_steered(i);
        self.with_nav(i, |sim, nav, pm, r| nav.move_to_entity_within(sim, pm, r, target, reach, speed))
    }
}

/// `MeleeAttackGoal`: chases the target along a path, recomputed now and then, and hits it when
/// in reach and in sight, every `attack_interval` ticks (20 but for a frostbite's).
#[derive(Clone, Debug)]
pub struct MeleeAttackGoal {
    pub speed_modifier: f64,
    pub following_target_even_if_not_seen: bool,
    path: Option<Path>,
    pathed_target: [f64; 3],
    ticks_until_next_path_recalculation: i32,
    pub ticks_until_next_attack: i32,
    pub attack_interval: i32,
    last_can_use_check: i64,
}

impl MeleeAttackGoal {
    pub fn new(speed_modifier: f64, following_target_even_if_not_seen: bool) -> MeleeAttackGoal {
        MeleeAttackGoal {
            speed_modifier,
            following_target_even_if_not_seen,
            path: None,
            pathed_target: [0.0; 3],
            ticks_until_next_path_recalculation: 0,
            ticks_until_next_attack: 0,
            attack_interval: 20,
            last_can_use_check: 0,
        }
    }

    /// `canPerformAttack`.
    fn can_perform_attack(&self, sim: &mut Sim, me: usize, t: usize) -> bool {
        self.ticks_until_next_attack <= 0 && sim.mob_within_melee_range(me, t) && sim.mob_has_line_of_sight(me, t)
    }
}

impl Goal for MeleeAttackGoal {
    goal_basics!("MeleeAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let time = sim.time as i64;
        if time - self.last_can_use_check < 20 {
            return false;
        }
        self.last_can_use_check = time;
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.is_alive(t) {
            return false;
        }
        self.path = sim.mob_create_path_to(me, t, 0);
        self.path.is_some() || sim.mob_within_melee_range(me, t)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.is_alive(t) {
            return false;
        }
        if !self.following_target_even_if_not_seen {
            return !sim.mob_nav_done(me);
        }
        let at = sim.entities[t].block_pos();
        sim.mob_within_home(me, at) && !(sim.is_player(t) && (sim.is_spectator(t) || sim.is_creative(t)))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let path = self.path.clone();
        sim.mob_move_to_path(me, path, self.speed_modifier);
        sim.mob_mut(me).aggressive = true;
        self.ticks_until_next_path_recalculation = 0;
        self.ticks_until_next_attack = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        // `EntitySelector.NO_CREATIVE_OR_SPECTATOR`: a creative or spectator player is let go.
        if let Some(t) = sim.mob_target(me)
            && sim.is_player(t)
            && (sim.is_spectator(t) || sim.is_creative(t))
        {
            sim.mob_set_target(me, None);
        }
        sim.mob_mut(me).aggressive = false;
        sim.mob_nav_stop(me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
        self.ticks_until_next_path_recalculation = (self.ticks_until_next_path_recalculation - 1).max(0);
        let seen = self.following_target_even_if_not_seen || sim.mob_has_line_of_sight(me, t);
        if seen && self.ticks_until_next_path_recalculation <= 0 {
            let tp = sim.entities[t].pos;
            let recalc = self.pathed_target == [0.0; 3] || dist_sqr(tp, self.pathed_target) >= 1.0 || {
                // RANDOM: `this.mob.getRandom().nextFloat() < 0.05F`.
                sim.entities[me].random.next_float() < 0.05
            };
            if recalc {
                self.pathed_target = tp;
                // RANDOM: `4 + this.mob.getRandom().nextInt(7)`.
                self.ticks_until_next_path_recalculation = 4 + sim.entities[me].random.next_int(7);
                let d = sim.dist_sqr_between(me, t);
                if d > 1024.0 {
                    self.ticks_until_next_path_recalculation += 10;
                } else if d > 256.0 {
                    self.ticks_until_next_path_recalculation += 5;
                }
                if !sim.mob_move_to_entity_within(me, t, 0, self.speed_modifier) {
                    self.ticks_until_next_path_recalculation += 15;
                }
                self.ticks_until_next_path_recalculation =
                    adjusted_tick_delay(true, self.ticks_until_next_path_recalculation);
            }
        }
        self.ticks_until_next_attack = (self.ticks_until_next_attack - 1).max(0);
        // `checkAndPerformAttack`.
        if self.can_perform_attack(sim, me, t) {
            self.ticks_until_next_attack = adjusted_tick_delay(true, self.attack_interval);
            sim.mob_do_hurt_target(me, t);
        }
    }
}

/// `LeapAtTargetGoal`: jumps at a target 2 to 4 blocks away.
#[derive(Clone, Debug)]
pub struct LeapAtTargetGoal {
    target: Option<u64>,
    pub yd: f32,
}

impl LeapAtTargetGoal {
    pub fn new(yd: f32) -> LeapAtTargetGoal {
        LeapAtTargetGoal { target: None, yd }
    }
}

impl Goal for LeapAtTargetGoal {
    goal_basics!("LeapAtTargetGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_has_controlling_passenger(me) {
            return false;
        }
        let target = sim.mob_target(me);
        self.target = target.map(|t| sim.entities[t].uid);
        let Some(t) = target else { return false };
        let d = sim.dist_sqr_between(me, t);
        if !(4.0..=16.0).contains(&d) {
            return false;
        }
        if !sim.entities[me].on_ground {
            return false;
        }
        // RANDOM: `this.mob.getRandom().nextInt(reducedTickDelay(5)) == 0`.
        sim.entities[me].random.next_int(reduced_tick_delay(5)) == 0
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.entities[me].on_ground
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = self.target.and_then(|u| sim.index_of(u)) else { return };
        let v = sim.entities[me].vel;
        let (a, b) = (sim.entities[me].pos, sim.entities[t].pos);
        let mut delta = [b[0] - a[0], 0.0, b[2] - a[2]];
        let len = delta[0] * delta[0] + delta[2] * delta[2];
        if len > 1.0e-7 {
            let n = crate::entity::normalize(delta);
            delta = [n[0] * 0.4 + v[0] * 0.2, 0.0, n[2] * 0.4 + v[2] * 0.2];
        }
        sim.entities[me].vel = [delta[0], self.yd as f64, delta[2]];
    }
}

/// `ZombieAttackGoal`: a [`MeleeAttackGoal`] that raises the zombie's arms (`setAggressive`)
/// once it has chased 5 ticks and is past half its attack interval.
#[derive(Clone, Debug)]
pub struct ZombieAttackGoal {
    pub base: MeleeAttackGoal,
    raise_arm_ticks: i32,
}

impl ZombieAttackGoal {
    /// `new ZombieAttackGoal(zombie, speedModifier, trackTarget)`.
    pub fn new(speed_modifier: f64, track_target: bool) -> ZombieAttackGoal {
        ZombieAttackGoal { base: MeleeAttackGoal::new(speed_modifier, track_target), raise_arm_ticks: 0 }
    }

    /// `new ZombieAttackGoal(zombie, speedModifier, trackTarget, attackInterval)`.
    pub fn with_interval(speed_modifier: f64, track_target: bool, attack_interval: i32) -> ZombieAttackGoal {
        let mut goal = ZombieAttackGoal::new(speed_modifier, track_target);
        goal.base.attack_interval = attack_interval;
        goal
    }
}

impl Goal for ZombieAttackGoal {
    goal_basics!("ZombieAttackGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        self.raise_arm_ticks = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
        sim.mob_mut(me).aggressive = false;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        self.raise_arm_ticks += 1;
        // `getAttackInterval`.
        let interval = adjusted_tick_delay(true, self.base.attack_interval);
        sim.mob_mut(me).aggressive = self.raise_arm_ticks >= 5 && self.base.ticks_until_next_attack < interval / 2;
    }
}

/// `MoveTowardsTargetGoal`: walks toward its target, when within `within`, a random spot at a
/// time.
#[derive(Clone, Debug)]
pub struct MoveTowardsTargetGoal {
    target: Option<u64>,
    wanted: [f64; 3],
    pub speed_modifier: f64,
    pub within: f32,
}

impl MoveTowardsTargetGoal {
    /// `new MoveTowardsTargetGoal(mob, speedModifier, within)`.
    pub fn new(speed_modifier: f64, within: f32) -> MoveTowardsTargetGoal {
        MoveTowardsTargetGoal { target: None, wanted: [0.0; 3], speed_modifier, within }
    }
}

impl Goal for MoveTowardsTargetGoal {
    goal_basics!("MoveTowardsTargetGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let t = sim.mob_target(me);
        self.target = t.map(|t| sim.entities[t].uid);
        let Some(t) = t else { return false };
        if sim.dist_sqr_between(t, me) > (self.within * self.within) as f64 {
            return false;
        }
        let at = sim.entities[t].pos;
        let Some(pos) = sim.mob_default_random_pos_towards(me, 16, 7, at, std::f32::consts::FRAC_PI_2 as f64) else {
            return false;
        };
        self.wanted = pos;
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = self.target.and_then(|u| sim.index_of(u)) else { return false };
        !sim.mob_nav_done(me) && sim.is_alive(t) && sim.dist_sqr_between(t, me) < (self.within * self.within) as f64
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.target = None;
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.wanted, self.speed_modifier);
    }
}

/// `OcelotAttackGoal`: runs at its target, faster when close, slower further off, and bites it
/// every 20 ticks within twice its width.
#[derive(Clone, Debug, Default)]
pub struct OcelotAttackGoal {
    target: Option<u64>,
    attack_time: i32,
}

impl OcelotAttackGoal {
    pub fn new() -> OcelotAttackGoal {
        OcelotAttackGoal::default()
    }
}

impl Goal for OcelotAttackGoal {
    goal_basics!("OcelotAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        self.target = Some(sim.entities[t].uid);
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = self.target.and_then(|u| sim.index_of(u)) else { return false };
        if !sim.is_alive(t) {
            return false;
        }
        if sim.dist_sqr_between(me, t) > 225.0 {
            return false;
        }
        !sim.mob_nav_done(me) || self.can_use(sim, me)
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.target = None;
        sim.mob_nav_stop(me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = self.target.and_then(|u| sim.index_of(u)) else { return };
        sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
        let w = sim.entities[me].size().0 * 2.0;
        let melee = (w * w) as f64;
        let d = sim.dist_sqr_between(me, t);
        let mut speed = 0.8;
        if d > melee && d < 16.0 {
            speed = 1.33;
        } else if d < 225.0 {
            speed = 0.6;
        }
        sim.mob_move_to_entity(me, t, speed);
        self.attack_time = (self.attack_time - 1).max(0);
        if !(d > melee) && self.attack_time <= 0 {
            self.attack_time = 20;
            sim.mob_do_hurt_target(me, t);
        }
    }
}

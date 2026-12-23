//! Goals of shooting and using items: `RangedAttackGoal`, `RangedBowAttackGoal`,
//! `RangedCrossbowAttackGoal`, `UseItemGoal`. The shot itself is the kind's
//! [`MobKind::perform_ranged_attack`](crate::mob::MobKind::perform_ranged_attack).

use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::using::crossbow_charge_duration;
use crate::world::Stack;

/// `RangedAttackGoal`: chases the target until it is within `attackRadius` and seen for 5
/// ticks, and shoots every `attackIntervalMin` to `attackIntervalMax` ticks, sooner when close.
#[derive(Clone, Debug)]
pub struct RangedAttackGoal {
    target: Option<u64>,
    pub attack_time: i32,
    pub speed_modifier: f64,
    see_time: i32,
    pub attack_interval_min: i32,
    pub attack_interval_max: i32,
    pub attack_radius: f32,
    attack_radius_sqr: f32,
    /// `stopWhenInRange`.
    pub stop_when_in_range: bool,
}

impl RangedAttackGoal {
    /// `new RangedAttackGoal(mob, speedModifier, attackInterval, attackRadius)`.
    pub fn new(speed_modifier: f64, attack_interval: i32, attack_radius: f32) -> RangedAttackGoal {
        RangedAttackGoal::with(speed_modifier, attack_interval, attack_interval, attack_radius)
    }

    /// `new RangedAttackGoal(mob, speedModifier, attackIntervalMin, attackIntervalMax,
    /// attackRadius)`.
    pub fn with(speed_modifier: f64, min: i32, max: i32, attack_radius: f32) -> RangedAttackGoal {
        RangedAttackGoal {
            target: None,
            attack_time: -1,
            speed_modifier,
            see_time: 0,
            attack_interval_min: min,
            attack_interval_max: max,
            attack_radius,
            attack_radius_sqr: attack_radius * attack_radius,
            stop_when_in_range: true,
        }
    }

    /// The second half of `canContinueToUse`: the last target lives and the path goes on.
    pub(crate) fn still_going_to_target(&self, sim: &Sim, me: usize) -> bool {
        let alive = self.target.and_then(|u| sim.index_of(u)).is_some_and(|t| sim.is_alive(t));
        alive && !sim.mob_nav_done(me)
    }
}

impl Goal for RangedAttackGoal {
    goal_basics!("RangedAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        match sim.mob_target(me) {
            Some(t) if sim.is_alive(t) => {
                self.target = Some(sim.entities[t].uid);
                true
            }
            _ => false,
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_use(sim, me) || self.still_going_to_target(sim, me)
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.target = None;
        self.see_time = 0;
        self.attack_time = -1;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = self.target.and_then(|u| sim.index_of(u)) else { return };
        let d = sim.dist_sqr_between(me, t);
        let seen = sim.mob_has_line_of_sight(me, t);
        if seen {
            self.see_time += 1;
        } else {
            self.see_time = 0;
        }
        if !(d > self.attack_radius_sqr as f64) && self.see_time >= 5 && self.stop_when_in_range {
            sim.mob_nav_stop(me);
        } else {
            sim.mob_move_to_entity(me, t, self.speed_modifier);
        }
        sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
        self.attack_time -= 1;
        if self.attack_time == 0 {
            if !seen {
                return;
            }
            let dist = d.sqrt() as f32 / self.attack_radius;
            let power = crate::mob::util::clamp(dist, 0.1, 1.0);
            let kind = sim.mob_kind(me);
            kind.perform_ranged_attack(sim, me, t, power);
            let span = (self.attack_interval_max - self.attack_interval_min) as f32;
            self.attack_time = (dist * span + self.attack_interval_min as f32).floor() as i32;
        } else if self.attack_time < 0 {
            let delta = d.sqrt() / self.attack_radius as f64;
            let (a, b) = (self.attack_interval_min as f64, self.attack_interval_max as f64);
            self.attack_time = (a + delta * (b - a)).floor() as i32;
        }
    }
}

/// `BowItem.getPowerForTime`.
pub fn bow_power_for_time(time_held: i32) -> f32 {
    let mut pow = time_held as f32 / 20.0;
    pow = (pow * pow + pow * 2.0) / 3.0;
    if pow > 1.0 { 1.0 } else { pow }
}

/// `RangedBowAttackGoal`: a monster holding a bow closes in, then strafes about its target,
/// drawing the bow for 20 ticks before each shot.
#[derive(Clone, Debug)]
pub struct RangedBowAttackGoal {
    pub speed_modifier: f64,
    pub attack_interval_min: i32,
    attack_radius_sqr: f32,
    pub attack_time: i32,
    see_time: i32,
    strafing_clockwise: bool,
    strafing_backwards: bool,
    strafing_time: i32,
}

impl RangedBowAttackGoal {
    pub fn new(speed_modifier: f64, attack_interval_min: i32, attack_radius: f32) -> RangedBowAttackGoal {
        RangedBowAttackGoal {
            speed_modifier,
            attack_interval_min,
            attack_radius_sqr: attack_radius * attack_radius,
            attack_time: -1,
            see_time: 0,
            strafing_clockwise: false,
            strafing_backwards: false,
            strafing_time: -1,
        }
    }

    /// `setMinAttackInterval`.
    pub fn set_min_attack_interval(&mut self, ticks: i32) {
        self.attack_interval_min = ticks;
    }

    /// `isHoldingBow`.
    fn holding_bow(sim: &Sim, me: usize) -> bool {
        sim.mob_is_holding(me, "minecraft:bow")
    }
}

impl Goal for RangedBowAttackGoal {
    goal_basics!("RangedBowAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_some() && RangedBowAttackGoal::holding_bow(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        (self.can_use(sim, me) || !sim.mob_nav_done(me)) && RangedBowAttackGoal::holding_bow(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_mut(me).aggressive = true;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_mut(me).aggressive = false;
        self.see_time = 0;
        self.attack_time = -1;
        sim.mob_stop_using_item(me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        let d = sim.dist_sqr_between(me, t);
        let seen = sim.mob_has_line_of_sight(me, t);
        let had = self.see_time > 0;
        if seen != had {
            self.see_time = 0;
        }
        if seen {
            self.see_time += 1;
        } else {
            self.see_time -= 1;
        }
        if !(d > self.attack_radius_sqr as f64) && self.see_time >= 20 {
            sim.mob_nav_stop(me);
            self.strafing_time += 1;
        } else {
            sim.mob_move_to_entity(me, t, self.speed_modifier);
            self.strafing_time = -1;
        }
        if self.strafing_time >= 20 {
            let r = &mut sim.entities[me].random;
            // RANDOM: `this.mob.getRandom().nextFloat() < 0.3`.
            if (r.next_float() as f64) < 0.3 {
                self.strafing_clockwise = !self.strafing_clockwise;
            }
            // RANDOM: `this.mob.getRandom().nextFloat() < 0.3`.
            if (r.next_float() as f64) < 0.3 {
                self.strafing_backwards = !self.strafing_backwards;
            }
            self.strafing_time = 0;
        }
        if self.strafing_time > -1 {
            if d > (self.attack_radius_sqr * 0.75) as f64 {
                self.strafing_backwards = false;
            } else if d < (self.attack_radius_sqr * 0.25) as f64 {
                self.strafing_backwards = true;
            }
            let forwards = if self.strafing_backwards { -0.5 } else { 0.5 };
            let right = if self.strafing_clockwise { 0.5 } else { -0.5 };
            let steered = sim.mob_steered(me);
            sim.mob_mut(steered).move_control.strafe(forwards, right);
            if let Some(v) = sim.mob_steered_vehicle(me) {
                sim.mob_turn_to(v, t, 30.0, 30.0);
            }
            sim.mob_turn_to(me, t, 30.0, 30.0);
        } else {
            sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
        }
        if sim.mob_is_using_item(me) {
            if !seen && self.see_time < -60 {
                sim.mob_stop_using_item(me);
            } else if seen {
                let pull = sim.mob_ticks_using_item(me);
                if pull >= 20 {
                    sim.mob_stop_using_item(me);
                    let kind = sim.mob_kind(me);
                    kind.perform_ranged_attack(sim, me, t, bow_power_for_time(pull));
                    self.attack_time = self.attack_interval_min;
                }
            }
        } else {
            self.attack_time -= 1;
            if self.attack_time <= 0 && self.see_time >= -60 {
                let hand = sim.mob_weapon_hand(me, "minecraft:bow");
                sim.mob_start_using_item(me, hand);
            }
        }
    }
}

/// `RangedCrossbowAttackGoal.CrossbowState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossbowState {
    Uncharged,
    Charging,
    Charged,
    ReadyToAttack,
}

/// `RangedCrossbowAttackGoal`: a monster holding a crossbow walks up to its target, charges the
/// crossbow, waits 20 to 39 ticks and shoots once it sees the target.
#[derive(Clone, Debug)]
pub struct RangedCrossbowAttackGoal {
    pub crossbow_state: CrossbowState,
    pub speed_modifier: f64,
    attack_radius_sqr: f32,
    see_time: i32,
    attack_delay: i32,
    update_path_delay: i32,
}

impl RangedCrossbowAttackGoal {
    pub fn new(speed_modifier: f64, attack_radius: f32) -> RangedCrossbowAttackGoal {
        RangedCrossbowAttackGoal {
            crossbow_state: CrossbowState::Uncharged,
            speed_modifier,
            attack_radius_sqr: attack_radius * attack_radius,
            see_time: 0,
            attack_delay: 0,
            update_path_delay: 0,
        }
    }

    fn holding_crossbow(sim: &Sim, me: usize) -> bool {
        sim.mob_is_holding(me, "minecraft:crossbow")
    }

    fn valid_target(sim: &Sim, me: usize) -> bool {
        sim.mob_target(me).is_some_and(|t| sim.is_alive(t))
    }

    /// `canRun`.
    fn can_run(&self) -> bool {
        self.crossbow_state == CrossbowState::Uncharged
    }
}

impl Goal for RangedCrossbowAttackGoal {
    goal_basics!("RangedCrossbowAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        RangedCrossbowAttackGoal::valid_target(sim, me) && RangedCrossbowAttackGoal::holding_crossbow(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        RangedCrossbowAttackGoal::valid_target(sim, me)
            && (self.can_use(sim, me) || !sim.mob_nav_done(me))
            && RangedCrossbowAttackGoal::holding_crossbow(sim, me)
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_mut(me).aggressive = false;
        sim.mob_set_target(me, None);
        self.see_time = 0;
        if sim.mob_is_using_item(me) {
            sim.mob_stop_using_item(me);
            let kind = sim.mob_kind(me);
            kind.set_charging_crossbow(sim, me, false);
            // `getUseItem().set(CHARGED_PROJECTILES, EMPTY)`: the use item is already empty
            // once the use stopped, so this changes nothing.
        }
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        let seen = sim.mob_has_line_of_sight(me, t);
        let had = self.see_time > 0;
        if seen != had {
            self.see_time = 0;
        }
        if seen {
            self.see_time += 1;
        } else {
            self.see_time -= 1;
        }
        let d = sim.dist_sqr_between(me, t);
        let needs_to_move = (d > self.attack_radius_sqr as f64 || self.see_time < 5) && self.attack_delay == 0;
        if needs_to_move {
            self.update_path_delay -= 1;
            if self.update_path_delay <= 0 {
                let speed = if self.can_run() { self.speed_modifier } else { self.speed_modifier * 0.5 };
                sim.mob_move_to_entity(me, t, speed);
                // RANDOM: `PATHFINDING_DELAY_RANGE.sample(this.mob.getRandom())`:
                // `UniformInt.of(20, 40)`, `nextInt(21) + 20`.
                self.update_path_delay = sim.entities[me].random.next_int_between(20, 40);
            }
        } else {
            self.update_path_delay = 0;
            sim.mob_nav_stop(me);
        }
        sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
        let kind = sim.mob_kind(me);
        match self.crossbow_state {
            CrossbowState::Uncharged => {
                if !needs_to_move {
                    let hand = sim.mob_weapon_hand(me, "minecraft:crossbow");
                    sim.mob_start_using_item(me, hand);
                    self.crossbow_state = CrossbowState::Charging;
                    kind.set_charging_crossbow(sim, me, true);
                }
            }
            CrossbowState::Charging => {
                if !sim.mob_is_using_item(me) {
                    self.crossbow_state = CrossbowState::Uncharged;
                }
                let pull = sim.mob_ticks_using_item(me);
                let used = sim.mob_use_item(me).cloned();
                if pull >= crossbow_charge_duration(sim, me, used.as_ref()) {
                    sim.mob_release_using_item(me);
                    self.crossbow_state = CrossbowState::Charged;
                    // RANDOM: `20 + this.mob.getRandom().nextInt(20)`.
                    self.attack_delay = 20 + sim.entities[me].random.next_int(20);
                    kind.set_charging_crossbow(sim, me, false);
                }
            }
            CrossbowState::Charged => {
                self.attack_delay -= 1;
                if self.attack_delay == 0 {
                    self.crossbow_state = CrossbowState::ReadyToAttack;
                }
            }
            CrossbowState::ReadyToAttack => {
                if seen {
                    kind.perform_ranged_attack(sim, me, t, 1.0);
                    self.crossbow_state = CrossbowState::Uncharged;
                }
            }
        }
    }
}

/// `UseItemGoal`: when the selector says so, takes an item into the main hand and uses it; when
/// the use ends, the hand is emptied (and the finishing sound, if any, draws its pitch).
#[derive(Clone, Debug)]
pub struct UseItemGoal {
    pub item: Stack,
    /// Whether there is a `finishUsingSound`.
    pub finish_using_sound: bool,
    /// `canUseSelector`.
    pub can_use_selector: fn(&Sim, usize) -> bool,
}

impl UseItemGoal {
    pub fn new(item: Stack, finish_using_sound: bool, can_use_selector: fn(&Sim, usize) -> bool) -> UseItemGoal {
        UseItemGoal { item, finish_using_sound, can_use_selector }
    }
}

impl Goal for UseItemGoal {
    goal_basics!("UseItemGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        (self.can_use_selector)(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_is_using_item(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        // `setItemSlot(MAINHAND, item.copy())`: a drink is not equippable, so no equip sound.
        sim.living_mut(me).equipment[Slot::MainHand as usize] = Some(self.item.clone());
        sim.mob_start_using_item(me, Slot::MainHand);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.living_mut(me).equipment[Slot::MainHand as usize] = None;
        if self.finish_using_sound {
            // RANDOM: `this.mob.getRandom().nextFloat() * 0.2F + 0.9F`, the sound's pitch.
            sim.entities[me].random.next_float();
        }
    }
}

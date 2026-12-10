//! Goals of raiders: `PathfindToRaidGoal`, and the target goals
//! `NearestAttackableWitchTargetGoal` and `NearestHealableRaiderTargetGoal`. Raids are not
//! copied; whether a raider has one is the kind's
//! [`has_active_raid`](crate::mob::MobKind::has_active_raid).

use super::NearestAttackableTargetGoal;
use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, TargetSelector};
use crate::mob::util::reduced_tick_delay;

/// `PathfindToRaidGoal`: a raider in an active raid without a target heads for the raid's
/// center and recruits raiders near it.
#[derive(Clone, Debug, Default)]
pub struct PathfindToRaidGoal {
    recruitment_tick: u32,
}

impl PathfindToRaidGoal {
    pub fn new() -> PathfindToRaidGoal {
        PathfindToRaidGoal::default()
    }
}

impl Goal for PathfindToRaidGoal {
    goal_basics!("PathfindToRaidGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `!getCurrentRaid().isOver()`: there is no raid to ask, so an active raid counts as one
        // going on.
        sim.mob(me).target.is_none()
            && !sim.mob_has_controlling_passenger(me)
            && sim.mob_kind(me).has_active_raid(sim, me)
            && !super::village::is_village(sim, sim.entities[me].block_pos())
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_kind(me).has_active_raid(sim, me) && !super::village::is_village(sim, sim.entities[me].block_pos())
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !sim.mob_kind(me).has_active_raid(sim, me) {
            return;
        }
        if sim.entities[me].ticks > self.recruitment_tick {
            self.recruitment_tick = sim.entities[me].ticks + 20;
            // `recruitNearby(raid)` needs the raid.
        }
        if !sim.mob_is_path_finding(me) {
            // `DefaultRandomPos.getPosTowards(mob, 15, 4, raid center, PI / 2)` needs the raid.
            let p = sim.entities[me].block_pos();
            sim.note(p, "PathfindToRaidGoal: raids are not simulated");
        }
    }
}

/// `NearestAttackableWitchTargetGoal`: a [`NearestAttackableTargetGoal`] a witch can turn off.
#[derive(Clone, Debug)]
pub struct NearestAttackableWitchTargetGoal {
    pub base: NearestAttackableTargetGoal,
    pub can_attack: bool,
}

impl NearestAttackableWitchTargetGoal {
    /// `new NearestAttackableWitchTargetGoal(raider, targetType, randomInterval, mustSee,
    /// mustReach, selector)`.
    pub fn new(
        target_type: EntityFilter,
        random_interval: i32,
        must_see: bool,
        must_reach: bool,
        selector: Option<TargetSelector>,
    ) -> NearestAttackableWitchTargetGoal {
        NearestAttackableWitchTargetGoal {
            base: NearestAttackableTargetGoal::with(target_type, random_interval, must_see, must_reach, selector),
            can_attack: true,
        }
    }

    /// `setCanAttack`.
    pub fn set_can_attack(&mut self, can_attack: bool) {
        self.can_attack = can_attack;
    }
}

impl Goal for NearestAttackableWitchTargetGoal {
    goal_basics!("NearestAttackableWitchTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_attack && self.base.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `NearestHealableRaiderTargetGoal`: in an active raid, half the time, a raider to heal, then
/// waits 200 ticks.
#[derive(Clone, Debug)]
pub struct NearestHealableRaiderTargetGoal {
    pub base: NearestAttackableTargetGoal,
    cooldown: i32,
}

impl NearestHealableRaiderTargetGoal {
    /// `new NearestHealableRaiderTargetGoal(raider, targetType, mustSee, selector)`: interval
    /// 500.
    pub fn new(target_type: EntityFilter, must_see: bool, selector: Option<TargetSelector>) -> Self {
        NearestHealableRaiderTargetGoal {
            base: NearestAttackableTargetGoal::with(target_type, 500, must_see, false, selector),
            cooldown: 0,
        }
    }

    /// `getCooldown`.
    pub fn cooldown(&self) -> i32 {
        self.cooldown
    }

    /// `decrementCooldown`.
    pub fn decrement_cooldown(&mut self) {
        self.cooldown -= 1;
    }
}

impl Goal for NearestHealableRaiderTargetGoal {
    goal_basics!("NearestHealableRaiderTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `!this.mob.getRandom().nextBoolean()`, only once the cooldown is over.
        if self.cooldown > 0 || !sim.entities[me].random.next_bool() {
            return false;
        }
        if !sim.mob_kind(me).has_active_raid(sim, me) {
            return false;
        }
        self.base.find_target(sim, me);
        self.base.target.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.cooldown = reduced_tick_delay(200);
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

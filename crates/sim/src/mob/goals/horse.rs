//! The state of a horse (its temper, standing) belongs to its kind, through the `horse_*` hooks of
//! [`MobKind`](crate::mob::MobKind).

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::util::adjusted_tick_delay;

#[derive(Clone, Debug)]
pub struct RunAroundLikeCrazyGoal {
    pub speed_modifier: f64,
    pos: [f64; 3],
}

impl RunAroundLikeCrazyGoal {
    pub fn new(speed_modifier: f64) -> RunAroundLikeCrazyGoal {
        RunAroundLikeCrazyGoal { speed_modifier, pos: [0.0; 3] }
    }
}

impl Goal for RunAroundLikeCrazyGoal {
    goal_basics!("RunAroundLikeCrazyGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let kind = sim.mob_kind(me);
        let tamed = kind.horse_is_tamed(sim, me);
        if kind.horse_is_mob_controlled(sim, me) || tamed || sim.entities[me].passengers.is_empty() {
            return false;
        }
        let Some(pos) = sim.mob_default_random_pos(me, 5, 4) else { return false };
        self.pos = pos;
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.pos, self.speed_modifier);
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_kind(me).horse_is_tamed(sim, me) && !sim.mob_nav_done(me) && !sim.entities[me].passengers.is_empty()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        if kind.horse_is_tamed(sim, me) {
            return;
        }
        if sim.entities[me].random.next_int(adjusted_tick_delay(false, 50)) != 0 {
            return;
        }
        let Some(p) = sim.entities[me].passengers.first().and_then(|u| sim.index_of(*u)) else { return };
        if sim.is_player(p) {
            let (temper, max_temper) = kind.horse_temper(sim, me);
            if max_temper > 0 && sim.entities[me].random.next_int(max_temper) < temper {
                kind.horse_tame_with_name(sim, me, p);
                return;
            }
            kind.horse_modify_temper(sim, me, 5);
        }
        sim.eject_passengers(me);
        kind.horse_make_mad(sim, me);
        // Entity event 6, the smoke, is only for clients.
    }
}

#[derive(Clone, Debug)]
pub struct RandomStandGoal {
    next_stand: i32,
}

impl RandomStandGoal {
    pub fn new(sim: &Sim, i: usize) -> RandomStandGoal {
        RandomStandGoal { next_stand: -sim.mob_kind(i).horse_ambient_stand_interval() }
    }
}

impl Goal for RandomStandGoal {
    goal_basics!("RandomStandGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.horse_stand_if_possible(sim, me);
        // `playStandSound` plays at pitch 1, which draws nothing.
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.next_stand += 1;
        if self.next_stand > 0 && sim.entities[me].random.next_int(1000) < self.next_stand {
            let kind = sim.mob_kind(me);
            self.next_stand = -kind.horse_ambient_stand_interval();
            // RANDOM: this draws only when the horse is not immobile.
            !kind.is_immobile(sim, me) && sim.entities[me].random.next_int(10) == 0
        } else {
            false
        }
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }
}

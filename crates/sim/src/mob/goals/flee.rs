//! Goals of keeping away: `AvoidEntityGoal`, `FleeSunGoal`, `RestrictSunGoal`.

use super::{LivingTest, bright_outside, no_creative_or_spectator};
use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::dist_sqr;
use crate::path::{NavKind, Path};

/// `AvoidEntityGoal`: when an entity of a class it fears comes within `max_dist`, runs to a
/// place away from it, walking, and sprinting while it is within 7 blocks.
#[derive(Clone, Debug)]
pub struct AvoidEntityGoal {
    pub walk_speed_modifier: f64,
    pub sprint_speed_modifier: f64,
    /// `toAvoid`, by entity id.
    pub to_avoid: Option<u64>,
    pub max_dist: f32,
    path: Option<Path>,
    pub avoid_class: EntityFilter,
    /// `avoidPredicate`.
    pub avoid_predicate: LivingTest,
    /// `predicateOnAvoidEntity`.
    pub predicate_on_avoid_entity: LivingTest,
}

impl AvoidEntityGoal {
    /// `new AvoidEntityGoal(mob, avoidClass, maxDist, walkSpeedModifier, sprintSpeedModifier)`:
    /// creative and spectator players are not feared (`EntitySelector.NO_CREATIVE_OR_SPECTATOR`).
    pub fn new(avoid_class: EntityFilter, max_dist: f32, walk: f64, sprint: f64) -> AvoidEntityGoal {
        AvoidEntityGoal::with(avoid_class, |_, _| true, max_dist, walk, sprint, no_creative_or_spectator)
    }

    /// `new AvoidEntityGoal(mob, avoidClass, avoidPredicate, maxDist, walkSpeedModifier,
    /// sprintSpeedModifier, predicateOnAvoidEntity)`.
    pub fn with(
        avoid_class: EntityFilter,
        avoid_predicate: LivingTest,
        max_dist: f32,
        walk: f64,
        sprint: f64,
        predicate_on_avoid_entity: LivingTest,
    ) -> AvoidEntityGoal {
        AvoidEntityGoal {
            walk_speed_modifier: walk,
            sprint_speed_modifier: sprint,
            to_avoid: None,
            max_dist,
            path: None,
            avoid_class,
            avoid_predicate,
            predicate_on_avoid_entity,
        }
    }

    /// `new AvoidEntityGoal(mob, avoidClass, maxDist, walkSpeedModifier, sprintSpeedModifier,
    /// predicateOnAvoidEntity)`.
    pub fn with_predicate(
        avoid_class: EntityFilter,
        max_dist: f32,
        walk: f64,
        sprint: f64,
        predicate_on_avoid_entity: LivingTest,
    ) -> AvoidEntityGoal {
        AvoidEntityGoal::with(avoid_class, |_, _| true, max_dist, walk, sprint, predicate_on_avoid_entity)
    }
}

impl Goal for AvoidEntityGoal {
    goal_basics!("AvoidEntityGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let d = self.max_dist as f64;
        let area = inflate(&sim.entities[me].aabb(), d, 3.0, d);
        // `avoidEntityTargeting`: for combat within `maxDist`, its selector both predicates. The
        // predicates read nothing the other tests change, so they are applied first here.
        let (a, b) = (self.predicate_on_avoid_entity, self.avoid_predicate);
        let list: Vec<usize> =
            sim.living_in(&area, self.avoid_class).into_iter().filter(|&j| a(sim, j) && b(sim, j)).collect();
        let t = Targeting::combat().range(d);
        let at = sim.entities[me].pos;
        let found = sim.nearest_of(list, &t, Some(me), at);
        self.to_avoid = found.map(|j| sim.entities[j].uid);
        let Some(j) = found else { return false };
        let avoid = sim.entities[j].pos;
        let Some(pos) = sim.mob_default_random_pos_away(me, 16, 7, avoid) else { return false };
        if dist_sqr(avoid, pos) < sim.dist_sqr_between(j, me) {
            return false;
        }
        self.path = sim.mob_create_path_at(me, pos, 0);
        self.path.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let path = self.path.clone();
        sim.mob_move_to_path(me, path, self.walk_speed_modifier);
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.to_avoid = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.to_avoid.and_then(|u| sim.index_of(u)) else { return };
        let speed =
            if sim.dist_sqr_between(me, j) < 49.0 { self.sprint_speed_modifier } else { self.walk_speed_modifier };
        sim.mob_nav_set_speed(me, speed);
    }
}

/// `FleeSunGoal`: a mob burning in the sun walks to a shaded place where it would rather be.
#[derive(Clone, Debug)]
pub struct FleeSunGoal {
    wanted: [f64; 3],
    pub speed_modifier: f64,
}

impl FleeSunGoal {
    pub fn new(speed_modifier: f64) -> FleeSunGoal {
        FleeSunGoal { wanted: [0.0; 3], speed_modifier }
    }

    /// `setWantedPos`.
    pub fn set_wanted_pos(&mut self, sim: &mut Sim, me: usize) -> bool {
        match FleeSunGoal::hide_pos(sim, me) {
            Some(p) => {
                self.wanted = p;
                true
            }
            None => false,
        }
    }

    /// `getHidePos`: ten tries within 10 blocks across and 3 up or down for a place out of the
    /// sky the mob likes less than nothing.
    pub fn hide_pos(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
        let pos = sim.entities[me].block_pos();
        for _ in 0..10 {
            let r = &mut sim.entities[me].random;
            // RANDOM: `random.nextInt(20) - 10`, `random.nextInt(6) - 3`, `random.nextInt(20) - 10`.
            let x = r.next_int(20) - 10;
            let y = r.next_int(6) - 3;
            let z = r.next_int(20) - 10;
            let p = rdk_core::Pos::new(pos.x + x, pos.y + y, pos.z + z);
            if !sim.can_see_sky(p) && sim.walk_target_value(me, p) < 0.0 {
                return Some([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]);
            }
        }
        None
    }
}

impl Goal for FleeSunGoal {
    goal_basics!("FleeSunGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_target(me).is_some() || !bright_outside(sim) || !sim.on_fire(me) {
            return false;
        }
        if !sim.can_see_sky(sim.entities[me].block_pos()) {
            return false;
        }
        if sim.living(me).item(Slot::Head).is_some() {
            return false;
        }
        self.set_wanted_pos(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.wanted, self.speed_modifier);
    }
}

/// `RestrictSunGoal`: by day, a mob with nothing on its head keeps its paths out of the sun
/// (`GroundPathNavigation.setAvoidSun`).
#[derive(Clone, Debug, Default)]
pub struct RestrictSunGoal;

impl RestrictSunGoal {
    pub fn new() -> RestrictSunGoal {
        RestrictSunGoal
    }
}

impl Goal for RestrictSunGoal {
    goal_basics!("RestrictSunGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        bright_outside(sim) && sim.living(me).item(Slot::Head).is_none() && sim.mob_has_ground_nav(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let steered = sim.mob_steered(me);
        if let Some(n) = sim.mob_mut(steered).nav.as_mut()
            && matches!(n.kind, NavKind::Ground | NavKind::WallClimber)
        {
            n.avoid_sun = true;
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let steered = sim.mob_steered(me);
        if let Some(n) = sim.mob_mut(steered).nav.as_mut()
            && matches!(n.kind, NavKind::Ground | NavKind::WallClimber)
        {
            n.avoid_sun = false;
        }
    }
}

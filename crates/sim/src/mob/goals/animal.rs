//! Goals of animals: `BreedGoal`, `TemptGoal`, `FollowParentGoal`.

use super::ItemTest;
use crate::Sim;
use crate::goal_basics;
use crate::living::Slot;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, dist_sqr, reduced_tick_delay};
use crate::world::Stack;

/// `BreedGoal`: an animal in love finds a partner of its own class within 8 blocks, walks to it,
/// and after 60 ticks together close by, they breed.
#[derive(Clone, Debug)]
pub struct BreedGoal {
    pub partner: Option<u64>,
    love_time: i32,
    pub speed_modifier: f64,
    /// `partnerClass`: by default the animal's own class.
    pub partner_class: Option<&'static str>,
}

impl BreedGoal {
    pub fn new(speed_modifier: f64) -> BreedGoal {
        BreedGoal { partner: None, love_time: 0, speed_modifier, partner_class: None }
    }

    /// `getFreePartner`.
    fn free_partner(&self, sim: &mut Sim, me: usize) -> Option<usize> {
        // `PARTNER_TARGETING`: non-combat, range 8, ignoring line of sight.
        let t = Targeting::non_combat().range(8.0).ignore_line_of_sight();
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let filter = match self.partner_class {
            Some(c) => EntityFilter::Class(c),
            None => EntityFilter::Type(own_type(sim, me)),
        };
        let found = sim.nearby_targeted(filter, &t, me, &area);
        let mut dist = f64::MAX;
        let mut partner = None;
        for j in found {
            if sim.animal_can_mate(me, j) && !sim.is_panicking(j) && sim.dist_sqr_between(me, j) < dist {
                partner = Some(j);
                dist = sim.dist_sqr_between(me, j);
            }
        }
        partner
    }
}

/// The entity type of mob `i` as a `'static` id, for class filters (`getClass()`).
fn own_type(sim: &Sim, i: usize) -> &'static str {
    sim.living(i).info.id
}

impl Goal for BreedGoal {
    goal_basics!("BreedGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.animal_in_love(me) {
            return false;
        }
        let p = self.free_partner(sim, me);
        self.partner = p.map(|j| sim.entities[j].uid);
        self.partner.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return false };
        sim.is_alive(j) && sim.animal_in_love(j) && self.love_time < 60 && !sim.is_panicking(j)
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.partner = None;
        self.love_time = 0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return };
        let x = sim.mob_max_head_x_rot(me);
        sim.mob_look_at_entity_with(me, j, 10.0, x);
        sim.mob_move_to_entity(me, j, self.speed_modifier);
        self.love_time += 1;
        if self.love_time >= adjusted_tick_delay(false, 60) && sim.dist_sqr_between(me, j) < 9.0 {
            sim.animal_spawn_child(me, j);
        }
    }
}

/// `TemptGoal`: follows the nearest player holding an item it likes, keeping 2.5 blocks off,
/// and, if it may be scared, stops when the player moves or turns quickly nearby.
#[derive(Clone, Debug)]
pub struct TemptGoal {
    pub speed_modifier: f64,
    p: [f64; 3],
    p_rot_x: f64,
    p_rot_y: f64,
    pub player: Option<u64>,
    calm_down: i32,
    pub is_running: bool,
    pub items: ItemTest,
    /// What tempts this mob when that depends on the mob (a lambda over `this` in Java): if
    /// set, used in place of `items`.
    pub mob_items: Option<fn(&Sim, usize, &Stack) -> bool>,
    pub can_scare: bool,
    pub stop_distance: f64,
    /// How it stops and goes toward the player.
    pub nav: TemptNav,
    name: &'static str,
    flags: Flags,
}

/// How a [`TemptGoal`] stops and goes toward the player (`stopNavigation`, `navigateTowards`).
#[derive(Clone, Copy, Debug)]
pub enum TemptNav {
    /// `TemptGoal`: its path navigation.
    Path,
    /// `TemptGoal.ForNonPathfinders`: its move control waits, or heads for a point drawn
    /// between it and the player's eyes.
    NonPathfinder,
    /// A subclass's own `stopNavigation` and `navigateTowards(player)`.
    Custom { stop: fn(&mut Sim, usize), towards: fn(&mut Sim, usize, usize) },
}

impl TemptGoal {
    pub fn new(speed_modifier: f64, items: ItemTest, can_scare: bool) -> TemptGoal {
        TemptGoal::with_stop_distance(speed_modifier, items, can_scare, 2.5)
    }

    pub fn with_stop_distance(speed_modifier: f64, items: ItemTest, can_scare: bool, stop_distance: f64) -> Self {
        TemptGoal {
            speed_modifier,
            p: [0.0; 3],
            p_rot_x: 0.0,
            p_rot_y: 0.0,
            player: None,
            calm_down: 0,
            is_running: false,
            items,
            mob_items: None,
            can_scare,
            stop_distance,
            nav: TemptNav::Path,
            name: "TemptGoal",
            flags: Flags::MOVE | Flags::LOOK,
        }
    }

    /// `new TemptGoal.ForNonPathfinders(mob, speedModifier, items, canScare, stopDistance)`,
    /// with what tempts it depending on the mob.
    pub fn for_non_pathfinders(
        speed_modifier: f64,
        items: fn(&Sim, usize, &Stack) -> bool,
        can_scare: bool,
        stop_distance: f64,
    ) -> Self {
        let mut g = TemptGoal::with_stop_distance(speed_modifier, |_, _| false, can_scare, stop_distance);
        g.mob_items = Some(items);
        g.nav = TemptNav::NonPathfinder;
        g.name = "TemptGoal.ForNonPathfinders";
        g
    }

    /// A subclass of `TemptGoal.ForNonPathfinders` with its own name, flags and movement.
    pub fn subclass(mut self, name: &'static str, flags: Flags, nav: TemptNav) -> Self {
        self.name = name;
        self.flags = flags;
        self.nav = nav;
        self
    }

    fn tempts(&self, sim: &Sim, me: usize, stack: &Stack) -> bool {
        match self.mob_items {
            Some(f) => f(sim, me, stack),
            None => (self.items)(sim, stack),
        }
    }

    /// `stopNavigation`.
    fn stop_navigation(&self, sim: &mut Sim, me: usize) {
        match self.nav {
            TemptNav::Path => sim.mob_nav_stop(me),
            TemptNav::NonPathfinder => sim.mob_mut(me).move_control.set_wait(),
            TemptNav::Custom { stop, .. } => stop(sim, me),
        }
    }

    /// `navigateTowards(player)`.
    fn navigate_towards(&self, sim: &mut Sim, me: usize, j: usize) {
        match self.nav {
            TemptNav::Path => {
                sim.mob_move_to_entity(me, j, self.speed_modifier);
            }
            TemptNav::NonPathfinder => {
                let e = &sim.entities[j];
                let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
                let pos = sim.entities[me].pos;
                // RANDOM: `.scale(this.mob.getRandom().nextDouble())`.
                let f = sim.entities[me].random.next_double();
                let t = [(eye[0] - pos[0]) * f + pos[0], (eye[1] - pos[1]) * f + pos[1], (eye[2] - pos[2]) * f + pos[2]];
                let speed = self.speed_modifier;
                sim.mob_mut(me).move_control.set_wanted_position(t[0], t[1], t[2], speed);
            }
            TemptNav::Custom { towards, .. } => towards(sim, me, j),
        }
    }

    fn player_index(&self, sim: &Sim) -> Option<usize> {
        self.player.and_then(|u| sim.index_of(u))
    }
}

impl Goal for TemptGoal {
    fn name(&self) -> &'static str {
        self.name
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn flags(&self) -> Flags {
        self.flags
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.calm_down > 0 {
            self.calm_down -= 1;
            return false;
        }
        let range = sim.living(me).attributes.value("minecraft:tempt_range");
        let t = Targeting::non_combat().ignore_line_of_sight().range(range);
        // `getNearestPlayer(conditions, mob)`: from the mob's feet; the selector (`shouldFollow`)
        // runs inside the test, so only players holding the item count.
        let candidates: Vec<usize> = sim
            .player_indices()
            .into_iter()
            .filter(|&j| {
                let l = sim.living(j);
                l.item(Slot::MainHand).is_some_and(|s| self.tempts(sim, me, s))
                    || l.item(Slot::OffHand).is_some_and(|s| self.tempts(sim, me, s))
            })
            .collect();
        let at = sim.entities[me].pos;
        let found = sim.nearest_of(candidates, &t, Some(me), at);
        self.player = found.map(|j| sim.entities[j].uid);
        self.player.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.can_scare
            && let Some(j) = self.player_index(sim)
        {
            let pp = sim.entities[j].pos;
            let (rx, ry) = (sim.living(j).x_rot as f64, sim.living(j).y_rot as f64);
            if sim.dist_sqr_between(me, j) < 36.0 {
                if dist_sqr(pp, self.p) > 0.010000000000000002 {
                    return false;
                }
                if (rx - self.p_rot_x).abs() > 5.0 || (ry - self.p_rot_y).abs() > 5.0 {
                    return false;
                }
            } else {
                self.p = pp;
            }
            self.p_rot_x = rx;
            self.p_rot_y = ry;
        }
        self.can_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, _me: usize) {
        if let Some(j) = self.player_index(sim) {
            self.p = sim.entities[j].pos;
        }
        self.is_running = true;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.player = None;
        self.stop_navigation(sim, me);
        self.calm_down = reduced_tick_delay(100);
        self.is_running = false;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.player_index(sim) else { return };
        let y = sim.mob_max_head_y_rot(me) + 20.0;
        let x = sim.mob_max_head_x_rot(me);
        sim.mob_look_at_entity_with(me, j, y, x);
        if sim.dist_sqr_between(me, j) < self.stop_distance * self.stop_distance {
            self.stop_navigation(sim, me);
        } else {
            self.navigate_towards(sim, me, j);
        }
    }
}

/// `FollowParentGoal`: a baby keeps within 3 to 16 blocks of the nearest adult of its class.
#[derive(Clone, Debug)]
pub struct FollowParentGoal {
    pub parent: Option<u64>,
    pub speed_modifier: f64,
    time_to_recalc_path: i32,
}

impl FollowParentGoal {
    pub fn new(speed_modifier: f64) -> FollowParentGoal {
        FollowParentGoal { parent: None, speed_modifier, time_to_recalc_path: 0 }
    }
}

impl Goal for FollowParentGoal {
    goal_basics!("FollowParentGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob(me).age >= 0 {
            return false;
        }
        let area = inflate(&sim.entities[me].aabb(), 8.0, 4.0, 8.0);
        let parents = sim.living_in(&area, EntityFilter::Type(own_type(sim, me)));
        let mut closest = None;
        let mut closest_dist = f64::MAX;
        for j in parents {
            if sim.mob(j).age >= 0 {
                let d = sim.dist_sqr_between(me, j);
                if !(d > closest_dist) {
                    closest_dist = d;
                    closest = Some(j);
                }
            }
        }
        let Some(c) = closest else { return false };
        if closest_dist < 9.0 {
            return false;
        }
        self.parent = Some(sim.entities[c].uid);
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob(me).age >= 0 {
            return false;
        }
        let Some(j) = self.parent.and_then(|u| sim.index_of(u)) else { return false };
        if !sim.is_alive(j) {
            return false;
        }
        let d = sim.dist_sqr_between(me, j);
        !(d < 9.0) && !(d > 256.0)
    }

    fn start(&mut self, _sim: &mut Sim, _me: usize) {
        self.time_to_recalc_path = 0;
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.parent = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.time_to_recalc_path -= 1;
        if self.time_to_recalc_path <= 0 {
            self.time_to_recalc_path = adjusted_tick_delay(false, 10);
            if let Some(j) = self.parent.and_then(|u| sim.index_of(u)) {
                sim.mob_move_to_entity(me, j, self.speed_modifier);
            }
        }
    }
}

//! `SulfurCube`: a harmless cube mob that follows players holding what it can swallow, hops
//! after such items on the ground, and splits into two babies when it dies. A swallowed block
//! (its body item) stops its controls and goals and gives it an archetype's physics; the
//! archetypes hang on item tags the game data does not have, so a cube with a body item is only
//! noted.

use super::cube::{CubeExt, CubeType};
use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::control::{LookKind, MoveKind, Operation};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::item_in_tag;
use crate::mob::util::{dist_sqr, reduced_tick_delay};
use crate::mob::{MobExt, MobKind, SpawnReason, Targeting};
use crate::entity::EntityKind;
use crate::world::Stack;

/// `SulfurCube`'s own fields.
#[derive(Clone, Debug)]
pub struct SulfurState {
    pub pickup_timer: i32,
    pub push_sound_cooldown: i32,
    /// `fuse`: -1 when not primed. Only an explosive archetype primes it.
    pub fuse: i32,
}

impl Default for SulfurState {
    fn default() -> SulfurState {
        SulfurState { pickup_timer: 0, push_sound_cooldown: 0, fuse: -1 }
    }
}

/// `minecraft:sulfur_cube`.
#[derive(Debug)]
pub struct SulfurCube;

impl Sim {
    /// `SulfurCube.hasBodyItem`.
    fn sulfur_has_body_item(&self, i: usize) -> bool {
        self.living(i).item(Slot::Body).is_some_and(|s| s.count > 0)
    }
}

/// `SulfurCube.isSwallowableItem`.
fn swallowable(sim: &Sim, stack: &Stack) -> bool {
    item_in_tag(sim, stack, "minecraft:sulfur_cube_swallowable")
}

impl MobKind for SulfurCube {
    /// `AbstractCubeMob.registerGoals` with `SulfurCube.addBehaviourGoals`; it targets nothing.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        sim.cube_register_base_goals(i);
        let m = sim.mob_mut(i);
        m.goals.add(2, TemptGoalForNonPathfinders::new(1.0, TemptItems::SulfurCube, false, 1.0, Flags::LOOK));
        m.goals.add(3, SulfurCubeSearchForItemsGoal { target_item: None });
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.cube_construct(i);
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CubeExt::new(CubeType::SulfurCube)))
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    /// `SulfurCubeMobMoveControl.tick`: nothing with a body item.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.sulfur_has_body_item(i) {
            sim.cube_move_tick(i);
        }
    }

    /// `SulfurCubeLookControl.tick`: with a body item it squares its yaw to the nearest axis.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.sulfur_has_body_item(i) {
            sim.default_look_tick(i, true);
            return;
        }
        let l = sim.living_mut(i);
        // `Mth.wrapDegrees90`.
        let mut close = l.y_rot % 90.0;
        if close >= 45.0 {
            close -= 90.0;
        }
        if close < -45.0 {
            close += 90.0;
        }
        l.y_rot -= close;
        l.y_head_rot = l.y_rot;
    }

    /// `finalizeSpawn`: `AgeableMob`'s (no group data: no baby draw), `Mob`'s, then
    /// `setSpawnSize`, which draws nothing: 1 for a baby, else 2.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.mob_finalize_spawn(i, reason);
        let size = if sim.living(i).is_baby() { 1 } else { 2 };
        sim.cube_set_size(i, size, true);
    }

    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `SulfurCube.tick`: the fuse and priming on power come before `AbstractCubeMob.tick`;
    /// with no archetype there is no explosion data, so neither does anything.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let s = &mut sim.cube_mut(i).sulfur;
        if s.fuse > 0 {
            s.fuse -= 1;
        }
        if sim.sulfur_has_body_item(i) {
            let p = sim.entities[i].block_pos();
            sim.note(
                p,
                "a sulfur cube's swallowed block (its archetype's physics, explosion, contact damage, knockback, and the goals it drops) is not copied",
            );
        }
        sim.cube_tick_pre(i);
    }

    fn tick_post(&self, sim: &mut Sim, i: usize) {
        sim.cube_tick_post(i);
    }

    /// `customServerAiStep`: the pickup and push sound timers run down.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let s = &mut sim.cube_mut(i).sulfur;
        if s.pickup_timer > 0 {
            s.pickup_timer -= 1;
        }
        if s.push_sound_cooldown > 0 {
            s.push_sound_cooldown -= 1;
        }
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        0.0
    }

    fn jump_from_ground(&self, sim: &mut Sim, i: usize) -> bool {
        let power = sim.jump_power(i);
        sim.entities[i].vel[1] = power as f64;
        true
    }

    fn light_magic_value(&self) -> Option<f32> {
        Some(1.0)
    }

    /// `SulfurCube.hurtServer`: with a body item, damage of
    /// `#sulfur_cube_with_block_immune_to` only knocks it back.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.sulfur_has_body_item(i) && src.is("minecraft:sulfur_cube_with_block_immune_to") {
            let p = sim.entities[i].block_pos();
            sim.note(p, "a sulfur cube with a swallowed block is only knocked back, by its archetype, which is not copied");
            return true;
        }
        sim.living_hurt_server(i, src, amount)
    }

    fn on_remove(&self, sim: &mut Sim, i: usize) {
        sim.cube_split(i);
    }

    fn cube_size(&self, sim: &Sim, i: usize) -> Option<i32> {
        Some(sim.cube(i).size)
    }

    /// `SulfurCube.ageBoundaryReached`: a grown cube is size 2.
    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        if sim.mob_ext::<CubeExt>(i).is_some() && !sim.living(i).is_baby() {
            sim.cube_set_size(i, 2, true);
        }
    }
}

/// What a [`TemptGoalForNonPathfinders`] follows players for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemptItems {
    /// A sulfur cube: `#sulfur_cube_food` for a baby, else what it can swallow; and its own
    /// `stopNavigation` and `navigateTowards` (`SulfurCubeTemptGoal`).
    SulfurCube,
    /// A happy ghast: `#happy_ghast_tempt_items` for an adult with no harness, else
    /// `#happy_ghast_food`.
    HappyGhast,
}

// SHARED: replace with mob::goals::TemptGoal.ForNonPathfinders once merged
/// `TemptGoal.ForNonPathfinders`: a `TemptGoal` for a mob with no path navigation, which sets
/// its move control toward a point drawn between it and the player's eyes; and
/// `SulfurCube.SulfurCubeTemptGoal` (`TemptItems::SulfurCube`).
#[derive(Clone, Debug)]
pub struct TemptGoalForNonPathfinders {
    pub speed_modifier: f64,
    p: [f64; 3],
    p_rot_x: f64,
    p_rot_y: f64,
    pub player: Option<u64>,
    calm_down: i32,
    pub is_running: bool,
    pub items: TemptItems,
    pub can_scare: bool,
    pub stop_distance: f64,
    flags: Flags,
}

impl TemptGoalForNonPathfinders {
    pub fn new(speed_modifier: f64, items: TemptItems, can_scare: bool, stop_distance: f64, flags: Flags) -> Self {
        TemptGoalForNonPathfinders {
            speed_modifier,
            p: [0.0; 3],
            p_rot_x: 0.0,
            p_rot_y: 0.0,
            player: None,
            calm_down: 0,
            is_running: false,
            items,
            can_scare,
            stop_distance,
            flags,
        }
    }

    fn player_index(&self, sim: &Sim) -> Option<usize> {
        self.player.and_then(|u| sim.index_of(u))
    }

    fn tempts(&self, sim: &Sim, me: usize, stack: &Stack) -> bool {
        match self.items {
            TemptItems::SulfurCube => {
                if sim.living(me).is_baby() {
                    item_in_tag(sim, stack, "minecraft:sulfur_cube_food")
                } else {
                    swallowable(sim, stack)
                }
            }
            TemptItems::HappyGhast => {
                let l = sim.living(me);
                if l.item(Slot::Body).is_none() && !l.is_baby() {
                    item_in_tag(sim, stack, "minecraft:happy_ghast_tempt_items")
                } else {
                    item_in_tag(sim, stack, "minecraft:happy_ghast_food")
                }
            }
        }
    }

    /// `stopNavigation`.
    fn stop_navigation(&self, sim: &mut Sim, me: usize) {
        if self.items == TemptItems::SulfurCube {
            // `setWantedMovement(0.0)` on the cube's move control.
            let mc = &mut sim.mob_mut(me).move_control;
            mc.speed_modifier = 0.0;
            mc.operation = Operation::MoveTo;
        } else {
            sim.mob_mut(me).move_control.set_wait();
        }
    }

    /// `navigateTowards`.
    fn navigate_towards(&self, sim: &mut Sim, me: usize, j: usize) {
        if self.items == TemptItems::SulfurCube {
            sim.mob_turn_to(me, j, 10.0, 10.0);
            let y = sim.living(me).y_rot;
            sim.cube_set_direction(me, y, true);
            return;
        }
        let e = &sim.entities[j];
        let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        let pos = sim.entities[me].pos;
        // RANDOM: `.scale(this.mob.getRandom().nextDouble())`.
        let f = sim.entities[me].random.next_double();
        let t = [(eye[0] - pos[0]) * f + pos[0], (eye[1] - pos[1]) * f + pos[1], (eye[2] - pos[2]) * f + pos[2]];
        let speed = self.speed_modifier;
        sim.mob_mut(me).move_control.set_wanted_position(t[0], t[1], t[2], speed);
    }
}

impl Goal for TemptGoalForNonPathfinders {
    fn name(&self) -> &'static str {
        if self.items == TemptItems::SulfurCube { "SulfurCubeTemptGoal" } else { "TemptGoal.ForNonPathfinders" }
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

/// `SulfurCube.SulfurCubeSearchForItemsGoal`: an adult hops toward the nearest item it could
/// swallow within eight blocks.
#[derive(Clone, Debug)]
pub struct SulfurCubeSearchForItemsGoal {
    target_item: Option<u64>,
}

impl Goal for SulfurCubeSearchForItemsGoal {
    goal_basics!("SulfurCubeSearchForItemsGoal");

    fn flags(&self) -> Flags {
        Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).is_baby() || sim.cube(me).sulfur.pickup_timer > 0 {
            return false;
        }
        let area = crate::mob::sensing::inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let found = sim.entities_in(&area, |e| {
            matches!(&e.kind, EntityKind::Item { pickup_delay, .. } if *pickup_delay == 0) && e.alive
        });
        let at = sim.entities[me].pos;
        let mut best: Option<(usize, f64)> = None;
        for j in found {
            let EntityKind::Item { stack, .. } = &sim.entities[j].kind else { continue };
            if !swallowable(sim, stack) {
                continue;
            }
            let d = dist_sqr(sim.entities[j].pos, at);
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((j, d));
            }
        }
        self.target_item = best.map(|(j, _)| sim.entities[j].uid);
        self.target_item.is_some()
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if let Some(j) = self.target_item.and_then(|u| sim.index_of(u)) {
            sim.mob_turn_to(me, j, 10.0, 10.0);
        }
        let y = sim.living(me).y_rot;
        sim.cube_set_direction(me, y, true);
    }
}

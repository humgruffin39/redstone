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
use crate::mob::goals::{TemptGoal, TemptNav, item_in_tag};
use crate::mob::util::dist_sqr;
use crate::mob::{MobExt, MobKind, SpawnReason};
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
        // `SulfurCube.SulfurCubeTemptGoal`, a `TemptGoal.ForNonPathfinders`.
        let nav = TemptNav::Custom { stop: sulfur_tempt_stop, towards: sulfur_tempt_towards };
        let g = TemptGoal::for_non_pathfinders(1.0, sulfur_tempts, false, 1.0).subclass("SulfurCubeTemptGoal", Flags::LOOK, nav);
        m.goals.add(2, g);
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

    fn light_value(&self) -> Option<f32> {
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

/// What tempts a `SulfurCubeTemptGoal`: `#sulfur_cube_food` for a baby, else what it can
/// swallow.
fn sulfur_tempts(sim: &Sim, me: usize, stack: &Stack) -> bool {
    if sim.living(me).is_baby() { item_in_tag(sim, stack, "minecraft:sulfur_cube_food") } else { swallowable(sim, stack) }
}

/// `SulfurCubeTemptGoal.stopNavigation`: `setWantedMovement(0.0)` on the cube's move control.
fn sulfur_tempt_stop(sim: &mut Sim, me: usize) {
    let mc = &mut sim.mob_mut(me).move_control;
    mc.speed_modifier = 0.0;
    mc.operation = Operation::MoveTo;
}

/// `SulfurCubeTemptGoal.navigateTowards`: turns to the player and hops that way.
fn sulfur_tempt_towards(sim: &mut Sim, me: usize, j: usize) {
    sim.mob_turn_to(me, j, 10.0, 10.0);
    let y = sim.living(me).y_rot;
    sim.cube_set_direction(me, y, true);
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

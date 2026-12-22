//! `Frog` and the brain of its `Tadpole` (a fish, in [`super::fish`]): frogs long jump toward
//! the blocks they like, croak, swim, eat small slimes and magma cubes with their tongue, look
//! for land, and after breeding lay frogspawn on still water by land; tadpoles swim about and
//! grow up into frogs.

use super::fish::{self, fudge_position_after_size_change};
use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behavior::{GateBehavior, OrderPolicy, RunningPolicy};
use crate::mob::brain::behaviors::combat::{start_attacking, stop_attacking_if_target_invalid_default};
use crate::mob::brain::behaviors::jump::{
    default_acceptable_landing_spot, long_jump_mid_jump, long_jump_to_random_pos,
};
use crate::mob::brain::behaviors::misc::trigger_if;
use crate::mob::brain::behaviors::{
    animal_make_love, animal_panic, count_down_cooldown_ticks, follow_temptation, look_at_target_sink,
    move_to_target_sink, random_stroll, random_stroll_swim, sample, set_entity_look_target_sometimes,
    set_walk_target_from_look_target,
};
use crate::mob::brain::sensors::{IsInWaterSensor, PlayerSensor};
use crate::mob::brain::{
    Activity, Behavior, BehaviorControl, Brain, HurtBySensor, Memory, MemoryStatus, MemoryValue,
    NearestLivingEntitySensor, OneShot, PositionTracker, Sensor, Task, TemptingSensor, Trigger, WalkTarget, priorities,
    run_one,
};
use crate::mob::control::LookKind;
use crate::mob::goals::item_in_tag;
use crate::mob::goals::water::fluid_in_tag;
use crate::mob::util::manhattan_ordered;
use crate::mob::{MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::path::{EvaluatorKind, NavKind, PathType, path_type_static};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::{Dir, Pos};
use std::any::Any;

/// `minecraft:frog`.
#[derive(Debug)]
pub struct Frog;

/// The poses a frog takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrogPose {
    Standing,
    LongJumping,
    Croaking,
    UsingTongue,
}

/// What a `Frog` keeps: `DATA_VARIANT_ID`, its pose, and `DATA_TONGUE_TARGET_ID`.
#[derive(Clone, Debug)]
pub struct FrogExt {
    pub variant: &'static str,
    pub pose: FrogPose,
    pub tongue_target: Option<u64>,
}

impl MobExt for FrogExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &FrogExt {
    sim.mob_ext::<FrogExt>(i).expect("a frog")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut FrogExt {
    sim.mob_ext_mut::<FrogExt>(i).expect("a frog")
}

fn pose(sim: &Sim, i: usize) -> FrogPose {
    sim.mob_ext::<FrogExt>(i).map_or(FrogPose::Standing, |f| f.pose)
}

fn set_pose(sim: &mut Sim, i: usize, p: FrogPose) {
    if let Some(f) = sim.mob_ext_mut::<FrogExt>(i) {
        f.pose = p;
    }
}

/// `FrogAi.TIME_BETWEEN_LONG_JUMPS`.
const TIME_BETWEEN_LONG_JUMPS: (i32, i32) = (100, 140);

/// `i -> i.is(ItemTags.FROG_FOOD)`.
fn frog_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:frog_food")
}

/// `Frog.canEat`: a cube mob only at size 1, and then what frogs eat.
fn can_eat(sim: &Sim, j: usize) -> bool {
    if sim.is_mob(j) && sim.mob_kind(j).cube_size(sim, j).is_some_and(|s| s != 1) {
        return false;
    }
    sim.entity_type_is(j, "minecraft:frog_food")
}

/// `FrogAi.canAttack`: not while breeding.
fn can_attack(sim: &mut Sim, i: usize) -> bool {
    !sim.brain(i).has_memory(Memory::BreedTarget)
}

/// `body.getBrain().getMemory(NEAREST_ATTACKABLE)`.
fn nearest_attackable(sim: &mut Sim, i: usize) -> Option<usize> {
    sim.brain_entity(i, Memory::NearestAttackable)
}

/// `FrogAi.isAcceptableLandingSpot`: out of any fluid, anywhere by a block frogs like, and
/// otherwise the default spot (or anywhere by a trapdoor).
fn acceptable_landing_spot(sim: &Sim, i: usize, pos: Pos) -> bool {
    let below = pos.below();
    if sim.fluid_at(pos).is_some() || sim.fluid_at(below).is_some() || sim.fluid_at(pos.above()).is_some() {
        return false;
    }
    let liked = |p: Pos| sim.p.info(sim.get(p)).has_tag("minecraft:frog_prefer_jump_to");
    if liked(pos) || liked(below) {
        return true;
    }
    let t = path_type_static(sim, pos);
    let below_t = path_type_static(sim, below);
    if t != PathType::Trapdoor && (!sim.p.is_air(sim.get(pos)) || below_t != PathType::Trapdoor) {
        default_acceptable_landing_spot(sim, i, pos)
    } else {
        true
    }
}

/// `getDimensions(Pose.LONG_JUMPING)`: a frog's size does not change with its pose.
fn jumping_dims(sim: &Sim, i: usize) -> (f32, f32) {
    sim.entities[i].size()
}

/// The long jump's `setPose(LONG_JUMPING)` and back to `STANDING`.
fn set_long_jumping(sim: &mut Sim, i: usize, on: bool) {
    if on {
        set_pose(sim, i, FrogPose::LongJumping);
    } else if pose(sim, i) == FrogPose::LongJumping {
        set_pose(sim, i, FrogPose::Standing);
    }
}

/// `FrogAi.initMemories`.
fn init_memories(sim: &mut Sim, i: usize) {
    // RANDOM: `TIME_BETWEEN_LONG_JUMPS.sample(random)` on the level's generator.
    let t = sample(&mut sim.random, TIME_BETWEEN_LONG_JUMPS.0, TIME_BETWEEN_LONG_JUMPS.1);
    sim.brain_mut(i).set(Memory::LongJumpCooldownTicks, MemoryValue::Int(t));
}

/// The frog sensors' tempting: `FROG_TEMPTATIONS`.
fn frog_temptations() -> TemptingSensor {
    TemptingSensor { temptations: |sim, _me, st| frog_food(sim, st) }
}

/// `CollisionContext.of(body)`: whether the block at `pos` has no collision shape for it.
fn no_collision_for(sim: &Sim, me: usize, state_at: Pos, pos: Pos) -> bool {
    let ctx = sim.coll_ctx(me);
    sim.collision_boxes(sim.get(state_at), pos, &ctx).is_empty()
}

// --- behaviors ---------------------------------------------------------------------------------

/// `Croak`: a frog standing out of water croaks for three seconds.
#[derive(Clone, Debug, Default)]
pub struct Croak {
    croak_counter: i32,
}

/// `new Croak()`.
pub fn croak() -> Box<dyn BehaviorControl> {
    Behavior::new(Croak::default(), vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)], 100, 100).boxed()
}

impl Task for Croak {
    fn name(&self) -> &'static str {
        "Croak"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        pose(sim, me) == FrogPose::Standing
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        self.croak_counter < 60
    }

    /// In a liquid it neither croaks nor resets its count.
    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !sim.in_liquid(me) {
            set_pose(sim, me, FrogPose::Croaking);
            self.croak_counter = 0;
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        set_pose(sim, me, FrogPose::Standing);
    }

    fn tick(&mut self, _sim: &mut Sim, _me: usize, _time: i64) {
        self.croak_counter += 1;
    }
}

/// `TryFindLand.create(range, speedModifier)`: a frog in water walks to the first dry spot it
/// can stand on, by Manhattan distance, no more often than every three seconds.
#[derive(Clone, Debug)]
pub struct TryFindLand {
    range: i32,
    speed: f32,
    next_ok_start_time: i64,
}

pub fn try_find_land(range: i32, speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(TryFindLand { range, speed, next_ok_start_time: 0 })
}

impl Trigger for TryFindLand {
    fn name(&self) -> &'static str {
        "TryFindLand"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::LookTarget, MemoryStatus::Registered),
        ];
        let here = sim.entities[me].block_pos();
        if !sim.brain(me).check_all(&conds) || !fluid_in_tag(sim, here, "minecraft:water") {
            return false;
        }
        if time < self.next_ok_start_time {
            self.next_ok_start_time = time + 60;
            return true;
        }
        let r = self.range;
        let found = manhattan_ordered(here, r, r, r, 3 * r).into_iter().find(|&p| {
            (p.x != here.x || p.z != here.z)
                && sim.fluid_at(p).is_none()
                && no_collision_for(sim, me, p, p)
                && sim.sturdy_at(p.below(), Dir::Up)
        });
        if let Some(p) = found {
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
            let walk = WalkTarget { target: PositionTracker::block(p), speed: self.speed, close_enough: 1 };
            b.set(Memory::WalkTarget, MemoryValue::Walk(walk));
        }
        self.next_ok_start_time = time + 60;
        true
    }
}

/// `TryFindLandNearLiquid.create(range, speedModifier, fluidTag)`: a frog out of the fluid
/// walks to the first open spot on solid ground beside an air block over the fluid, no more
/// often than every two seconds.
#[derive(Clone, Debug)]
pub struct TryFindLandNearLiquid {
    range: i32,
    speed: f32,
    fluid_tag: &'static str,
    next_ok_start_time: i64,
}

pub fn try_find_land_near_liquid(range: i32, speed: f32, fluid_tag: &'static str) -> Box<dyn BehaviorControl> {
    OneShot::boxed(TryFindLandNearLiquid { range, speed, fluid_tag, next_ok_start_time: 0 })
}

impl Trigger for TryFindLandNearLiquid {
    fn name(&self) -> &'static str {
        "TryFindLandNearLiquid"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::LookTarget, MemoryStatus::Registered),
        ];
        let here = sim.entities[me].block_pos();
        if !sim.brain(me).check_all(&conds) || fluid_in_tag(sim, here, self.fluid_tag) {
            return false;
        }
        if time < self.next_ok_start_time {
            self.next_ok_start_time = time + 40;
            return true;
        }
        let r = self.range;
        let tag = self.fluid_tag;
        let found = manhattan_ordered(here, r, r, r, 3 * r).into_iter().find(|&p| {
            if p.x == here.x && p.z == here.z {
                return false;
            }
            // The block below's shape is asked for at this position, as the game does.
            if !no_collision_for(sim, me, p, p) || no_collision_for(sim, me, p.below(), p) {
                return false;
            }
            Dir::HORIZONTAL.into_iter().any(|d| {
                let t = p.offset(d);
                sim.p.is_air(sim.get(t)) && fluid_in_tag(sim, t.below(), tag)
            })
        });
        if let Some(p) = found {
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
            let walk = WalkTarget { target: PositionTracker::block(p), speed: self.speed, close_enough: 0 };
            b.set(Memory::WalkTarget, MemoryValue::Walk(walk));
        }
        self.next_ok_start_time = time + 40;
        true
    }
}

/// `TryLaySpawnOnFluidNearLand.create(spawnBlock)`: a pregnant frog on the ground, out of water,
/// lays its spawn on the first open fluid (or block) beside the one it stands on.
#[derive(Clone, Debug)]
pub struct TryLaySpawnOnFluidNearLand {
    spawn_block: &'static str,
}

pub fn try_lay_spawn_on_fluid_near_land(spawn_block: &'static str) -> Box<dyn BehaviorControl> {
    OneShot::boxed(TryLaySpawnOnFluidNearLand { spawn_block })
}

/// `getCollisionShape(level, pos).getFaceShape(UP).isEmpty()`: nothing reaches the top.
fn top_face_empty(sim: &Sim, pos: Pos) -> bool {
    !sim.block_shape(pos).iter().any(|b| b[4] >= 1.0 - 1.0e-7)
}

impl Trigger for TryLaySpawnOnFluidNearLand {
    fn name(&self) -> &'static str {
        "TryLaySpawnOnFluidNearLand"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::WalkTarget, Memory::IsPregnant]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValuePresent),
            (Memory::IsPregnant, MemoryStatus::ValuePresent),
        ];
        if !sim.brain(me).check_all(&conds) || sim.is_in_water(me) || !sim.entities[me].on_ground {
            return false;
        }
        let below = sim.entities[me].block_pos().below();
        for d in Dir::HORIZONTAL {
            let rel = below.offset(d);
            let supports = fluid_in_tag(sim, rel, "minecraft:supports_frogspawn")
                || sim.p.info(sim.get(rel)).has_tag("minecraft:supports_frogspawn");
            if !top_face_empty(sim, rel) || !supports {
                continue;
            }
            let spawn_pos = rel.above();
            if sim.p.is_air(sim.get(spawn_pos))
                && let Some(state) = sim.default_by_id(self.spawn_block)
            {
                sim.set_block(spawn_pos, state, crate::level::flag::ALL);
                let uid = sim.entities[me].uid;
                sim.game_event_at(
                    GameEvent::BlockPlace,
                    spawn_pos,
                    Context::of(Some(Source::Entity(uid)), Some(state)),
                );
                sim.brain_mut(me).erase(Memory::IsPregnant);
                return true;
            }
        }
        true
    }
}

/// `ShootTongue.State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TongueState {
    MoveToTarget,
    CatchAnimation,
    EatAnimation,
    Done,
}

/// `ShootTongue`: walks up to its attack target, pulls it in with its tongue and eats it.
#[derive(Clone, Debug)]
pub struct ShootTongue {
    eat_animation_timer: i32,
    calculate_path_counter: i32,
    state: TongueState,
}

pub fn shoot_tongue() -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::AttackTarget, MemoryStatus::ValuePresent),
        (Memory::IsPanicking, MemoryStatus::ValueAbsent),
    ];
    let t = ShootTongue { eat_animation_timer: 0, calculate_path_counter: 0, state: TongueState::Done };
    Behavior::new(t, entry, 100, 100).boxed()
}

impl ShootTongue {
    /// `canPathfindToTarget`: a path there that ends within 1.75.
    fn can_pathfind_to(sim: &mut Sim, me: usize, t: usize) -> bool {
        sim.mob_create_path_to(me, t, 0).is_some_and(|p| p.dist_to_target() < 1.75)
    }

    /// `addUnreachableTargetToMemory`: up to five, for five seconds.
    fn add_unreachable(sim: &mut Sim, me: usize, uid: u64) {
        let mut list = match sim.brain(me).get(Memory::UnreachableTongueTargets) {
            Some(MemoryValue::Entities(v)) => v.clone(),
            _ => Vec::new(),
        };
        let add = !list.contains(&uid);
        if list.len() == 5 && add {
            list.remove(0);
        }
        if add {
            list.push(uid);
        }
        sim.brain_mut(me).set_with_expiry(Memory::UnreachableTongueTargets, MemoryValue::Entities(list), 100);
    }

    fn target_position(sim: &Sim, t: usize) -> [f64; 3] {
        sim.entities[t].pos
    }

    /// `eatEntity`: the frog attacks it, and what dies is gone at once.
    fn eat_entity(sim: &mut Sim, me: usize) {
        let Some(t) = ext(sim, me).tongue_target.and_then(|u| sim.index_of(u)) else { return };
        if sim.is_alive(t) {
            sim.mob_do_hurt_target(me, t);
            if !sim.is_alive(t) {
                sim.remove_entity(t);
            }
        }
    }
}

impl Task for ShootTongue {
    fn name(&self) -> &'static str {
        "ShootTongue"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return false };
        let reachable = Self::can_pathfind_to(sim, me, t);
        if !reachable {
            sim.brain_mut(me).erase(Memory::AttackTarget);
            let uid = sim.entities[t].uid;
            Self::add_unreachable(sim, me, uid);
        }
        reachable && pose(sim, me) != FrogPose::Croaking && can_eat(sim, t)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let b = sim.brain(me);
        b.has_memory(Memory::AttackTarget) && self.state != TongueState::Done && !b.has_memory(Memory::IsPanicking)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        sim.brain_look_at_entity(me, t);
        ext_mut(sim, me).tongue_target = Some(sim.entities[t].uid);
        let walk = WalkTarget::to_point(Self::target_position(sim, t), 2.0, 0);
        sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(walk));
        self.calculate_path_counter = 10;
        self.state = TongueState::MoveToTarget;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.brain_mut(me).erase(Memory::AttackTarget);
        ext_mut(sim, me).tongue_target = None;
        set_pose(sim, me, FrogPose::Standing);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        ext_mut(sim, me).tongue_target = Some(sim.entities[t].uid);
        match self.state {
            TongueState::MoveToTarget => {
                let (a, b) = (sim.entities[t].pos, sim.entities[me].pos);
                let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if (dist as f32) < 1.75 {
                    set_pose(sim, me, FrogPose::UsingTongue);
                    // `target.position().vectorTo(body.position()).normalize().scale(0.75)`.
                    let n = if dist < 1.0e-5 { [0.0; 3] } else { [d[0] / dist, d[1] / dist, d[2] / dist] };
                    sim.entities[t].vel = [n[0] * 0.75, n[1] * 0.75, n[2] * 0.75];
                    self.eat_animation_timer = 0;
                    self.state = TongueState::CatchAnimation;
                } else if self.calculate_path_counter <= 0 {
                    let walk = WalkTarget::to_point(Self::target_position(sim, t), 2.0, 0);
                    sim.brain_mut(me).set(Memory::WalkTarget, MemoryValue::Walk(walk));
                    self.calculate_path_counter = 10;
                } else {
                    self.calculate_path_counter -= 1;
                }
            }
            TongueState::CatchAnimation => {
                let was = self.eat_animation_timer;
                self.eat_animation_timer += 1;
                if was >= 6 {
                    self.state = TongueState::EatAnimation;
                    Self::eat_entity(sim, me);
                }
            }
            TongueState::EatAnimation => {
                if self.eat_animation_timer >= 10 {
                    self.state = TongueState::Done;
                } else {
                    self.eat_animation_timer += 1;
                }
            }
            TongueState::Done => {}
        }
    }
}

/// `FrogAttackablesSensor`: the nearest visible attackable thing within 10 that a frog eats and
/// has not lately failed to reach (`NEAREST_ATTACKABLE`).
#[derive(Clone, Debug, Default)]
pub struct FrogAttackablesSensor;

impl Sensor for FrogAttackablesSensor {
    fn name(&self) -> &'static str {
        "FrogAttackablesSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestAttackable, Memory::NearestVisibleLivingEntities, Memory::UnreachableTongueTargets]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let matching = |sim: &mut Sim, j: usize| {
            if !sim.sensor_entity_attackable(me, j) || !can_eat(sim, j) {
                return false;
            }
            let uid = sim.entities[j].uid;
            let unreachable = matches!(
                sim.brain(me).get(Memory::UnreachableTongueTargets),
                Some(MemoryValue::Entities(v)) if v.contains(&uid)
            );
            !unreachable && sim.dist_sqr_between(j, me) < 100.0
        };
        let found = if sim.visible_entities(me).is_some() { sim.visible_find_closest(me, matching) } else { None };
        let v = found.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(Memory::NearestAttackable, v);
    }
}

fn on_ground(sim: &mut Sim, i: usize) -> bool {
    sim.entities[i].on_ground
}

fn in_water(sim: &mut Sim, i: usize) -> bool {
    sim.is_in_water(i)
}

impl MobKind for Frog {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(FrogExt { variant: "minecraft:temperate", pose: FrogPose::Standing, tongue_target: None }))
    }

    /// `Frog.get`: its variant, which a magma cube's loot asks for.
    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        let variant = sim.mob_ext::<FrogExt>(i).map(|f| f.variant)?;
        Some(serde_json::json!({ "minecraft:components": { "minecraft:frog/variant": variant } }))
    }

    /// `Frog`'s constructor: its look control, water costs 4 and trapdoors are shut, and the
    /// `FrogPathNavigation` with its `FrogNodeEvaluator`, which prefers shallow water.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::Water, 4.0);
        m.set_malus(PathType::Trapdoor, -1.0);
        if let Some(n) = m.nav.as_mut() {
            n.finder.evaluator.kind = EvaluatorKind::Amphibious { prefers_shallow_swimming: true, frog: true };
        }
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Amphibious
    }

    /// `SmoothSwimmingMoveControl(this, 85, 10, 0.02F, 0.1F, true)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::SmoothSwimming {
            max_turn_x: 85,
            max_turn_y: 10,
            in_water_speed: 0.02,
            outside_water_speed: 0.1,
            gravity: true,
        }
    }

    /// `FrogLookControl`: the pitch resets each tick unless it has a tongue target.
    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        let reset = ext(sim, i).tongue_target.is_none();
        sim.default_look_tick(i, reset);
    }

    fn head_rot_speed(&self, _sim: &Sim, _i: usize) -> f32 {
        35.0
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        5.0
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    /// `Frog.BRAIN_PROVIDER.makeBrain`: `FrogAi.getActivities()` makes the behaviors (the
    /// `RunOne` and `GateBehavior` lists and the long jump's shuffle each seeding a generator),
    /// then the sensors in order, each drawing its start delay from the frog's generator.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                animal_panic(2.0, "minecraft:panic_causes").boxed(),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
                count_down_cooldown_ticks(Memory::LongJumpCooldownTicks),
            ],
        );
        let look = || set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60));
        let attack = || start_attacking(can_attack, nearest_attackable);
        let tempt = || follow_temptation(|_, _| 1.25, |_, _| 2.5);
        let idle_l = look();
        let idle_love = animal_make_love("minecraft:frog", 1.0, 2);
        let idle_tempt = tempt();
        let idle_attack = attack();
        let idle_land = try_find_land(6, 1.0);
        let idle_run = run_one(
            sim,
            vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
            vec![
                (random_stroll(1.0), 1),
                (set_walk_target_from_look_target(1.0, 3), 1),
                (croak(), 3),
                (trigger_if(on_ground, None), 2),
            ],
        );
        let idle =
            vec![(0, idle_l), (0, idle_love), (1, idle_tempt), (2, idle_attack), (3, idle_land), (4, idle_run.boxed())];
        let swim_l = look();
        let swim_tempt = tempt();
        let swim_attack = attack();
        let swim_land = try_find_land(8, 1.5);
        let swim_gate = GateBehavior::new(
            sim,
            vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
            Vec::new(),
            OrderPolicy::Ordered,
            RunningPolicy::TryAll,
            vec![
                (random_stroll_swim(0.75), 1),
                (random_stroll(1.0), 1),
                (set_walk_target_from_look_target(1.0, 3), 1),
                (trigger_if(in_water, None), 5),
            ],
        );
        let swim = vec![(0, swim_l), (1, swim_tempt), (2, swim_attack), (3, swim_land), (5, swim_gate.boxed())];
        let lay_l = look();
        let lay_attack = attack();
        let lay_land = try_find_land_near_liquid(8, 1.0, "minecraft:frog_tries_to_find_land_near");
        let lay_spawn = try_lay_spawn_on_fluid_near_land("minecraft:frogspawn");
        let lay_run = run_one(
            sim,
            Vec::new(),
            vec![
                (random_stroll(1.0), 2),
                (set_walk_target_from_look_target(1.0, 3), 1),
                (croak(), 2),
                (trigger_if(on_ground, None), 1),
            ],
        );
        let lay = vec![(0, lay_l), (1, lay_attack), (2, lay_land), (3, lay_spawn), (4, lay_run.boxed())];
        let tongue = priorities(0, vec![stop_attacking_if_target_invalid_default(), shoot_tongue()]);
        let jump = vec![
            (0, long_jump_mid_jump(TIME_BETWEEN_LONG_JUMPS, Some(set_long_jumping))),
            (
                1,
                long_jump_to_random_pos(
                    sim,
                    TIME_BETWEEN_LONG_JUMPS,
                    2,
                    4,
                    3.5714288,
                    acceptable_landing_spot,
                    jumping_dims,
                    Some(("minecraft:frog_prefer_jump_to", 0.5)),
                ),
            ),
        ];
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(FrogAttackablesSensor));
        b.add_sensor(r, Box::new(frog_temptations()));
        b.add_sensor(r, Box::new(IsInWaterSensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Idle,
            idle,
            vec![(Memory::LongJumpMidJump, MemoryStatus::ValueAbsent), (Memory::IsInWater, MemoryStatus::ValueAbsent)],
            Vec::new(),
        );
        b.add_activity(
            Activity::Swim,
            swim,
            vec![(Memory::LongJumpMidJump, MemoryStatus::ValueAbsent), (Memory::IsInWater, MemoryStatus::ValuePresent)],
            Vec::new(),
        );
        b.add_activity(
            Activity::LaySpawn,
            lay,
            vec![
                (Memory::LongJumpMidJump, MemoryStatus::ValueAbsent),
                (Memory::IsPregnant, MemoryStatus::ValuePresent),
            ],
            Vec::new(),
        );
        b.add_activity(
            Activity::Tongue,
            tongue,
            vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
            vec![Memory::AttackTarget],
        );
        b.add_activity(
            Activity::LongJump,
            jump,
            vec![
                (Memory::TemptingPlayer, MemoryStatus::ValueAbsent),
                (Memory::BreedTarget, MemoryStatus::ValueAbsent),
                (Memory::LongJumpCooldownTicks, MemoryStatus::ValueAbsent),
                (Memory::IsInWater, MemoryStatus::ValueAbsent),
            ],
            Vec::new(),
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a frog picks what to do when idle (`RunOne`) and orders its long jump angles from generators the game \
             seeds uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `Frog.customServerAiStep`: the brain, then `FrogAi.updateActivity`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[
            Activity::Tongue,
            Activity::LaySpawn,
            Activity::LongJump,
            Activity::Swim,
            Activity::Idle,
        ]);
    }

    /// `Frog.finalizeSpawn`: the variant for the biome, the first long jump, then `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `VariantUtils.selectVariantToSpawn` picks among the variants of the highest
        // priority that fit with `Util.getRandomSafe`: `random.nextInt(1)`. The simulator has
        // no biomes: only `temperate`, the default, fits.
        sim.random.next_int(1);
        let p = sim.entities[i].block_pos();
        sim.note(p, "a frog's variant depends on the biome, which the simulator takes to be temperate");
        init_memories(sim, i);
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        frog_food(sim, stack)
    }

    /// `canBeABaby`: never.
    fn can_be_a_baby(&self) -> bool {
        false
    }

    /// `getBreedOffspring`: a frog with its first long jump drawn (which only
    /// `spawnChildFromBreeding` would ask for; a frog's breeding makes it pregnant instead).
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:frog", at, &MobOptions { reason: None, ..Default::default() })?;
        let j = sim.index_of(uid)?;
        init_memories(sim, j);
        Some(j)
    }

    /// `Frog.spawnChildFromBreeding`: no child; the parents' wait and experience, and it is
    /// pregnant.
    fn spawn_child_from_breeding(&self, sim: &mut Sim, i: usize, partner: usize) -> bool {
        sim.animal_finalize_spawn_child_from_breeding(i, partner);
        sim.brain_mut(i).set(Memory::IsPregnant, MemoryValue::Unit);
        true
    }

    /// `calculateFallDamage`: five less.
    fn fall_damage_reduction(&self) -> i32 {
        5
    }

    /// `isPushedByFluid`: never.
    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Frog.travelInWater`: it moves at its own speed and slows by a tenth.
    fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        let speed = sim.living(i).speed;
        sim.move_relative(i, speed, input);
        let v = sim.entities[i].vel;
        sim.entity_move(i, v);
        if sim.entities[i].alive {
            let v = &mut sim.entities[i].vel;
            *v = [v[0] * 0.9, v[1] * 0.9, v[2] * 0.9];
        }
        true
    }
}

impl Sim {
    /// Frog `uid`'s variant, pose and tongue target.
    pub fn frog_state(&self, uid: u64) -> Option<(&'static str, FrogPose, Option<u64>)> {
        let i = self.index_of(uid)?;
        let f = self.mob_ext::<FrogExt>(i)?;
        Some((f.variant, f.pose, f.tongue_target))
    }

    /// Tadpole `uid`'s age and whether it is age locked.
    pub fn tadpole_age(&self, uid: u64) -> Option<(i32, bool)> {
        let i = self.index_of(uid)?;
        if self.living(i).id != "minecraft:tadpole" {
            return None;
        }
        let e = fish::ext(self, i);
        Some((e.age, e.age_locked))
    }

    /// Sets tadpole `uid`'s age (`Age`), which may make it a frog at once.
    pub fn set_tadpole_age(&mut self, uid: u64, age: i32) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.living(i).id == "minecraft:tadpole") else { return false };
        tadpole_set_age(self, i, age);
        true
    }
}

// --- tadpole -----------------------------------------------------------------------------------

/// `Tadpole.ticksToBeFrog`.
pub const TICKS_TO_BE_FROG: i32 = 24000;

/// `Tadpole.BRAIN_PROVIDER.makeBrain`: `TadpoleAi.getActivities()`, then the sensors.
pub(crate) fn tadpole_brain(sim: &mut Sim, i: usize) -> Brain {
    let core = priorities(
        0,
        vec![
            animal_panic(2.0, "minecraft:panic_causes").boxed(),
            look_at_target_sink(45, 90),
            move_to_target_sink(None),
            count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
        ],
    );
    let look = set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60));
    let tempt = follow_temptation(|_, _| 1.25, |_, _| 2.5);
    let gate = GateBehavior::new(
        sim,
        vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
        Vec::new(),
        OrderPolicy::Ordered,
        RunningPolicy::TryAll,
        vec![
            (random_stroll_swim(0.5), 2),
            (set_walk_target_from_look_target(0.5, 3), 3),
            (trigger_if(in_water, None), 5),
        ],
    );
    let idle = vec![(0, look), (1, tempt), (2, gate.boxed())];
    let mut b = Brain::new();
    let r = &mut sim.entities[i].random;
    b.add_sensor(r, Box::new(NearestLivingEntitySensor));
    b.add_sensor(r, Box::new(PlayerSensor));
    b.add_sensor(r, Box::new(HurtBySensor));
    b.add_sensor(r, Box::new(frog_temptations()));
    b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
    b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
    b.finish();
    b
}

/// `Tadpole.setAge`: at the age to be a frog, it becomes one.
fn tadpole_set_age(sim: &mut Sim, i: usize, age: i32) {
    fish::ext_mut(sim, i).age = age;
    if age >= TICKS_TO_BE_FROG {
        tadpole_age_up(sim, i);
    }
}

/// `Tadpole.ageUp()`: `convertTo(FROG, single(this, false, false))`, and in the callback the
/// frog's `finalizeSpawn` (a conversion), kept for good, moved to keep the tadpole's center.
fn tadpole_age_up(sim: &mut Sim, i: usize) {
    let old = sim.entities[i].size();
    let Some(j) = sim.mob_convert_to(i, "minecraft:frog", false, false) else { return };
    let kind = sim.mob_kind(j);
    kind.finalize_spawn(sim, j, SpawnReason::Conversion);
    sim.mob_mut(j).persistent = true;
    fudge_position_after_size_change(sim, j, old);
    let (from, to) = (sim.entities[i].uid, sim.entities[j].uid);
    sim.mob_finish_conversion(from, to);
}

/// `Tadpole.aiStep` after `AbstractFish`'s: it ages unless locked, and the age lock particles
/// draw their places.
pub(crate) fn tadpole_ai_step(sim: &mut Sim, i: usize) {
    if !fish::ext(sim, i).age_locked {
        let age = fish::ext(sim, i).age + 1;
        tadpole_set_age(sim, i, age);
        if !sim.entities[i].alive {
            return;
        }
    }
    // `AgeableMob.makeAgeLockedParticle`.
    let t = fish::ext(sim, i).age_lock_particle_timer;
    if t > 0 {
        if t % 2 == 0 {
            // RANDOM: `getRandomX(1.0)`, `getRandomY(0.2)`, `getRandomZ(1.0)`.
            sim.random_xyz(i, 1.0);
        }
        fish::ext_mut(sim, i).age_lock_particle_timer -= 1;
    }
}

/// `Tadpole.mobInteract` before the bucket: frog food ages it up (unless locked); a golden
/// dandelion locks or unlocks its age.
pub(crate) fn tadpole_interact(sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
    let Some(held) = sim.living(player).item(hand).cloned() else { return false };
    let e = fish::ext(sim, i);
    let (age, locked, timer) = (e.age, e.age_locked, e.age_lock_particle_timer);
    if frog_food(sim, &held) && !locked {
        // `feed`: `itemStack.consume(1, player)`, then `ageUp(getSpeedUpSecondsWhenFeeding(...))`;
        // the particle is the client's.
        sim.use_player_item(player, hand);
        let left = (TICKS_TO_BE_FROG - age).max(0);
        let seconds = ((left / 20) as f32 * 0.1f32) as i32;
        tadpole_set_age(sim, i, age + seconds * 20);
        return true;
    }
    let golden = held.item == "minecraft:golden_dandelion";
    if golden && timer == 0 && !sim.entity_type_is(i, "minecraft:cannot_be_age_locked") {
        // `setAgeLockedData`, then the dandelion is used up.
        let e = fish::ext_mut(sim, i);
        e.age_locked = !locked;
        e.age = 0;
        e.age_lock_particle_timer = 40;
        sim.use_player_item(player, hand);
        if !locked {
            sim.mob_mut(i).persistent = true;
        }
        return true;
    }
    false
}

//! The player the simulator acts as is not an entity. A vibration it makes sets off the warden's
//! draws, but the anger at it is not kept.

use super::fish::refresh_dimensions;
use crate::Sim;
use crate::entity::Aabb;
use crate::living::{DamageSource, EffectInstance};
use crate::mob::brain::behaviors::combat::{
    melee_attack, never, set_walk_target_from_attack_target_if_target_out_of_reach, stop_attacking_if_target_invalid,
};
use crate::mob::brain::behaviors::misc::{LookFilter, go_to_target_location, set_entity_look_target};
use crate::mob::brain::behaviors::{look_at_target_sink, move_to_target_sink, random_stroll, swim};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, Behavior, Brain, DoNothing, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor, OneShot,
    PositionTracker, Sensor, Task, Trigger, priorities, run_one,
};
use crate::mob::{MobExt, MobKind, MobState, SpawnReason};
use crate::path::PathType;
use crate::vibration::{Context, GameEvent, Source, VibrationInfo};
use rdk_core::Pos;
use std::any::Any;

const DIGGING_DURATION: i32 = 100;
pub const EMERGE_DURATION: i32 = 134;
const ROAR_DURATION: i32 = 84;
const SNIFFING_DURATION: i32 = 84;
const DIGGING_COOLDOWN: i64 = 1200;
const DISTURBANCE_EXPIRY: i64 = 100;
const SONIC_BOOM_DURATION: i32 = 60;
const SONIC_BOOM_SOUND_DELAY: i64 = 34;
const MAX_ANGER: i32 = 150;
const AGITATED: i32 = 40;
const ANGRY: i32 = 80;
const DEFAULT_ANGER: i32 = 35;
const PROJECTILE_ANGER: i32 = 10;
/// Where the sonic boom leaves from, above the feet (`EntityAttachment.WARDEN_CHEST`).
const CHEST_HEIGHT: f64 = 1.6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WardenPose {
    #[default]
    Standing,
    Emerging,
    Digging,
    Roaring,
    Sniffing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngerLevel {
    Calm,
    Agitated,
    Angry,
}

impl AngerLevel {
    pub fn by_anger(anger: i32) -> AngerLevel {
        if anger >= ANGRY {
            AngerLevel::Angry
        } else if anger >= AGITATED {
            AngerLevel::Agitated
        } else {
            AngerLevel::Calm
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct WardenExt {
    pub pose: WardenPose,
    /// Sorted with angry ones first, then players, then by anger.
    pub suspects: Vec<u64>,
    pub anger: Vec<(u64, i32)>,
    pub highest: i32,
    /// Anger at those not yet found in the level, which only saved data gives.
    pub by_uuid: Vec<(u64, i32)>,
    pub conversion_delay: i32,
}

impl MobExt for WardenExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl WardenExt {
    fn anger_of(&self, uid: u64) -> i32 {
        self.anger.iter().find(|a| a.0 == uid).map_or(0, |a| a.1)
    }
}

fn ext(sim: &Sim, i: usize) -> &WardenExt {
    sim.mob_ext::<WardenExt>(i).expect("a warden")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut WardenExt {
    sim.mob_ext_mut::<WardenExt>(i).expect("a warden")
}

fn pose(sim: &Sim, i: usize) -> WardenPose {
    ext(sim, i).pose
}

fn set_pose(sim: &mut Sim, i: usize, p: WardenPose) {
    if pose(sim, i) == p {
        return;
    }
    let old = sim.entities[i].size();
    ext_mut(sim, i).pose = p;
    refresh_dimensions(sim, i, old);
}

fn digging_or_emerging(sim: &Sim, i: usize) -> bool {
    matches!(pose(sim, i), WardenPose::Digging | WardenPose::Emerging)
}

fn digging_or_emerging_state(m: &MobState) -> bool {
    m.ext
        .as_ref()
        .and_then(|e| e.as_any().downcast_ref::<WardenExt>())
        .is_some_and(|w| matches!(w.pose, WardenPose::Digging | WardenPose::Emerging))
}

fn dead_or_dying(sim: &Sim, i: usize) -> bool {
    sim.living(i).health <= 0.0
}

fn can_target(sim: &Sim, i: usize, j: usize) -> bool {
    if !sim.entities[j].alive || !sim.is_living(j) {
        return false;
    }
    let l = sim.living(j);
    !sim.is_creative(j)
        && !sim.is_spectator(j)
        && !sim.is_allied_to(i, j)
        && l.id != "minecraft:armor_stand"
        && l.id != "minecraft:warden"
        && !l.invulnerable
        && l.health > 0.0
        && sim.world_border().contains_box(&sim.entities[j].aabb())
}

fn can_target_uid(sim: &Sim, i: usize, uid: u64) -> bool {
    sim.index_of(uid).is_some_and(|j| can_target(sim, i, j))
}

fn closer_than_xz_y(sim: &Sim, i: usize, j: usize, xz: f64, y: f64) -> bool {
    let (a, b) = (sim.entities[i].pos, sim.entities[j].pos);
    let (dx, dy, dz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    dx * dx + dz * dz < xz * xz && dy * dy < y * y
}

fn closer_than(sim: &Sim, i: usize, j: usize, d: f64) -> bool {
    sim.dist_sqr_between(i, j) < d * d
}

/// The sort must be stable, like the game's.
fn sort_suspects(sim: &mut Sim, i: usize) {
    let w = ext(sim, i);
    let mut suspects = w.suspects.clone();
    let anger = w.anger.clone();
    let of = |u: u64| anger.iter().find(|a| a.0 == u).map_or(0, |a| a.1);
    let player = |u: u64| sim.index_of(u).is_some_and(|j| sim.is_player(j));
    suspects.sort_by(|&a, &b| {
        let (x, y) = (of(a), of(b));
        let (ax, ay) = (x >= ANGRY, y >= ANGRY);
        if ax != ay {
            return ay.cmp(&ax);
        }
        let (px, py) = (player(a), player(b));
        if px != py {
            return py.cmp(&px);
        }
        y.cmp(&x)
    });
    let highest = suspects.iter().map(|&u| of(u)).max().unwrap_or(0);
    let w = ext_mut(sim, i);
    w.suspects = suspects;
    w.highest = highest;
}

fn anger_tick(sim: &mut Sim, i: usize) {
    let by_uuid = std::mem::take(&mut ext_mut(sim, i).by_uuid);
    let (found, away): (Vec<_>, Vec<_>) = by_uuid.into_iter().partition(|a| sim.index_of(a.0).is_some());
    let w = ext_mut(sim, i);
    w.conversion_delay -= 1;
    w.by_uuid = away;
    if w.conversion_delay <= 0 {
        w.conversion_delay = 2;
        for (u, a) in found {
            w.suspects.push(u);
            match w.anger.iter_mut().find(|x| x.0 == u) {
                Some(x) => x.1 = a,
                None => w.anger.push((u, a)),
            }
        }
    } else {
        w.by_uuid.extend(found);
    }
    w.by_uuid.retain_mut(|a| {
        a.1 -= 1;
        a.1 > 0
    });
    let anger = ext(sim, i).anger.clone();
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for (u, a) in anger {
        if a > 1 && can_target_uid(sim, i, u) {
            kept.push((u, a - 1));
        } else {
            dropped.push(u);
        }
    }
    let w = ext_mut(sim, i);
    w.anger = kept;
    w.suspects.retain(|u| !dropped.contains(u));
    sort_suspects(sim, i);
}

fn increase_anger(sim: &mut Sim, i: usize, uid: u64, by: i32) -> i32 {
    let w = ext_mut(sim, i);
    let now = match w.anger.iter_mut().find(|a| a.0 == uid) {
        Some(a) => {
            a.1 = (a.1 + by).min(MAX_ANGER);
            a.1
        }
        None => {
            let known = w.by_uuid.iter().position(|a| a.0 == uid).map_or(0, |k| w.by_uuid.remove(k).1);
            let a = by.min(MAX_ANGER) + known;
            w.anger.push((uid, a));
            w.suspects.push(uid);
            a
        }
    };
    sort_suspects(sim, i);
    now
}

impl Sim {
    pub(crate) fn load_warden_anger(&mut self, i: usize, anger: Vec<(u64, i32)>) {
        let w = ext_mut(self, i);
        (w.suspects, w.anger, w.by_uuid, w.highest, w.conversion_delay) = (vec![], vec![], vec![], 0, 0);
        for (u, a) in anger {
            match w.by_uuid.iter_mut().find(|x| x.0 == u) {
                Some(x) => x.1 = a,
                None => w.by_uuid.push((u, a)),
            }
        }
        // The game draws `conversionDelay` from 0 to 2 with a thread-local generator. 0 and 1 find
        // them in the first `AngerManagement.tick`, and 2 in the second.
        if !ext(self, i).by_uuid.is_empty() {
            let p = self.entities[i].block_pos();
            self.chance(p, "a loaded warden finds those it is angry at a second sooner or later");
        }
    }
}

fn clear_anger(sim: &mut Sim, i: usize, uid: u64) {
    let w = ext_mut(sim, i);
    w.anger.retain(|a| a.0 != uid);
    w.suspects.retain(|&u| u != uid);
    sort_suspects(sim, i);
}

fn active_entity(sim: &Sim, i: usize) -> Option<usize> {
    ext(sim, i).suspects.iter().filter_map(|&u| sim.index_of(u)).find(|&j| can_target(sim, i, j))
}

fn active_anger(sim: &Sim, i: usize) -> i32 {
    match sim.brain_of(i).and_then(|b| b.get_entity(Memory::AttackTarget)) {
        Some(t) => ext(sim, i).anger_of(t),
        None => ext(sim, i).highest,
    }
}

fn anger_level(sim: &Sim, i: usize) -> AngerLevel {
    AngerLevel::by_anger(active_anger(sim, i))
}

fn entity_angry_at(sim: &Sim, i: usize) -> Option<usize> {
    if anger_level(sim, i) == AngerLevel::Angry { active_entity(sim, i) } else { None }
}

fn play_listening_sound(sim: &mut Sim, i: usize) {
    if pose(sim, i) != WardenPose::Roaring {
        sim.voice_pitch(i);
    }
}

fn increase_anger_at(sim: &mut Sim, i: usize, target: Option<usize>, amount: i32, play_sound: bool) {
    let Some(j) = target else { return };
    if sim.mob(i).no_ai || !can_target(sim, i, j) {
        return;
    }
    set_dig_cooldown(sim, i);
    let maybe_switch = !sim.mob_target(i).is_some_and(|t| sim.is_player(t));
    let uid = sim.entities[j].uid;
    let now = increase_anger(sim, i, uid, amount);
    if sim.is_player(j) && maybe_switch && AngerLevel::by_anger(now) == AngerLevel::Angry {
        sim.brain_mut(i).erase(Memory::AttackTarget);
    }
    if play_sound {
        play_listening_sound(sim, i);
    }
}

/// `increaseAngerAt` without the anger, as the player the simulator acts as is not an entity.
fn increase_anger_at_hand_player(sim: &mut Sim, i: usize, play_sound: bool) {
    if sim.mob(i).no_ai || sim.player.creative {
        return;
    }
    set_dig_cooldown(sim, i);
    let p = sim.entities[i].block_pos();
    sim.note(p, "a warden grows angry at the player, which the simulator does not keep: the player is not an entity");
    if play_sound {
        play_listening_sound(sim, i);
    }
}

/// Only a cooldown that is already running starts over.
fn set_dig_cooldown(sim: &mut Sim, i: usize) {
    if sim.brain_of(i).is_some_and(|b| b.has_memory(Memory::DigCooldown)) {
        sim.brain_mut(i).set_with_expiry(Memory::DigCooldown, MemoryValue::Unit, DIGGING_COOLDOWN);
    }
}

fn set_disturbance_location(sim: &mut Sim, i: usize, pos: Pos) {
    if !sim.world_border().contains_block(pos)
        || entity_angry_at(sim, i).is_some()
        || sim.brain(i).has_memory(Memory::AttackTarget)
    {
        return;
    }
    set_dig_cooldown(sim, i);
    let b = sim.brain_mut(i);
    b.set_with_expiry(Memory::SniffCooldown, MemoryValue::Unit, 100);
    b.set_with_expiry(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(pos)), DISTURBANCE_EXPIRY);
    b.set_with_expiry(Memory::DisturbanceLocation, MemoryValue::Pos(pos), DISTURBANCE_EXPIRY);
    b.erase(Memory::WalkTarget);
}

fn set_attack_target(sim: &mut Sim, i: usize, j: usize) {
    let uid = sim.entities[j].uid;
    let b = sim.brain_mut(i);
    b.erase(Memory::RoarTarget);
    b.set(Memory::AttackTarget, MemoryValue::Entity(uid));
    b.erase(Memory::CantReachWalkTargetSince);
    set_sonic_boom_cooldown(sim, i, 200);
}

fn set_sonic_boom_cooldown(sim: &mut Sim, i: usize, ticks: i64) {
    sim.brain_mut(i).set_with_expiry(Memory::SonicBoomCooldown, MemoryValue::Unit, ticks);
}

pub(crate) fn apply_darkness_around(sim: &mut Sim, source: Option<usize>, at: [f64; 3], radius: f64) {
    let mut darkness = EffectInstance::new("minecraft:darkness", 260, 0);
    darkness.ambient = false;
    darkness.visible = false;
    sim.add_effect_to_players_around(source, at, radius, &darkness, 200);
}

#[derive(Clone, Debug)]
struct Emerging;

impl Task for Emerging {
    fn name(&self) -> &'static str {
        "Emerging"
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        set_pose(sim, me, WardenPose::Emerging);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if pose(sim, me) == WardenPose::Emerging {
            set_pose(sim, me, WardenPose::Standing);
        }
    }
}

#[derive(Clone, Debug)]
struct ForceUnmount;

impl Task for ForceUnmount {
    fn name(&self) -> &'static str {
        "ForceUnmount"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].vehicle.is_some()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !sim.entities[me].passengers.is_empty() {
            sim.eject_passengers(me);
        }
        if sim.entities[me].vehicle.is_some() {
            sim.entity_stop_riding(me);
        }
    }
}

#[derive(Clone, Debug)]
struct Digging;

impl Digging {
    fn discard(sim: &mut Sim, me: usize) {
        if sim.entities[me].alive {
            sim.remove_entity(me);
        }
    }
}

impl Task for Digging {
    fn name(&self) -> &'static str {
        "Digging"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].on_ground || sim.is_in_water(me) || sim.is_in_lava(me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.entities[me].alive
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if sim.entities[me].on_ground {
            set_pose(sim, me, WardenPose::Digging);
        } else {
            Digging::discard(sim, me);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        Digging::discard(sim, me);
    }
}

#[derive(Clone, Debug)]
struct Roar;

impl Task for Roar {
    fn name(&self) -> &'static str {
        "Roar"
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.set_with_expiry(Memory::RoarSoundDelay, MemoryValue::Unit, 25);
        b.erase(Memory::WalkTarget);
        let target = sim.brain_entity(me, Memory::RoarTarget);
        if let Some(t) = target {
            sim.brain_look_at_entity(me, t);
        }
        set_pose(sim, me, WardenPose::Roaring);
        increase_anger_at(sim, me, target, 20, false);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain(me);
        if !b.has_memory(Memory::RoarSoundDelay) && !b.has_memory(Memory::RoarSoundCooldown) {
            sim.brain_mut(me).set_with_expiry(
                Memory::RoarSoundCooldown,
                MemoryValue::Unit,
                (ROAR_DURATION - 25) as i64,
            );
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if pose(sim, me) == WardenPose::Roaring {
            set_pose(sim, me, WardenPose::Standing);
        }
        if let Some(t) = sim.brain_entity(me, Memory::RoarTarget) {
            set_attack_target(sim, me, t);
        }
        sim.brain_mut(me).erase(Memory::RoarTarget);
    }
}

#[derive(Clone, Debug)]
struct Sniffing;

impl Task for Sniffing {
    fn name(&self) -> &'static str {
        "Sniffing"
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if pose(sim, me) == WardenPose::Sniffing {
            set_pose(sim, me, WardenPose::Standing);
        }
        sim.brain_mut(me).erase(Memory::IsSniffing);
        let Some(j) = sim.brain_entity(me, Memory::NearestAttackable) else { return };
        if !can_target(sim, me, j) {
            return;
        }
        if closer_than_xz_y(sim, me, j, 6.0, 20.0) {
            increase_anger_at(sim, me, Some(j), DEFAULT_ANGER, true);
        }
        if !sim.brain(me).has_memory(Memory::DisturbanceLocation) {
            let p = sim.entities[j].block_pos();
            set_disturbance_location(sim, me, p);
        }
    }
}

#[derive(Clone, Debug)]
struct SonicBoom;

impl Task for SonicBoom {
    fn name(&self) -> &'static str {
        "SonicBoom"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.brain_entity(me, Memory::AttackTarget).is_some_and(|t| closer_than_xz_y(sim, me, t, 15.0, 20.0))
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.set_with_expiry(Memory::AttackCoolingDown, MemoryValue::Bool(true), SONIC_BOOM_DURATION as i64);
        b.set_with_expiry(Memory::SonicBoomSoundDelay, MemoryValue::Unit, SONIC_BOOM_SOUND_DELAY);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if let Some(t) = sim.brain_entity(me, Memory::AttackTarget) {
            let at = sim.entities[t].pos;
            sim.mob_look_at(me, at);
        }
        let b = sim.brain(me);
        if b.has_memory(Memory::SonicBoomSoundDelay) || b.has_memory(Memory::SonicBoomSoundCooldown) {
            return;
        }
        sim.brain_mut(me).set_with_expiry(
            Memory::SonicBoomSoundCooldown,
            MemoryValue::Unit,
            SONIC_BOOM_DURATION as i64 - SONIC_BOOM_SOUND_DELAY,
        );
        let Some(t) = sim.brain_entity(me, Memory::AttackTarget) else { return };
        if !can_target(sim, me, t) || !closer_than_xz_y(sim, me, t, 15.0, 20.0) {
            return;
        }
        let p = sim.entities[me].pos;
        let source = [p[0], p[1] + CHEST_HEIGHT, p[2]];
        let e = &sim.entities[t];
        let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        let d = [eye[0] - source[0], eye[1] - source[1], eye[2] - source[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
        let uid = sim.entities[me].uid;
        let src = DamageSource { kind: "minecraft:sonic_boom", direct: Some(uid), causing: Some(uid), at: None };
        if sim.living_hurt(t, &src, 10.0) && sim.entities[t].alive {
            let resist = 1.0 - sim.living(t).attributes.value("minecraft:knockback_resistance");
            let (v, h) = (0.5 * resist, 2.5 * resist);
            sim.entity_push_by(t, [n[0] * h, n[1] * v, n[2] * h]);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        set_sonic_boom_cooldown(sim, me, 40);
    }
}

#[derive(Clone, Debug)]
struct SetWardenLookTarget;

impl Trigger for SetWardenLookTarget {
    fn name(&self) -> &'static str {
        "SetWardenLookTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::LookTarget, Memory::DisturbanceLocation, Memory::RoarTarget, Memory::AttackTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::LookTarget, MemoryStatus::Registered),
            (Memory::DisturbanceLocation, MemoryStatus::Registered),
            (Memory::RoarTarget, MemoryStatus::Registered),
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let target = sim
            .brain_entity(me, Memory::RoarTarget)
            .map(|t| sim.entities[t].block_pos())
            .or_else(|| sim.brain(me).get_pos(Memory::DisturbanceLocation));
        let Some(pos) = target else { return false };
        sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(pos)));
        true
    }
}

#[derive(Clone, Debug)]
struct SetRoarTarget;

impl Trigger for SetRoarTarget {
    fn name(&self) -> &'static str {
        "SetRoarTarget"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::RoarTarget, Memory::AttackTarget, Memory::CantReachWalkTargetSince]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::RoarTarget, MemoryStatus::ValueAbsent),
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::CantReachWalkTargetSince, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(t) = entity_angry_at(sim, me).filter(|&t| can_target(sim, me, t)) else { return false };
        let uid = sim.entities[t].uid;
        let b = sim.brain_mut(me);
        b.set(Memory::RoarTarget, MemoryValue::Entity(uid));
        b.erase(Memory::CantReachWalkTargetSince);
        true
    }
}

#[derive(Clone, Debug)]
struct TryToSniff;

impl Trigger for TryToSniff {
    fn name(&self) -> &'static str {
        "TryToSniff"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![
            Memory::IsSniffing,
            Memory::WalkTarget,
            Memory::SniffCooldown,
            Memory::NearestAttackable,
            Memory::DisturbanceLocation,
        ]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::IsSniffing, MemoryStatus::Registered),
            (Memory::WalkTarget, MemoryStatus::Registered),
            (Memory::SniffCooldown, MemoryStatus::ValueAbsent),
            (Memory::NearestAttackable, MemoryStatus::ValuePresent),
            (Memory::DisturbanceLocation, MemoryStatus::ValueAbsent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let cooldown = 100 + sim.random.next_int(101) as i64;
        let b = sim.brain_mut(me);
        b.set(Memory::IsSniffing, MemoryValue::Unit);
        b.set_with_expiry(Memory::SniffCooldown, MemoryValue::Unit, cooldown);
        b.erase(Memory::WalkTarget);
        set_pose(sim, me, WardenPose::Sniffing);
        true
    }
}

#[derive(Clone, Debug)]
struct DigCooldownSetter;

impl Trigger for DigCooldownSetter {
    fn name(&self) -> &'static str {
        "DigCooldownSetter"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::DigCooldown]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check_all(&[(Memory::DigCooldown, MemoryStatus::Registered)]) {
            return false;
        }
        set_dig_cooldown(sim, me);
        true
    }
}

#[derive(Clone, Debug, Default)]
struct WardenEntitySensor;

impl Sensor for WardenEntitySensor {
    fn name(&self) -> &'static str {
        "WardenEntitySensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestLivingEntities, Memory::NearestVisibleLivingEntities, Memory::NearestAttackable]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        NearestLivingEntitySensor.do_tick(sim, me);
        let near: Vec<usize> = match sim.brain(me).get(Memory::NearestLivingEntities) {
            Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
            _ => Vec::new(),
        };
        let targets: Vec<usize> = near.into_iter().filter(|&j| can_target(sim, me, j)).collect();
        let found = targets
            .iter()
            .copied()
            .find(|&j| sim.is_player(j))
            .or_else(|| targets.iter().copied().find(|&j| !sim.is_player(j)));
        match found {
            Some(j) => {
                let uid = sim.entities[j].uid;
                sim.brain_mut(me).set(Memory::NearestAttackable, MemoryValue::Entity(uid));
            }
            None => sim.brain_mut(me).erase(Memory::NearestAttackable),
        }
    }
}

fn on_target_invalid(sim: &mut Sim, me: usize, target: Option<usize>) {
    let uid = sim.brain(me).get_entity(Memory::AttackTarget);
    if let Some(u) = uid
        && !target.is_some_and(|t| can_target(sim, me, t))
    {
        clear_anger(sim, me, u);
    }
    set_dig_cooldown(sim, me);
}

#[derive(Debug)]
pub struct Warden;

impl MobKind for Warden {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(WardenExt::default()))
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_float(true);
            n.finder.xz_distance = true;
        }
        let m = sim.mob_mut(i);
        m.set_malus(PathType::UnpassableRail, 0.0);
        m.set_malus(PathType::Damaging, 8.0);
        m.set_malus(PathType::PowderSnow, 8.0);
        m.set_malus(PathType::Lava, 8.0);
        m.set_malus(PathType::Fire, 0.0);
        m.set_malus(PathType::FireInNeighbor, 0.0);
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let follow = sim.living(i).attributes.value("minecraft:follow_range") as f32;
        let core = priorities(
            0,
            vec![
                swim(0.8),
                OneShot::boxed(SetWardenLookTarget),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
            ],
        );
        let emerge = vec![(
            5,
            Behavior::new(
                Emerging,
                vec![
                    (Memory::IsEmerging, MemoryStatus::ValuePresent),
                    (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                    (Memory::LookTarget, MemoryStatus::Registered),
                ],
                EMERGE_DURATION,
                EMERGE_DURATION,
            )
            .boxed(),
        )];
        let dig = vec![
            (0, Behavior::with_default_duration(ForceUnmount, Vec::new()).boxed()),
            (
                1,
                Behavior::new(
                    Digging,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValueAbsent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                    ],
                    DIGGING_DURATION,
                    DIGGING_DURATION,
                )
                .boxed(),
            ),
        ];
        let stroll = run_one(
            sim,
            vec![(Memory::IsSniffing, MemoryStatus::ValueAbsent)],
            vec![(random_stroll(0.5), 2), (DoNothing::boxed(30, 60), 1)],
        );
        let idle = priorities(10, vec![OneShot::boxed(SetRoarTarget), OneShot::boxed(TryToSniff), stroll.boxed()]);
        let roar = vec![(
            10,
            Behavior::new(
                Roar,
                vec![
                    (Memory::RoarTarget, MemoryStatus::ValuePresent),
                    (Memory::AttackTarget, MemoryStatus::ValueAbsent),
                    (Memory::RoarSoundCooldown, MemoryStatus::Registered),
                    (Memory::RoarSoundDelay, MemoryStatus::Registered),
                ],
                ROAR_DURATION,
                ROAR_DURATION,
            )
            .boxed(),
        )];
        let fight = priorities(
            10,
            vec![
                OneShot::boxed(DigCooldownSetter),
                stop_attacking_if_target_invalid(
                    |sim, me, t| anger_level(sim, me) != AngerLevel::Angry || !can_target(sim, me, t),
                    on_target_invalid,
                    false,
                ),
                set_entity_look_target(
                    LookFilter::PredOf(|sim, me, j| {
                        sim.brain(me).get_entity(Memory::AttackTarget) == Some(sim.entities[j].uid)
                    }),
                    follow,
                ),
                set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.2, never),
                Behavior::new(
                    SonicBoom,
                    vec![
                        (Memory::AttackTarget, MemoryStatus::ValuePresent),
                        (Memory::SonicBoomCooldown, MemoryStatus::ValueAbsent),
                        (Memory::SonicBoomSoundCooldown, MemoryStatus::Registered),
                        (Memory::SonicBoomSoundDelay, MemoryStatus::Registered),
                    ],
                    SONIC_BOOM_DURATION,
                    SONIC_BOOM_DURATION,
                )
                .boxed(),
                melee_attack(|_, _| true, 18, never),
            ],
        );
        let investigate = priorities(
            5,
            vec![OneShot::boxed(SetRoarTarget), go_to_target_location(Memory::DisturbanceLocation, 2, 0.7)],
        );
        let sniff = priorities(
            5,
            vec![
                OneShot::boxed(SetRoarTarget),
                Behavior::new(
                    Sniffing,
                    vec![
                        (Memory::IsSniffing, MemoryStatus::ValuePresent),
                        (Memory::AttackTarget, MemoryStatus::ValueAbsent),
                        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                        (Memory::LookTarget, MemoryStatus::Registered),
                        (Memory::NearestAttackable, MemoryStatus::Registered),
                        (Memory::DisturbanceLocation, MemoryStatus::Registered),
                        (Memory::SniffCooldown, MemoryStatus::Registered),
                    ],
                    SNIFFING_DURATION,
                    SNIFFING_DURATION,
                )
                .boxed(),
            ],
        );
        let present = |m: Memory| vec![(m, MemoryStatus::ValuePresent)];
        let mut b = Brain::new();
        for m in
            [Memory::NearestVisibleNemesis, Memory::RecentProjectile, Memory::TouchCooldown, Memory::VibrationCooldown]
        {
            b.register(m);
        }
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(WardenEntitySensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Emerge, emerge, present(Memory::IsEmerging), vec![Memory::IsEmerging]);
        b.add_activity(
            Activity::Dig,
            dig,
            vec![(Memory::RoarTarget, MemoryStatus::ValueAbsent), (Memory::DigCooldown, MemoryStatus::ValueAbsent)],
            Vec::new(),
        );
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(Activity::Roar, roar, present(Memory::RoarTarget), vec![Memory::RoarTarget]);
        b.add_activity(Activity::Fight, fight, present(Memory::AttackTarget), vec![Memory::AttackTarget]);
        b.add_activity(
            Activity::Investigate,
            investigate,
            present(Memory::DisturbanceLocation),
            vec![Memory::DisturbanceLocation],
        );
        b.add_activity(Activity::Sniff, sniff, present(Memory::IsSniffing), vec![Memory::IsSniffing]);
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a warden picks whether to stroll or wait (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.brain_mut(i).set_with_expiry(Memory::DigCooldown, MemoryValue::Unit, DIGGING_COOLDOWN);
        if reason == SpawnReason::Triggered {
            set_pose(sim, i, WardenPose::Emerging);
            sim.brain_mut(i).set_with_expiry(Memory::IsEmerging, MemoryValue::Unit, EMERGE_DURATION as i64);
        }
        sim.mob_finalize_spawn(i, reason);
    }

    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        sim.entity_vibration_tick(i);
        if sim.entities[i].alive && (sim.mob(i).persistent || sim.mob_requires_custom_persistence(i)) {
            set_dig_cooldown(sim, i);
        }
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.entities[i].alive {
            return;
        }
        let e = &sim.entities[i];
        if (e.ticks as i64 + sim.entity_number(i) as i64) % 120 == 0 {
            let at = e.pos;
            apply_darkness_around(sim, Some(i), at, 20.0);
        }
        if sim.entities[i].ticks.is_multiple_of(20) {
            anger_tick(sim, i);
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[
            Activity::Emerge,
            Activity::Dig,
            Activity::Roar,
            Activity::Fight,
            Activity::Investigate,
            Activity::Sniff,
            Activity::Idle,
        ]);
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        can_target(sim, i, target)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if !sim.entities[i].alive || sim.mob(i).no_ai || digging_or_emerging(sim, i) {
            return hurt;
        }
        let attacker = src.causing.and_then(|u| sim.met(u));
        increase_anger_at(sim, i, attacker, ANGRY + 20, false);
        if let Some(a) = attacker
            && !sim.brain(i).has_memory(Memory::AttackTarget)
            && sim.is_living(a)
            && (src.direct == src.causing || closer_than(sim, i, a, 5.0))
        {
            set_attack_target(sim, i, a);
        }
        hurt
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        sim.voice_pitch(i);
        set_sonic_boom_cooldown(sim, i, 40);
        sim.mob_do_hurt_target_default(i, target)
    }

    fn do_push(&self, sim: &mut Sim, i: usize, other: usize) {
        if sim.mob(i).no_ai || sim.brain(i).has_memory(Memory::TouchCooldown) {
            return;
        }
        sim.brain_mut(i).set_with_expiry(Memory::TouchCooldown, MemoryValue::Unit, 20);
        increase_anger_at(sim, i, Some(other), DEFAULT_ANGER, true);
        let p = sim.entities[other].block_pos();
        set_disturbance_location(sim, i, p);
    }

    fn invulnerable_to(&self, sim: &Sim, i: usize, src: &DamageSource) -> bool {
        digging_or_emerging(sim, i) && !src.is("minecraft:bypasses_invulnerability")
    }

    fn ignores_explosion(&self, sim: &Sim, i: usize) -> bool {
        digging_or_emerging(sim, i)
    }

    fn pushable(&self, m: &MobState, _ridden: bool, base: bool) -> bool {
        base && !digging_or_emerging_state(m)
    }

    fn can_ride(&self) -> bool {
        false
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }

    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }

    fn next_step(&self, sim: &Sim, i: usize) -> f32 {
        sim.entities[i].move_dist + 0.55
    }

    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !matches!(pose(sim, i), WardenPose::Roaring | WardenPose::Digging | WardenPose::Emerging)
    }

    fn dims(&self, m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        if digging_or_emerging_state(m) { (base.0, 1.0, 0.85) } else { base }
    }

    /// These are `EntityDimensions.fixed` in the game.
    fn dims_fixed(&self, m: &MobState) -> bool {
        digging_or_emerging_state(m)
    }

    fn vibration_radius(&self) -> Option<i32> {
        Some(16)
    }

    /// `#minecraft:warden_can_listen`.
    fn listens_to(&self, event: GameEvent) -> bool {
        event.is_vibration() && event != GameEvent::Flap
            || matches!(event, GameEvent::Shriek | GameEvent::SculkSensorTendrilsClicking)
    }

    fn can_receive_vibration(&self, sim: &Sim, i: usize, at: Pos, _event: GameEvent, ctx: Context) -> bool {
        if sim.mob(i).no_ai
            || dead_or_dying(sim, i)
            || sim.brain(i).has_memory(Memory::VibrationCooldown)
            || digging_or_emerging(sim, i)
            || !sim.world_border().contains_block(at)
        {
            return false;
        }
        match ctx.source {
            Some(Source::Player) => !sim.player.creative,
            Some(Source::Entity(u)) => match sim.index_of(u) {
                Some(j) if sim.is_living(j) => can_target(sim, i, j),
                _ => true,
            },
            // An armour stand is living and never a target.
            Some(Source::Broken { stand, .. }) => !stand,
            _ => true,
        }
    }

    fn on_receive_vibration(&self, sim: &mut Sim, i: usize, at: Pos, info: VibrationInfo, _distance: f32) {
        if dead_or_dying(sim, i) {
            return;
        }
        sim.brain_mut(i).set_with_expiry(Memory::VibrationCooldown, MemoryValue::Unit, 40);
        sim.voice_pitch(i);
        let source = match info.source {
            // For something that broke, this is its `getLastDamagingEntity`.
            Some(Source::Entity(u) | Source::Broken { by: Some(u), .. }) => sim.index_of(u),
            _ => None,
        };
        let owner = info.owner.and_then(|u| sim.index_of(u));
        let mut suspicious = at;
        if let Some(o) = owner {
            if closer_than(sim, i, o, 30.0) {
                if sim.brain(i).has_memory(Memory::RecentProjectile) {
                    if can_target(sim, i, o) {
                        suspicious = sim.entities[o].block_pos();
                    }
                    increase_anger_at(sim, i, Some(o), DEFAULT_ANGER, true);
                } else {
                    increase_anger_at(sim, i, Some(o), PROJECTILE_ANGER, true);
                }
            }
            sim.brain_mut(i).set_with_expiry(Memory::RecentProjectile, MemoryValue::Unit, 100);
        } else if matches!(info.source, Some(Source::Player | Source::Broken { by_hand: true, .. })) {
            increase_anger_at_hand_player(sim, i, true);
        } else {
            increase_anger_at(sim, i, source, DEFAULT_ANGER, true);
        }
        if !sim.entities[i].alive || anger_level(sim, i) == AngerLevel::Angry {
            return;
        }
        let active = active_entity(sim, i);
        if owner.is_some() || active.is_none() || active == source {
            set_disturbance_location(sim, i, suspicious);
        }
    }
}

impl Sim {
    pub fn warden_pose(&self, uid: u64) -> Option<WardenPose> {
        let i = self.index_of(uid)?;
        self.mob_ext::<WardenExt>(i).map(|w| w.pose)
    }

    pub fn warden_anger(&self, uid: u64, at: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        self.mob_ext::<WardenExt>(i).map(|w| w.anger_of(at))
    }

    pub fn warden_anger_level(&self, uid: u64) -> Option<AngerLevel> {
        let i = self.index_of(uid)?;
        self.mob_ext::<WardenExt>(i)?;
        Some(anger_level(self, i))
    }

    pub(crate) fn warden_in(&self, area: &Aabb) -> bool {
        self.entities.iter().any(|e| {
            e.alive
                && matches!(&e.kind, crate::entity::EntityKind::Living(l) if l.id == "minecraft:warden")
                && crate::entity::intersects(&e.aabb(), area)
        })
    }
}

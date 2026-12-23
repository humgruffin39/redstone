//! `Creaking`, with `CreakingAi`, and `CreakingHeartBlockEntity`: a mob that freezes while a
//! player looks at it and, once a player has looked at it from within 12 blocks, hunts that
//! player whenever no one is looking. A creaking heart that is awake at night summons one near
//! a player within 32 blocks, binds it as its protector and keeps it within 34 blocks; the bound
//! creaking cannot be hurt, only made to shudder (which spreads resin on the heart's logs when a
//! player is to blame), and crumbles when the heart is broken, uprooted or the day comes.
//!
//! The player the simulator acts as is not an entity: only players added as entities look at
//! creakings, wake their hearts or are hunted.

use crate::Sim;
use crate::entity::{ClipBlock, ClipFluid};
use crate::level::flag;
use crate::living::DamageSource;
use crate::living::Slot;
use crate::mob::brain::behaviors::combat::{
    melee_attack, never, set_walk_target_from_attack_target_if_target_out_of_reach, start_attacking,
    stop_attacking_if_target_invalid,
};
use crate::mob::brain::behaviors::{
    Swim, look_at_target_sink, move_to_target_sink, random_stroll, set_entity_look_target_sometimes,
    set_walk_target_from_look_target,
};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, Behavior, Brain, DoNothing, Memory, MemoryValue, NearestLivingEntitySensor, Task, priorities, run_one,
};
use crate::mob::control::{LookKind, MoveKind};
use crate::mob::goals::item_in_tag;
use crate::mob::spawn_util::SpawnMob;
use crate::mob::{MobExt, MobKind, MobState};
use crate::path::PathType;
use crate::vibration::{Context, GameEvent};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::any::Any;

/// `Creaking.ATTACK_ANIMATION_DURATION`.
const ATTACK_ANIMATION_DURATION: i32 = 15;
/// `Creaking.INVULNERABILITY_ANIMATION_DURATION`.
const INVULNERABILITY_ANIMATION_DURATION: i32 = 8;
/// `Creaking.TWITCH_DEATH_DURATION`.
const TWITCH_DEATH_DURATION: i32 = 45;
/// `Creaking.MAX_PLAYER_STUCK_COUNTER`.
const MAX_PLAYER_STUCK_COUNTER: i32 = 4;
/// `Creaking.ACTIVATION_RANGE_SQ`.
const ACTIVATION_RANGE_SQ: f64 = 144.0;

/// A creaking's own state.
#[derive(Clone, Debug)]
pub struct CreakingExt {
    /// `CAN_MOVE`: no player is looking at it.
    pub can_move: bool,
    /// `IS_ACTIVE`: it has been looked at and hunts.
    pub active: bool,
    /// `IS_TEARING_DOWN`: its heart was broken and it twitches before it crumbles.
    pub tearing_down: bool,
    /// `HOME_POS`: the heart it is bound to.
    pub home: Option<Pos>,
    attack_animation: i32,
    invulnerability_animation: i32,
    player_stuck: i32,
}

impl Default for CreakingExt {
    fn default() -> CreakingExt {
        CreakingExt {
            can_move: true,
            active: false,
            tearing_down: false,
            home: None,
            attack_animation: 0,
            invulnerability_animation: 0,
            player_stuck: 0,
        }
    }
}

impl MobExt for CreakingExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &CreakingExt {
    sim.mob_ext::<CreakingExt>(i).expect("a creaking")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut CreakingExt {
    sim.mob_ext_mut::<CreakingExt>(i).expect("a creaking")
}

fn can_move(sim: &Sim, i: usize) -> bool {
    sim.mob_ext::<CreakingExt>(i).is_none_or(|x| x.can_move)
}

/// `getHomePos`.
fn home(sim: &Sim, i: usize) -> Option<Pos> {
    sim.mob_ext::<CreakingExt>(i).and_then(|x| x.home)
}

fn is_creaking(sim: &Sim, j: usize) -> bool {
    sim.is_mob(j) && sim.living(j).id == "minecraft:creaking"
}

/// `getBoundingBox().getCenter()`.
fn center(sim: &Sim, i: usize) -> [f64; 3] {
    let b = sim.entities[i].aabb();
    [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0]
}

/// `setTransient`: bound to the heart at `home`, it walks around damage, powder snow and lava,
/// and through fire.
fn set_transient(sim: &mut Sim, i: usize, home: Pos) {
    ext_mut(sim, i).home = Some(home);
    let m = sim.mob_mut(i);
    m.set_malus(PathType::Damaging, 8.0);
    m.set_malus(PathType::PowderSnow, 8.0);
    m.set_malus(PathType::Lava, 8.0);
    m.set_malus(PathType::Fire, 0.0);
    m.set_malus(PathType::FireInNeighbor, 0.0);
}

/// `blameSourceForDamage`: the mob and the player held responsible.
fn blame(sim: &mut Sim, i: usize, src: &DamageSource) -> Option<usize> {
    sim.resolve_mob_responsible(i, src);
    sim.resolve_player_responsible(i, src)
}

/// `playerIsStuckInYou`: a player's eyes have been inside it for more than four asks in a row.
fn player_is_stuck(sim: &mut Sim, i: usize) -> bool {
    let players = nearest_players(sim, i);
    if players.is_empty() {
        ext_mut(sim, i).player_stuck = 0;
        return false;
    }
    let b = sim.entities[i].aabb();
    for j in players {
        let e = &sim.entities[j];
        let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        if (0..3).all(|k| b[k] <= eye[k] && eye[k] < b[k + 3]) {
            let x = ext_mut(sim, i);
            x.player_stuck += 1;
            return x.player_stuck > MAX_PLAYER_STUCK_COUNTER;
        }
    }
    ext_mut(sim, i).player_stuck = 0;
    false
}

/// The players in `NEAREST_PLAYERS`.
fn nearest_players(sim: &Sim, i: usize) -> Vec<usize> {
    match sim.brain(i).get(Memory::NearestPlayers) {
        Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
        _ => Vec::new(),
    }
}

/// `LivingEntity.isLookingAtMe(player, 0.5, false, true, gazeHeights)`: the player's view is
/// within the cone toward one of the heights, which it can see through glass to.
fn player_looks_at(sim: &Sim, me: usize, player: usize, heights: &[f64]) -> bool {
    let look = normalize(sim.view_vector(player));
    let p = &sim.entities[player];
    let eye_y = p.pos[1] + p.eye_height() as f64;
    let at = sim.entities[me].pos;
    heights.iter().any(|&h| {
        let dir = normalize([at[0] - p.pos[0], h - eye_y, at[2] - p.pos[2]]);
        let dot = look[0] * dir[0] + look[1] * dir[1] + look[2] * dir[2];
        dot > 1.0 - 0.5 && {
            // `hasLineOfSight(this, VISUAL, NONE, gazeHeight)`.
            let from = [p.pos[0], eye_y, p.pos[2]];
            let to = [at[0], h, at[2]];
            let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= 128.0
                && sim.clip(from, to, ClipBlock::Visual, ClipFluid::None, &sim.coll_ctx(player)).is_none()
        }
    })
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / l, v[1] / l, v[2] / l] }
}

/// `PLAYER_NOT_WEARING_DISGUISE_ITEM`: no carved pumpkin or the like on its head.
fn not_disguised(sim: &Sim, player: usize) -> bool {
    sim.living(player).item(Slot::Head).is_none_or(|s| !item_in_tag(sim, s, "minecraft:gaze_disguise_equipment"))
}

/// `checkCanMove`: it may move unless a player it could attack looks at it; an inactive one is
/// woken by being looked at from within 12 blocks, and an active one goes back to sleep with
/// no one to attack near.
fn check_can_move(sim: &mut Sim, i: usize) -> bool {
    let players = nearest_players(sim, i);
    let active = ext(sim, i).active;
    if players.is_empty() {
        if active {
            deactivate(sim, i);
        }
        return true;
    }
    let e = &sim.entities[i];
    let (y, eye_y) = (e.pos[1], e.pos[1] + e.eye_height() as f64);
    let scale = sim.living(i).attributes.value("minecraft:scale") as f32;
    let heights = [eye_y, y + 0.5 * scale as f64, (eye_y + y) / 2.0];
    let mut potential = false;
    for p in players {
        if sim.can_attack(i, p) && !sim.is_allied_to(i, p) {
            potential = true;
            if (!active || not_disguised(sim, p)) && player_looks_at(sim, i, p, &heights) {
                if active {
                    return false;
                }
                if sim.dist_sqr_between(p, i) < ACTIVATION_RANGE_SQ {
                    activate(sim, i, p);
                    return false;
                }
            }
        }
    }
    if !potential && active {
        deactivate(sim, i);
    }
    true
}

/// `activate`: the player becomes its target.
fn activate(sim: &mut Sim, i: usize, player: usize) {
    let uid = sim.entities[player].uid;
    sim.brain_mut(i).set(Memory::AttackTarget, MemoryValue::Entity(uid));
    sim.mob_game_event(i, GameEvent::EntityAction);
    // RANDOM: `makeSound(CREAKING_ACTIVATE)`: a voice pitch.
    sim.voice_pitch(i);
    ext_mut(sim, i).active = true;
}

/// `deactivate`.
fn deactivate(sim: &mut Sim, i: usize) {
    sim.brain_mut(i).erase(Memory::AttackTarget);
    sim.mob_game_event(i, GameEvent::EntityAction);
    // RANDOM: `makeSound(CREAKING_DEACTIVATE)`: a voice pitch.
    sim.voice_pitch(i);
    ext_mut(sim, i).active = false;
}

/// `stopInPlace`.
fn stop_in_place(sim: &mut Sim, i: usize) {
    sim.mob_nav_stop(i);
    let l = sim.living_mut(i);
    l.xxa = 0.0;
    l.yya = 0.0;
    l.speed = 0.0;
    l.zza = 0.0;
    sim.entities[i].vel = [0.0; 3];
    sim.entities[i].leash_momentum = 0.0;
}

/// `tearDown`: it crumbles and is gone.
fn tear_down(sim: &mut Sim, i: usize) {
    // RANDOM: `makeSound(getDeathSound())`: a voice pitch.
    sim.voice_pitch(i);
    sim.remove_entity(i);
}

/// `creakingDeathEffects`: it dies of the damage and twitches.
fn death_effects(sim: &mut Sim, i: usize, src: &DamageSource) {
    blame(sim, i, src);
    sim.living_die(i, src);
    // RANDOM: `makeSound(CREAKING_TWITCH)`: a voice pitch.
    sim.voice_pitch(i);
}

/// The swim that only a creaking that may move does.
#[derive(Clone, Debug)]
struct CreakingSwim(Swim);

impl Task for CreakingSwim {
    fn name(&self) -> &'static str {
        "Swim"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        can_move(sim, me) && self.0.check_extra_start_conditions(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        self.0.can_still_use(sim, me, time)
    }

    fn times_out(&self) -> bool {
        self.0.times_out()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.0.start(sim, me, time);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        self.0.tick(sim, me, time);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, time: i64, timed_out: bool) {
        self.0.stop_timed(sim, me, time, timed_out);
    }
}

/// `CreakingAi.isAttackTargetStillValid`: a player among those it can see and attack.
fn target_unreachable(sim: &mut Sim, me: usize, t: usize) -> bool {
    let uid = sim.entities[t].uid;
    !sim.is_player(t)
        || !matches!(sim.brain(me).get(Memory::NearestVisibleAttackablePlayers), Some(MemoryValue::Entities(v)) if v.contains(&uid))
        || !sim.can_attack(me, t)
}

/// `Creaking`.
#[derive(Debug)]
pub struct Creaking;

impl MobKind for Creaking {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(CreakingExt::default()))
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_float(true);
        }
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    /// `CreakingMoveControl.tick`: only while it may move.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if can_move(sim, i) {
            sim.default_move_tick(i);
        }
    }

    /// `CreakingLookControl.tick`: only while it may move.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if can_move(sim, i) {
            sim.default_look_tick(i, true);
        }
    }

    /// `CreakingJumpControl.tick`: frozen, it does not jump, though the wish to stays.
    fn jump_control_tick(&self, sim: &mut Sim, i: usize) {
        if can_move(sim, i) {
            sim.default_jump_control_tick(i);
        } else {
            sim.living_mut(i).jumping = false;
        }
    }

    /// `CreakingBodyRotationControl.clientTick`: only while it may move.
    fn body_control_enabled(&self, sim: &Sim, i: usize) -> bool {
        can_move(sim, i)
    }

    /// `CreakingPathNavigation.tick`: only while it may move.
    fn nav_ticks(&self, sim: &Sim, i: usize) -> bool {
        can_move(sim, i)
    }

    fn path_home(&self, sim: &Sim, i: usize) -> Option<Pos> {
        home(sim, i)
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let swim = Behavior::with_default_duration(CreakingSwim(Swim { chance: 0.8 }), Vec::new()).boxed();
        let core = priorities(0, vec![swim, look_at_target_sink(45, 90), move_to_target_sink(None)]);
        let stroll = run_one(
            sim,
            Vec::new(),
            vec![(random_stroll(0.3), 2), (set_walk_target_from_look_target(0.3, 3), 2), (DoNothing::boxed(30, 60), 1)],
        );
        let idle = priorities(
            10,
            vec![
                start_attacking(
                    |sim, me| ext(sim, me).active,
                    |sim, me| sim.brain_entity(me, Memory::NearestVisibleAttackablePlayer),
                ),
                set_entity_look_target_sometimes(None, 8.0, (30, 60)),
                stroll.boxed(),
            ],
        );
        let fight = priorities(
            10,
            vec![
                set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.0, never),
                melee_attack(|sim, me| can_move(sim, me), 40, never),
                stop_attacking_if_target_invalid(target_unreachable, |_, _, _| {}, true),
            ],
        );
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Fight,
            fight,
            vec![(Memory::AttackTarget, crate::mob::brain::MemoryStatus::ValuePresent)],
            Vec::new(),
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a creaking picks how to wander (`RunOne`) in an order drawn from generators the game seeds uniquely, \
             which the simulator cannot know",
        );
        Some(b)
    }

    /// `customServerAiStep`: the brain, then `CreakingAi.updateActivity`; it does not call
    /// `Mob`'s.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        if can_move(sim, i) {
            sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Idle]);
        } else {
            sim.brain_mut(i).use_default_activity();
        }
    }

    /// `aiStep` before `super.aiStep()`: the animations count down, and whether it may move is
    /// checked; freezing stops it where it is.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let x = ext_mut(sim, i);
        if x.invulnerability_animation > 0 {
            x.invulnerability_animation -= 1;
        }
        if x.attack_animation > 0 {
            x.attack_animation -= 1;
        }
        let was = x.can_move;
        let now = check_can_move(sim, i);
        if now != was {
            sim.mob_game_event(i, GameEvent::EntityAction);
            if !now {
                stop_in_place(sim, i);
            }
            // RANDOM: `makeSound(CREAKING_UNFREEZE)` or `makeSound(CREAKING_FREEZE)`: a voice
            // pitch.
            sim.voice_pitch(i);
        }
        ext_mut(sim, i).can_move = now;
    }

    /// `tick` before `super.tick()`: bound to a heart that no longer has it as its protector, it
    /// is left with no health.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        let Some(home) = ext(sim, i).home else { return };
        if sim.heart_protector_at(home) != Some(i) {
            sim.living_mut(i).set_health(0.0);
        }
    }

    /// `tickDeath`: one that is tearing down twitches for 45 ticks, then crumbles.
    fn tick_death(&self, sim: &mut Sim, i: usize) -> bool {
        let x = ext(sim, i);
        if x.home.is_none() || !x.tearing_down {
            return false;
        }
        sim.living_mut(i).death_time += 1;
        if sim.living(i).death_time > TWITCH_DEATH_DURATION && sim.entities[i].alive {
            tear_down(sim, i);
        }
        true
    }

    /// `hurtServer`: bound to a heart, it only shudders, and only when something living, a
    /// projectile or a player is to blame; a player to blame makes the heart call out.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let Some(home) = ext(sim, i).home else { return sim.living_hurt_server(i, src, amount) };
        if src.is("minecraft:bypasses_invulnerability") {
            return sim.living_hurt_server(i, src, amount);
        }
        if sim.living_invulnerable_to(i, src)
            || ext(sim, i).invulnerability_animation > 0
            || sim.living(i).dead_or_dying()
        {
            return false;
        }
        let player = blame(sim, i, src);
        let direct = src.direct.and_then(|u| sim.met(u));
        let living_or_projectile =
            direct.is_some_and(|d| sim.is_living(d) || crate::projectile::is_projectile(&sim.entities[d]));
        if !living_or_projectile && player.is_none() {
            return false;
        }
        ext_mut(sim, i).invulnerability_animation = INVULNERABILITY_ANIMATION_DURATION;
        sim.mob_game_event(i, GameEvent::EntityAction);
        if sim.heart_protector_at(home) == Some(i) {
            if player.is_some() {
                sim.heart_creaking_hurt(home);
            }
            // RANDOM: `playHurtSound`: `CREAKING_SWAY`'s voice pitch.
            sim.voice_pitch(i);
        }
        true
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        if !sim.is_living(target) {
            return false;
        }
        ext_mut(sim, i).attack_animation = ATTACK_ANIMATION_DURATION;
        sim.mob_do_hurt_target_default(i, target)
    }

    fn pushable(&self, m: &MobState, _ridden: bool, base: bool) -> bool {
        base && m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<CreakingExt>()).is_none_or(|c| c.can_move)
    }

    fn accepts_impulse(&self, sim: &Sim, i: usize) -> bool {
        can_move(sim, i)
    }

    fn takes_knockback(&self, sim: &Sim, i: usize) -> bool {
        can_move(sim, i)
    }

    fn fire_immune(&self, sim: &Sim, i: usize) -> bool {
        home(sim, i).is_some()
    }

    /// `getAmbientSound`: none while active.
    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        sim.mob_ext::<CreakingExt>(i).is_none_or(|x| !x.active)
    }

    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }
}

// Creaking hearts.

/// A `CreakingHeartBlockEntity`'s state.
#[derive(Clone, Debug, Default)]
pub struct Heart {
    /// `ticker`, which is not saved.
    ticker: i32,
    /// `ticksExisted`.
    ticks_existed: i64,
    /// `emitter` and `emitterTarget`: the call after its creaking was hurt.
    emitter: i32,
    emitter_target: Option<[f64; 3]>,
    /// `outputSignal`.
    output_signal: i32,
    /// `creakingInfo`: the creaking's id, and whether it is held as the entity (rather than
    /// only by id, as after loading).
    creaking: Option<(u64, bool)>,
}

impl Sim {
    /// The block entity id of a creaking heart at `pos`, its state made on first use.
    fn heart_be(&mut self, pos: Pos) -> Option<u64> {
        if !self.p.info(self.get(pos)).is_a("CreakingHeartBlock") {
            return None;
        }
        let uid = self.bes.get(pos)?.uid;
        if !self.hearts.contains_key(&uid) {
            let mut h = Heart::default();
            // `loadAdditional`: a saved creaking is known only by its UUID, which stands for an
            // entity that may be loaded later.
            if let Some(id) = self.be_tag(pos, "creaking") {
                self.meet_uuids(&id);
                h.creaking = self.entity_by_uuid(&id).map(|u| (u, false));
            }
            self.hearts.insert(uid, h);
        }
        Some(uid)
    }

    fn heart(&mut self, be: u64) -> &mut Heart {
        self.hearts.get_mut(&be).expect("a heart")
    }

    /// `setChanged` of the heart `be`.
    fn heart_changed(&mut self, be: u64) {
        let at = self.bes.map.iter().find(|(_, b)| b.uid == be).map(|(p, _)| *p);
        if let Some(p) = at {
            self.block_entity_changed(p);
        }
    }

    /// `getCreakingProtector`: the creaking, once found again by its id if need be; one not
    /// found within 30 ticks of losing it is forgotten.
    fn heart_protector(&mut self, be: u64) -> Option<usize> {
        let (uid, held) = self.heart(be).creaking?;
        if held {
            if let Some(j) = self.index_of(uid) {
                return Some(j);
            }
            let h = self.heart(be);
            h.creaking = Some((uid, false));
            h.ticks_existed = 0;
            self.heart_changed(be);
        }
        match self.index_of(uid).filter(|&j| is_creaking(self, j)) {
            Some(j) => {
                self.heart(be).creaking = Some((uid, true));
                Some(j)
            }
            None => {
                let h = self.heart(be);
                if h.ticks_existed >= 30 {
                    h.creaking = None;
                    self.heart_changed(be);
                }
                None
            }
        }
    }

    /// `isProtector` of the heart at `pos`, answered as the creaking it protects.
    pub(crate) fn heart_protector_at(&mut self, pos: Pos) -> Option<usize> {
        let be = self.heart_be(pos)?;
        self.heart_protector(be)
    }

    /// `distanceToCreaking`: from the middle of the heart's bottom.
    fn heart_distance_to_creaking(&mut self, pos: Pos, be: u64) -> f64 {
        self.heart_protector(be).map_or(0.0, |j| {
            let p = self.entities[j].pos;
            let (dx, dy, dz) = (p[0] - (pos.x as f64 + 0.5), p[1] - pos.y as f64, p[2] - (pos.z as f64 + 0.5));
            (dx * dx + dy * dy + dz * dz).sqrt()
        })
    }

    /// `computeAnalogOutputSignal`: 15 with its creaking at the heart, down to 0 at 32 blocks.
    fn heart_compute_output(&mut self, pos: Pos, be: u64) -> i32 {
        if self.heart(be).creaking.is_none() || self.heart_protector(be).is_none() {
            return 0;
        }
        let d = self.heart_distance_to_creaking(pos, be);
        15 - (d.clamp(0.0, 32.0) / 32.0 * 15.0).floor() as i32
    }

    /// `CreakingHeartBlock.getAnalogOutputSignal`: the block entity's `outputSignal`.
    pub(crate) fn heart_analog(&self, s: StateId, pos: Pos) -> i32 {
        if self.heart_state(s) == "uprooted" {
            return 0;
        }
        self.bes.get(pos).and_then(|b| self.hearts.get(&b.uid)).map_or(0, |h| h.output_signal)
    }

    /// `CreakingHeartBlockEntity.serverTick`; `getTicker` gives none to an uprooted heart.
    pub(crate) fn heart_be_tick(&mut self, pos: Pos, s: StateId) {
        if self.heart_state(s) == "uprooted" {
            return;
        }
        let Some(be) = self.heart_be(pos) else { return };
        self.heart(be).ticks_existed += 1;
        let computed = self.heart_compute_output(pos, be);
        if self.heart(be).output_signal != computed {
            self.heart(be).output_signal = computed;
            let block = self.block(s);
            self.update_neighbour_for_output_signal(pos, block);
        }
        let emitter = self.heart(be).emitter;
        if emitter > 0 {
            if emitter > 50 {
                self.heart_emit_particles(pos, be, 1, true);
                self.heart_emit_particles(pos, be, 1, false);
            }
            // The call's sound only plays.
            if emitter % 10 == 0
                && self.heart(be).emitter_target.is_some()
                && let Some(j) = self.heart_protector(be)
            {
                let c = center(self, j);
                self.heart(be).emitter_target = Some(c);
            }
            self.heart(be).emitter -= 1;
        }
        let ticker = self.heart(be).ticker;
        self.heart(be).ticker = ticker - 1;
        if ticker >= 0 {
            return;
        }
        // RANDOM: `level.getRandom().nextInt(5) + 20`.
        let next = self.random.next_int(5) + 20;
        self.heart(be).ticker = next;
        self.chance(pos, "how often the heart checks the time of day is drawn");
        // `updateCreakingState`.
        let heart_state = if !self.heart_has_logs(s, pos) && self.heart(be).creaking.is_none() {
            "uprooted"
        } else if self.creaking_active(pos) {
            "awake"
        } else {
            "dormant"
        };
        let new = self.p.data.with(s, "creaking_heart_state", heart_state);
        if new != s {
            self.set_block(pos, new, flag::ALL);
            if heart_state == "uprooted" {
                return;
            }
        }
        if self.heart(be).creaking.is_none() {
            let rule_on = |k: &str| self.game_rule(k) != Some("false");
            if heart_state == "awake" && rule_on("spawn_mobs") && rule_on("spawn_monsters") && self.difficulty_id() != 0
            {
                let at = [pos.x as f64, pos.y as f64, pos.z as f64];
                if self.nearest_player(at, 32.0, |sim, j| !sim.is_spectator(j)).is_some() {
                    self.heart_spawn_protector(pos, be);
                }
            }
        } else if let Some(j) = self.heart_protector(be) {
            let keep_by_night = self.creaking_active(pos) || self.mob(j).persistent;
            if !keep_by_night || self.heart_distance_to_creaking(pos, be) > 34.0 || player_is_stuck(self, j) {
                self.heart_remove(be, None);
            }
        }
    }

    /// `spawnProtector`: a creaking summoned within 16 blocks across and 8 up or down, bound to
    /// the heart.
    fn heart_spawn_protector(&mut self, pos: Pos, be: u64) {
        let Some(g) = self.try_spawn_mob(&SpawnMob::creaking(pos)) else { return };
        self.mob_game_event(g, GameEvent::EntityPlace);
        set_transient(self, g, pos);
        let uid = self.entities[g].uid;
        self.heart(be).creaking = Some((uid, true));
        self.heart_changed(be);
        // RANDOM: `creaking.makeSound(CREAKING_SPAWN)`: a voice pitch.
        self.voice_pitch(g);
    }

    /// `emitParticles`: trails between the creaking and the heart, each drawing seven numbers
    /// from the level's generator.
    fn heart_emit_particles(&mut self, _pos: Pos, be: u64, count: i32, _towards_creaking: bool) {
        if self.heart_protector(be).is_none() {
            return;
        }
        for _ in 0..count {
            // RANDOM: the source in the creaking's box and the destination in the heart's block
            // (three `nextDouble()` each), then the trail's `nextInt(40) + 10` ticks.
            for _ in 0..6 {
                self.random.next_double();
            }
            self.random.next_int(40);
        }
    }

    /// `creakingHurt`: the heart calls out (and, awake, spreads two or three resin clumps on its
    /// logs) unless it already is.
    pub(crate) fn heart_creaking_hurt(&mut self, pos: Pos) {
        let Some(be) = self.heart_be(pos) else { return };
        let Some(j) = self.heart_protector(be) else { return };
        if self.heart(be).emitter > 0 {
            return;
        }
        self.heart_emit_particles(pos, be, 20, false);
        let s = self.get(pos);
        if self.heart_state(s) == "awake" {
            // RANDOM: `level.getRandom().nextIntBetweenInclusive(2, 3)`.
            let clumps = self.random.next_int_between(2, 3);
            for _ in 0..clumps {
                if let Some(p) = self.heart_spread_resin(pos) {
                    let s = self.get(pos);
                    self.game_event_at(GameEvent::BlockPlace, p, Context::of(None, Some(s)));
                }
            }
        }
        let c = center(self, j);
        let h = self.heart(be);
        h.emitter = 100;
        h.emitter_target = Some(c);
    }

    /// `spreadResin`: through the heart's pale oak logs, two deep, the first face of a log
    /// (in a drawn order) with air, a water source or a resin clump without that face before it
    /// gets a clump.
    fn heart_spread_resin(&mut self, start: Pos) -> Option<Pos> {
        let mut nodes = std::collections::VecDeque::from([(start, 0)]);
        let mut visited = std::collections::HashSet::new();
        let mut count = 0;
        while let Some((at, depth)) = nodes.pop_front() {
            if !visited.insert(at) {
                continue;
            }
            // The node processor.
            if self.p.info(self.get(at)).has_tag("minecraft:pale_oak_logs") {
                for d in self.shuffled_directions() {
                    let n = at.offset(d);
                    let ns = self.get(n);
                    let opposite = d.opposite();
                    let clump = if self.is_air(ns) {
                        self.p.data.block_index("minecraft:resin_clump").map(|b| self.p.default_of(b))
                    } else if self.p.info(ns).id == "minecraft:water" && self.fluid(ns).is_some_and(|f| f.source) {
                        self.p
                            .data
                            .block_index("minecraft:resin_clump")
                            .map(|b| self.p.default_of(b))
                            .map(|c| self.p.data.with(c, "waterlogged", "true"))
                    } else {
                        Some(ns)
                    };
                    let Some(clump) = clump else { continue };
                    let face = dir_name(opposite);
                    if self.p.info(clump).id == "minecraft:resin_clump" && self.p.data.get(clump, face) != Some("true")
                    {
                        let new = self.p.data.with(clump, face, "true");
                        self.set_block(n, new, flag::ALL);
                        return Some(n);
                    }
                }
            }
            count += 1;
            if count >= 64 {
                return None;
            }
            if depth < 2 {
                // The neighbour provider.
                for d in self.shuffled_directions() {
                    let n = at.offset(d);
                    if self.p.info(self.get(n)).has_tag("minecraft:pale_oak_logs") {
                        nodes.push_back((n, depth + 1));
                    }
                }
            }
        }
        None
    }

    /// `Util.shuffledCopy(Direction.values(), level.getRandom())`.
    fn shuffled_directions(&mut self) -> [Dir; 6] {
        let mut dirs = Dir::ALL;
        for k in (2..=dirs.len()).rev() {
            // RANDOM: `random.nextInt(i)`.
            let j = self.random.next_int(k as i32) as usize;
            dirs.swap(k - 1, j);
        }
        dirs
    }

    /// `removeProtector(damageSource)` of the heart at `pos`: with no source its creaking crumbles
    /// at once; with one it dies of it, twitching before it crumbles.
    pub(crate) fn heart_remove_protector(&mut self, pos: Pos, src: Option<DamageSource>) {
        let Some(be) = self.bes.get(pos).map(|b| b.uid) else { return };
        if self.hearts.contains_key(&be) {
            self.heart_remove(be, src);
        }
    }

    fn heart_remove(&mut self, be: u64, src: Option<DamageSource>) {
        let Some(j) = self.heart_protector(be) else { return };
        match src {
            None => tear_down(self, j),
            Some(src) => {
                death_effects(self, j, &src);
                if self.entities[j].alive {
                    ext_mut(self, j).tearing_down = true;
                    self.living_mut(j).set_health(0.0);
                }
            }
        }
        self.heart(be).creaking = None;
        self.heart_changed(be);
    }

    /// Whether the creaking with id `uid` may move, is active, and the heart it is bound to.
    pub fn creaking_state(&self, uid: u64) -> Option<(bool, bool, Option<Pos>)> {
        let i = self.index_of(uid)?;
        let x = self.mob_ext::<CreakingExt>(i)?;
        Some((x.can_move, x.active, x.home))
    }

    /// The id of the creaking the heart at `pos` protects, if it holds one.
    pub fn heart_creaking(&self, pos: Pos) -> Option<u64> {
        let b = self.bes.get(pos)?;
        self.hearts.get(&b.uid)?.creaking.map(|(u, _)| u)
    }

    /// `CreakingHeartBlockEntity.saveAdditional`: the UUID of its creaking. `None` for a heart
    /// that has not been asked for one yet, whose loaded data stands.
    pub(crate) fn saved_heart_creaking(&self, be: u64) -> Option<Option<rdk_core::nbt::Nbt>> {
        self.hearts.get(&be).map(|h| h.creaking.map(|(u, _)| self.saved_uuid(u)))
    }

    /// `Creaking.readAdditionalSaveData` of the heart it is bound to.
    pub(crate) fn creaking_set_transient(&mut self, i: usize, home: Pos) {
        set_transient(self, i, home);
    }

    /// `Creaking.setTransient`: binds the creaking with id `uid` to the heart at `home`, as a
    /// heart does the creaking it summons.
    pub fn bind_creaking(&mut self, uid: u64, home: Pos) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| is_creaking(self, i)) else { return false };
        let Some(be) = self.heart_be(home) else { return false };
        set_transient(self, i, home);
        self.heart(be).creaking = Some((uid, true));
        self.heart_changed(be);
        true
    }
}

/// The name of a `MultifaceBlock` face property.
fn dir_name(d: Dir) -> &'static str {
    match d {
        Dir::Down => "down",
        Dir::Up => "up",
        Dir::North => "north",
        Dir::South => "south",
        Dir::West => "west",
        Dir::East => "east",
    }
}

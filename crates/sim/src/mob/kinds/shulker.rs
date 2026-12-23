//! `Shulker`: a box that sits fixed to a block face, opens now and then to peek, opens to shoot
//! homing bullets at players, and teleports away when hurt badly or when its block goes. Its box
//! grows out of its face as it opens and pushes what is in the way.
//!
//! Projectiles here never hit living entities, so its bullets never reach anyone and arrows never
//! bounce off it closed; a hurt whose direct entity is a bullet or an arrow (as `/damage ... by`
//! makes) runs as theirs would.

use crate::Sim;
use crate::entity::{Aabb, EntityKind};
use crate::goal_basics;
use crate::living::DamageSource;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{HurtByTargetGoal, LookAtPlayerGoal, NearestAttackableTargetGoal, RandomLookAroundGoal};
use crate::mob::sensing::EntityFilter;
use crate::mob::util::{adjusted_tick_delay, atan2, reduced_tick_delay, rotate_towards, sin};
use crate::mob::{LookKind, MobExt, MobKind, MobOptions, MobState, SpawnReason};
use crate::vibration::{Context, GameEvent, Source};
use crate::{Modifier, Operation};
use rdk_core::data::Support;
use rdk_core::{Dir, Pos};

/// `minecraft:shulker`.
#[derive(Debug)]
pub struct Shulker;

/// `Shulker.COVERED_ARMOR_MODIFIER_ID`.
const COVERED: &str = "minecraft:covered";

/// What a shulker keeps: the face it is attached by (`DATA_ATTACH_FACE_ID`), how far it is
/// asked to open in hundredths (`DATA_PEEK_ID`), how far it is open (`currentPeekAmount`, and
/// last tick's `currentPeekAmountO`), and its colour (`DATA_COLOR_ID`, 16 for none).
#[derive(Clone, Debug)]
pub struct ShulkerExt {
    pub attach: Dir,
    pub peek: i32,
    pub current_peek: f32,
    pub current_peek_o: f32,
    pub color: u8,
}

impl MobExt for ShulkerExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// `getPhysicalPeek`.
fn physical_peek(amount: f32) -> f32 {
    0.5 - sin(((0.5 + amount) * std::f32::consts::PI) as f64) * 0.5
}

/// `Shulker.getProgressDeltaAabb(size, direction, progressFrom, progressTo, position)`.
pub fn progress_delta_aabb(size: f32, dir: Dir, from: f32, to: f32, at: [f64; 3]) -> Aabb {
    let s = size as f64;
    let mut b = [-s * 0.5, 0.0, -s * 0.5, s * 0.5, s, s * 0.5];
    let max = from.max(to) as f64;
    let min = from.min(to) as f64;
    let v = dir.vec();
    let step = [v.x as f64, v.y as f64, v.z as f64];
    for k in 0..3 {
        // `expandTowards`.
        let e = step[k] * max * s;
        if e < 0.0 {
            b[k] += e;
        } else if e > 0.0 {
            b[k + 3] += e;
        }
    }
    for k in 0..3 {
        // `contract`.
        let c = -step[k] * (1.0 + min) * s;
        if c < 0.0 {
            b[k] -= c;
        } else if c > 0.0 {
            b[k + 3] -= c;
        }
    }
    [b[0] + at[0], b[1] + at[1], b[2] + at[2], b[3] + at[0], b[4] + at[1], b[5] + at[2]]
}

/// `Shulker.getProgressAabb`.
pub fn progress_aabb(size: f32, dir: Dir, to: f32, at: [f64; 3]) -> Aabb {
    progress_delta_aabb(size, dir, -1.0, to, at)
}

fn ext_of(m: &MobState) -> Option<&ShulkerExt> {
    m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<ShulkerExt>())
}

/// `Direction.getRotation().transform(FORWARD)` and the face's normal crossed with it, for
/// each face the shulker looks out of, as JOML works them out in floats (all exact here).
fn look_frame(out: Dir) -> ([f32; 3], [f32; 3]) {
    match out {
        Dir::Down => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        Dir::Up => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        Dir::North => ([0.0, -1.0, 0.0], [-1.0, -0.0, -0.0]),
        Dir::South => ([0.0, -1.0, 0.0], [1.0, 0.0, -0.0]),
        Dir::West => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        Dir::East => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
    }
}

/// JOML's `Vector3f.dot`: `fma(x, x', fma(y, y', z * z'))`.
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0].mul_add(b[0], a[1].mul_add(b[1], a[2] * b[2]))
}

impl Sim {
    fn shulker(&self, i: usize) -> &ShulkerExt {
        self.mob_ext::<ShulkerExt>(i).expect("a shulker")
    }

    fn shulker_mut(&mut self, i: usize) -> &mut ShulkerExt {
        self.mob_ext_mut::<ShulkerExt>(i).expect("a shulker")
    }

    /// `Shulker.getAttachFace`.
    pub fn shulker_attach_face(&self, uid: u64) -> Option<Dir> {
        self.index_of(uid).and_then(|i| self.mob_ext::<ShulkerExt>(i)).map(|s| s.attach)
    }

    /// The raw peek amount (`DATA_PEEK_ID`): 0 closed, 30 peeking, 100 open to shoot.
    pub fn shulker_peek(&self, uid: u64) -> Option<i32> {
        self.index_of(uid).and_then(|i| self.mob_ext::<ShulkerExt>(i)).map(|s| s.peek)
    }

    /// `currentPeekAmount`.
    pub fn shulker_open_amount(&self, uid: u64) -> Option<f32> {
        self.index_of(uid).and_then(|i| self.mob_ext::<ShulkerExt>(i)).map(|s| s.current_peek)
    }

    /// `Shulker.getColor` as a dye id, or 16 for none.
    pub fn shulker_color(&self, uid: u64) -> Option<u8> {
        self.index_of(uid).and_then(|i| self.mob_ext::<ShulkerExt>(i)).map(|s| s.color)
    }

    /// `setVariant` (the `Color` tag): a dye id, 16 for none.
    pub fn shulker_set_color(&mut self, uid: u64, color: u8) {
        if let Some(i) = self.index_of(uid) {
            self.shulker_mut(i).color = color;
        }
    }

    /// `setAttachFace` (the `AttachFace` tag).
    pub fn shulker_set_attach_face(&mut self, uid: u64, face: Dir) {
        if let Some(i) = self.index_of(uid) {
            self.shulker_mut(i).attach = face;
        }
    }

    /// `isClosed`.
    fn shulker_closed(&self, i: usize) -> bool {
        self.shulker(i).peek == 0
    }

    /// `setRawPeekAmount`: closed, it takes 20 armour more.
    fn shulker_set_raw_peek(&mut self, i: usize, amount: i32) {
        let attrs = &mut self.living_mut(i).attributes;
        attrs.remove_modifier("minecraft:armor", COVERED);
        let uid = self.entities[i].uid;
        let at = self.entities[i].pos;
        let ctx = Context::of(Some(Source::Entity(uid)), None);
        if amount == 0 {
            let m = Modifier { id: COVERED.to_string(), amount: 20.0, op: Operation::AddValue };
            self.living_mut(i).attributes.add_modifier("minecraft:armor", m);
            // The close sound draws nothing.
            self.game_event(GameEvent::ContainerClose, at, ctx);
        } else {
            self.game_event(GameEvent::ContainerOpen, at, ctx);
        }
        self.shulker_mut(i).peek = amount;
    }

    /// `isPositionBlocked`: anything but air, unless it is a moving piston where it is.
    fn shulker_position_blocked(&self, i: usize, p: Pos) -> bool {
        let s = self.get(p);
        if self.is_air(s) {
            return false;
        }
        let moving_here = self.p.info(s).id == "minecraft:moving_piston" && p == self.entities[i].block_pos();
        !moving_here
    }

    /// `canStayAt`: room to open fully, and a full face to hold on to.
    fn shulker_can_stay_at(&self, i: usize, p: Pos, face: Dir) -> bool {
        if self.shulker_position_blocked(i, p) {
            return false;
        }
        let opposite = face.opposite();
        // `loadedAndEntityCanStandOnFace`: the block's collision shape for the shulker covers the
        // face.
        let on = p.offset(face);
        let ctx = self.coll_ctx(i);
        let boxes = self.collision_boxes(self.get(on), on, &ctx);
        if !crate::push::boxes_support(&boxes, opposite, Support::Full) {
            return false;
        }
        let at = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
        let b = progress_aabb(self.living_scale(i), opposite, 1.0, at);
        let d = 1.0e-6;
        let b = [b[0] + d, b[1] + d, b[2] + d, b[3] - d, b[4] - d, b[5] - d];
        self.no_collision(&b, &ctx)
    }

    /// `findAttachableSurface`: the first face, in `Direction` order, it could hold on to.
    fn shulker_attachable_surface(&self, i: usize, p: Pos) -> Option<Dir> {
        Dir::ALL.into_iter().find(|&d| self.shulker_can_stay_at(i, p, d))
    }

    /// `teleportSomewhere`: five tries at a random place within 8 blocks it could hold on to.
    pub(crate) fn shulker_teleport_somewhere(&mut self, i: usize) -> bool {
        if self.mob(i).no_ai || !self.is_alive(i) {
            return false;
        }
        let old = self.entities[i].block_pos();
        for _ in 0..5 {
            let r = &mut self.entities[i].random;
            // RANDOM: `Mth.randomBetweenInclusive(this.random, -8, 8)` three times, for x, y, z.
            let dx = r.next_int(17) - 8;
            let dy = r.next_int(17) - 8;
            let dz = r.next_int(17) - 8;
            let t = Pos::new(old.x + dx, old.y + dy, old.z + dz);
            let d = 1.0e-6;
            let cell = [
                t.x as f64 + d,
                t.y as f64 + d,
                t.z as f64 + d,
                t.x as f64 + 1.0 - d,
                t.y as f64 + 1.0 - d,
                t.z as f64 + 1.0 - d,
            ];
            let ctx = self.coll_ctx(i);
            if t.y > self.min_y() && self.is_air(self.get(t)) && self.border.contains_block(t) && self.no_collision(&cell, &ctx) {
                let Some(face) = self.shulker_attachable_surface(i, t) else { continue };
                if self.p.info(self.get(t.offset(face))).has_tag("minecraft:shulker_does_not_teleport_to") {
                    continue;
                }
                // `unRide`.
                self.eject_passengers(i);
                self.entity_stop_riding(i);
                self.shulker_mut(i).attach = face;
                // The teleport sound draws nothing.
                self.set_entity_pos(i, [t.x as f64 + 0.5, t.y as f64, t.z as f64 + 0.5]);
                let uid = self.entities[i].uid;
                self.game_event_at(GameEvent::Teleport, old, Context::of(Some(Source::Entity(uid)), None));
                // Level event 2016 draws nothing on the server.
                self.shulker_mut(i).peek = 0;
                self.mob_set_target(i, None);
                return true;
            }
        }
        false
    }

    /// `hitByShulkerBullet`: teleports, and unless crowded leaves a new shulker where it was.
    fn shulker_hit_by_bullet(&mut self, i: usize) {
        let old_pos = self.entities[i].pos;
        let old_box = self.entities[i].aabb();
        if self.shulker_closed(i) || !self.shulker_teleport_somewhere(i) {
            return;
        }
        let area = crate::mob::sensing::inflate(&old_box, 8.0, 8.0, 8.0);
        let count = self
            .entities_in(
                &area,
                |e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:shulker" && l.health > 0.0),
            )
            .len();
        let failure = (count as i32 - 1) as f32 / 5.0;
        // RANDOM: `this.level().getRandom().nextFloat() < failureChance`.
        if self.random.next_float() < failure {
            return;
        }
        // `EntityTypes.SHULKER.create(level, BREEDING)`: made, not spawned (no `finalizeSpawn`).
        let color = self.shulker(i).color;
        let opts = MobOptions { reason: None, ..MobOptions::default() };
        if let Some(baby) = self.summon_mob("minecraft:shulker", old_pos, &opts) {
            self.shulker_set_color(baby, color);
        }
    }

    /// `ShulkerLookControl.getYRotD`: the yaw about its own face.
    fn shulker_y_rot_d(&self, i: usize) -> Option<f32> {
        let (forward, right) = look_frame(self.shulker(i).attach.opposite());
        let w = self.mob(i).look.wanted;
        let p = self.entities[i].pos;
        let out = [(w[0] - p[0]) as f32, (w[1] - self.eye_y(i)) as f32, (w[2] - p[2]) as f32];
        let dr = dot(right, out);
        let df = dot(forward, out);
        if !(dr.abs() > 1.0e-5) && !(df.abs() > 1.0e-5) {
            return None;
        }
        Some((atan2(-dr as f64, df as f64) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32)
    }

    /// `updatePeekAmount`, then `onPeekAmountChange` if it moved: what its opening box meets is
    /// pushed out of the way.
    fn shulker_update_peek(&mut self, i: usize) {
        let s = self.shulker_mut(i);
        s.current_peek_o = s.current_peek;
        let target = s.peek as f32 * 0.01;
        if s.current_peek == target {
            return;
        }
        if s.current_peek > target {
            s.current_peek = (s.current_peek - 0.05).clamp(target, 1.0);
        } else {
            s.current_peek = (s.current_peek + 0.05).clamp(0.0, target);
        }
        // `reapplyPosition` and `refreshDimensions`: the box follows. A shulker that grows taller
        // is not moved to fit, as its `setPos` would put it back in its block anyway.
        let phys = physical_peek(s.current_peek);
        let phys_old = physical_peek(s.current_peek_o);
        let dir = s.attach.opposite();
        let scale = self.living_scale(i);
        let push = (phys - phys_old) * scale;
        if push <= 0.0 {
            return;
        }
        let at = self.entities[i].pos;
        let area = progress_delta_aabb(scale, dir, phys_old, phys, at);
        let me = self.entities[i].uid;
        let mut found = self.entities_in(&area, |e| e.uid != me);
        // `EntitySelector.NO_SPECTATORS` and not `isPassengerOfSameVehicle`.
        found.retain(|&j| !self.is_spectator(j) && !self.same_vehicle_e(&self.entities[j], &self.entities[i]));
        let v = dir.vec();
        let delta = [(push * v.x as f32) as f64, (push * v.y as f32) as f64, (push * v.z as f32) as f64];
        for j in found {
            let e = &self.entities[j];
            let shulker = matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:shulker");
            if !shulker && !e.no_physics {
                // `move(MoverType.SHULKER, ...)`, which only a shulker tells from a shulker box's.
                self.shulker_box_move(j, delta);
            }
        }
    }
}

impl MobKind for Shulker {
    /// `Shulker.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.goals.add(1, LookAtPlayerGoal::with(EntityFilter::Player, 8.0, 0.02, true));
        m.goals.add(4, AttackGoal { attack_time: 0 });
        m.goals.add(7, PeekGoal { peek_time: 0 });
        m.goals.add(8, RandomLookAroundGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(vec!["Shulker"]).set_alert_others(Vec::new()));
        m.targets.add(2, NearestAttackGoal(NearestAttackableTargetGoal::new(EntityFilter::Player, true)));
        m.targets.add(3, DefenseAttackGoal::new());
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(ShulkerExt { attach: Dir::Down, peek: 0, current_peek: 0.0, current_peek_o: 0.0, color: 16 }))
    }

    /// Where it was put, through its own `setPos`.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let p = sim.entities[i].pos;
        sim.set_entity_pos(i, p);
    }

    /// `Shulker.setPos`: unless riding, always at the bottom centre of a block; a move to
    /// another block after its first tick closes it (without the armour or sound).
    fn set_pos(&self, sim: &mut Sim, i: usize, at: [f64; 3]) -> [f64; 3] {
        let e = &sim.entities[i];
        let old = e.block_pos();
        let at =
            if e.vehicle.is_some() { at } else { [at[0].floor() + 0.5, (at[1] + 0.5).floor(), at[2].floor() + 0.5] };
        if e.ticks != 0 && crate::path::containing(at[0], at[1], at[2]) != old {
            sim.shulker_mut(i).peek = 0;
        }
        at
    }

    /// `Shulker.startRiding` holds on downward, even if the ride is then refused.
    fn before_start_riding(&self, sim: &mut Sim, i: usize) {
        sim.shulker_mut(i).attach = Dir::Down;
    }

    /// `Shulker.stopRiding` turns its body to 0.
    fn after_stop_riding(&self, sim: &mut Sim, i: usize) {
        let l = sim.living_mut(i);
        l.y_body_rot_o = 0.0;
        l.y_body_rot = 0.0;
    }

    /// `Shulker.finalizeSpawn`: facing south, then `Mob`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let l = sim.living_mut(i);
        l.y_rot = 0.0;
        l.y_head_rot = 0.0;
        sim.mob_finalize_spawn(i, reason);
    }

    /// `AbstractGolem.getAmbientSoundInterval`.
    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        120
    }

    /// `Shulker.playAmbientSound`: not while closed.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if !sim.shulker_closed(i) {
            sim.voice_pitch(i);
        }
    }

    /// `AbstractGolem.removeWhenFarAway`.
    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        false
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        180.0
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        180.0
    }

    /// Its `getDeltaMovement` is always zero and `setDeltaMovement` does nothing.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        sim.entities[i].vel = [0.0; 3];
    }

    /// `Shulker.tick` after `super.tick()`: a new face or place if it cannot stay, then the
    /// opening.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        sim.entities[i].vel = [0.0; 3];
        let here = sim.entities[i].block_pos();
        let face = sim.shulker(i).attach;
        if sim.entities[i].vehicle.is_none() && !sim.shulker_can_stay_at(i, here, face) {
            // `findNewAttachment`.
            match sim.shulker_attachable_surface(i, here) {
                Some(d) => sim.shulker_mut(i).attach = d,
                None => {
                    sim.shulker_teleport_somewhere(i);
                }
            }
        }
        sim.shulker_update_peek(i);
        // On brittle ice it stands as heavily as any mob, though it never lands.
        let below = sim.entities[i].block_pos().below();
        let s = sim.get(below);
        if sim.shulker(i).attach == Dir::Down && sim.id_is(s, "minecraft:brittle_ice") {
            sim.brittle_ice_step_on(i, s, below);
        }
    }

    /// `travel` with no movement: `move(SELF, ZERO)`, which still lands, collides and checks
    /// the blocks inside.
    fn travel(&self, sim: &mut Sim, i: usize, _input: [f64; 3]) -> bool {
        sim.entities[i].vel = [0.0; 3];
        sim.entity_move(i, [0.0; 3]);
        sim.entities[i].vel = [0.0; 3];
        true
    }

    /// `Shulker.hurtServer`.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.shulker_closed(i)
            && let Some(d) = src.direct.and_then(|u| sim.met(u))
            && matches!(sim.entities[d].kind, EntityKind::Arrow { .. })
        {
            return false;
        }
        if sim.living_invulnerable_to(i, src) || !sim.living_hurt_server(i, src, amount) {
            return false;
        }
        let half = sim.living(i).attributes.value("minecraft:max_health") * 0.5;
        // RANDOM: `this.random.nextInt(4) == 0`, only below half health.
        if (sim.living(i).health as f64) < half && sim.entities[i].random.next_int(4) == 0 {
            sim.shulker_teleport_somewhere(i);
        } else if src.is("minecraft:is_projectile")
            && src
                .direct
                .and_then(|u| sim.index_of(u))
                .is_some_and(|d| matches!(sim.entities[d].kind, EntityKind::ShulkerBullet(_)))
        {
            sim.shulker_hit_by_bullet(i);
        }
        true
    }

    /// `Shulker.getDefaultDimensions`: taller as it opens on the floor.
    fn dims(&self, m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        match ext_of(m) {
            Some(s) if s.attach == Dir::Down && s.current_peek > 0.0 => {
                let k = 1.0 + s.current_peek;
                (base.0, base.1 * k, base.2 * k)
            }
            _ => base,
        }
    }

    /// `Shulker.makeBoundingBox`: out of its face as far as it is open.
    fn make_box(&self, m: &MobState, scale: f32, at: [f64; 3]) -> Option<Aabb> {
        let s = ext_of(m)?;
        Some(progress_aabb(scale, s.attach.opposite(), physical_peek(s.current_peek), at))
    }

    /// `Shulker.sanitizeScale`: at most 3.
    fn sanitize_scale(&self, scale: f32) -> f32 {
        scale.min(3.0)
    }

    fn accepts_push(&self) -> bool {
        false
    }

    fn solid(&self, _m: &crate::mob::MobState, _ridden: bool, _other: Option<&crate::entity::Entity>) -> bool {
        true
    }

    /// `MovementEmission.NONE`.
    fn movement_emission(&self) -> (bool, bool) {
        (false, false)
    }

    /// `ShulkerBodyRotationControl.clientTick` does nothing.
    fn body_tick(&self, _sim: &mut Sim, _i: usize) {}

    /// `ShulkerLookControl.tick`: `LookControl.tick` with its own yaw, a pitch of 0, and no
    /// clamp to the body.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        sim.living_mut(i).x_rot = 0.0;
        let lc = sim.mob(i).look.clone();
        if lc.look_at_cooldown > 0 {
            sim.mob_mut(i).look.look_at_cooldown -= 1;
            if let Some(y) = sim.shulker_y_rot_d(i) {
                let l = sim.living_mut(i);
                l.y_head_rot = rotate_towards(l.y_head_rot, y, lc.y_max_rot_speed);
            }
            let l = sim.living_mut(i);
            l.x_rot = rotate_towards(l.x_rot, 0.0, lc.x_max_rot_angle);
        } else {
            let l = sim.living_mut(i);
            l.y_head_rot = rotate_towards(l.y_head_rot, l.y_body_rot, 10.0);
        }
    }
}

/// `Shulker.ShulkerAttackGoal`: opens wide and shoots at its target while within 20 blocks.
#[derive(Clone, Debug)]
pub struct AttackGoal {
    attack_time: i32,
}

impl Goal for AttackGoal {
    goal_basics!("ShulkerAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_some_and(|t| sim.is_alive(t)) && sim.difficulty_id() != 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.attack_time = 20;
        sim.shulker_set_raw_peek(me, 100);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.shulker_set_raw_peek(me, 0);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.difficulty_id() == 0 {
            return;
        }
        self.attack_time -= 1;
        let Some(t) = sim.mob_target(me) else { return };
        sim.mob_look_at_entity_with(me, t, 180.0, 180.0);
        if sim.dist_sqr_between(me, t) < 400.0 {
            if self.attack_time <= 0 {
                // RANDOM: `20 + Shulker.this.random.nextInt(10) * 20 / 2`.
                self.attack_time = 20 + sim.entities[me].random.next_int(10) * 20 / 2;
                let b = sim.entities[me].aabb();
                let center = [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0];
                let target = sim.entities[t].uid;
                let axis = sim.shulker(me).attach.axis();
                // `new ShulkerBullet(level, Shulker.this, target, axis)` owns it.
                if let Some(b) = sim.fire_shulker_bullet(center, target, Some(axis))
                    && let Some(k) = sim.index_of(b)
                {
                    sim.set_projectile_owner(k, Some(me));
                }
                // RANDOM: the shoot sound's `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
                let r = &mut sim.entities[me].random;
                r.next_float();
                r.next_float();
            }
        } else {
            sim.mob_set_target(me, None);
        }
    }
}

/// `Shulker.ShulkerPeekGoal`: with nothing to shoot, now and then opens a little for a while.
#[derive(Clone, Debug)]
pub struct PeekGoal {
    peek_time: i32,
}

impl Goal for PeekGoal {
    goal_basics!("ShulkerPeekGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.mob_target(me).is_some() {
            return false;
        }
        // RANDOM: `Shulker.this.random.nextInt(reducedTickDelay(40)) == 0`, with no target.
        if sim.entities[me].random.next_int(reduced_tick_delay(40)) != 0 {
            return false;
        }
        let here = sim.entities[me].block_pos();
        let face = sim.shulker(me).attach;
        sim.shulker_can_stay_at(me, here, face)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob_target(me).is_none() && self.peek_time > 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `adjustedTickDelay(20 * (1 + Shulker.this.random.nextInt(3)))`.
        let n = sim.entities[me].random.next_int(3);
        self.peek_time = adjusted_tick_delay(false, 20 * (1 + n));
        sim.shulker_set_raw_peek(me, 30);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if sim.mob_target(me).is_none() {
            sim.shulker_set_raw_peek(me, 0);
        }
    }

    fn tick(&mut self, _sim: &mut Sim, _me: usize) {
        self.peek_time -= 1;
    }
}

/// `Shulker.ShulkerNearestAttackGoal`: the nearest player, but not in peaceful. (Its own search
/// box is only for other classes than players, so it is the plain goal's.)
#[derive(Clone, Debug)]
pub struct NearestAttackGoal(pub NearestAttackableTargetGoal);

impl Goal for NearestAttackGoal {
    goal_basics!("ShulkerNearestAttackGoal");

    fn flags(&self) -> Flags {
        self.0.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.difficulty_id() != 0 && self.0.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me);
    }
}

/// `Shulker.ShulkerDefenseAttackGoal`: a shulker on a team targets enemies that are not on it, 4
/// blocks off along the axis it is attached on and the follow range on the others.
#[derive(Clone, Debug)]
pub struct DefenseAttackGoal(NearestAttackableTargetGoal);

impl DefenseAttackGoal {
    fn new() -> DefenseAttackGoal {
        let mut goal = NearestAttackableTargetGoal::with(
            EntityFilter::Living,
            10,
            true,
            false,
            Some(|sim, _, j| super::raider::is_enemy(sim, j)),
        );
        goal.search_area = Some(|sim, me, d| match sim.shulker_attach_face(sim.entities[me].uid) {
            Some(Dir::East | Dir::West) => [4.0, d, d],
            Some(Dir::North | Dir::South) => [d, d, 4.0],
            _ => [d, 4.0, d],
        });
        DefenseAttackGoal(goal)
    }
}

impl Goal for DefenseAttackGoal {
    goal_basics!("ShulkerDefenseAttackGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.team_of(me).is_some() && self.0.can_use(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.0.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.0.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.0.stop(sim, me);
    }
}

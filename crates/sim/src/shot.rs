//! The projectiles mobs and players shoot, as the server moves them when nobody owns them:
//! tridents (`ThrownTrident`), ghasts' fireballs (`LargeFireball`), dragon fireballs
//! (`DragonFireball`), wither skulls (`WitherSkull`), breezes' wind charges (`BreezeWindCharge`),
//! shulker bullets (`ShulkerBullet`), llama spit (`LlamaSpit`), ender pearls
//! (`ThrownEnderpearl`) and fishing bobbers (`FishingHook`); and the eye of ender (`EyeOfEnder`),
//! which is no projectile but flies alone.
//!
//! Tridents tick as arrows, the fireballs, skulls and wind charges as the other
//! `AbstractHurtingProjectile`s, and ender pearls as the other thrown items, all in
//! `projectile.rs`, which also holds what each does when it hits. Here are the ticks of the rest
//! and the ways to make them.

use crate::Sim;
use crate::entity::{Aabb, EntityKind, cell, len_sqr};
use crate::projectile::{Pickup, Throwable};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::{Axis, Dir, Pos};

/// What a `ThrownTrident` keeps beside what every arrow has: its loyalty (the level of the
/// enchantment on its item) and whether it has dealt its damage (`dealtDamage`), after which it
/// hits no more entities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trident {
    pub loyalty: i32,
    pub dealt_damage: bool,
}

/// What a `ShulkerBullet` keeps: the entity it homes in on (`finalTarget`), the way it is going
/// (`currentMoveDirection`), the ticks until it picks a new way (`flightSteps`), and the speed it
/// steers toward (`targetDeltaX`, `targetDeltaY`, `targetDeltaZ`).
#[derive(Clone, Debug)]
pub struct Bullet {
    pub target: Option<u64>,
    pub dir: Option<Dir>,
    pub steps: i32,
    pub target_delta: [f64; 3],
    /// `Entity.lastKnownSpeed` and `lastKnownPosition`, which `computeSpeed` keeps at the start of
    /// each tick: how far it moved over the last one.
    pub(crate) known_speed: [f64; 3],
    pub(crate) known_pos: Option<[f64; 3]>,
}

/// `Shapes.isFaceFull(shape, UP)` for boxes relative to their block: the boxes reaching the top
/// cover the whole top face.
fn top_face_full(boxes: &[Aabb]) -> bool {
    let top: Vec<&Aabb> = boxes.iter().filter(|b| b[4] >= 1.0 - 1.0e-7).collect();
    let mut xs = vec![0.0, 1.0];
    let mut zs = vec![0.0, 1.0];
    for b in &top {
        xs.extend([b[0].clamp(0.0, 1.0), b[3].clamp(0.0, 1.0)]);
        zs.extend([b[2].clamp(0.0, 1.0), b[5].clamp(0.0, 1.0)]);
    }
    xs.sort_by(f64::total_cmp);
    zs.sort_by(f64::total_cmp);
    for x in xs.windows(2).filter(|w| w[1] - w[0] > 1.0e-7) {
        for z in zs.windows(2).filter(|w| w[1] - w[0] > 1.0e-7) {
            let (mx, mz) = ((x[0] + x[1]) / 2.0, (z[0] + z[1]) / 2.0);
            if !top.iter().any(|b| b[0] <= mx && mx <= b[3] && b[2] <= mz && mz <= b[5]) {
                return false;
            }
        }
    }
    true
}

/// `EyeOfEnder.updateDeltaMovement`: toward the target across, rising or sinking slowly to its
/// height, slower once less than a block away.
fn eye_movement(old: [f64; 3], position: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let h = [target[0] - position[0], 0.0, target[2] - position[2]];
    let length = len_sqr(h).sqrt();
    let old_h = (old[0] * old[0] + old[2] * old[2]).sqrt();
    // `Mth.lerp(0.0025, ...)`.
    let mut wanted = old_h + 0.0025 * (length - old_h);
    let mut y = old[1];
    if length < 1.0 {
        wanted *= 0.8;
        y *= 0.8;
    }
    let wanted_y = if position[1] - old[1] < target[1] { 1.0 } else { -1.0 };
    let k = wanted / length;
    [h[0] * k + 0.0, h[1] * k + (y + (wanted_y - y) * 0.015), h[2] * k + 0.0]
}

impl Sim {
    fn summoned(&mut self, kind: EntityKind, at: [f64; 3], vel: [f64; 3]) -> u64 {
        let i = self.add_entity(kind, at, vel);
        self.entities[i].uid
    }

    // Making them.

    /// Puts a `minecraft:trident` at `at` flying at `vel`, as `/summon` would, with its item
    /// enchanted with loyalty `loyalty` (none when 0) and who may pick it up. A summoned trident
    /// has no owner, so loyalty only keeps one anyone may take from despawning.
    pub fn summon_trident(&mut self, at: [f64; 3], vel: [f64; 3], loyalty: i32, pickup: Pickup) -> u64 {
        let mut stack = self.stack_of("minecraft:trident");
        if loyalty > 0 {
            stack.components = Some(format!("{{\"minecraft:enchantments\":{{\"minecraft:loyalty\":{loyalty}}}}}"));
        }
        // `getLoyaltyFromItem` clamps to 0..=127.
        let trident = Some(Trident { loyalty: loyalty.clamp(0, 127), dealt_damage: false });
        let kind = EntityKind::Arrow {
            spectral: false,
            trident,
            stack,
            in_ground: false,
            in_ground_time: 0,
            life: 0,
            shake: 0,
            pickup,
            last_state: None,
            extra: Default::default(),
        };
        self.summoned(kind, at, vel)
    }

    /// Puts a `minecraft:fireball`, a ghast's, at `at` flying at `vel`, bursting with
    /// `ExplosionPower` `power` (1 by default), as `/summon` would.
    pub fn summon_fireball(&mut self, at: [f64; 3], vel: [f64; 3], power: i32) -> u64 {
        self.summoned(EntityKind::LargeFireball { acceleration: 0.1, power }, at, vel)
    }

    /// `new SmallFireball(level, mob, direction)` or `new LargeFireball(level, mob, direction,
    /// power)` (`power` given), then `setPos(at)` and `addFreshEntity`: a fireball mob `i` owns,
    /// flying along `direction` at the acceleration power, 0.1. Returns its index.
    pub(crate) fn mob_shoot_fireball(&mut self, i: usize, at: [f64; 3], direction: [f64; 3], power: Option<i32>) -> usize {
        // `assignDirectionalMovement`: `direction.normalize().scale(accelerationPower)`.
        let vel = crate::entity::normalize(direction).map(|c| c * 0.1);
        let kind = match power {
            Some(power) => EntityKind::LargeFireball { acceleration: 0.1, power },
            None => EntityKind::SmallFireball { stack: self.stack_of("minecraft:fire_charge"), acceleration: 0.1 },
        };
        let j = self.add_entity(kind, at, vel);
        self.set_projectile_owner(j, Some(i));
        let rot = self.entity_rot(i);
        self.entities[j].rot = rot.into();
        j
    }

    /// Puts a `minecraft:dragon_fireball` at `at` flying at `vel`, as `/summon` would.
    pub fn summon_dragon_fireball(&mut self, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.summoned(EntityKind::DragonFireball { acceleration: 0.1 }, at, vel)
    }

    /// Puts a `minecraft:wither_skull` at `at` flying at `vel`, the blue `dangerous` kind or not,
    /// as `/summon` would.
    pub fn summon_wither_skull(&mut self, at: [f64; 3], vel: [f64; 3], dangerous: bool) -> u64 {
        self.summoned(EntityKind::WitherSkull { acceleration: 0.1, dangerous }, at, vel)
    }

    /// Puts a `minecraft:breeze_wind_charge` at `at` flying at `vel`, as `/summon` would.
    pub fn summon_breeze_wind_charge(&mut self, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.summoned(EntityKind::WindCharge { acceleration: 0.0, no_deflect: 0, breeze: true }, at, vel)
    }

    /// Puts a `minecraft:shulker_bullet` at `at` moving at `vel`, as `/summon` would, homing on
    /// the entity with id `target` if one is given. It starts with no way to go and no steps, as
    /// a summoned one does; [`Sim::fire_shulker_bullet`] aims one as a shulker does.
    pub fn summon_shulker_bullet(&mut self, at: [f64; 3], vel: [f64; 3], target: Option<u64>) -> u64 {
        let i = self.add_bullet(at, vel, target);
        self.entities[i].uid
    }

    fn add_bullet(&mut self, at: [f64; 3], vel: [f64; 3], target: Option<u64>) -> usize {
        let b = Bullet { target, dir: None, steps: 0, target_delta: [0.0; 3], known_speed: [0.0; 3], known_pos: None };
        let i = self.add_entity(EntityKind::ShulkerBullet(Box::new(b)), at, vel);
        // `ShulkerBullet(type, level)`: it passes through blocks, and touches them all the same.
        self.entities[i].no_physics = true;
        i
    }

    /// A shulker bullet made at `at` (the shulker's centre) the way `new ShulkerBullet(level,
    /// owner, target, invalidStartAxis)` makes it: heading up, then turned toward the entity with
    /// id `target`, keeping off the axis `avoid` (the one the shulker is attached along). `None`
    /// when there is no such entity.
    pub fn fire_shulker_bullet(&mut self, at: [f64; 3], target: u64, avoid: Option<Axis>) -> Option<u64> {
        let t = self.entities.iter().position(|e| e.alive && e.uid == target)?;
        let i = self.add_bullet(at, [0.0; 3], Some(target));
        self.bullet_mut(i).dir = Some(Dir::Up);
        self.select_next_move_direction(i, avoid, Some(t));
        Some(self.entities[i].uid)
    }

    /// Puts a `minecraft:llama_spit` at `at` flying at `vel`, as `/summon` would.
    pub fn summon_llama_spit(&mut self, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.summoned(EntityKind::LlamaSpit, at, vel)
    }

    /// Puts a `minecraft:ender_pearl` at `at` flying at `vel`, as `/summon` would. With no owner it
    /// teleports nobody where it lands.
    pub fn summon_ender_pearl(&mut self, at: [f64; 3], vel: [f64; 3]) -> u64 {
        let stack = self.stack_of("minecraft:ender_pearl");
        self.summoned(EntityKind::Thrown { what: Throwable::EnderPearl, stack }, at, vel)
    }

    /// Puts a `minecraft:eye_of_ender` at `at` moving at `vel`, and with `target` sends it there
    /// as a thrown eye is sent toward a stronghold (`EyeOfEnder.signalTo`). A summoned one sent
    /// nowhere drifts on and breaks after 80 ticks.
    pub fn summon_eye_of_ender(&mut self, at: [f64; 3], vel: [f64; 3], target: Option<[f64; 3]>) -> u64 {
        let stack = self.stack_of("minecraft:ender_eye");
        let kind = EntityKind::EyeOfEnder { stack, target: None, life: 0, survive: false };
        let i = self.add_entity(kind, at, vel);
        if let Some(t) = target {
            self.signal_to(i, t);
        }
        self.entities[i].uid
    }

    /// Puts a `minecraft:fishing_bobber` at `at` flying at `vel`. The game will not summon one; a
    /// bobber without its player is gone in its first tick.
    pub fn summon_fishing_bobber(&mut self, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.summoned(EntityKind::FishingBobber(crate::fishing::Hook::new(0, 0)), at, vel)
    }

    // Shulker bullets.

    fn bullet(&self, i: usize) -> &Bullet {
        match &self.entities[i].kind {
            EntityKind::ShulkerBullet(b) => b,
            _ => unreachable!("not a shulker bullet"),
        }
    }

    fn bullet_mut(&mut self, i: usize) -> &mut Bullet {
        match &mut self.entities[i].kind {
            EntityKind::ShulkerBullet(b) => b,
            _ => unreachable!("not a shulker bullet"),
        }
    }

    /// `ShulkerBullet.destroy`: it goes, with a game event of being damaged where it was.
    pub(crate) fn bullet_destroy(&mut self, i: usize) {
        self.entities[i].alive = false;
        let (at, uid) = (self.entities[i].pos, self.entities[i].uid);
        self.game_event(GameEvent::EntityDamage, at, Context::source(Some(Source::Entity(uid))));
    }

    /// `Level.isEmptyBlock`: air.
    fn empty_block(&self, p: Pos) -> bool {
        self.is_air(self.get(p))
    }

    /// `ShulkerBullet.selectNextMoveDirection`: unless it is within two blocks of the target's
    /// middle, a step of one block along an axis that brings it closer through air, or one drawn
    /// by chance, and how many ticks to keep at it.
    fn select_next_move_direction(&mut self, i: usize, avoid: Option<Axis>, target: Option<usize>) {
        let pos = self.entities[i].pos;
        let mut y_offset = 0.5;
        let target_pos = match target {
            None => self.entities[i].block_pos().below(),
            Some(t) => {
                let e = &self.entities[t];
                y_offset = e.size().1 as f64 * 0.5;
                Pos::new(cell(e.pos[0]), cell(e.pos[1] + y_offset), cell(e.pos[2]))
            }
        };
        let mut tx = target_pos.x as f64 + 0.5;
        let mut ty = target_pos.y as f64 + y_offset;
        let mut tz = target_pos.z as f64 + 0.5;
        let mut selection = None;
        // `closerToCenterThan(position, 2.0)`.
        let (dx, dy, dz) = (
            target_pos.x as f64 + 0.5 - pos[0],
            target_pos.y as f64 + 0.5 - pos[1],
            target_pos.z as f64 + 0.5 - pos[2],
        );
        if dx * dx + dy * dy + dz * dz >= 4.0 {
            let cur = self.entities[i].block_pos();
            let mut options = Vec::new();
            if avoid != Some(Axis::X) {
                if cur.x < target_pos.x && self.empty_block(cur.offset(Dir::East)) {
                    options.push(Dir::East);
                } else if cur.x > target_pos.x && self.empty_block(cur.offset(Dir::West)) {
                    options.push(Dir::West);
                }
            }
            if avoid != Some(Axis::Y) {
                if cur.y < target_pos.y && self.empty_block(cur.offset(Dir::Up)) {
                    options.push(Dir::Up);
                } else if cur.y > target_pos.y && self.empty_block(cur.offset(Dir::Down)) {
                    options.push(Dir::Down);
                }
            }
            if avoid != Some(Axis::Z) {
                if cur.z < target_pos.z && self.empty_block(cur.offset(Dir::South)) {
                    options.push(Dir::South);
                } else if cur.z > target_pos.z && self.empty_block(cur.offset(Dir::North)) {
                    options.push(Dir::North);
                }
            }
            // RANDOM: Direction.getRandom(this.random), a direction by this.random.nextInt(6).
            let mut sel = Dir::ALL[self.entities[i].random.next_int(6) as usize];
            if options.is_empty() {
                let mut attempts = 5;
                while !self.empty_block(cur.offset(sel)) && attempts > 0 {
                    // RANDOM: Direction.getRandom(this.random) again, while the way is blocked.
                    sel = Dir::ALL[self.entities[i].random.next_int(6) as usize];
                    attempts -= 1;
                }
            } else {
                // RANDOM: options.get(this.random.nextInt(options.size())).
                sel = options[self.entities[i].random.next_int(options.len() as i32) as usize];
            }
            let v = sel.vec();
            tx = pos[0] + v.x as f64;
            ty = pos[1] + v.y as f64;
            tz = pos[2] + v.z as f64;
            selection = Some(sel);
        }
        let (xa, ya, za) = (tx - pos[0], ty - pos[1], tz - pos[2]);
        let distance = (xa * xa + ya * ya + za * za).sqrt();
        let delta =
            if distance == 0.0 { [0.0; 3] } else { [xa / distance * 0.15, ya / distance * 0.15, za / distance * 0.15] };
        // RANDOM: this.flightSteps = 10 + this.random.nextInt(5) * 10.
        let steps = 10 + self.entities[i].random.next_int(5) * 10;
        let b = self.bullet_mut(i);
        b.dir = selection;
        b.target_delta = delta;
        b.steps = steps;
        let at = self.entities[i].block_pos();
        self.chance(at, "a shulker bullet picks its next way and how long to keep to it by chance");
    }

    /// `BlockState.entityCanStandOn` for a shulker bullet: the top of the block's collision shape
    /// is whole.
    fn bullet_can_stand_on(&self, i: usize, p: Pos) -> bool {
        let s = self.get(p);
        top_face_full(&self.collision_boxes(s, p, &self.coll_ctx(i)))
    }

    /// `ShulkerBullet.tick` on the server, after `checkDespawn` (gone in peaceful, though it still
    /// ticks this once). Without a target it falls; with one it steers toward its chosen speed and
    /// picks a new way when its steps run out, when a block blocks its way, or when it lines up
    /// with the target.
    pub(crate) fn bullet_tick(&mut self, i: usize) {
        if self.difficulty_id() == 0 {
            self.entities[i].alive = false;
        }
        // `Entity.computeSpeed`, the first thing `baseTick` does.
        let pos = self.entities[i].pos;
        let b = self.bullet_mut(i);
        let last = b.known_pos.unwrap_or(pos);
        b.known_speed = [pos[0] - last[0], pos[1] - last[1], pos[2] - last[2]];
        b.known_pos = Some(pos);
        self.projectile_base_tick(i);
        let uid = self.bullet(i).target;
        let target = uid.and_then(|u| self.entities.iter().position(|e| e.alive && e.uid == u));
        match target {
            None => {
                self.bullet_mut(i).target = None;
                // `applyGravity`.
                self.entities[i].vel[1] -= self.entities[i].gravity();
            }
            // A target that is dying or a spectator is kept, but not flown toward.
            Some(t) if !self.is_alive(t) || self.is_spectator(t) => {
                self.entities[i].vel[1] -= self.entities[i].gravity();
            }
            Some(_) => {
                let b = self.bullet_mut(i);
                let d = b.target_delta.map(|v| (v * 1.025).clamp(-1.0, 1.0));
                b.target_delta = d;
                let v = self.entities[i].vel;
                self.entities[i].vel =
                    [v[0] + (d[0] - v[0]) * 0.2, v[1] + (d[1] - v[1]) * 0.2, v[2] + (d[2] - v[2]) * 0.2];
            }
        }
        let hit = self.hit_on_move_vector(i);
        let movement = self.entities[i].vel;
        let p = self.entities[i].pos;
        self.set_entity_pos(i, [p[0] + movement[0], p[1] + movement[1], p[2] + movement[2]]);
        self.apply_block_effects(i);
        if self.inside_portal_this_tick(i) {
            self.handle_portal(i);
        }
        if self.entities[i].alive && !hit.miss() {
            self.hit_target_or_deflect(i, hit);
        }
        self.rotate_towards_movement(i, 0.5);
        let Some(t) = target else { return };
        let b = self.bullet_mut(i);
        if b.steps > 0 {
            b.steps -= 1;
            if b.steps == 0 {
                let axis = b.dir.map(Dir::axis);
                self.select_next_move_direction(i, axis, Some(t));
            }
        }
        if let Some(d) = self.bullet(i).dir {
            let cur = self.entities[i].block_pos();
            let axis = d.axis();
            if self.bullet_can_stand_on(i, cur.offset(d)) {
                self.select_next_move_direction(i, Some(axis), Some(t));
            } else {
                let tp = self.entities[t].block_pos();
                let lined_up = match axis {
                    Axis::X => cur.x == tp.x,
                    Axis::Z => cur.z == tp.z,
                    Axis::Y => cur.y == tp.y,
                };
                if lined_up {
                    self.select_next_move_direction(i, Some(axis), Some(t));
                }
            }
        }
    }

    // Llama spit.

    /// `LlamaSpit.tick`: it looks for what its move meets before moving, goes when its box is in
    /// no air or it is in water, and otherwise slows by 0.99 and falls by 0.06. It never takes
    /// effects from the blocks it passes.
    pub(crate) fn spit_tick(&mut self, i: usize) {
        self.projectile_base_tick(i);
        let movement = self.entities[i].vel;
        let hit = self.hit_on_move_vector(i);
        // A miss is no hit: `onHit` does nothing with one.
        if !hit.miss() {
            self.hit_target_or_deflect(i, hit);
        }
        let p = self.entities[i].pos;
        let to = [p[0] + movement[0], p[1] + movement[1], p[2] + movement[2]];
        self.update_rotation(i);
        // `findBlocksIn(getBoundingBox()).filterState(isAir).noneMatched()`.
        let b = self.entities[i].aabb();
        let (lo, hi) = (Pos::new(cell(b[0]), cell(b[1]), cell(b[2])), Pos::new(cell(b[3]), cell(b[4]), cell(b[5])));
        let mut any_air = false;
        'scan: for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    if self.is_air(self.get(Pos::new(x, y, z))) {
                        any_air = true;
                        break 'scan;
                    }
                }
            }
        }
        if !any_air || self.is_in_water(i) {
            self.entities[i].alive = false;
        } else {
            let f = 0.99f32 as f64;
            let g = self.entities[i].gravity();
            self.entities[i].vel = [movement[0] * f, movement[1] * f - g, movement[2] * f];
            self.set_entity_pos(i, to);
        }
    }

    // Eyes of ender.

    /// `EyeOfEnder.signalTo`: a target over twelve blocks away across is brought to twelve blocks
    /// that way and eight up; whether the eye survives its flight is drawn.
    fn signal_to(&mut self, i: usize, target: [f64; 3]) {
        let p = self.entities[i].pos;
        let d = [target[0] - p[0], target[1] - p[1], target[2] - p[2]];
        let across = (d[0] * d[0] + d[2] * d[2]).sqrt();
        let to =
            if across > 12.0 { [p[0] + d[0] / across * 12.0, p[1] + 8.0, p[2] + d[2] / across * 12.0] } else { target };
        // RANDOM: this.surviveAfterDeath = this.random.nextInt(5) > 0.
        let survives = self.entities[i].random.next_int(5) > 0;
        if let EntityKind::EyeOfEnder { target, life, survive, .. } = &mut self.entities[i].kind {
            *target = Some(to);
            *life = 0;
            *survive = survives;
        }
        let at = self.entities[i].block_pos();
        self.chance(at, "an eye of ender is sent off, and whether it drops as an item at the end is drawn by chance");
    }

    /// `EyeOfEnder.tick` on the server: `baseTick`, then it moves without meeting anything,
    /// steering toward its target, and after 80 ticks it drops as an item or breaks.
    pub(crate) fn eye_tick(&mut self, i: usize) {
        self.base_tick(i);
        let p = self.entities[i].pos;
        let v = self.entities[i].vel;
        let to = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
        if let EntityKind::EyeOfEnder { target: Some(t), .. } = self.entities[i].kind {
            self.entities[i].vel = eye_movement(v, to, t);
        }
        self.set_entity_pos(i, to);
        let (life, survive, stack) = match &mut self.entities[i].kind {
            EntityKind::EyeOfEnder { life, survive, stack, .. } => {
                *life += 1;
                (*life, *survive, stack.clone())
            }
            _ => return,
        };
        if life > 80 {
            self.entities[i].alive = false;
            if survive {
                // `new ItemEntity(level, x, y, z, item)`, with no pickup delay.
                let at = self.entities[i].pos;
                self.spawn_item(at, stack, 0);
            }
            // Otherwise level event 2003 only shows it breaking.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_block_and_a_slab_top_are_whole_but_a_bottom_slab_is_not() {
        assert!(top_face_full(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]));
        assert!(top_face_full(&[[0.0, 0.5, 0.0, 1.0, 1.0, 1.0]]));
        assert!(!top_face_full(&[[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]));
        assert!(top_face_full(&[[0.0, 0.0, 0.0, 0.5, 1.0, 1.0], [0.5, 0.0, 0.0, 1.0, 1.0, 1.0]]));
        assert!(!top_face_full(&[[0.125, 0.0, 0.125, 0.875, 1.0, 0.875]]));
        assert!(!top_face_full(&[]));
    }
}

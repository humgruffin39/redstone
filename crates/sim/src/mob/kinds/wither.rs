//! `WitherBoss`: built from soul sand and three wither skeleton skulls, it charges up while
//! invulnerable, bursts, then flies after its targets with three heads shooting wither skulls,
//! breaking the blocks around it when hurt. Its boss bar only shows its health to players.

use crate::Sim;
use crate::entity::EntityKind;
use crate::explosion::Interaction;
use crate::goal_basics;
use crate::living::{DamageSource, type_in_tag};
use crate::mob::control::MoveKind;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{
    HurtByTargetGoal, LookAtPlayerGoal, NearestAttackableTargetGoal, RandomLookAroundGoal, RandomStrollGoal,
    RangedAttackGoal,
};
use crate::mob::sensing::{Targeting, TargetSelector, inflate};
use crate::mob::util::{atan2, cos, sin};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions};
use crate::path::NavKind;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:wither`.
#[derive(Debug)]
pub struct Wither;

/// What a wither keeps.
#[derive(Clone, Debug, Default)]
pub struct WitherExt {
    /// `DATA_ID_INV`: ticks left of the invulnerable start.
    pub invulnerable_ticks: i32,
    /// `DATA_TARGET_A`, `_B` and `_C`: each head's target, by entity id.
    pub head_targets: [Option<u64>; 3],
    /// `nextHeadUpdate` and `idleHeadUpdates` of the two side heads.
    pub next_head_update: [i64; 2],
    pub idle_head_updates: [i32; 2],
    /// `destroyBlocksTick`.
    pub destroy_blocks_tick: i32,
}

impl MobExt for WitherExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `LIVING_ENTITY_SELECTOR`: not one of `#wither_friends`, and `attackable`.
fn living_entity_selector(sim: &Sim, j: usize) -> bool {
    let id = &sim.living(j).id;
    !type_in_tag(id, "minecraft:wither_friends") && id != "minecraft:armor_stand"
}

impl Sim {
    /// The wither state of the mob with id `uid`.
    pub fn wither_by_id(&self, uid: u64) -> Option<&WitherExt> {
        self.mob_ext::<WitherExt>(self.index_of(uid)?)
    }

    fn wither(&self, i: usize) -> Option<&WitherExt> {
        self.mob_ext::<WitherExt>(i)
    }

    fn wither_mut(&mut self, i: usize) -> Option<&mut WitherExt> {
        self.mob_ext_mut::<WitherExt>(i)
    }

    /// `WitherBoss.isPowered`: at half health or less.
    fn wither_powered(&self, i: usize) -> bool {
        let l = self.living(i);
        l.health <= l.max_health() / 2.0
    }

    /// `WitherBoss.makeInvulnerable`: 220 ticks to charge, at a third of its health.
    pub fn wither_make_invulnerable(&mut self, uid: u64) {
        let Some(i) = self.index_of(uid) else { return };
        if let Some(w) = self.wither_mut(i) {
            w.invulnerable_ticks = 220;
        }
        let max = self.living(i).max_health();
        self.living_mut(i).set_health(max / 3.0);
    }

    /// `WitherSkullBlock.checkSpawn`'s wither, made without `finalizeSpawn`: at the middle of
    /// the block 0.55 up, its body turned along the pattern, charging.
    pub(crate) fn spawn_built_wither(&mut self, at: Pos, yaw: f32) {
        let mut opts = MobOptions { reason: None, ..Default::default() };
        opts.living.y_rot = Some(yaw);
        let p = [at.x as f64 + 0.5, at.y as f64 + 0.55, at.z as f64 + 0.5];
        let Some(uid) = self.summon_mob("minecraft:wither", p, &opts) else { return };
        if let Some(l) = self.living_by_id_mut(uid) {
            l.y_body_rot = yaw;
        }
        self.wither_make_invulnerable(uid);
    }

    /// `WitherBoss.getHeadX`, `getHeadY` and `getHeadZ`.
    fn wither_head(&self, i: usize, head: usize) -> [f64; 3] {
        let p = self.entities[i].pos;
        let scale = self.living_scale(i);
        if head == 0 {
            return [p[0], p[1] + (3.0f32 * scale) as f64, p[2]];
        }
        let angle = (self.living(i).y_body_rot + (180 * (head as i32 - 1)) as f32) * (std::f32::consts::PI / 180.0);
        let s = scale as f64;
        let (c, d) = (cos(angle as f64) as f64, sin(angle as f64) as f64);
        [p[0] + c * 1.3 * s, p[1] + (2.2f32 * scale) as f64, p[2] + d * 1.3 * s]
    }

    /// `WitherBoss.performRangedAttack(head, x, y, z, dangerous)`: a wither skull from the head
    /// toward the point.
    fn wither_shoot(&mut self, i: usize, head: usize, t: [f64; 3], dangerous: bool) {
        // The shoot sound is a level event, which draws nothing.
        let h = self.wither_head(i, head);
        let d = [t[0] - h[0], t[1] - h[1], t[2] - h[2]];
        // `new WitherSkull(level, this, direction.normalize())`: `assignDirectionalMovement`
        // normalizes again and scales by the acceleration power, 0.1.
        let n = normalize(normalize(d));
        let uid = self.summon_wither_skull(h, [n[0] * 0.1, n[1] * 0.1, n[2] * 0.1], dangerous);
        // `entity.setOwner(this)`.
        if let Some(k) = self.index_of(uid) {
            self.set_projectile_owner(k, Some(i));
            self.entities[k].rot = self.entity_rot(i).into();
        }
    }

    /// `WitherBoss.performRangedAttack(head, target)`: at the middle of its eye height; only the
    /// middle head's shot may be dangerous.
    fn wither_shoot_at(&mut self, i: usize, head: usize, target: usize) {
        let p = self.entities[target].pos;
        let eye = self.eye_y(target) - p[1];
        let t = [p[0], p[1] + eye * 0.5, p[2]];
        // RANDOM: `head == 0 && this.random.nextFloat() < 0.001F`.
        let dangerous = head == 0 && self.entities[i].random.next_float() < 0.001;
        self.wither_shoot(i, head, t, dangerous);
    }
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1.0e-5 { [0.0; 3] } else { [v[0] / len, v[1] / len, v[2] / len] }
}

/// `Mth.nextDouble(random, min, max)`.
fn next_double_between(r: &mut crate::LegacyRandom, min: f64, max: f64) -> f64 {
    if min >= max { min } else { r.next_double() * (max - min) + min }
}

/// `Mth.rotLerp`-like `rotlerp` of the heads is client-side looks only, and draws nothing.
/// `WitherBoss.WitherDoNothingGoal`: while invulnerable it holds still.
#[derive(Clone, Debug)]
pub struct WitherDoNothingGoal;

impl Goal for WitherDoNothingGoal {
    goal_basics!("WitherDoNothingGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.wither(me).is_some_and(|w| w.invulnerable_ticks > 0)
    }
}

impl MobKind for Wither {
    /// `WitherBoss.canRide`: never.
    fn can_ride(&self) -> bool {
        false
    }

    /// `WitherBoss.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let selector: TargetSelector = |sim, _, j| living_entity_selector(sim, j);
        let m = sim.mob_mut(i);
        m.goals.add(0, WitherDoNothingGoal);
        m.goals.add(2, RangedAttackGoal::new(1.0, 40, 20.0));
        m.goals.add(5, RandomStrollGoal::water_avoiding_flying(1.0));
        m.goals.add(6, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(7, RandomLookAroundGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(Vec::new()));
        m.targets.add(2, NearestAttackableTargetGoal::with(EntityFilter::Living, 0, false, false, Some(selector)));
    }

    /// The constructor: the boss bar's id (`Mth.createInsecureUUID(this.random)`, two
    /// `nextLong`s) is made as its fields are, after `Mob`'s constructor.
    fn construct(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `Mth.createInsecureUUID(this.random)`: two `random.nextLong()`.
        sim.entities[i].random.next_long();
        sim.entities[i].random.next_long();
        // `createNavigation`: a flying navigation that floats and opens no doors.
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_open_doors(false);
            n.set_can_float(true);
        }
    }

    /// `FlyingPathNavigation`, which may float and opens no doors.
    fn nav_kind(&self) -> NavKind {
        NavKind::Flying
    }

    /// `FlyingMoveControl(this, 10, false)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Flying { max_turn: 10, hovers_in_place: false }
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(WitherExt::default()))
    }

    /// `WitherBoss.aiStep` before `Monster`'s: it rises above and closes on its target, and
    /// turns where it flies.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let v = sim.entities[i].vel;
        let mut d = [v[0], v[1] * 0.6, v[2]];
        let target = sim.wither(i).and_then(|w| w.head_targets[0]).and_then(|u| sim.index_of(u));
        if let Some(t) = target {
            let (tp, mp) = (sim.entities[t].pos, sim.entities[i].pos);
            let mut yd = d[1];
            if mp[1] < tp[1] || !sim.wither_powered(i) && mp[1] < tp[1] + 5.0 {
                yd = yd.max(0.0);
                yd += 0.3 - yd * 0.6f32 as f64;
            }
            d[1] = yd;
            let delta = [tp[0] - mp[0], 0.0, tp[2] - mp[2]];
            if delta[0] * delta[0] + delta[2] * delta[2] > 9.0 {
                let s = normalize(delta);
                d[0] += s[0] * 0.3 - d[0] * 0.6;
                d[2] += s[2] * 0.3 - d[2] * 0.6;
            }
        }
        sim.entities[i].vel = d;
        if d[0] * d[0] + d[2] * d[2] > 0.05 {
            sim.living_mut(i).y_rot = (atan2(d[2], d[0]) as f32) * (180.0f32 / std::f32::consts::PI) - 90.0;
        }
    }

    /// `WitherBoss.aiStep` after `Monster`'s: the heads' smoke (and, powered, the level's draw
    /// for a second puff), and while charging the swirl around it; their places are drawn.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let powered = sim.wither_powered(i);
        for _ in 0..3 {
            let r = &mut sim.entities[i].random;
            // RANDOM: three `this.random.nextGaussian()`s, the smoke's place.
            r.next_gaussian();
            r.next_gaussian();
            r.next_gaussian();
            // RANDOM: `this.level().getRandom().nextInt(4) == 0` when powered, then three more
            // `this.random.nextGaussian()`s.
            if powered && sim.random.next_int(4) == 0 {
                let r = &mut sim.entities[i].random;
                r.next_gaussian();
                r.next_gaussian();
                r.next_gaussian();
            }
        }
        if sim.wither(i).is_some_and(|w| w.invulnerable_ticks > 0) {
            for _ in 0..3 {
                let r = &mut sim.entities[i].random;
                // RANDOM: `nextGaussian()`, `nextFloat()`, `nextGaussian()`, the swirl's place.
                r.next_gaussian();
                r.next_float();
                r.next_gaussian();
            }
        }
    }

    /// `WitherBoss.customServerAiStep`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let ticks = sim.entities[i].ticks as i64;
        let inv = sim.wither(i).map_or(0, |w| w.invulnerable_ticks);
        if inv > 0 {
            let n = inv - 1;
            if n <= 0 {
                let p = sim.entities[i].pos;
                let at = [p[0], sim.eye_y(i), p[2]];
                sim.explode(Some(i), None, None, at, 7.0, false, Interaction::Mob);
                // The spawn sound is a global level event, which draws nothing.
            }
            if let Some(w) = sim.wither_mut(i) {
                w.invulnerable_ticks = n;
            }
            if ticks % 10 == 0 {
                sim.living_heal(i, 10.0);
            }
            return;
        }
        let difficulty = sim.difficulty_id();
        for k in 1..3usize {
            let Some(w) = sim.wither(i) else { return };
            if ticks < w.next_head_update[k - 1] {
                continue;
            }
            // RANDOM: `this.tickCount + 10 + this.random.nextInt(10)`.
            let next = ticks + 10 + sim.entities[i].random.next_int(10) as i64;
            let idle = {
                let Some(w) = sim.wither_mut(i) else { return };
                w.next_head_update[k - 1] = next;
                let idle = w.idle_head_updates[k - 1];
                if difficulty >= 2 {
                    w.idle_head_updates[k - 1] += 1;
                }
                idle
            };
            if difficulty >= 2 && idle > 15 {
                let p = sim.entities[i].pos;
                let r = &mut sim.entities[i].random;
                // RANDOM: `Mth.nextDouble(this.random, ...)` for x, y and z around it.
                let xt = next_double_between(r, p[0] - 10.0, p[0] + 10.0);
                let yt = next_double_between(r, p[1] - 5.0, p[1] + 5.0);
                let zt = next_double_between(r, p[2] - 10.0, p[2] + 10.0);
                sim.wither_shoot(i, k + 1, [xt, yt, zt], true);
                if let Some(w) = sim.wither_mut(i) {
                    w.idle_head_updates[k - 1] = 0;
                }
            }
            let head_target = sim.wither(i).and_then(|w| w.head_targets[k]);
            if let Some(u) = head_target {
                let current = sim.index_of(u).filter(|&j| sim.is_living(j));
                let ok = current.is_some_and(|j| {
                    sim.can_attack(i, j) && !(sim.dist_sqr_between(i, j) > 900.0) && sim.has_line_of_sight(i, j)
                });
                if let (true, Some(j)) = (ok, current) {
                    sim.wither_shoot_at(i, k + 1, j);
                    // RANDOM: `this.tickCount + 40 + this.random.nextInt(20)`.
                    let next = ticks + 40 + sim.entities[i].random.next_int(20) as i64;
                    if let Some(w) = sim.wither_mut(i) {
                        w.next_head_update[k - 1] = next;
                        w.idle_head_updates[k - 1] = 0;
                    }
                } else if let Some(w) = sim.wither_mut(i) {
                    w.head_targets[k] = None;
                }
            } else {
                let mut t = Targeting::combat().range(20.0);
                t.selector = Some(|sim, _, j| living_entity_selector(sim, j));
                let area = inflate(&sim.entities[i].aabb(), 20.0, 8.0, 20.0);
                let found = sim.nearby_targeted(EntityFilter::Living, &t, i, &area);
                if !found.is_empty() {
                    // RANDOM: `this.random.nextInt(entities.size())`.
                    let j = found[sim.entities[i].random.next_int(found.len() as i32) as usize];
                    let uid = sim.entities[j].uid;
                    if let Some(w) = sim.wither_mut(i) {
                        w.head_targets[k] = Some(uid);
                    }
                }
            }
        }
        let target = sim.mob_target(i).map(|t| sim.entities[t].uid);
        if let Some(w) = sim.wither_mut(i) {
            w.head_targets[0] = target;
        }
        let destroy = sim.wither_mut(i).map_or(0, |w| {
            if w.destroy_blocks_tick > 0 {
                w.destroy_blocks_tick -= 1;
                if w.destroy_blocks_tick == 0 { 1 } else { 0 }
            } else {
                0
            }
        });
        if destroy == 1 && sim.rule_on("mob_griefing", true) {
            let (w, h) = sim.entities[i].size();
            let width = (w / 2.0 + 1.0).floor() as i32;
            let height = h.floor() as i32;
            let b = sim.entities[i].block_pos();
            let uid = sim.entities[i].uid;
            // `BlockPos.betweenClosed` runs along x, then y, then z.
            for z in b.z - width..=b.z + width {
                for y in b.y..=b.y + height {
                    for x in b.x - width..=b.x + width {
                        let p = Pos::new(x, y, z);
                        let s = sim.get(p);
                        // `canDestroy`.
                        if !sim.is_air(s) && !sim.p.info(s).has_tag("minecraft:wither_immune") {
                            sim.destroy_block_by(p, true, Some(crate::vibration::Source::Entity(uid)), 512);
                        }
                    }
                }
            }
            // The break sound is a level event, which draws nothing.
        }
        if ticks % 20 == 0 {
            sim.living_heal(i, 1.0);
        }
    }

    /// `WitherBoss.performRangedAttack(target, power)`: the middle head shoots.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, _power: f32) {
        sim.wither_shoot_at(i, 0, target);
    }

    /// `WitherBoss.hurtServer`: nothing from its friends or other withers, nothing while
    /// charging, no arrows or wind charges once powered; a hit sets it breaking blocks and the
    /// side heads looking about sooner.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        let by = src.causing.and_then(|u| sim.met(u)).filter(|&j| sim.is_living(j));
        if src.is("minecraft:wither_immune_to") || by.is_some_and(|j| sim.living(j).id == "minecraft:wither") {
            return false;
        }
        if sim.wither(i).is_some_and(|w| w.invulnerable_ticks > 0) && !src.is("minecraft:bypasses_invulnerability") {
            return false;
        }
        if sim.wither_powered(i) {
            let direct = src.direct.and_then(|u| sim.met(u));
            if direct.is_some_and(|d| {
                matches!(
                    sim.entities[d].kind,
                    EntityKind::Arrow { .. }
                        | EntityKind::WindCharge { .. }
                        | EntityKind::Thrown { what: crate::projectile::Throwable::IceBall, .. }
                )
            }) {
                return false;
            }
        }
        if by.is_some_and(|j| type_in_tag(&sim.living(j).id, "minecraft:wither_friends")) {
            return false;
        }
        if let Some(w) = sim.wither_mut(i) {
            if w.destroy_blocks_tick <= 0 {
                w.destroy_blocks_tick = 20;
            }
            for h in &mut w.idle_head_updates {
                *h += 3;
            }
        }
        sim.living_hurt_server(i, src, amount)
    }

    /// `WitherBoss.dropCustomDeathLoot`: a nether star that lasts longer (`setExtendedLifetime`).
    fn drop_custom_death_loot(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        let star = sim.stack_of("minecraft:nether_star");
        let at = sim.entities[i].pos;
        let before = sim.entities.len();
        sim.spawn_item(at, star, 10);
        for e in &mut sim.entities[before..] {
            if let EntityKind::Item { age, .. } = &mut e.kind {
                *age = -6000;
            }
        }
    }

    /// `WitherBoss.checkDespawn`: gone in peaceful, else it never idles out.
    fn check_despawn(&self, sim: &mut Sim, i: usize) -> bool {
        if sim.difficulty_id() == 0 {
            sim.entities[i].alive = false;
        } else {
            sim.living_mut(i).no_action_time = 0;
        }
        true
    }

    /// `WitherBoss.addEffect` takes none, so no effect affects it.
    fn can_be_affected(&self, _sim: &Sim, _i: usize, _effect: &str) -> bool {
        false
    }
}

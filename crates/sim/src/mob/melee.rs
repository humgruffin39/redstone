//! What the mace and the spears do when a living entity hits with them: `MaceItem`'s smash, and a
//! spear's thrust (`PiercingWeapon.attack`) and charge (`KineticWeapon.damageEntities`), with
//! `LivingEntity.stabAttack` and `Player.stabAttack`.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::placing::{cos, sin};
use crate::projectile::{add, dist_sqr, normalize, scale};
use crate::world::Stack;
use serde_json::Value;

/// `KineticWeapon.Condition`.
#[derive(Clone, Copy, Debug)]
struct Condition {
    max_ticks: i32,
    min_speed: f32,
    min_relative_speed: f32,
}

impl Condition {
    fn test(self, ticks: i32, speed: f64, relative: f64, factor: f64) -> bool {
        ticks <= self.max_ticks
            && speed >= self.min_speed as f64 * factor
            && relative >= self.min_relative_speed as f64 * factor
    }

    fn from_json(v: &Value) -> Option<Condition> {
        Some(Condition {
            max_ticks: v.get("max_duration_ticks")?.as_i64()? as i32,
            min_speed: float(v, "min_speed", 0.0),
            min_relative_speed: float(v, "min_relative_speed", 0.0),
        })
    }
}

/// `KineticWeapon`, without its sounds and animation.
#[derive(Clone, Copy, Debug)]
struct Kinetic {
    contact_cooldown: i32,
    delay: i32,
    dismount: Option<Condition>,
    knockback: Option<Condition>,
    damage: Option<Condition>,
    multiplier: f32,
}

/// `AttackRange`.
#[derive(Clone, Copy, Debug)]
struct AttackRange {
    min: f32,
    max: f32,
    min_creative: f32,
    max_creative: f32,
    margin: f32,
    mob_factor: f32,
}

fn float(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map_or(default, |f| f as f32)
}

/// The numbers `Items` gives `Item.Properties.spear` after the material and the attack duration:
/// the damage multiplier, the delay, then the time and threshold of dismounting, of knockback
/// and of damage.
fn spear_numbers(item: &str) -> Option<[f32; 8]> {
    Some(match item {
        "minecraft:wooden_spear" => [0.7, 0.75, 5.0, 14.0, 10.0, 5.1, 15.0, 4.6],
        "minecraft:stone_spear" => [0.82, 0.7, 4.5, 13.0, 9.0, 5.1, 13.75, 4.6],
        "minecraft:copper_spear" => [0.82, 0.65, 4.0, 12.0, 8.25, 5.1, 12.5, 4.6],
        "minecraft:iron_spear" => [0.95, 0.6, 2.5, 11.0, 6.75, 5.1, 11.25, 4.6],
        "minecraft:golden_spear" => [0.7, 0.7, 3.5, 13.0, 8.5, 5.1, 13.75, 4.6],
        "minecraft:diamond_spear" => [1.075, 0.5, 3.0, 10.0, 6.5, 5.1, 10.0, 4.6],
        "minecraft:netherite_spear" => [1.2, 0.4, 2.5, 9.0, 5.5, 5.1, 8.75, 4.6],
        _ => return None,
    })
}

/// Whether an item is a spear, which the game data does not list the components of.
pub(crate) fn is_spear(item: &str) -> bool {
    spear_numbers(item).is_some()
}

impl Sim {
    /// `MaceItem.canSmashAttack`.
    pub(crate) fn can_smash(&self, i: usize) -> bool {
        self.entities[i].fall_distance > 1.5 && !self.is_gliding(i)
    }

    fn kinetic_weapon(&self, st: &Stack) -> Option<Kinetic> {
        if let Some(c) = self.item_component(st, "minecraft:kinetic_weapon") {
            let condition = |key: &str| c.get(key).and_then(Condition::from_json);
            return Some(Kinetic {
                contact_cooldown: float(&c, "contact_cooldown_ticks", 10.0) as i32,
                delay: float(&c, "delay_ticks", 0.0) as i32,
                dismount: condition("dismount_conditions"),
                knockback: condition("knockback_conditions"),
                damage: condition("damage_conditions"),
                multiplier: float(&c, "damage_multiplier", 1.0),
            });
        }
        let [multiplier, delay, dismount, dismount_speed, knock, knock_speed, damage, damage_speed] = spear_numbers(&st.item)?;
        let of = |time: f32, min_speed: f32, min_relative_speed: f32| {
            Some(Condition { max_ticks: (time * 20.0) as i32, min_speed, min_relative_speed })
        };
        Some(Kinetic {
            contact_cooldown: 10,
            delay: (delay * 20.0) as i32,
            dismount: of(dismount, dismount_speed, 0.0),
            knockback: of(knock, knock_speed, 0.0),
            damage: of(damage, 0.0, damage_speed),
            multiplier,
        })
    }

    /// Whether a stack has the `KINETIC_WEAPON` component, so that using it holds it out.
    pub(crate) fn is_kinetic_weapon(&self, st: &Stack) -> bool {
        self.kinetic_weapon(st).is_some()
    }

    /// `PIERCING_WEAPON`: whether its hits knock back and dismount.
    pub(crate) fn piercing_weapon(&self, st: &Stack) -> Option<(bool, bool)> {
        if let Some(c) = self.item_component(st, "minecraft:piercing_weapon") {
            let flag = |key: &str, default| c.get(key).and_then(Value::as_bool).unwrap_or(default);
            return Some((flag("deals_knockback", true), flag("dismounts", false)));
        }
        is_spear(&st.item).then_some((true, false))
    }

    /// The `ATTACK_RANGE` component of an item.
    fn attack_range_of(&self, st: &Stack) -> Option<AttackRange> {
        if let Some(c) = self.item_component(st, "minecraft:attack_range") {
            return Some(AttackRange {
                min: float(&c, "min_reach", 0.0),
                max: float(&c, "max_reach", 3.0),
                min_creative: float(&c, "min_creative_reach", 0.0),
                max_creative: float(&c, "max_creative_reach", 5.0),
                margin: float(&c, "hitbox_margin", 0.3),
                mob_factor: float(&c, "mob_factor", 1.0),
            });
        }
        is_spear(&st.item).then_some(AttackRange {
            min: 2.0,
            max: 4.5,
            min_creative: 2.0,
            max_creative: 6.5,
            margin: 0.125,
            mob_factor: 0.5,
        })
    }

    /// The effective reaches of the `ATTACK_RANGE` of `LivingEntity.getActiveItem`: the item in
    /// use, else the main hand's.
    pub(crate) fn active_attack_range(&self, i: usize) -> Option<(f64, f64)> {
        let l = self.living(i);
        let slot = l.using.as_ref().map_or(Slot::MainHand, |u| u.hand);
        let range = self.attack_range_of(l.item(slot).filter(|s| s.count > 0)?)?;
        let (min, max) = self.effective_range(i, range);
        Some((min as f64, max as f64))
    }

    /// `LivingEntity.getAttackRangeWith(weapon)`.
    fn attack_range_with(&self, i: usize, st: Option<&Stack>) -> AttackRange {
        if let Some(range) = st.and_then(|s| self.attack_range_of(s)) {
            return range;
        }
        let r = self.living(i).attributes.value("minecraft:entity_interaction_range") as f32;
        AttackRange { min: 0.0, max: r, min_creative: 0.0, max_creative: r, margin: 0.0, mob_factor: 1.0 }
    }

    /// `AttackRange.effectiveMinRange` and `effectiveMaxRange` of living entity `i`.
    fn effective_range(&self, i: usize, r: AttackRange) -> (f32, f32) {
        match (self.is_player(i), self.is_creative(i)) {
            (true, true) => (r.min_creative, r.max_creative),
            (true, false) => (r.min, r.max),
            _ => (r.min * r.mob_factor, r.max * r.mob_factor),
        }
    }

    /// `Player.isWithinAttackRange(weapon, box, buffer)`.
    pub(crate) fn within_attack_range(&self, i: usize, weapon: Option<&Stack>, target: &crate::entity::Aabb, buffer: f64) -> bool {
        let r = self.attack_range_with(i, weapon);
        let (min, max) = self.effective_range(i, r);
        let e = &self.entities[i];
        let eye = [e.pos[0], self.eye_y(i), e.pos[2]];
        let d = |k: usize| (target[k] - eye[k]).max(0.0).max(eye[k] - target[k + 3]);
        let distance = (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt();
        distance >= (min - r.margin) as f64 - buffer && distance <= (max + r.margin) as f64 + buffer
    }

    /// `ProjectileUtil.getHitEntitiesAlong(attacker, range, canHitEntity, COLLIDER)`: everything
    /// between the weapon's reaches along the attacker's look, up to the first block, by id; the
    /// parts of dragons have their own.
    fn hit_entities_along(&self, i: usize, r: AttackRange) -> Vec<u64> {
        let l = self.living(i);
        let look = crate::shooter::view_vector(l.x_rot, l.y_head_rot);
        let e = &self.entities[i];
        let eye = [e.pos[0], self.eye_y(i), e.pos[2]];
        let (min, max) = self.effective_range(i, r);
        let from = add(eye, scale(look, min as f64));
        // `getKnownMovement`: a player's is what its client sent.
        let moved = self.known_movement(i);
        let ahead = moved[0] * look[0] + moved[1] * look[1] + moved[2] * look[2];
        let mut to = add(eye, scale(look, max as f64 + ahead.max(0.0)));
        let ctx = self.coll_ctx(i);
        let block = self.clip_including_border(eye, to, &ctx);
        if !block.miss {
            to = block.loc;
            if dist_sqr(eye, to) < dist_sqr(eye, from) {
                return Vec::new();
            }
        }
        let half = (r.margin / 2.0) as f64;
        let area = std::array::from_fn(|k| {
            if k < 3 { from[k].min(to[k]) - half - 1.0 } else { from[k - 3].max(to[k - 3]) + half + 1.0 }
        });
        let mut out = Vec::new();
        let mut found = self.entities_in(&area, |_| true);
        found.retain(|&j| j != i && self.can_be_stabbed(i, j));
        let found = found.into_iter().map(|j| (self.entities[j].uid, self.entities[j].aabb()));
        let parts = self.dragon_parts_in(&area, Some(i)).into_iter();
        let parts = parts.map(|(j, k)| (self.dragon_part_id(j, k), self.box_of(j, Some(k))));
        for (id, b) in found.chain(parts) {
            let inside = (0..3).all(|k| from[k] >= b[k] && from[k] < b[k + 3]);
            let hit = inside || crate::inside::clip(&b, from, to).is_some() || r.margin > 0.0 && {
                let m = r.margin as f64;
                let grown = std::array::from_fn(|k| if k < 3 { b[k] - m } else { b[k] + m });
                crate::inside::clip(&grown, from, to).is_some_and(|outside| {
                    let mut towards = [0, 1, 2].map(|k| b[k] + (b[k + 3] - b[k]) * 0.5);
                    let block = self.clip_including_border(outside, towards, &ctx);
                    if !block.miss {
                        towards = block.loc;
                    }
                    crate::inside::clip(&b, outside, towards).is_some()
                })
            };
            if hit {
                out.push(id);
            }
        }
        out
    }

    /// `PiercingWeapon.canHitEntity`.
    fn can_be_stabbed(&self, i: usize, j: usize) -> bool {
        let e = &self.entities[j];
        // `isInvulnerableToPiercingWeapon`.
        let invulnerable =
            (e.invulnerable || e.invulnerable_time > 0 || self.is_living(j) && self.living(j).invulnerable)
                && !self.sulfur_is_primed(j);
        if invulnerable || !e.alive {
            return false;
        }
        matches!(e.kind, EntityKind::Interaction { .. })
            || self.hittable(j)
                && self.player_may_harm(i, j)
                && self.root_vehicle(e) != self.root_vehicle(&self.entities[i])
    }

    /// `ServerboundPlayerActionPacket.STAB`: a player's left click with a spear, wherever it
    /// aims. Whether it thrust, which it does not before its attack strength is nearly full.
    pub fn player_stab(&mut self, player: u64) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && !self.is_spectator(i)) else { return false };
        let Some(weapon) = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0) else { return false };
        if self.cannot_attack_with_item(i, 5) {
            return false;
        }
        let Some((knockback, dismounts)) = self.piercing_weapon(&weapon) else { return false };
        // `PiercingWeapon.attack`.
        let damage = self.living(i).attributes.value("minecraft:attack_damage") as f32;
        let range = self.attack_range_with(i, Some(&weapon));
        for t in self.hit_entities_along(i, range) {
            let (Some(i), Some((j, part))) = (self.index_of(player), self.entity_or_part(t)) else { continue };
            self.striking(j, part, |s| s.stab_attack(i, Slot::MainHand, j, damage, true, knockback, dismounts));
        }
        if let Some(i) = self.index_of(player) {
            // `Player.onAttack`.
            self.reset_attack_strength(i);
            self.ench_post_piercing_attack(i);
            self.player_swing_and_reset(i);
        }
        true
    }

    /// `KineticWeapon.damageEntities`: a spear held out hits what it meets by how fast the two
    /// close in, each entity again only after a pause.
    pub(crate) fn kinetic_damage_entities(&mut self, i: usize, st: &Stack, remaining: i32, hand: Slot) {
        let Some(w) = self.kinetic_weapon(st) else { return };
        let ticks = crate::mob::using::use_duration(st) - remaining - w.delay;
        if ticks < 0 {
            return;
        }
        let look = self.look_angle(i);
        let along = |v: [f64; 3]| look[0] * v[0] + look[1] * v[1] + look[2] * v[2];
        let speed = along(self.kinetic_motion(i));
        let factor = if self.is_player(i) { 1.0 } else { 0.2f32 as f64 };
        let base = self.living(i).attributes.base("minecraft:attack_damage");
        let range = self.attack_range_with(i, Some(st));
        let me = self.entities[i].uid;
        let now = self.ticks_run() as i64;
        for t in self.hit_entities_along(i, range) {
            // A dragon's part counts as the dragon.
            let (Some(i), Some((j, _))) = (self.index_of(me), self.entity_or_part(t)) else { continue };
            let t = self.entities[j].uid;
            let Some(recent) = self.living_mut(i).recent_kinetic.as_mut() else { continue };
            match recent.iter_mut().find(|(u, _)| *u == t) {
                Some((_, at)) if now - *at < w.contact_cooldown as i64 => continue,
                Some((_, at)) => *at = now,
                None => recent.push((t, now)),
            }
            let relative = (speed - along(self.kinetic_motion(j))).max(0.0);
            let test = |c: Option<Condition>| c.is_some_and(|c| c.test(ticks, speed, relative, factor));
            let (dismounts, knockback, damages) = (test(w.dismount), test(w.knockback), test(w.damage));
            if dismounts || knockback || damages {
                let damage = base as f32 + (relative * w.multiplier as f64).floor() as f32;
                self.stab_attack(i, hand, j, damage, damages, knockback, dismounts);
            }
        }
    }

    /// `KineticWeapon.getMotion`, in blocks a second: for a passenger other than a player, that
    /// of what it rides.
    fn kinetic_motion(&self, mut e: usize) -> [f64; 3] {
        if !self.is_player(e) && self.entities[e].vehicle.is_some() {
            e = self.index_of(self.root_vehicle(&self.entities[e])).unwrap_or(e);
        }
        scale(self.known_speed(e), 20.0)
    }

    /// `LivingEntity.stabAttack` and `Player.stabAttack` with the weapon in `slot`.
    #[allow(clippy::too_many_arguments)]
    fn stab_attack(&mut self, i: usize, slot: Slot, j: usize, base: f32, damages: bool, knockback: bool, dismounts: bool) -> bool {
        let player = self.is_player(i);
        if player && self.player_cannot_attack(i, j) {
            return false;
        }
        let (me, target) = (self.entities[i].uid, self.entities[j].uid);
        let weapon = self.living(i).item(slot).cloned().filter(|s| s.count > 0);
        let src = self.weapon_damage_source(i, weapon.as_ref());
        let mut total = match &weapon {
            Some(w) => self.enchant_modify_damage(w, j, &src, base),
            None => base,
        };
        if player {
            // A thrust is as weak as any early hit; a charge is not.
            if self.living(i).using.as_ref().is_none_or(|u| u.hand != slot) {
                let s = self.attack_strength_scale(i, 0.5);
                total = base * (0.2 + s * s * 0.8) + (total - base) * s;
            }
            if knockback && self.player_deflects(i, j) {
                return true;
            }
        }
        let old = self.entities[j].vel;
        let amount = if player && !damages { 0.0 } else { total };
        let hurt = damages && self.hurt_with(j, &src, amount);
        if knockback {
            let own = self.knockback_of(me, target, weapon.as_ref(), &src);
            self.extra_knockback(me, target, 0.4, old, &src, amount, false);
            self.extra_knockback(me, target, own, old, &src, amount, true);
        }
        let mut dismounted = false;
        if dismounts
            && let Some(j) = self.index_of(target)
            && self.entities[j].vehicle.is_some()
            && !self.entity_type_is(j, "minecraft:cannot_be_dismounted_by_item_usage")
        {
            dismounted = true;
            self.stop_riding(target);
        }
        let affected = hurt || knockback || dismounted;
        let (Some(i), Some(j)) = (self.index_of(me), self.index_of(target)) else { return affected };
        if player {
            if affected {
                self.set_last_hurt_mob(i, j);
                self.item_attack_interaction(i, j, slot, weapon.as_ref(), &src, hurt);
                if let Some(i) = self.index_of(me) {
                    self.player_exhaust(i, 0.1);
                }
            }
            return affected;
        }
        self.weapon_hurt_enemy(i, j, weapon.as_ref());
        if hurt {
            self.ench_post_attack_effects(j, &src);
        }
        if affected && let (Some(i), true) = (self.index_of(me), self.index_of(target).is_some()) {
            if self.is_mob(i) {
                let ticks = self.entities[i].ticks;
                let m = self.mob_mut(i);
                m.last_hurt_mob = Some(target);
                m.last_hurt_mob_timestamp = ticks;
                let kind = self.mob_kind(i);
                kind.play_attack_sound(self, i);
            }
        }
        affected
    }

    /// `LivingEntity.getKnockback(target, source)`.
    pub(crate) fn knockback_of(&mut self, me: u64, target: u64, weapon: Option<&Stack>, src: &DamageSource) -> f32 {
        let Some(i) = self.index_of(me) else { return 0.0 };
        let base = self.living(i).attributes.value("minecraft:attack_knockback") as f32;
        (match (weapon, self.index_of(target)) {
            (Some(w), Some(j)) => self.enchant_modify_knockback(w, j, src, base),
            _ => base,
        }) / 2.0
    }

    /// `causeExtraKnockback`: `amount` of knockback along the attacker's yaw, which slows the
    /// attacker down. A player also pushes what is not living and stops sprinting, and leaves
    /// another player the movement `old` its client gives it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extra_knockback(
        &mut self,
        me: u64,
        target: u64,
        amount: f32,
        old: [f64; 3],
        src: &DamageSource,
        damage: f32,
        from_effect: bool,
    ) {
        let (Some(i), Some(j)) = (self.index_of(me), self.index_of(target)) else { return };
        let player = self.is_player(i);
        let living = self.strikes_living(j);
        if amount > 0.0 && (living || player) {
            let y = (self.living(i).y_rot * (std::f32::consts::PI / 180.0)) as f64;
            if living {
                self.living_knockback(j, amount as f64, sin(y) as f64, -cos(y) as f64, src, damage, from_effect);
            } else if self.struck_part(j).is_none() {
                self.entity_push_by(j, [(-sin(y) * amount) as f64, 0.1, (cos(y) * amount) as f64]);
            }
            let v = &mut self.entities[i].vel;
            v[0] *= 0.6;
            v[2] *= 0.6;
            if let Some(p) = self.living_mut(i).player.as_mut() {
                p.sprinting = false;
            }
        }
        if player && self.is_player(j) {
            self.entities[j].vel = old;
        }
    }

    /// `Player.deflectProjectile`: a fireball or wind charge is turned back the way the player
    /// looks, and is the player's from then on.
    pub(crate) fn player_deflects(&mut self, i: usize, j: usize) -> bool {
        let me = self.entities[i].uid;
        self.entity_type_is(j, "minecraft:redirectable_projectile")
            && crate::projectile::is_projectile(&self.entities[j])
            && self.deflect(j, crate::projectile::Deflection::AimDeflect, Some(i), Some(me), true, [1.0; 3])
    }

    /// `Player.itemAttackInteraction`: the weapon's `hurtEnemy`, the post-attack enchantment
    /// effects when `applies`, then `postHurtEnemy`, which ends a smash's fall and wears the
    /// weapon.
    pub(crate) fn item_attack_interaction(
        &mut self,
        i: usize,
        j: usize,
        slot: Slot,
        weapon: Option<&Stack>,
        src: &DamageSource,
        applies: bool,
    ) {
        let me = self.entities[i].uid;
        let living = self.is_living(j);
        self.weapon_hurt_enemy(i, j, weapon);
        if applies {
            self.ench_post_attack_effects(j, src);
        }
        let Some(i) = self.index_of(me) else { return };
        // `ItemStack.hurtEnemy`: only an item with the `WEAPON` component goes on.
        let wear = weapon
            .and_then(|w| self.item_component(w, "minecraft:weapon"))
            .map(|c| c.get("item_damage_per_attack").and_then(|v| v.as_i64()).unwrap_or(1) as i32);
        let (Some(wear), true) = (wear, living) else { return };
        if let Some(w) = weapon {
            self.award_used(i, &w.item);
        }
        if weapon.is_some_and(|w| w.item == "minecraft:mace") && self.can_smash(i) {
            self.entities[i].fall_distance = 0.0;
        }
        if wear > 0 && !self.is_creative(i) && self.living(i).item(slot) == weapon {
            self.mob_hurt_equipment(i, slot, wear);
        }
    }

    /// `Item.getAttackDamageBonus`: only the mace's, by how far its bearer has fallen, with what
    /// its enchantments add for each block.
    pub(crate) fn attack_damage_bonus(&mut self, i: usize, j: usize, weapon: Option<&Stack>, src: &DamageSource) -> f32 {
        let fall = self.entities[i].fall_distance;
        let Some(w) = weapon.filter(|w| w.item == "minecraft:mace" && self.can_smash(i)) else { return 0.0 };
        let damage = if fall <= 3.0 {
            4.0 * fall
        } else if fall <= 8.0 {
            12.0 + 2.0 * (fall - 3.0)
        } else {
            22.0 + fall - 8.0
        };
        let per_block = self.ench_damage_value(w, "minecraft:smash_damage_per_fallen_block", j, src, 0.0);
        (damage + per_block as f64 * fall) as f32
    }

    /// `Item.hurtEnemy`: only the mace's does anything. A smash stops its bearer's fall, whose
    /// damage then counts from there, and throws back everything near the target.
    pub(crate) fn weapon_hurt_enemy(&mut self, i: usize, j: usize, weapon: Option<&Stack>) {
        let fall = self.entities[i].fall_distance;
        if !weapon.is_some_and(|w| w.item == "minecraft:mace") || !self.can_smash(i) || !self.is_living(j) {
            return;
        }
        self.entities[i].vel[1] = 0.01f32 as f64;
        let pos = self.entities[i].pos;
        // `calculateImpactPosition`: an earlier impact stands while it is not above.
        let impact = self.living(i).impulse_pos.filter(|p| p[1] <= pos[1]).unwrap_or(pos);
        self.set_impulse(i, Some(impact));
        // `MaceItem.knockback`.
        let b = self.entities[j].aabb();
        let area = std::array::from_fn(|k| if k < 3 { b[k] - 3.5 } else { b[k] + 3.5 });
        let center = self.entities[j].pos;
        for k in self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_))) {
            let p = self.entities[k].pos;
            // The game leaves out a pet of the one that was hit, not of the attacker.
            let pet = self.is_mob(k) && self.is_tame(k) && self.mob_owner(k) == Some(j);
            if k == i
                || k == j
                || self.is_player(k) && self.is_flying(k)
                || self.is_allied_to(i, k)
                || pet
                || self.living(k).is_marker()
                || dist_sqr(center, p) > 3.5 * 3.5
            {
                continue;
            }
            let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let resistance = self.living(k).attributes.value("minecraft:knockback_resistance");
            let power = (3.5 - length) * 0.7f32 as f64 * if fall > 5.0 { 2.0 } else { 1.0 } * (1.0 - resistance);
            if power > 0.0 {
                let push = scale(normalize(d), power);
                self.entity_push_by(k, [push[0], 0.7f32 as f64, push[2]]);
            }
        }
    }

    /// `LivingEntity.setIgnoreFallDamageFromCurrentImpulse`: with a place, falls count from its
    /// height for at least 40 ticks.
    pub(crate) fn set_impulse(&mut self, i: usize, at: Option<[f64; 3]>) {
        let l = self.living_mut(i);
        match at {
            Some(at) => {
                l.impulse_grace = l.impulse_grace.max(40);
                l.impulse_pos = Some(at);
            }
            None => l.impulse_grace = 0,
        }
    }

    /// `tryResetCurrentImpulseContext`.
    pub(crate) fn try_reset_impulse(&mut self, i: usize) {
        let l = self.living_mut(i);
        if l.impulse_grace == 0 {
            l.impulse_pos = None;
        }
    }

    /// `resetCurrentImpulseContext`.
    pub(crate) fn reset_impulse(&mut self, i: usize) {
        let l = self.living_mut(i);
        l.impulse_grace = 0;
        l.impulse_pos = None;
    }

    /// The fall that counts for `LivingEntity.causeFallDamage`: from no higher than the place of
    /// the current impulse.
    pub(crate) fn impulse_fall(&mut self, i: usize, fall: f64) -> f64 {
        let Some(at) = self.living(i).impulse_pos else { return fall };
        let effective = fall.min(at[1] - self.entities[i].pos[1]);
        if effective <= 0.0 {
            self.reset_impulse(i);
        } else {
            self.try_reset_impulse(i);
        }
        effective
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Condition.test` takes the factor as a double: `5.1F * 0.2F` is 1.0199999961256978 in
    /// doubles and 1.0199999809265137 in floats.
    #[test]
    fn a_mob_s_spear_asks_for_a_fifth_of_the_speed_in_doubles() {
        let c = Condition { max_ticks: 10, min_speed: 5.1, min_relative_speed: 0.0 };
        assert!(!c.test(0, 1.01999999, 0.0, 0.2f32 as f64));
        assert!(c.test(0, 1.019999997, 0.0, 0.2f32 as f64));
    }
}

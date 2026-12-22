//! Projectiles with an owner, and what they do to living entities.
//!
//! The shooting API for mobs (the pieces `RangedAttackMob.performRangedAttack` is made of):
//!
//! - [`Sim::mob_arrow`] is `ProjectileUtil.getMobArrow`: an arrow (or spectral arrow) the mob
//!   owns, at its eyes, its base damage from the shot's power.
//! - [`Sim::mob_bow_attack`] is `AbstractSkeleton.performRangedAttack`: the arrow from the bow
//!   hand, aimed at the target's lower third, with the difficulty's spread.
//! - [`Sim::mob_crossbow_attack`] is `CrossbowAttackMob.performCrossbowAttack` with
//!   `CrossbowItem.performShooting`: the charged projectile, aimed the same way.
//! - [`Sim::mob_throw`] is a `ThrowableItemProjectile` made by its owner (`Snowball`,
//!   `ThrownPotion`...), then `shoot` toward a direction.
//! - [`Sim::shoot_from_rotation`] is `Projectile.shootFromRotation`, which adds the shooter's
//!   movement.
//! - [`Sim::shoot_arrow_from`] is the public form of a bow attack, by entity ids.
//!
//! Owners themselves (`Projectile.setOwner`, `getOwner`, `leftOwner`) are in `projectile.rs`:
//! [`Sim::set_owner`] and `set_projectile_owner`.
//!
//! Also here: the potions table (`Potions`), splash and lingering potions on living entities,
//! the enchantment effects arrows and tridents use, the egg's chickens and the ender pearl's
//! teleport.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, EffectInstance, Slot};
use crate::placing::{cos, sin};
use crate::projectile::{Pickup, Throwable};
use crate::world::Stack;
use rdk_core::nbt::{Nbt, from_snbt, path};

/// How `ProjectileWeaponItem.shootProjectile` aims.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Aim {
    /// `BowItem`: the way the shooter looks.
    Rotation,
    /// `CrossbowItem`: at a target, or the way the shooter looks.
    Crossbow(Option<usize>),
}

/// `Entity.calculateViewVector(xRot, yRot)`.
pub(crate) fn view_vector(x_rot: f32, y_rot: f32) -> [f64; 3] {
    let rx = x_rot * (std::f32::consts::PI / 180.0);
    let ry = -y_rot * (std::f32::consts::PI / 180.0);
    let (yc, ys) = (cos(ry as f64), sin(ry as f64));
    let (xc, xs) = (cos(rx as f64), sin(rx as f64));
    [(ys * xc) as f64, -xs as f64, (yc * xc) as f64]
}

/// The effects of each potion in `Potions`, as (effect, duration, amplifier).
fn potion_table(id: &str) -> &'static [(&'static str, i32, i32)] {
    match id.trim_start_matches("minecraft:") {
        "night_vision" => &[("minecraft:night_vision", 3600, 0)],
        "long_night_vision" => &[("minecraft:night_vision", 9600, 0)],
        "invisibility" => &[("minecraft:invisibility", 3600, 0)],
        "long_invisibility" => &[("minecraft:invisibility", 9600, 0)],
        "leaping" => &[("minecraft:jump_boost", 3600, 0)],
        "long_leaping" => &[("minecraft:jump_boost", 9600, 0)],
        "strong_leaping" => &[("minecraft:jump_boost", 1800, 1)],
        "fire_resistance" => &[("minecraft:fire_resistance", 3600, 0)],
        "long_fire_resistance" => &[("minecraft:fire_resistance", 9600, 0)],
        "swiftness" => &[("minecraft:speed", 3600, 0)],
        "long_swiftness" => &[("minecraft:speed", 9600, 0)],
        "strong_swiftness" => &[("minecraft:speed", 1800, 1)],
        "slowness" => &[("minecraft:slowness", 1800, 0)],
        "long_slowness" => &[("minecraft:slowness", 4800, 0)],
        "strong_slowness" => &[("minecraft:slowness", 400, 3)],
        "turtle_master" => &[("minecraft:slowness", 400, 3), ("minecraft:resistance", 400, 2)],
        "long_turtle_master" => &[("minecraft:slowness", 800, 3), ("minecraft:resistance", 800, 2)],
        "strong_turtle_master" => &[("minecraft:slowness", 400, 5), ("minecraft:resistance", 400, 3)],
        "water_breathing" => &[("minecraft:water_breathing", 3600, 0)],
        "long_water_breathing" => &[("minecraft:water_breathing", 9600, 0)],
        "healing" => &[("minecraft:instant_health", 1, 0)],
        "strong_healing" => &[("minecraft:instant_health", 1, 1)],
        "harming" => &[("minecraft:instant_damage", 1, 0)],
        "strong_harming" => &[("minecraft:instant_damage", 1, 1)],
        "poison" => &[("minecraft:poison", 900, 0)],
        "long_poison" => &[("minecraft:poison", 1800, 0)],
        "strong_poison" => &[("minecraft:poison", 432, 1)],
        "regeneration" => &[("minecraft:regeneration", 900, 0)],
        "long_regeneration" => &[("minecraft:regeneration", 1800, 0)],
        "strong_regeneration" => &[("minecraft:regeneration", 450, 1)],
        "strength" => &[("minecraft:strength", 3600, 0)],
        "long_strength" => &[("minecraft:strength", 9600, 0)],
        "strong_strength" => &[("minecraft:strength", 1800, 1)],
        "weakness" => &[("minecraft:weakness", 1800, 0)],
        "long_weakness" => &[("minecraft:weakness", 4800, 0)],
        "luck" => &[("minecraft:luck", 6000, 0)],
        "slow_falling" => &[("minecraft:slow_falling", 1800, 0)],
        "long_slow_falling" => &[("minecraft:slow_falling", 4800, 0)],
        "wind_charged" => &[("minecraft:wind_charged", 3600, 0)],
        "weaving" => &[("minecraft:weaving", 3600, 0)],
        "oozing" => &[("minecraft:oozing", 3600, 0)],
        "infested" => &[("minecraft:infested", 3600, 0)],
        // `water`, `mundane`, `thick` and `awkward` have none.
        _ => &[],
    }
}

/// The static id of a mob effect, if the game has it.
fn effect_id(id: &str) -> Option<&'static str> {
    let full = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
    crate::living::tables::EFFECTS.iter().find(|e| e.id == full).map(|e| e.id)
}

fn nbt_int(v: Option<&Nbt>) -> Option<i32> {
    match v? {
        Nbt::Byte(n) => Some(*n as i32),
        Nbt::Short(n) => Some(*n as i32),
        Nbt::Int(n) => Some(*n),
        Nbt::Long(n) => Some(*n as i32),
        _ => None,
    }
}

fn nbt_bool(v: Option<&Nbt>, default: bool) -> bool {
    match v {
        Some(Nbt::Byte(n)) => *n != 0,
        _ => default,
    }
}

/// `PotionContents.getAllEffects` of a stack: its potion's effects, then its custom ones.
pub(crate) fn potion_effects(stack: &Stack) -> Vec<EffectInstance> {
    let Some(c) = stack.components.as_deref().and_then(|c| from_snbt(c).ok()) else { return Vec::new() };
    path(&c, &["minecraft:potion_contents"]).map(contents_effects).unwrap_or_default()
}

/// `PotionContents.getAllEffects` of a `minecraft:potion_contents` as text.
pub(crate) fn potion_contents_effects(text: &str) -> Vec<EffectInstance> {
    from_snbt(text).ok().as_ref().map(contents_effects).unwrap_or_default()
}

fn contents_effects(contents: &Nbt) -> Vec<EffectInstance> {
    let mut out = Vec::new();
    let (potion, custom) = match contents {
        Nbt::String(s) => (Some(s.clone()), None),
        v @ Nbt::Compound(_) => {
            let p = match path(v, &["potion"]) {
                Some(Nbt::String(s)) => Some(s.clone()),
                _ => None,
            };
            (p, path(v, &["custom_effects"]))
        }
        _ => (None, None),
    };
    if let Some(p) = potion {
        for &(id, d, a) in potion_table(&p) {
            out.push(EffectInstance::new(id, d, a));
        }
    }
    if let Some(Nbt::List(l)) = custom {
        for e in l {
            let Some(Nbt::String(id)) = path(e, &["id"]) else { continue };
            let Some(id) = effect_id(id) else { continue };
            let mut inst = EffectInstance::new(
                id,
                nbt_int(path(e, &["duration"])).unwrap_or(0),
                nbt_int(path(e, &["amplifier"])).unwrap_or(0),
            );
            inst.ambient = nbt_bool(path(e, &["ambient"]), false);
            inst.visible = nbt_bool(path(e, &["show_particles"]), true);
            inst.show_icon = nbt_bool(path(e, &["show_icon"]), inst.visible);
            out.push(inst);
        }
    }
    out
}

/// A stack's `minecraft:potion_duration_scale`, or its item's default: an eighth for a tipped
/// arrow, a quarter for a lingering potion, else one.
pub(crate) fn potion_duration_scale(stack: &Stack) -> f32 {
    let c = stack.components.as_deref().and_then(|c| from_snbt(c).ok());
    match c.as_ref().and_then(|c| path(c, &["minecraft:potion_duration_scale"])) {
        Some(Nbt::Float(f)) => *f,
        Some(Nbt::Double(d)) => *d as f32,
        _ => match stack.item.trim_start_matches("minecraft:") {
            "tipped_arrow" => 0.125,
            "lingering_potion" => 0.25,
            _ => 1.0,
        },
    }
}

/// `MobEffectInstance.withScaledDuration(scale)`: `max(floor(duration * scale), 1)`, an
/// infinite one kept.
pub(crate) fn with_scaled_duration(mut e: EffectInstance, scale: f32) -> EffectInstance {
    if e.duration != -1 {
        e.duration = ((e.duration as f32 * scale).floor() as i32).max(1);
    }
    e
}

/// `AABB.distanceToSqr(AABB)`.
fn box_distance_sqr(a: &crate::entity::Aabb, b: &crate::entity::Aabb) -> f64 {
    let d = |amin: f64, amax: f64, bmin: f64, bmax: f64| 0.0f64.max(amin - bmax).max(bmin - amax);
    let dx = d(a[0], a[3], b[0], b[3]);
    let dy = d(a[1], a[4], b[1], b[4]);
    let dz = d(a[2], a[5], b[2], b[5]);
    dx * dx + dy * dy + dz * dz
}

fn grow(b: &crate::entity::Aabb, x: f64, y: f64, z: f64) -> crate::entity::Aabb {
    [b[0] - x, b[1] - y, b[2] - z, b[3] + x, b[4] + y, b[5] + z]
}

impl Sim {
    // Enchantment effects of the weapon.

    /// `EnchantmentHelper.modifyDamage(level, weapon, victim, source, damage)`: the weapon's
    /// `damage` effects.
    pub(crate) fn enchant_modify_damage(&mut self, weapon: &Stack, victim: usize, src: &DamageSource, damage: f32) -> f32 {
        self.ench_damage_value(weapon, "minecraft:damage", victim, src, damage)
    }

    /// `EnchantmentHelper.modifyKnockback`: the weapon's `knockback` effects.
    pub(crate) fn enchant_modify_knockback(&mut self, weapon: &Stack, victim: usize, src: &DamageSource, knockback: f32) -> f32 {
        self.ench_damage_value(weapon, "minecraft:knockback", victim, src, knockback)
    }

    /// `LivingEntity.addEffect(new MobEffectInstance(effect, duration, amplifier), source)` on a
    /// living entity; the source only matters to players.
    pub(crate) fn add_effect_from(&mut self, j: usize, id: &str, duration: i32, amplifier: i32) -> bool {
        let Some(id) = effect_id(id) else { return false };
        self.is_living(j) && self.living_add_effect(j, EffectInstance::new(id, duration, amplifier))
    }

    // Potions.

    /// `AbstractThrownPotion.affectEntitiesAround`: water (every potion tag holds only
    /// `minecraft:water`) hurts water-sensitive living entities within four blocks of potion
    /// `i` (`indirectMagic(this, owner)`, 1), puts out the burning ones, then rehydrates the
    /// axolotls in the area.
    pub(crate) fn potion_affect_entities_around(&mut self, i: usize, stack: &Stack) {
        if !crate::projectile::is_plain_water(stack) {
            return;
        }
        let area = grow(&self.entities[i].aabb(), 4.0, 2.0, 4.0);
        let found = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)));
        let sensitive = |sim: &Sim, k: usize| sim.is_mob(k) && sim.mob_kind(k).sensitive_to_water();
        // `WATER_SENSITIVE_OR_ON_FIRE`, tested when they are gathered.
        let found: Vec<usize> = found.into_iter().filter(|&k| sensitive(self, k) || self.entities[k].fire > 0).collect();
        let owner = self.projectile_owner(i).map(|o| self.entities[o].uid);
        let me = self.entities[i].pos;
        for k in found {
            let p = self.entities[k].pos;
            let dist = (p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2) + (p[2] - me[2]).powi(2);
            if dist < 16.0 {
                if sensitive(self, k) {
                    let src = DamageSource { kind: "minecraft:indirect_magic", direct: Some(self.entities[i].uid), causing: owner, at: None };
                    self.hurt_with(k, &src, 1.0);
                }
                if self.entities[k].fire > 0 && self.entity_is_alive(k) {
                    // `extinguishFire`: the sound's pitch draws from the entity's generator.
                    // RANDOM: 1.6F + (this.random.nextFloat() - this.random.nextFloat()) * 0.4F.
                    let r = &mut self.entities[k].random;
                    r.next_float();
                    r.next_float();
                    let f = &mut self.entities[k].fire;
                    *f = (*f).min(0);
                }
            }
        }
        // `REHYDRATES_AXOLOTLS`.
        let axolotls = self.entities_in(&area, |e| e.alive && matches!(e.kind, EntityKind::Living(_)));
        let axolotls: Vec<usize> =
            axolotls.into_iter().filter(|&k| self.living(k).type_id() == "minecraft:axolotl").collect();
        for k in axolotls {
            self.axolotl_rehydrate(k);
        }
    }

    /// `ThrownSplashPotion.onHitAsPotion`: every living entity that takes potions within four
    /// blocks of the potion's box (moved to where it hit, `loc`) gets its effects, less with
    /// distance; instant ones act at once (`applyInstantaneousEffect`), the others last for
    /// their scaled time unless that is within a second.
    pub(crate) fn splash_potion(&mut self, i: usize, stack: &Stack, loc: [f64; 3]) {
        let effects = potion_effects(stack);
        let scale_d = potion_duration_scale(stack);
        let p = self.entities[i].pos;
        let b = self.entities[i].aabb();
        let off = [loc[0] - p[0], loc[1] - p[1], loc[2] - p[2]];
        let potion_box = [b[0] + off[0], b[1] + off[1], b[2] + off[2], b[3] + off[0], b[4] + off[1], b[5] + off[2]];
        let area = grow(&potion_box, 4.0, 2.0, 4.0);
        let found = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)));
        let ticks = self.entities[i].ticks as i32;
        let margin = 0.0f32.max(0.3f32.min((ticks - 2) as f32 / 20.0f32)) as f64;
        let owner = self.projectile_owner(i);
        for k in found {
            // `isAffectedByPotions`: not dead or dying, and never an armor stand.
            let affected = self.entity_is_alive(k) && self.living(k).armor_stand.is_none();
            if !affected {
                continue;
            }
            let dist = box_distance_sqr(&potion_box, &grow(&self.entities[k].aabb(), margin, margin, margin));
            if dist >= 16.0 {
                continue;
            }
            let scale = 1.0 - dist.sqrt() / 4.0;
            for e in &effects {
                let instant = crate::living::tables::EFFECTS.iter().find(|x| x.id == e.id).is_some_and(|x| x.instantaneous);
                if instant {
                    self.instantaneous_effect(Some(i), owner, k, e.id, e.amplifier, scale);
                } else {
                    let d = if e.duration == -1 {
                        -1
                    } else {
                        (scale * e.duration as f64 * scale_d as f64 + 0.5) as i32
                    };
                    let mut n = EffectInstance::new(e.id, d, e.amplifier);
                    n.ambient = e.ambient;
                    (n.visible, n.show_icon) = (e.visible, e.visible);
                    // `endsWithin(20)`.
                    if (d == -1 || d > 20) && self.entities[k].alive {
                        self.living_add_effect(k, n);
                    }
                }
            }
        }
    }

    /// `MobEffect.applyInstantaneousEffect` with `source` and `owner`: healing and harming
    /// (`HealOrHarmMobEffect`), turned around for `minecraft:inverted_healing_and_harm`. The
    /// other instant effect, saturation, feeds players only.
    pub(crate) fn instantaneous_effect(&mut self, source: Option<usize>, owner: Option<usize>, k: usize, id: &str, amp: i32, scale: f64) {
        let harm = match id {
            "minecraft:instant_damage" => true,
            "minecraft:instant_health" => false,
            _ => return,
        };
        let inverted = self.entity_type_is(k, "minecraft:inverted_healing_and_harm");
        if harm == inverted {
            let amount = (scale * 4i32.wrapping_shl(amp as u32) as f64 + 0.5) as i32;
            self.living_heal(k, amount as f32);
        } else {
            let amount = (scale * 6i32.wrapping_shl(amp as u32) as f64 + 0.5) as i32;
            let src = match source {
                None => DamageSource::of("minecraft:magic"),
                Some(s) => DamageSource {
                    kind: "minecraft:indirect_magic",
                    direct: Some(self.entities[s].uid),
                    causing: owner.map(|o| self.entities[o].uid),
                    at: None,
                },
            };
            self.hurt_with(k, &src, amount as f32);
        }
    }

    /// `DragonFireball.onHit`'s cloud: dragon's breath of instant damage II, radius 3 growing to
    /// 7 over 30 seconds, on the first living entity within four blocks of the fireball if any.
    pub(crate) fn dragon_breath_cloud(&mut self, i: usize) {
        let cloud = crate::still::Cloud {
            radius: 3.0,
            duration: 600,
            radius_per_tick: (7.0 - 3.0) / 600.0,
            potion_duration_scale: 0.25,
            potion: Some("{custom_effects:[{id:\"minecraft:instant_damage\",amplifier:1b,duration:1}]}".into()),
            owner: self.projectile_owner(i).filter(|&o| self.is_living(o)).map(|o| self.entities[o].uid),
            ..crate::still::Cloud::default()
        };
        let area = grow(&self.entities[i].aabb(), 4.0, 2.0, 4.0);
        let me = self.entities[i].pos;
        let near = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_))).into_iter().find(|&k| {
            let p = self.entities[k].pos;
            (p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2) + (p[2] - me[2]).powi(2) < 16.0
        });
        let at = near.map_or(me, |k| self.entities[k].pos);
        self.summon_area_effect_cloud(at, cloud);
    }

    // Eggs and ender pearls.

    /// `ThrownEgg.onHit`: one time in eight a baby chicken hatches (four, one time in 32 of
    /// those), each made without `finalizeSpawn`, at the egg's place and yaw.
    pub(crate) fn egg_hatch(&mut self, i: usize) {
        let at = self.entities[i].block_pos();
        let r = &mut self.entities[i].random;
        // RANDOM: this.random.nextInt(8) == 0, then this.random.nextInt(32) == 0 for four.
        let hatch = r.next_int(8) == 0;
        let count = if hatch && r.next_int(32) == 0 { 4 } else { 1 };
        self.chance(at, "an egg hatches a chicken or not, by chance");
        if !hatch {
            return;
        }
        let (pos, y_rot) = (self.entities[i].pos, self.entity_y_rot(i));
        let variant = match &self.entities[i].kind {
            EntityKind::Thrown { stack, .. } => self
                .item_component(stack, "minecraft:chicken/variant")
                .and_then(|v| v.as_str().map(str::to_string)),
            _ => None,
        };
        for _ in 0..count {
            let opts = crate::mob::MobOptions {
                reason: None,
                age: Some(-24000),
                ..Default::default()
            };
            let Some(uid) = self.summon_mob("minecraft:chicken", pos, &opts) else { return };
            if let Some(c) = self.index_of(uid) {
                self.snap_rot(c, y_rot, 0.0);
            }
            if let Some(v) = &variant {
                self.set_chicken_variant(uid, v);
            }
            // `fudgePositionAfterSizeChange` from no size at all; with no room for it none follow.
            let Some(c) = self.index_of(uid) else { return };
            if !crate::mob::kinds::fish::fudge_position_after_size_change(self, c, (0.0, 0.0)) {
                self.remove_entity(c);
                break;
            }
        }
    }

    /// The teleport half of `ThrownEnderpearl.onHit`: an owner in the level, alive and not
    /// sleeping, or in another level and able to use a portal, goes to where the pearl was when its
    /// tick began. A player owner may bring an endermite, where it stood but in the pearl's level,
    /// and takes 5 `ender_pearl` damage; another owner keeps its rotation.
    pub(crate) fn ender_pearl_teleport(&mut self, i: usize) {
        let Some(owner) = self.entities[i].owner else { return };
        let here = self.dimension();
        let Some(there) = self.level_of(owner) else { return };
        // `isAllowedToTeleportOwner`.
        let found = self.in_level(there, |s| {
            let o = s.index_of(owner)?;
            let may = if there == here {
                s.entity_is_alive(o) && !(s.is_living(o) && s.is_sleeping(o))
            } else {
                s.may_use_portal(o, true)
            };
            may.then(|| (s.is_player(o), s.entities[o].pos, s.entity_rot(o)))
        });
        let Some((player, stood, (y_rot, x_rot))) = found.flatten() else { return };
        let to = self.entities[i].old_pos;
        let cooldown = player && self.entities[i].portal_cooldown > 0;
        if player {
            // RANDOM: this.random.nextFloat() < 0.05F for an endermite.
            let mite = self.entities[i].random.next_float() < 0.05f32;
            let p = self.entities[i].block_pos();
            self.chance(p, "an ender pearl brings an endermite or not, by chance");
            if mite && self.rule_on("spawn_mobs", true) && self.rule_on("spawn_monsters", true) && self.difficulty_id() != 0 {
                let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
                if let Some(m) = self.summon_mob("minecraft:endermite", stood, &opts).and_then(|u| self.index_of(u)) {
                    self.snap_rot(m, y_rot, x_rot);
                }
            }
        }
        let keeps = player;
        let (y_rot, x_rot) = if keeps { (0.0, 0.0) } else { (y_rot, x_rot) };
        let to = crate::portal::Transition {
            pos: to,
            y_rot,
            x_rot,
            keeps: [false; 3],
            keeps_y_rot: keeps,
            keeps_x_rot: keeps,
            keeps_delta: [false; 3],
            turns_delta: false,
            ticket: crate::portal::Ticket::None,
        };
        self.in_level(there, |s| {
            let o = s.index_of(owner)?;
            if cooldown {
                // `owner.setPortalCooldown()`.
                s.entities[o].portal_cooldown = s.dimension_changing_delay(o);
            }
            s.teleport_to(o, here, &to, false)
        });
        let Some(o) = self.index_of(owner) else { return };
        self.entities[o].fall_distance = 0.0;
        if self.is_living(o) {
            self.reset_impulse(o);
        }
        if player {
            self.hurt_with(o, &DamageSource::of("minecraft:ender_pearl"), 5.0);
        }
    }

    // Shooting.

    /// `AbstractArrow(type, owner, level, pickupItemStack, firedFromWeapon)`: an arrow of `ammo`
    /// (spectral for a spectral arrow) at mob `owner`'s eyes less 0.1, owned by it, fired from
    /// `weapon`, whose `projectile_piercing` sets its pierce level now. Returns its index.
    pub(crate) fn owned_arrow(&mut self, owner: usize, ammo: &Stack, weapon: Option<&Stack>) -> usize {
        let mut one = ammo.clone();
        one.count = 1;
        let spectral = one.item == "minecraft:spectral_arrow";
        // `INTANGIBLE_PROJECTILE` makes it creative-only.
        let intangible = one.components.as_deref().is_some_and(|c| c.contains("minecraft:intangible_projectile"));
        let kind = EntityKind::Arrow {
            spectral,
            trident: None,
            stack: one.clone(),
            in_ground: false,
            in_ground_time: 0,
            life: 0,
            shake: 0,
            pickup: if intangible { Pickup::CreativeOnly } else { Pickup::Disallowed },
            last_state: None,
            extra: Default::default(),
        };
        let p = self.entities[owner].pos;
        let eye = p[1] + self.entities[owner].eye_height() as f64 - 0.1f32 as f64;
        let i = self.add_entity(kind, [p[0], eye, p[2]], [0.0; 3]);
        if let Some(w) = weapon.filter(|w| w.count > 0) {
            self.arrow_state_mut(i).weapon = Some(w.clone());
            // `EnchantmentHelper.getPiercingCount(level, firedFromWeapon, pickupItemStack)`.
            let at = self.entities[i].pos;
            let pierce = self.ench_piercing(w, &one, at);
            if pierce > 0 {
                self.arrow_state_mut(i).pierce_level = pierce as u8;
            }
        }
        self.set_projectile_owner(i, Some(owner));
        i
    }

    /// `Projectile.applyOnProjectileSpawned(level, pickupItemStack)`: the item's
    /// `projectile_spawned` effects on projectile `i`, then an arrow's weapon's when it is
    /// another item (flame); a weapon that breaks there is let go (`onItemBreak`).
    pub(crate) fn projectile_spawned(&mut self, i: usize, pickup: &Stack) {
        self.ench_projectile_spawned(pickup, i);
        // `AbstractArrow.getWeaponItem`: a trident's own item.
        let weapon = self.arrow_weapon(i);
        if let Some(w) = weapon.filter(|w| w.count > 0 && w.item != pickup.item)
            && self.index_of(self.entities[i].uid).is_some()
        {
            self.ench_projectile_spawned(&w, i);
        }
    }

    /// `Arrow.addEffect(effect)`: `withEffectAdded`, the effect put after the custom effects of
    /// the potion contents of arrow `i`'s item. Only a plain `Arrow` has them.
    pub(crate) fn arrow_add_effect(&mut self, i: usize, id: &str, duration: i32) {
        let EntityKind::Arrow { stack, spectral: false, trident: None, .. } = &mut self.entities[i].kind else {
            return;
        };
        let mut c = stack
            .components
            .as_deref()
            .and_then(|c| from_snbt(c).ok())
            .unwrap_or_else(|| Nbt::Compound(Default::default()));
        let Nbt::Compound(m) = &mut c else { return };
        let pc = m
            .entry("minecraft:potion_contents".to_string())
            .or_insert_with(|| Nbt::Compound(Default::default()));
        if let Nbt::String(p) = pc {
            let p = p.clone();
            *pc = Nbt::Compound([("potion".to_string(), Nbt::String(p))].into_iter().collect());
        }
        if let Nbt::Compound(pc) = pc
            && let Nbt::List(l) = pc.entry("custom_effects".to_string()).or_insert_with(|| Nbt::List(Vec::new()))
        {
            l.push(Nbt::Compound(
                [("id".to_string(), Nbt::String(id.to_string())), ("duration".to_string(), Nbt::Int(duration))]
                    .into_iter()
                    .collect(),
            ));
        }
        stack.components = Some(rdk_core::nbt::to_snbt(&c));
    }

    /// `ProjectileUtil.getMobArrow(mob, projectile, power, firedFromWeapon)`: the arrow the
    /// ammo makes (a plain arrow for anything but arrows), with `setBaseDamageFromMob(power)`.
    pub fn mob_arrow(&mut self, mob: usize, ammo: &Stack, power: f32, weapon: Option<&Stack>) -> usize {
        let ammo = if matches!(ammo.item.as_str(), "minecraft:arrow" | "minecraft:tipped_arrow" | "minecraft:spectral_arrow") {
            ammo.clone()
        } else {
            self.stack_of("minecraft:arrow")
        };
        let i = self.owned_arrow(mob, &ammo, weapon);
        let difficulty = self.difficulty_id() as f64;
        // RANDOM: power * 2.0F + this.random.triangle(difficulty.getId() * 0.11, 0.57425).
        let t = self.entities[i].random.triangle(difficulty * 0.11, 0.57425);
        self.arrow_state_mut(i).base_damage = (power * 2.0) as f64 + t;
        i
    }

    /// `Monster.getProjectile(weapon)` for a bow or crossbow: an arrow (the held one in the
    /// other hand when it is one, `ProjectileWeaponItem.getHeldProjectile`), else a plain arrow.
    fn mob_ammo(&self, mob: usize, crossbow: bool) -> Stack {
        let l = self.living(mob);
        for slot in [Slot::OffHand, Slot::MainHand] {
            if let Some(s) = l.item(slot) {
                let arrow = matches!(s.item.as_str(), "minecraft:arrow" | "minecraft:tipped_arrow" | "minecraft:spectral_arrow");
                if arrow || crossbow && s.item == "minecraft:firework_rocket" {
                    return s.clone();
                }
            }
        }
        self.stack_of("minecraft:arrow")
    }

    /// `AbstractSkeleton.performRangedAttack(target, power)`: an arrow from the bow hand
    /// (`getArrow`) aimed at the target's lower third, raised by a fifth of the distance,
    /// at 1.6 with the difficulty's spread; then the shot sound's pitch. Returns the arrow.
    pub fn mob_bow_attack(&mut self, mob: usize, target: usize, power: f32) -> usize {
        self.mob_bow_attack_with(mob, target, power, |_, _| {})
    }

    /// [`Sim::mob_bow_attack`] with a type's `getArrow` override, `get_arrow`, run on the new
    /// arrow before it is aimed.
    pub(crate) fn mob_bow_attack_with(
        &mut self,
        mob: usize,
        target: usize,
        power: f32,
        get_arrow: impl FnOnce(&mut Sim, usize),
    ) -> usize {
        let hand = self.mob_weapon_hand(mob, "minecraft:bow");
        let bow = self.living(mob).item(hand).cloned();
        let ammo = self.mob_ammo(mob, false);
        let arrow = self.mob_arrow(mob, &ammo, power, bow.as_ref());
        get_arrow(self, arrow);
        let t = self.entities[target].pos;
        let m = self.entities[mob].pos;
        let xd = t[0] - m[0];
        let yd = t[1] + self.entities[target].size().1 as f64 * 0.3333333333333333 - self.entities[arrow].pos[1];
        let zd = t[2] - m[2];
        let dist = (xd * xd + zd * zd).sqrt();
        let uncertainty = (14 - self.difficulty_id() * 4) as f32;
        self.shoot(arrow, [xd, yd + dist * 0.2f32 as f64, zd], 1.6, uncertainty);
        // `spawnProjectileUsingShoot`: `applyOnProjectileSpawned` with the ammo.
        self.projectile_spawned(arrow, &ammo);
        // RANDOM: 1.0F / (this.getRandom().nextFloat() * 0.4F + 0.8F), the shot sound's pitch.
        self.entities[mob].random.next_float();
        arrow
    }

    /// `CrossbowItem.tryLoadProjectiles` for `shooter`'s crossbow `weapon`, which keeps what
    /// `draw` gives in `CHARGED_PROJECTILES`.
    pub(crate) fn crossbow_load(&mut self, shooter: usize, weapon: &mut Stack) -> bool {
        let drawn = self.draw_projectiles(shooter, weapon, true);
        if drawn.is_empty() {
            return false;
        }
        set_charged_projectiles(weapon, &drawn);
        true
    }

    /// `ProjectileWeaponItem.draw`: as many projectiles as the weapon's `projectile_count` says
    /// (multishot), each spending the `ammo_use` of the shooter's ammo (`getProjectile`: for a
    /// mob an arrow or rocket in hand, else a new arrow), the copies after the first free. A
    /// creative player spends none.
    pub(crate) fn draw_projectiles(&mut self, shooter: usize, weapon: &Stack, crossbow: bool) -> Vec<Stack> {
        let player = self.is_player(shooter);
        let (from, mut projectile) = if player {
            match self.player_projectile(shooter, crossbow) {
                Some((slot, st)) => (slot, st),
                None => return Vec::new(),
            }
        } else {
            let held = [Slot::OffHand, Slot::MainHand].into_iter().find(|&s| {
                self.living(shooter).item(s).is_some_and(|st| {
                    st.count > 0
                        && matches!(
                            st.item.as_str(),
                            "minecraft:arrow"
                                | "minecraft:tipped_arrow"
                                | "minecraft:spectral_arrow"
                                | "minecraft:firework_rocket"
                        )
                })
            });
            match held {
                Some(s) => (Some(s as usize), self.living(shooter).item(s).cloned().expect("held")),
                None => (None, self.stack_of("minecraft:arrow")),
            }
        };
        let n = self.ench_projectile_count(weapon, shooter, 1);
        let copy = projectile.clone();
        let mut drawn = Vec::new();
        let at = self.entities[shooter].pos;
        let infinite = player && self.is_creative(shooter);
        for k in 0..n {
            let source = if k == 0 { projectile.clone() } else { copy.clone() };
            // `useAmmo(weapon, projectile, holder, forceInfinite = k > 0)`.
            let use_ammo = if k > 0 || infinite { 0 } else { self.ench_ammo_use(weapon, &source, 1, at) };
            if use_ammo.max(0) as u32 > source.count {
                continue;
            }
            let mut one = source.clone();
            if use_ammo == 0 {
                one.count = 1;
                let mut c = one
                    .components
                    .as_deref()
                    .and_then(|c| from_snbt(c).ok())
                    .unwrap_or_else(|| Nbt::Compound(Default::default()));
                if let Nbt::Compound(m) = &mut c {
                    m.insert("minecraft:intangible_projectile".into(), Nbt::Compound(Default::default()));
                }
                one.components = Some(rdk_core::nbt::to_snbt(&c));
            } else {
                one.count = use_ammo as u32;
                if k == 0 {
                    projectile.count -= use_ammo as u32;
                }
            }
            drawn.push(one);
        }
        if let Some(slot) = from {
            let left = (projectile.count > 0).then_some(projectile);
            if player {
                self.inv_set(shooter, slot, left);
            } else {
                self.living_mut(shooter).equipment[slot] = left;
            }
        }
        drawn
    }

    /// `CrossbowAttackMob.performCrossbowAttack(body, power)` with `CrossbowItem.performShooting`
    /// at the mob's target `target`: the crossbow is emptied and its projectiles shot at the
    /// difficulty's spread. Returns the first projectile, if the crossbow was charged.
    pub fn mob_crossbow_attack(&mut self, mob: usize, target: Option<usize>, power: f32) -> Option<usize> {
        let hand = self.mob_weapon_hand(mob, "minecraft:crossbow");
        let mut weapon = self.living(mob).item(hand).cloned()?;
        if weapon.item != "minecraft:crossbow" || !crate::mob::using::crossbow_charged(&weapon) {
            return None;
        }
        let projectiles = charged_projectiles(&weapon);
        crate::mob::using::set_crossbow_charged(&mut weapon, false);
        self.living_mut(mob).equipment[hand as usize] = Some(weapon);
        let uncertainty = (14 - self.difficulty_id() * 4) as f32;
        // `onCrossbowAttackPerformed`: `noActionTime = 0`.
        self.weapon_shoot(mob, hand, &projectiles, power, uncertainty, false, Aim::Crossbow(target))
    }

    /// `ProjectileWeaponItem.shoot` of the weapon in `hand`: each projectile (an arrow, or a
    /// rocket at the eyes less 0.15) is aimed by the weapon's `shootProjectile`, turned by its
    /// share of the weapon's `projectile_spread`; each spawned one gets the enchantments'
    /// `projectile_spawned` effects, and the weapon wears by 1 (3 for a crossbow's rocket).
    /// Returns the first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn weapon_shoot(
        &mut self,
        shooter: usize,
        hand: Slot,
        projectiles: &[Stack],
        power: f32,
        uncertainty: f32,
        crit: bool,
        aim: Aim,
    ) -> Option<usize> {
        let weapon = self.living(shooter).item(hand).cloned()?;
        let max_angle = self.ench_projectile_spread(&weapon, shooter, 0.0);
        let n = projectiles.len();
        let step = if n == 1 { 0.0 } else { 2.0 * max_angle / (n - 1) as f32 };
        let offset = ((n - 1) % 2) as f32 * step / 2.0;
        let mut direction = 1.0f32;
        let mut first = None;
        for (index, ammo) in projectiles.iter().enumerate() {
            if ammo.count == 0 {
                continue;
            }
            let angle = offset + direction * index.div_ceil(2) as f32 * step;
            direction = -direction;
            let p = self.entities[shooter].pos;
            let rocket = matches!(aim, Aim::Crossbow(_)) && ammo.item == "minecraft:firework_rocket";
            let k = if rocket {
                let eye = p[1] + self.entities[shooter].eye_height() as f64 - 0.15f32 as f64;
                let k = self.new_firework(ammo.clone(), [p[0], eye, p[2]]);
                self.set_projectile_owner(k, Some(shooter));
                k
            } else {
                let cur = self.living(shooter).item(hand).cloned().unwrap_or_else(|| weapon.clone());
                let k = self.owned_arrow(shooter, ammo, Some(&cur));
                self.arrow_state_mut(k).crit = crit;
                k
            };
            first.get_or_insert(k);
            match aim {
                Aim::Rotation => {
                    let (x_rot, y_rot) = (self.living(shooter).x_rot, self.living(shooter).y_rot);
                    self.shoot_from_rotation(k, shooter, x_rot, y_rot + angle, 0.0, power, uncertainty);
                }
                Aim::Crossbow(target) => {
                    let d = self.crossbow_shot_vector(shooter, k, target, angle);
                    self.shoot(k, d, power, uncertainty);
                    // `getShotPitch`: the first shot's draws nothing; each other one
                    // `1.0F / (random.nextFloat() * 0.5F + 1.8F) + base`.
                    if index != 0 {
                        // RANDOM: the shot sound's pitch, on the shooter's generator.
                        self.entities[shooter].random.next_float();
                    }
                }
            }
            self.projectile_spawned(k, ammo);
            // `weapon.hurtAndBreak(getDurabilityUse(projectile), shooter, hand)`.
            if !(self.is_player(shooter) && self.is_creative(shooter)) {
                self.mob_hurt_equipment(shooter, hand, if rocket { 3 } else { 1 });
            }
            if self.living(shooter).item(hand).is_none_or(|w| w.count == 0) {
                break;
            }
        }
        first
    }

    /// `CrossbowItem.shootProjectile`'s aim: at the target's lower third raised by a fifth of
    /// the distance, turned by `angle` about the side of the aim turned up
    /// (`getProjectileShotVector`); with no target, the view turned by `angle` about the
    /// shooter's up.
    fn crossbow_shot_vector(&self, mob: usize, k: usize, target: Option<usize>, angle: f32) -> [f64; 3] {
        let deg = angle * (std::f32::consts::PI / 180.0);
        let l = self.living(mob);
        match target {
            Some(t) => {
                let tp = self.entities[t].pos;
                let p = self.entities[mob].pos;
                let xd = tp[0] - p[0];
                let zd = tp[2] - p[2];
                let dist = (xd * xd + zd * zd).sqrt();
                let yd = tp[1] + self.entities[t].size().1 as f64 * 0.3333333333333333 - self.entities[k].pos[1]
                    + dist * 0.2f32 as f64;
                let view = crate::joml::normalize([xd as f32, yd as f32, zd as f32]);
                let mut right = crate::joml::cross(view, [0.0, 1.0, 0.0]);
                if crate::joml::length_squared(right) as f64 <= 1.0e-7 {
                    let up = view_vector(l.x_rot - 90.0, l.y_head_rot);
                    right = crate::joml::cross(view, [up[0] as f32, up[1] as f32, up[2] as f32]);
                }
                let turned = crate::joml::rotate_axis(view, std::f32::consts::FRAC_PI_2, right[0], right[1], right[2]);
                let v = crate::joml::rotate_axis(view, deg, turned[0], turned[1], turned[2]);
                [v[0] as f64, v[1] as f64, v[2] as f64]
            }
            None => {
                let up = view_vector(l.x_rot - 90.0, l.y_head_rot);
                let q = crate::joml::angle_axis(deg as f64, up[0], up[1], up[2]);
                let view = view_vector(l.x_rot, l.y_head_rot);
                let v = crate::joml::transform(q, [view[0] as f32, view[1] as f32, view[2] as f32]);
                [v[0] as f64, v[1] as f64, v[2] as f64]
            }
        }
    }

    /// A `ThrowableItemProjectile` of `what` with item `stack` made by its owner `owner` (at
    /// its eyes less 0.1) and shot along `d` at `power` with `uncertainty`, as a snowman, a
    /// witch or a player throws. Returns its index.
    pub fn mob_throw(&mut self, owner: usize, what: Throwable, stack: Stack, d: [f64; 3], power: f32, uncertainty: f32) -> usize {
        let i = self.new_thrown(owner, what, stack);
        self.shoot(i, d, power, uncertainty);
        i
    }

    /// `ThrowableItemProjectile(type, owner, level, stack)`: at the owner's eyes less 0.1.
    pub(crate) fn new_thrown(&mut self, owner: usize, what: Throwable, stack: Stack) -> usize {
        let p = self.entities[owner].pos;
        let eye = p[1] + self.entities[owner].eye_height() as f64 - 0.1f32 as f64;
        let i = self.add_entity(EntityKind::Thrown { what, stack }, [p[0], eye, p[2]], [0.0; 3]);
        self.set_projectile_owner(i, Some(owner));
        i
    }

    /// `new ThrownTrident(level, owner, stack)`: at the owner's eyes less 0.1, its loyalty
    /// (`getTridentReturnToOwnerAcceleration`, on the trident's generator) taken from the item.
    pub(crate) fn new_trident(&mut self, owner: usize, stack: Stack) -> usize {
        let p = self.entities[owner].pos;
        let kind = EntityKind::Arrow {
            spectral: false,
            trident: Some(crate::Trident { loyalty: 0, dealt_damage: false }),
            stack: stack.clone(),
            in_ground: false,
            in_ground_time: 0,
            life: 0,
            shake: 0,
            // Picked up again only when a player threw it, which `setOwner` sees to.
            pickup: Pickup::Disallowed,
            last_state: None,
            extra: Default::default(),
        };
        let k = self.add_entity(kind, [p[0], self.eye_y(owner) - 0.1f32 as f64, p[2]], [0.0; 3]);
        self.set_projectile_owner(k, Some(owner));
        let loyalty = self.ench_trident_return(&stack, k).clamp(0, 127);
        if let EntityKind::Arrow { trident: Some(t), .. } = &mut self.entities[k].kind {
            t.loyalty = loyalty;
        }
        k
    }

    /// `Llama.spit(target)`: `new LlamaSpit(level, llama)` beside its mouth (half its width and
    /// one ahead by its body yaw, at its eyes less 0.1), owned by it, shot at the target's lower
    /// third at 1.5 with a spread of 10; then the sound's pitch unless it is silent. Returns the spit.
    pub fn mob_spit(&mut self, mob: usize, target: usize) -> usize {
        let p = self.entities[mob].pos;
        let w = (self.entities[mob].size().0 + 1.0f32) as f64;
        let body = self.living(mob).y_body_rot * (std::f32::consts::PI / 180.0);
        let at = [
            p[0] - w * 0.5 * sin(body as f64) as f64,
            p[1] + self.entities[mob].eye_height() as f64 - 0.1f32 as f64,
            p[2] + w * 0.5 * cos(body as f64) as f64,
        ];
        let i = self.add_entity(EntityKind::LlamaSpit, at, [0.0; 3]);
        self.set_projectile_owner(i, Some(mob));
        let t = self.entities[target].pos;
        let xd = t[0] - p[0];
        let yd = t[1] + self.entities[target].size().1 as f64 * 0.3333333333333333 - self.entities[i].pos[1];
        let zd = t[2] - p[2];
        let dist = (xd * xd + zd * zd).sqrt() * 0.2f32 as f64;
        self.shoot(i, [xd, yd + dist, zd], 1.5, 10.0);
        if !self.living(mob).silent {
            // RANDOM: 1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.2F, the sound's pitch.
            let r = &mut self.entities[mob].random;
            r.next_float();
            r.next_float();
        }
        i
    }

    /// `Projectile.shootFromRotation(source, xRot, yRot, yOffset, pow, uncertainty)`: shot the
    /// way the rotation faces, then given the shooter's own movement (none upward on the
    /// ground).
    #[allow(clippy::too_many_arguments)]
    pub fn shoot_from_rotation(&mut self, i: usize, source: usize, x_rot: f32, y_rot: f32, y_offset: f32, pow: f32, uncertainty: f32) {
        let r = std::f32::consts::PI / 180.0;
        let xd = -sin((y_rot * r) as f64) * cos((x_rot * r) as f64);
        let yd = -sin(((x_rot + y_offset) * r) as f64);
        let zd = cos((y_rot * r) as f64) * cos((x_rot * r) as f64);
        self.shoot(i, [xd as f64, yd as f64, zd as f64], pow, uncertainty);
        let m = self.known_movement(source);
        let ground = self.entities[source].on_ground;
        let v = &mut self.entities[i].vel;
        *v = [v[0] + m[0], v[1] + if ground { 0.0 } else { m[1] }, v[2] + m[2]];
    }

    /// Shoots an arrow from mob `mob` at entity `target` as a skeleton does
    /// (`AbstractSkeleton.performRangedAttack`) with the shot's `power` (the bow's draw,
    /// `BowItem.getPowerForTime`); the bow and ammo come from its hands. Returns the arrow's id.
    pub fn shoot_arrow_from(&mut self, mob: u64, target: u64, power: f32) -> Option<u64> {
        let m = self.index_of(mob)?;
        let t = self.index_of(target)?;
        if !self.is_living(m) {
            return None;
        }
        let a = self.mob_bow_attack(m, t, power);
        Some(self.entities[a].uid)
    }

    /// Puts the projectile an arrow or throwable item makes (`ProjectileItem.asProjectile`:
    /// arrows, which anyone may pick up, snowballs, eggs, splash and lingering potions and
    /// bottles o' enchanting) at `at` moving at `vel`, owned by the entity `owner` if given.
    /// `None` for other items.
    pub fn summon_projectile(&mut self, stack: Stack, at: [f64; 3], vel: [f64; 3], owner: Option<u64>) -> Option<u64> {
        let item = stack.item.trim_start_matches("minecraft:");
        let ok = matches!(
            item,
            "arrow" | "tipped_arrow" | "spectral_arrow" | "snowball" | "egg" | "blue_egg" | "brown_egg"
                | "experience_bottle" | "splash_potion" | "lingering_potion"
        );
        if !ok {
            return None;
        }
        let pos = crate::projectile::containing(at);
        let (i, _, _) = self.as_projectile(Stack { count: 1, ..stack }, [at; 3], [0.0; 3], pos)?;
        self.entities[i].vel = vel;
        if owner.is_some() {
            let o = owner.and_then(|u| self.index_of(u));
            self.set_projectile_owner(i, o);
        }
        Some(self.entities[i].uid)
    }

    /// The base damage of arrow `arrow` (`AbstractArrow.baseDamage`).
    pub fn arrow_base_damage(&self, arrow: u64) -> Option<f64> {
        let i = self.index_of(arrow)?;
        match &self.entities[i].kind {
            EntityKind::Arrow { extra, .. } => Some(extra.base_damage),
            _ => None,
        }
    }

    /// Sets arrow `arrow`'s base damage, whether it is critical and its piercing level, as its
    /// `damage`, `crit` and `PierceLevel` tags do.
    pub fn set_arrow_state(&mut self, arrow: u64, base_damage: f64, crit: bool, pierce_level: u8) -> bool {
        let Some(i) = self.index_of(arrow) else { return false };
        if !matches!(self.entities[i].kind, EntityKind::Arrow { .. }) {
            return false;
        }
        let st = self.arrow_state_mut(i);
        st.base_damage = base_damage;
        st.crit = crit;
        st.pierce_level = pierce_level;
        true
    }

    /// Sets the weapon arrow `arrow` was fired from (`weapon` tag), whose enchantments act on
    /// what it hits.
    pub fn set_arrow_weapon(&mut self, arrow: u64, weapon: Option<Stack>) -> bool {
        let Some(i) = self.index_of(arrow) else { return false };
        if !matches!(self.entities[i].kind, EntityKind::Arrow { trident: None, .. }) {
            return false;
        }
        self.arrow_state_mut(i).weapon = weapon;
        true
    }
}

/// The first of a crossbow's `minecraft:charged_projectiles`, or an arrow.
pub(crate) fn charged_projectiles(weapon: &Stack) -> Vec<Stack> {
    let c = weapon.components.as_deref().and_then(|c| from_snbt(c).ok());
    let Some(Nbt::List(l)) = c.as_ref().and_then(|c| path(c, &["minecraft:charged_projectiles"])) else { return Vec::new() };
    l.iter()
        .filter_map(|e| {
            let Some(Nbt::String(id)) = path(e, &["id"]) else { return None };
            let count = match path(e, &["count"]) {
                Some(Nbt::Int(n)) => *n,
                Some(Nbt::Byte(n)) => *n as i32,
                _ => 1,
            };
            let components = path(e, &["components"]).map(rdk_core::nbt::to_snbt);
            Some(Stack { item: id.clone(), count: count.max(0) as u32, max: 64, components })
        })
        .collect()
}

/// `CHARGED_PROJECTILES` set to `drawn`.
fn set_charged_projectiles(weapon: &mut Stack, drawn: &[Stack]) {
    let mut comps = match weapon.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => Default::default(),
    };
    let list = drawn
        .iter()
        .map(|st| {
            let mut m = std::collections::HashMap::new();
            m.insert("id".to_string(), Nbt::String(st.item.clone()));
            m.insert("count".to_string(), Nbt::Int(st.count as i32));
            if let Some(c) = st.components.as_deref().and_then(|c| from_snbt(c).ok()) {
                m.insert("components".to_string(), c);
            }
            Nbt::Compound(m)
        })
        .collect();
    comps.insert("minecraft:charged_projectiles".to_string(), Nbt::List(list));
    weapon.components = Some(rdk_core::nbt::to_snbt(&Nbt::Compound(comps)));
}

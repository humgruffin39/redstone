//! Hurting and dying: `LivingEntity.hurtServer` and `actuallyHurt` with armor, toughness,
//! resistance, protection enchantments and absorption; `knockback`; falling (`causeFallDamage`);
//! `die`, the death loot, and `tickDeath` removing the body after 20 ticks.

use super::{Slot, damage_in_tag, type_in_tag};
use crate::Sim;
use crate::entity::EntityKind;
use crate::loot::LootParams;
use crate::projectile::Throwable;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use serde_json::Value;

/// Every damage type of `DamageTypes`.
const DAMAGE_TYPES: &[&str] = &[
    "minecraft:in_fire",
    "minecraft:campfire",
    "minecraft:lightning_bolt",
    "minecraft:on_fire",
    "minecraft:lava",
    "minecraft:hot_floor",
    "minecraft:sulfur_cube_hot",
    "minecraft:in_wall",
    "minecraft:cramming",
    "minecraft:drown",
    "minecraft:starve",
    "minecraft:cactus",
    "minecraft:fall",
    "minecraft:ender_pearl",
    "minecraft:fly_into_wall",
    "minecraft:out_of_world",
    "minecraft:generic",
    "minecraft:magic",
    "minecraft:wither",
    "minecraft:dragon_breath",
    "minecraft:dry_out",
    "minecraft:sweet_berry_bush",
    "minecraft:freeze",
    "minecraft:stalagmite",
    "minecraft:falling_block",
    "minecraft:falling_anvil",
    "minecraft:falling_stalactite",
    "minecraft:sting",
    "minecraft:mob_attack",
    "minecraft:mob_attack_no_aggro",
    "minecraft:player_attack",
    "minecraft:spear",
    "minecraft:arrow",
    "minecraft:trident",
    "minecraft:mob_projectile",
    "minecraft:spit",
    "minecraft:wind_charge",
    "minecraft:fireworks",
    "minecraft:fireball",
    "minecraft:unattributed_fireball",
    "minecraft:wither_skull",
    "minecraft:thrown",
    "minecraft:indirect_magic",
    "minecraft:thorns",
    "minecraft:explosion",
    "minecraft:player_explosion",
    "minecraft:sonic_boom",
    "minecraft:bad_respawn_point",
    "minecraft:outside_border",
    "minecraft:generic_kill",
    "minecraft:mace_smash",
];

/// The damage type named `id`, as the registry holds it.
pub(crate) fn damage_type(id: &str) -> Option<&'static str> {
    let full = format!("minecraft:{}", id.trim_start_matches("minecraft:"));
    DAMAGE_TYPES.iter().copied().find(|t| *t == full)
}

/// `DamageSource`: its type, the entity that dealt it directly and the one behind it, and the
/// place it came from when it has one of its own.
#[derive(Clone, Debug)]
pub struct DamageSource {
    pub kind: &'static str,
    pub direct: Option<u64>,
    pub causing: Option<u64>,
    pub at: Option<[f64; 3]>,
}

impl DamageSource {
    /// A source with no entity and no place, as `damageSources().inWall()` and the like.
    pub fn of(kind: &'static str) -> DamageSource {
        DamageSource { kind, direct: None, causing: None, at: None }
    }

    /// `DamageSource.is(TagKey)`.
    pub fn is(&self, tag: &str) -> bool {
        damage_in_tag(self.kind, tag)
    }
}

/// `CombatRules.getDamageAfterAbsorb`'s armor fraction, before the weapon changes it.
fn armor_fraction(damage: f32, armor: f32, toughness: f32) -> f32 {
    let toughness = 2.0f32 + toughness / 4.0f32;
    let real = (armor - damage / toughness).clamp(armor * 0.2f32, 20.0f32);
    real / 25.0f32
}

/// `CombatRules.getDamageAfterMagicAbsorb`.
fn after_magic(damage: f32, magic_armor: f32) -> f32 {
    let real = magic_armor.clamp(0.0, 20.0);
    damage * (1.0f32 - real / 25.0f32)
}

impl Sim {
    /// The place a damage source comes from: its own, else where its direct entity is.
    pub(crate) fn source_position(&self, src: &DamageSource) -> Option<[f64; 3]> {
        src.at.or_else(|| src.direct.and_then(|u| self.entities.iter().find(|e| e.uid == u)).map(|e| e.pos))
    }

    /// `hurtServer` for a living entity of any type.
    pub(crate) fn living_hurt(&mut self, i: usize, src: &DamageSource, amount: f32) -> bool {
        if self.living(i).armor_stand.is_some() {
            return self.armor_stand_hurt(i, src, amount);
        }
        if self.is_mob(i) {
            return self.mob_hurt(i, src, amount);
        }
        if self.is_player(i) {
            return self.player_hurt(i, src, amount);
        }
        self.living_hurt_server(i, src, amount)
    }

    /// `LivingEntity.isInvulnerableTo`: the mob type's own reasons first (the breeze's and the
    /// warden's come before the rest), then `Entity.isInvulnerableToBase`, then
    /// `EnchantmentHelper.isImmuneToDamage`.
    pub(crate) fn living_invulnerable_to(&mut self, i: usize, src: &DamageSource) -> bool {
        if self.is_mob(i) && self.mob_kind(i).invulnerable_to(self, i, src) {
            return true;
        }
        let e = &self.entities[i];
        let l = self.living(i);
        // `DamageSource.isCreativePlayer`: a creative player's hit gets through too.
        let creative = src.causing.and_then(|u| self.met(u)).is_some_and(|j| self.is_creative(j));
        let base = !e.alive
            || l.player.as_ref().is_some_and(|p| p.unharmed)
            || (l.invulnerable || e.invulnerable_time > 0)
                && !src.is("minecraft:bypasses_invulnerability")
                && !creative
            || src.is("minecraft:is_fire") && l.info.fire_immune
            || src.is("minecraft:is_fall") && type_in_tag(&l.id, "minecraft:fall_damage_immune");
        base || self.ench_immune_to_damage(i, src) || self.is_player(i) && self.player_spared_by_rule(src)
    }

    /// `Player.isInvulnerableTo`: the damage a game rule turns off, by the first tag it has.
    fn player_spared_by_rule(&self, src: &DamageSource) -> bool {
        let rules = [
            ("minecraft:is_drowning", "drowning_damage"),
            ("minecraft:is_fall", "fall_damage"),
            ("minecraft:is_fire", "fire_damage"),
            ("minecraft:is_freezing", "freeze_damage"),
        ];
        rules.into_iter().find(|(tag, _)| src.is(tag)).is_some_and(|(_, rule)| !self.rule_on(rule, true))
    }

    /// `LivingEntity.hurtServer`.
    pub(crate) fn living_hurt_server(&mut self, i: usize, src: &DamageSource, damage: f32) -> bool {
        if self.living_invulnerable_to(i, src) {
            return false;
        }
        if self.living(i).dead_or_dying() {
            return false;
        }
        if src.is("minecraft:is_fire") && self.living(i).has_effect("minecraft:fire_resistance") {
            return false;
        }
        let mut damage = damage;
        if self.is_sleeping(i) {
            self.stop_sleeping(i);
        }
        self.living_mut(i).no_action_time = 0;
        if damage < 0.0 {
            damage = 0.0;
        }
        // `applyItemBlocking`: what the item in use takes.
        let item_in_use = self.living(i).using.as_ref().map(|u| u.item.clone());
        let damage_blocked = self.apply_item_blocking(i, src, damage);
        let blocked = damage_blocked.is_some();
        damage -= damage_blocked.unwrap_or(0.0);
        if !self.is_living(i) || !self.entities[i].alive {
            return false;
        }
        if src.is("minecraft:is_freezing") && type_in_tag(&self.living(i).id, "minecraft:freeze_hurts_extra_types") {
            damage *= 5.0;
        }
        if src.is("minecraft:damages_helmet") && self.living(i).item(Slot::Head).is_some() {
            // `hurtHelmet`, which only `Player` has.
            if self.is_player(i) {
                self.hurt_equipment(i, src, damage, &[Slot::Head]);
            }
            damage *= 0.75;
        }
        if damage.is_nan() || damage.is_infinite() {
            damage = f32::MAX;
        }
        let mut took_full = true;
        if self.living(i).damage_cooldown as f32 > 10.0 && !src.is("minecraft:bypasses_cooldown") {
            let last = self.living(i).last_hurt;
            if damage <= last {
                return false;
            }
            self.actually_hurt(i, src, damage - last);
            self.living_mut(i).last_hurt = damage;
            took_full = false;
        } else {
            let l = self.living_mut(i);
            l.last_hurt = damage;
            l.damage_cooldown = 20;
            self.actually_hurt(i, src, damage);
            let l = self.living_mut(i);
            l.hurt_duration = 10;
            l.hurt_time = 10;
        }
        self.resolve_mob_responsible(i, src);
        self.resolve_player_responsible(i, src);
        // `BlocksAttacks.onBlocked` (the block sound) for a block, else the damage event.
        if took_full
            && blocked
            && let Some(b) = item_in_use.as_ref().and_then(|st| self.item_component(st, "minecraft:blocks_attacks"))
        {
            self.on_blocked(&b);
        }
        let fully_blocked = blocked && damage <= 0.0;
        if took_full && !src.is("minecraft:no_knockback") && !fully_blocked {
            self.deal_default_knockback(i, src, damage);
        }
        if self.living(i).dead_or_dying() {
            if !self.check_totem(i, src) {
                if took_full {
                    // `makeSound(getDeathSound())`: the pitch is drawn even when silent.
                    self.voice_pitch(i);
                }
                self.living_die(i, src);
            }
        } else if took_full {
            // `playHurtSound`; a mob's (`Mob.playHurtSound`) also puts off its next ambient sound.
            if self.is_mob(i) {
                self.mob_reset_ambient_sound_time(i);
            }
            if !src.is("minecraft:no_hurt_sound") {
                self.voice_pitch(i);
            }
        }
        // A hit the item took all of is no success: nothing is kept of it.
        let success = !blocked || damage > 0.0;
        if success {
            let time = self.time;
            self.living_mut(i).last_damage = Some((src.kind.to_string(), time));
            self.living_mut(i).last_damage_by = src.causing;
            // `MobEffectInstance.onMobHurt`: only `infested` does anything.
            if self.living(i).has_effect("minecraft:infested") {
                self.infested_mob_hurt(i);
            }
        }
        self.award_damage(i, "damage_blocked_by_shield", damage_blocked.unwrap_or(0.0));
        success
    }

    /// `LivingEntity.dealDefaultKnockback`: along a projectile's way across
    /// (`calculateHorizontalHurtKnockbackDirection`), else away from where the damage came from.
    pub(crate) fn deal_default_knockback(&mut self, i: usize, src: &DamageSource, damage: f32) {
        let (mut xd, mut zd) = (0.0, 0.0);
        let projectile = src.direct.and_then(|d| self.met(d)).filter(|&j| {
            matches!(
                self.entities[j].kind,
                EntityKind::Arrow { .. }
                    | EntityKind::Thrown { .. }
                    | EntityKind::SmallFireball { .. }
                    | EntityKind::LargeFireball { .. }
                    | EntityKind::DragonFireball { .. }
                    | EntityKind::WitherSkull { .. }
                    | EntityKind::WindCharge { .. }
                    | EntityKind::Firework { .. }
                    | EntityKind::ShulkerBullet(_)
                    | EntityKind::LlamaSpit
                    | EntityKind::FishingBobber(_)
            )
        });
        if let Some(j) = projectile {
            // `FireworkRocketEntity` and `AbstractThrownPotion` push from where they are;
            // the others along their speed.
            let potion = matches!(
                self.entities[j].kind,
                EntityKind::Thrown {
                    what: crate::projectile::Throwable::SplashPotion | crate::projectile::Throwable::LingeringPotion,
                    ..
                }
            );
            let (dx, dz) = if potion || matches!(self.entities[j].kind, EntityKind::Firework { .. }) {
                (self.entities[i].pos[0] - self.entities[j].pos[0], self.entities[i].pos[2] - self.entities[j].pos[2])
            } else {
                (self.entities[j].vel[0], self.entities[j].vel[2])
            };
            xd = -dx;
            zd = -dz;
        } else if let Some(at) = self.source_position(src) {
            xd = at[0] - self.entities[i].pos[0];
            zd = at[2] - self.entities[i].pos[2];
        }
        self.living_knockback(i, 0.4f32 as f64, xd, zd, src, damage, false);
    }

    /// `getVoicePitch`: two draws from the entity's own generator, for a sound nobody hears.
    pub(crate) fn voice_pitch(&mut self, i: usize) -> f32 {
        // A type with its own fixed `getVoicePitch` (happy ghasts) draws nothing.
        if self.is_mob(i)
            && let Some(p) = self.mob_kind(i).fixed_voice_pitch()
        {
            return p;
        }
        let baby = self.living(i).is_baby();
        let r = &mut self.entities[i].random;
        // `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F` (1.5F for babies).
        let a = r.next_float();
        let b = r.next_float();
        (a - b) * 0.2 + if baby { 1.5 } else { 1.0 }
    }

    /// `checkTotemDeathProtection`: a totem of undying in either hand saves the entity.
    fn check_totem(&mut self, i: usize, src: &DamageSource) -> bool {
        if src.is("minecraft:bypasses_invulnerability") {
            return false;
        }
        let mut found = false;
        for slot in [Slot::MainHand, Slot::OffHand] {
            let l = self.living_mut(i);
            if let Some(st) = &mut l.equipment[slot as usize]
                && st.count > 0
                && st.item == "minecraft:totem_of_undying"
            {
                st.count -= 1;
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
        self.award_used(i, "minecraft:totem_of_undying");
        self.living_mut(i).set_health(1.0);
        // `DeathProtection.TOTEM_OF_UNDYING`: clear every effect, then (with a draw against a
        // probability of 1) regeneration, absorption and fire resistance.
        self.living_remove_all_effects(i);
        // `ApplyStatusEffectsConsumeEffect.apply`: `user.getRandom().nextFloat() >= probability`.
        self.entities[i].random.next_float();
        for (id, d, a) in [
            ("minecraft:regeneration", 900, 1),
            ("minecraft:absorption", 100, 1),
            ("minecraft:fire_resistance", 800, 0),
        ] {
            let id =
                super::tables::EFFECTS.iter().find(|e| e.id == id).map(|e| e.id).unwrap_or("minecraft:regeneration");
            self.living_add_effect(i, super::EffectInstance::new(id, d, a));
        }
        true
    }

    /// `actuallyHurt` of the entity's class: what a mob does before `LivingEntity.actuallyHurt`,
    /// that, then what it does after.
    fn actually_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.replaces_actually_hurt(self, i, src, damage) {
                return;
            }
        }
        if self.is_mob(i) {
            self.mob_on_actually_hurt(i, src, damage);
        }
        self.living_actually_hurt(i, src, damage);
        if self.is_mob(i) {
            self.mob_after_actually_hurt(i, src, damage);
        }
    }

    /// `DamageSource.getWeaponItem`: the direct entity's (`getWeaponItem`): a living one's main
    /// hand, an arrow's weapon, a trident's own item, a thrown ball itself.
    pub(crate) fn source_weapon(&self, src: &DamageSource) -> Option<crate::world::Stack> {
        let d = src.direct.and_then(|u| self.met(u))?;
        if self.is_living(d) {
            return Some(self.living(d).item(Slot::MainHand).cloned().unwrap_or_else(|| crate::world::Stack {
                item: "minecraft:air".into(),
                count: 0,
                max: 64,
                components: None,
            }));
        }
        match self.entities[d].kind {
            crate::entity::EntityKind::Arrow { .. } => self.arrow_weapon(d),
            crate::entity::EntityKind::Thrown { what: Throwable::Snowball | Throwable::IceBall, ref stack } => Some(stack.clone()),
            _ => None,
        }
    }

    /// `hurtArmor`: a player's armor wears, and a horse's or wolf's; no other type's does.
    fn hurt_armor(&mut self, i: usize, src: &DamageSource, damage: f32) {
        if self.is_player(i) {
            self.hurt_equipment(i, src, damage, &[Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head]);
        } else if matches!(self.living(i).id.as_str(), "minecraft:horse" | "minecraft:wolf") {
            self.hurt_equipment(i, src, damage, &[Slot::Body]);
        }
    }

    /// `doHurtEquipment`: each item in `slots` that wears when its wearer is hurt and can be hurt
    /// by `src` wears by a quarter of the damage, at least 1.
    fn hurt_equipment(&mut self, i: usize, src: &DamageSource, damage: f32, slots: &[Slot]) {
        // `processDurabilityChange`: nothing wears for `hasInfiniteMaterials`.
        if damage <= 0.0 || self.is_creative(i) {
            return;
        }
        let wear = (damage / 4.0f32).max(1.0) as i32;
        for &slot in slots {
            let Some(st) = self.living(i).item(slot).filter(|s| s.count > 0).cloned() else { continue };
            if self.wears_when_hurt(&st) && self.can_be_hurt_by(&st, src) {
                self.mob_hurt_equipment(i, slot, wear);
            }
        }
    }

    /// `Equippable.damageOnHurt` of the stack; false without the component. The game data leaves
    /// out the defaults of the items: an elytra and the armor of horses and nautiluses do not wear.
    fn wears_when_hurt(&self, st: &Stack) -> bool {
        match self.item_component(st, "minecraft:equippable") {
            Some(c) => c.get("damage_on_hurt").and_then(Value::as_bool).unwrap_or(true),
            None if super::blocking::component_removed(st, "minecraft:equippable") => false,
            None => {
                crate::mob::equipment::equippable_slot(&st.item).is_some()
                    && st.item != "minecraft:elytra"
                    && !st.item.ends_with("_horse_armor")
                    && !st.item.ends_with("_nautilus_armor")
            }
        }
    }

    /// `ItemStack.canBeHurtBy`: not by a damage type its `DAMAGE_RESISTANT` component names.
    fn can_be_hurt_by(&self, st: &Stack, src: &DamageSource) -> bool {
        match self.item_component(st, "minecraft:damage_resistant") {
            Some(c) => !c.get("types").is_some_and(|set| self.damage_type_in_set(set, src.kind)),
            None if super::blocking::component_removed(st, "minecraft:damage_resistant") => true,
            None => !self.p.data.item(&st.item).is_some_and(|it| it.resists.iter().any(|r| r == src.kind)),
        }
    }

    /// `LivingEntity.actuallyHurt`.
    fn living_actually_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) {
        if self.living_invulnerable_to(i, src) {
            return;
        }
        let mut dmg = damage;
        // `getDamageAfterArmorAbsorb`.
        if !src.is("minecraft:bypasses_armor") {
            self.hurt_armor(i, src, dmg);
            let l = self.living(i);
            let armor = l.attributes.value("minecraft:armor").floor() as i32 as f32;
            let toughness = l.attributes.value("minecraft:armor_toughness") as f32;
            // `CombatRules.getDamageAfterAbsorb`: the weapon (`source.getWeaponItem`) changes
            // how much the armor counts (`armor_effectiveness`, breach).
            let mut fraction = armor_fraction(dmg, armor, toughness);
            if let Some(w) = self.source_weapon(src) {
                fraction = self.ench_damage_value(&w, "minecraft:armor_effectiveness", i, src, fraction).clamp(0.0, 1.0);
            }
            dmg *= 1.0f32 - fraction;
        }
        dmg = self.after_magic_absorb(i, src, dmg);
        let l = self.living_mut(i);
        let left = (dmg - l.absorption).max(0.0);
        let a = l.absorption - (dmg - left);
        l.set_absorption(a);
        if self.is_player(i) {
            self.award_damage(i, "damage_absorbed", dmg - left);
        } else if let Some(k) = self.dealing_player(src) {
            self.award_damage(k, "damage_dealt_absorbed", dmg - left);
        }
        if left != 0.0 {
            // `Player.actuallyHurt`: `causeFoodExhaustion` of the damage type's exhaustion.
            if self.is_player(i) {
                let e = self.damage_exhaustion(src.kind);
                self.player_exhaust(i, e);
            }
            let l = self.living_mut(i);
            let h = l.health - left;
            l.set_health(h);
            let a = l.absorption - left;
            l.set_absorption(a);
            self.award_damage(i, "damage_taken", left);
            let uid = self.entities[i].uid;
            let at = self.entities[i].pos;
            self.game_event(GameEvent::EntityDamage, at, Context::of(Some(Source::Entity(uid)), None));
        }
    }

    /// `getDamageAfterMagicAbsorb`: resistance, then the protection enchantments on the armor.
    fn after_magic_absorb(&mut self, i: usize, src: &DamageSource, damage: f32) -> f32 {
        let damage = self.living_after_magic_absorb(i, src, damage);
        // The mob type's own override, after `LivingEntity`'s.
        if self.is_mob(i) { self.mob_kind(i).damage_after_magic_absorb(self, i, src, damage) } else { damage }
    }

    /// `LivingEntity.getDamageAfterMagicAbsorb`.
    fn living_after_magic_absorb(&mut self, i: usize, src: &DamageSource, damage: f32) -> f32 {
        if src.is("minecraft:bypasses_effects") {
            return damage;
        }
        let mut damage = damage;
        if let Some(r) = self.living(i).effect("minecraft:resistance")
            && !src.is("minecraft:bypasses_resistance")
        {
            let absorb = 25 - (r.amplifier + 1) * 5;
            let v = damage * absorb as f32;
            let before = damage;
            damage = (v / 25.0f32).max(0.0);
            if self.is_player(i) {
                self.award_damage(i, "damage_resisted", before - damage);
            } else if let Some(k) = self.dealing_player(src) {
                self.award_damage(k, "damage_dealt_resisted", before - damage);
            }
        }
        if damage <= 0.0 {
            return 0.0;
        }
        if src.is("minecraft:bypasses_enchantments") {
            return damage;
        }
        let protection = self.damage_protection(i, src);
        if protection > 0.0 { after_magic(damage, protection) } else { damage }
    }

    /// `EnchantmentHelper.getDamageProtection`: the `damage_protection` effects of what entity
    /// `i` wears.
    fn damage_protection(&mut self, i: usize, src: &DamageSource) -> f32 {
        self.ench_damage_protection(i, src)
    }

    /// `LivingEntity.knockback(power, xd, zd, source, damage, comesFromEffect)`: `from_effect`
    /// marks the extra knockback of an attack (`causeExtraKnockback`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn living_knockback(
        &mut self,
        i: usize,
        power: f64,
        xd: f64,
        zd: f64,
        src: &DamageSource,
        damage: f32,
        from_effect: bool,
    ) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if !kind.takes_knockback(self, i) || kind.knockback(self, i, power, [xd, zd], src, damage, from_effect) {
                return;
            }
        }
        let power = power * (1.0 - self.living(i).attributes.value("minecraft:knockback_resistance"));
        if power <= 0.0 {
            return;
        }
        let (mut xd, mut zd) = (xd, zd);
        let mut drew = false;
        while xd * xd + zd * zd < 1.0e-5f32 as f64 {
            // `xd = (random.nextDouble() - random.nextDouble()) * 0.01`, the same for `zd`.
            let r = &mut self.entities[i].random;
            xd = (r.next_double() - r.next_double()) * 0.01;
            zd = (r.next_double() - r.next_double()) * 0.01;
            drew = true;
        }
        if drew {
            let p = self.entities[i].block_pos();
            self.chance(p, "a living entity hurt from nowhere is pushed a way drawn by chance");
        }
        let d = (xd * xd + zd * zd).sqrt();
        let dir = if d < 1.0e-5f32 as f64 { [0.0, 0.0] } else { [xd / d * power, zd / d * power] };
        let e = &mut self.entities[i];
        let v = e.vel;
        e.vel =
            [v[0] / 2.0 - dir[0], if e.on_ground { (v[1] / 2.0 + power).min(0.4) } else { v[1] }, v[2] / 2.0 - dir[1]];
    }

    /// `resolveMobResponsibleForDamage`: the living entity that caused it is remembered, unless
    /// the damage angers no one, or is a wind charge's and the entity is not angered by those.
    pub(crate) fn resolve_mob_responsible(&mut self, i: usize, src: &DamageSource) {
        if let Some(by) = src.causing
            && self.entities.iter().any(|e| e.uid == by && matches!(e.kind, EntityKind::Living(_)))
            && !src.is("minecraft:no_anger")
            && !(src.kind == "minecraft:wind_charge" && self.entity_type_is(i, "minecraft:no_anger_from_wind_charge"))
        {
            let t = self.entities[i].ticks;
            let l = self.living_mut(i);
            l.last_hurt_by_mob = Some(by);
            l.last_hurt_by_mob_time = t;
        }
    }

    /// `resolvePlayerResponsibleForDamage`: a player who caused it, or the owner of a tame wolf
    /// that did, is remembered for 100 ticks; the player remembered, if still there. A wolf is tame
    /// only with an owner (`TamableAnimal.readAdditionalSaveData` untames one without), so the
    /// branch that forgets the player for a tame wolf without one never runs.
    pub(crate) fn resolve_player_responsible(&mut self, i: usize, src: &DamageSource) -> Option<usize> {
        if let Some(c) = src.causing.and_then(|u| self.met(u)) {
            if self.is_player(c) {
                let uid = self.entities[c].uid;
                let l = self.living_mut(i);
                l.last_hurt_by_player = Some(uid);
                l.last_hurt_by_player_time = 100;
            } else if self.is_mob(c) && self.living(c).id == "minecraft:wolf" && self.mob(c).owner.is_some() {
                let owner = self.mob(c).owner;
                let l = self.living_mut(i);
                l.last_hurt_by_player = owner;
                l.last_hurt_by_player_time = 100;
            }
        }
        self.living(i).last_hurt_by_player.and_then(|u| self.meet(u)).filter(|&j| self.is_player(j))
    }

    /// `LivingEntity.die`.
    pub(crate) fn living_die(&mut self, i: usize, src: &DamageSource) {
        if !self.entities[i].alive || self.living(i).dead {
            return;
        }
        // `getKillCredit`: the player remembered, else the mob, if still there.
        let l = self.living(i);
        let killer = l.last_hurt_by_player.or(l.last_hurt_by_mob).filter(|&u| self.meet(u).is_some());
        if let Some(k) = killer.and_then(|u| self.met(u)).filter(|_| !self.is_player(i)) {
            self.award_kill_score(k, i);
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.died(self, i, src);
        }
        if self.is_sleeping(i) {
            self.stop_sleeping(i);
        }
        // `ServerPlayer.die` is its own and does not stop the player using an item.
        if !self.is_player(i) {
            self.mob_stop_using_item(i);
        }
        // `handleKillingBlow`.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.handle_killing_blow(self, i);
        } else {
            self.living_mut(i).dead = true;
        }
        let uid = self.entities[i].uid;
        let at = self.entities[i].pos;
        // `sourceEntity.killedEntity(level, this, source)`: a player counts it, and a mob may
        // take the body over. `ServerPlayer.die` asks neither.
        if let Some(k) = self.dealing_player(src).filter(|_| !self.is_player(i)) {
            let id = self.entity_type_id(i).to_string();
            self.award_stat(k, "killed", &id, 1);
        }
        if let Some(k) = src.causing.and_then(|u| self.met(u))
            && self.is_mob(k)
        {
            let kind = self.mob_kind(k);
            if !kind.killed_entity(self, k, i, src) {
                return;
            }
        }
        if !self.entities[i].alive {
            return;
        }
        self.game_event(GameEvent::EntityDie, at, Context::of(Some(Source::Entity(uid)), None));
        if self.is_player(i) {
            // `ServerPlayer.die`.
            self.player_remove_shoulder_entities(i);
            self.tell_neutral_mobs_player_died(i);
        }
        self.drop_all_death_loot(i, src);
        if self.is_player(i) {
            self.award_player_death(i, killer.and_then(|u| self.met(u)));
        }
        self.create_wither_rose(i, killer);
        // Entity event 3, then `Pose.DYING`, which shrinks a mannequin (`Living::size`).
    }

    /// `LivingEntity.createWitherRose`: what a wither killed leaves a wither rose, planted where
    /// it died if mobs may grief and the rose can stand there, else as an item.
    fn create_wither_rose(&mut self, i: usize, killer: Option<u64>) {
        let Some(k) = killer.and_then(|u| self.met(u)) else { return };
        if self.entity_type_id(k) != "minecraft:wither" {
            return;
        }
        let pos = self.entities[i].block_pos();
        if self.rule_on("mob_griefing", true)
            && let Some(rose) = self.p.data.block_index("minecraft:wither_rose")
        {
            let rose = self.p.default_of(rose);
            if self.is_air(self.get(pos)) && self.can_survive(rose, pos) {
                self.set_block(pos, rose, crate::level::flag::ALL);
                return;
            }
        }
        let at = self.entities[i].pos;
        let rose = self.stack_of("minecraft:wither_rose");
        // `new ItemEntity`, with no default pickup delay.
        self.spawn_item(at, rose, 0);
    }

    /// `dropAllDeathLoot`: `playerKilled` while it remembers a player hurting it.
    pub(crate) fn drop_all_death_loot(&mut self, i: usize, src: &DamageSource) {
        let player_killed = self.living(i).last_hurt_by_player_time > 0;
        // `getLastHurtByPlayer`: the player remembered, if still there.
        let killer_player = self.living(i).last_hurt_by_player.and_then(|u| self.meet(u)).filter(|&j| self.is_player(j));
        let killer_player = killer_player.filter(|_| player_killed);
        let luck = killer_player.map_or(0.0, |j| self.living(j).attributes.value("minecraft:luck") as f32);
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.before_death_loot(self, i);
        }
        let l = self.living(i);
        // `shouldDropLoot`: a baby drops nothing, unless it is a `Monster`, whose own asks only the
        // game rule.
        let drops = (!l.is_baby() || self.entity_is_class(i, "Monster")) && self.rule_on("mob_drops", true);
        // `Mob.getLootTable` and `getLootTableSeed`.
        let own = l.mob.as_ref().and_then(|m| m.death_loot.clone());
        if drops && (own.is_some() || !l.info.no_loot_table) {
            let table = || (format!("minecraft:entities/{}", l.id.trim_start_matches("minecraft:")), 0);
            let (table, seed) = own.unwrap_or_else(table);
            let at = self.entities[i].pos;
            let params = LootParams {
                entity: true,
                this: Some(i),
                at: Some(at),
                source: Some(src.clone()),
                attacker: src.causing.and_then(|u| self.met(u)),
                direct: src.direct.and_then(|u| self.met(u)),
                killer_player,
                luck,
                ..LootParams::block(self.entities[i].block_pos(), self.air())
            };
            let params = LootParams { state: None, ..params };
            for st in self.loot_table_seeded(&table, &params, seed) {
                // `spawnAtLocation`: no item for an empty or broken stack.
                if st.count > 0 && !self.is_broken(&st) {
                    self.spawn_item(at, st, 10);
                }
            }
        }
        // `Mob.dropCustomDeathLoot`, with the loot table under `shouldDropLoot`: the equipment,
        // by its drop chances, then what the type adds after `super`.
        if drops && self.is_mob(i) {
            self.mob_drop_custom_death_loot(i, src, player_killed);
            let kind = self.mob_kind(i);
            kind.drop_custom_death_loot(self, i, src);
        }
        // `dropEquipment`, whatever the game rules.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.drop_equipment(self, i);
        } else if self.is_player(i) {
            self.player_drop_equipment(i);
        }
        // `dropExperience`: for a player always, else after a player hurt it, when it drops
        // experience at all and mobs drop things.
        let always = self.is_player(i);
        if self.living(i).experience_consumed {
            return;
        }
        if always || player_killed && self.should_drop_experience(i) && self.rule_on("mob_drops", true) {
            let at = self.entities[i].pos;
            let killer = src.causing.and_then(|u| self.met(u));
            let amount = self.experience_reward(i, killer);
            self.drop_experience(at, amount);
        }
    }

    /// `LivingEntity.tickDeath`.
    pub(crate) fn tick_death(&mut self, i: usize) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if kind.tick_death(self, i) {
                return;
            }
        }
        let l = self.living_mut(i);
        l.death_time += 1;
        if l.death_time >= 20 && self.entities[i].alive {
            self.remove_entity(i);
            // `Player.remove` closes the menu open, and then the inventory screen.
            while self.is_player(i) && self.close_container(i) {}
        }
    }

    /// `LivingEntity.causeFallDamage`.
    pub(crate) fn living_cause_fall_damage(&mut self, i: usize, fall: f64, modifier: f32, src: &DamageSource) -> bool {
        // `Player.causeFallDamage`: not one that may fly.
        if self.may_fly(i) {
            return false;
        }
        if fall >= 2.0 {
            // `Math.round(fallDistance * 100.0)`.
            self.award_custom(i, "fall_one_cm", (fall * 100.0 + 0.5).floor() as i32);
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if let Some(hurt) = kind.own_fall_damage(self, i, fall, modifier, src) {
                return hurt;
            }
        }
        let id = self.living(i).id.clone();
        let landed = fall;
        let fall = self.impulse_fall(i, fall);
        // `Entity.causeFallDamage`: the passengers fall too.
        if !type_in_tag(&id, "minecraft:fall_damage_immune") {
            self.propagate_fall(i, fall, modifier, src);
        }
        let dmg = self.calculate_fall_damage(i, fall, modifier);
        let hurt = dmg > 0;
        if hurt {
            self.reset_impulse(i);
            // The fall sounds and `playBlockFallSound` draw nothing.
            self.hurt_with(i, src, dmg as f32);
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.after_cause_fall_damage(self, i, landed);
        }
        hurt
    }

    /// `Entity.propagateFallToPassengers`.
    pub(crate) fn propagate_fall(&mut self, i: usize, fall: f64, modifier: f32, src: &DamageSource) {
        let passengers = self.entities[i].passengers.clone();
        for p in passengers {
            if let Some(j) = self.index_of(p) {
                self.cause_fall_damage(j, fall, modifier, src);
            }
        }
    }

    /// `causeFallDamage` of any entity: living entities are hurt, vehicles pass it on.
    pub(crate) fn cause_fall_damage(&mut self, i: usize, fall: f64, modifier: f32, src: &DamageSource) -> bool {
        match self.entities[i].kind {
            EntityKind::Living(_) => self.living_cause_fall_damage(i, fall, modifier, src),
            EntityKind::FallingBlock { .. } => {
                self.falling_fall_damage(i, fall);
                false
            }
            EntityKind::Minecart(_) => {
                self.minecart_fall_damage(i, fall);
                false
            }
            _ => {
                if !self.entity_type_is(i, "minecraft:fall_damage_immune") {
                    self.propagate_fall(i, fall, modifier, src);
                }
                false
            }
        }
    }

    /// `calculateFallDamage`.
    pub(crate) fn calculate_fall_damage(&self, i: usize, fall: f64, modifier: f32) -> i32 {
        let l = self.living(i);
        if type_in_tag(&l.id, "minecraft:fall_damage_immune") {
            return 0;
        }
        let power = fall + 1.0e-6 - l.attributes.value("minecraft:safe_fall_distance");
        let dmg = (power * modifier as f64 * l.attributes.value("minecraft:fall_damage_multiplier")).floor() as i32;
        if self.is_mob(i) { dmg - self.mob_kind(i).fall_damage_reduction() } else { dmg }
    }

    /// `Entity.remove(KILLED)` and `setRemoved`: off its vehicle, its passengers off it.
    pub(crate) fn remove_entity(&mut self, i: usize) {
        if !self.entities[i].alive {
            return;
        }
        // A mob's own `remove(reason)` before `Entity.remove`: cube mobs split.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.on_remove(self, i);
            if !self.entities[i].alive {
                return;
            }
        }
        // `LivingEntity.remove`: `triggerOnDeathMobEffects` before `Entity.remove`.
        if self.is_living(i) {
            self.living_death_mob_effects(i);
        }
        self.entities[i].alive = false;
        self.entity_stop_riding(i);
        let passengers = self.entities[i].passengers.clone();
        for p in passengers {
            if let Some(j) = self.entities.iter().position(|e| e.uid == p) {
                self.entity_stop_riding(j);
            }
        }
    }

    /// `Entity.onBelowWorld` for a living entity: `fell_out_of_world` damage of 4.
    pub(crate) fn living_below_world(&mut self, i: usize) {
        self.living_hurt(i, &DamageSource::of("minecraft:out_of_world"), 4.0);
    }
}

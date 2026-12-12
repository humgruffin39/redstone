//! Hurting and dying: `LivingEntity.hurtServer` and `actuallyHurt` with armor, toughness,
//! resistance, protection enchantments and absorption; `knockback`; falling (`causeFallDamage`);
//! `die`, the death loot, and `tickDeath` removing the body after 20 ticks.

use super::{Slot, damage_in_tag, type_in_tag};
use crate::Sim;
use crate::entity::EntityKind;
use crate::loot::{LootParams, enchantment_level};
use crate::vibration::{Context, GameEvent, Source};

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

/// `CombatRules.getDamageAfterAbsorb`, with no weapon to change how much the armor counts.
fn after_armor(damage: f32, armor: f32, toughness: f32) -> f32 {
    let toughness = 2.0f32 + toughness / 4.0f32;
    let real = (armor - damage / toughness).clamp(armor * 0.2f32, 20.0f32);
    let fraction = real / 25.0f32;
    damage * (1.0f32 - fraction)
}

/// `CombatRules.getDamageAfterMagicAbsorb`.
fn after_magic(damage: f32, magic_armor: f32) -> f32 {
    let real = magic_armor.clamp(0.0, 20.0);
    damage * (1.0f32 - real / 25.0f32)
}

impl Sim {
    /// The place a damage source comes from: its own, else where its direct entity is.
    fn source_position(&self, src: &DamageSource) -> Option<[f64; 3]> {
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

    /// `Entity.isInvulnerableToBase`, as `LivingEntity.isInvulnerableTo` asks it. Enchantments
    /// that make the wearer immune to a damage type are not among the vanilla ones.
    pub(crate) fn living_invulnerable_to(&self, i: usize, src: &DamageSource) -> bool {
        let e = &self.entities[i];
        let l = self.living(i);
        !e.alive
            || (l.invulnerable || e.invulnerable_time > 0) && !src.is("minecraft:bypasses_invulnerability")
            || src.is("minecraft:is_fire") && l.info.fire_immune
            || src.is("minecraft:is_fall") && type_in_tag(&l.id, "minecraft:fall_damage_immune")
            || self.is_mob(i) && self.mob_kind(i).invulnerable_to(self, i, src)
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
        // `applyItemBlocking`: nothing here is using a shield.
        if src.is("minecraft:is_freezing") && type_in_tag(&self.living(i).id, "minecraft:freeze_hurts_extra_types") {
            damage *= 5.0;
        }
        if src.is("minecraft:damages_helmet") && self.living(i).item(Slot::Head).is_some() {
            // `hurtHelmet` wears nothing for a plain `LivingEntity`.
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
        if took_full && !src.is("minecraft:no_knockback") {
            // `dealDefaultKnockback`: along a projectile's way across
            // (`calculateHorizontalHurtKnockbackDirection`), else away from where the damage
            // came from.
            let (mut xd, mut zd) = (0.0, 0.0);
            let projectile = src.direct.and_then(|d| self.index_of(d)).filter(|&j| {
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
                        | EntityKind::FishingBobber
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
            self.living_knockback(i, 0.4f32 as f64, xd, zd);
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
            self.voice_pitch(i);
        }
        let time = self.time;
        self.living_mut(i).last_damage = Some((src.kind.to_string(), time));
        self.living_mut(i).last_damage_by = src.causing;
        // `MobEffectInstance.onMobHurt`: only `infested` does anything.
        if self.living(i).has_effect("minecraft:infested") {
            let p = self.entities[i].block_pos();
            self.note(p, "an infested entity may let out silverfish when hurt, which the simulator does not copy");
        }
        true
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

    /// `LivingEntity.actuallyHurt`.
    fn living_actually_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) {
        if self.living_invulnerable_to(i, src) {
            return;
        }
        let mut dmg = damage;
        // `getDamageAfterArmorAbsorb`.
        if !src.is("minecraft:bypasses_armor") {
            let l = self.living(i);
            let armor = l.attributes.value("minecraft:armor").floor() as i32 as f32;
            let toughness = l.attributes.value("minecraft:armor_toughness") as f32;
            dmg = after_armor(dmg, armor, toughness);
        }
        dmg = self.after_magic_absorb(i, src, dmg);
        let l = self.living_mut(i);
        let left = (dmg - l.absorption).max(0.0);
        let a = l.absorption - (dmg - left);
        l.set_absorption(a);
        if left != 0.0 {
            let h = l.health - left;
            l.set_health(h);
            let a = l.absorption - left;
            l.set_absorption(a);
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
            damage = (v / 25.0f32).max(0.0);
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

    /// `EnchantmentHelper.getDamageProtection` for the vanilla protection enchantments, as their
    /// `damage_protection` effects read: on each armor piece, protection gives a point a level,
    /// the others two (three for feather falling) against their kind of damage.
    fn damage_protection(&self, i: usize, src: &DamageSource) -> f32 {
        let l = self.living(i);
        let mut total = 0.0f32;
        for slot in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::Body] {
            let st = l.item(slot);
            if st.is_none() {
                continue;
            }
            let level = |id: &str| enchantment_level(st, id) as f32;
            if !src.is("minecraft:bypasses_invulnerability") {
                total += level("minecraft:protection");
            }
            if src.is("minecraft:is_fire") && !src.is("minecraft:bypasses_invulnerability") {
                total += 2.0 * level("minecraft:fire_protection");
            }
            if src.is("minecraft:is_explosion") && !src.is("minecraft:bypasses_invulnerability") {
                total += 2.0 * level("minecraft:blast_protection");
            }
            if src.is("minecraft:is_projectile") && !src.is("minecraft:bypasses_invulnerability") {
                total += 2.0 * level("minecraft:projectile_protection");
            }
            if src.is("minecraft:is_fall") && !src.is("minecraft:bypasses_invulnerability") && slot == Slot::Feet {
                total += 3.0 * level("minecraft:feather_falling");
            }
        }
        total
    }

    /// `LivingEntity.knockback`.
    pub(crate) fn living_knockback(&mut self, i: usize, power: f64, xd: f64, zd: f64) {
        if self.is_mob(i) && !self.mob_kind(i).takes_knockback(self, i) {
            return;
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
    /// that did, is remembered for 100 ticks; the player remembered, if still there.
    pub(crate) fn resolve_player_responsible(&mut self, i: usize, src: &DamageSource) -> Option<usize> {
        if let Some(c) = src.causing.and_then(|u| self.index_of(u)) {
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
        self.living(i).last_hurt_by_player.and_then(|u| self.index_of(u)).filter(|&j| self.is_player(j))
    }

    /// `LivingEntity.die`.
    pub(crate) fn living_die(&mut self, i: usize, src: &DamageSource) {
        if !self.entities[i].alive || self.living(i).dead {
            return;
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.died(self, i, src);
        }
        if self.is_sleeping(i) {
            self.stop_sleeping(i);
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
        // `sourceEntity.killedEntity(level, this, source)`: a mob may take the body over.
        if let Some(k) = src.causing.and_then(|u| self.index_of(u))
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
        self.drop_all_death_loot(i, src);
        // A wither rose grows only for a wither's kill; entity event 3, then `Pose.DYING`, which
        // shrinks a mannequin (`Living::size`).
        let _ = at;
    }

    /// `dropAllDeathLoot`: no player ever hurt it, so it is never `playerKilled`.
    pub(crate) fn drop_all_death_loot(&mut self, i: usize, src: &DamageSource) {
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.before_death_loot(self, i);
        }
        let l = self.living(i);
        // `shouldDropLoot`.
        let drops = !l.is_baby() && self.rule_on("mob_drops", true);
        if drops && !l.info.no_loot_table {
            let table = format!("minecraft:entities/{}", l.id.trim_start_matches("minecraft:"));
            let at = self.entities[i].pos;
            let type_of = |sim: &Sim, u: Option<u64>| u.and_then(|u| sim.index_of(u)).map(|j| sim.entity_type_id(j));
            let damage = Some((type_of(self, src.causing), type_of(self, src.direct)));
            let cube_size = if self.is_mob(i) { self.mob_kind(i).cube_size(self, i) } else { None };
            let entity_data = if self.is_mob(i) { self.mob_kind(i).loot_entity_data(self, i) } else { None };
            let l = self.living(i);
            let params = LootParams {
                entity: true,
                on_fire: self.entities[i].fire > 0 && !l.info.fire_immune,
                cube_size,
                entity_data,
                damage,
                ..LootParams::block(self.entities[i].block_pos(), self.air())
            };
            let params = LootParams { state: None, ..params };
            for st in self.loot_table(&table, &params) {
                // `spawnAtLocation`: no item for an empty stack.
                if st.count > 0 {
                    self.spawn_item(at, st, 10);
                }
            }
        }
        // `Mob.dropCustomDeathLoot`, with the loot table under `shouldDropLoot`: the equipment,
        // by its drop chances, then what the type adds after `super`. No player kills anything
        // in the simulator.
        if drops && self.is_mob(i) {
            self.mob_drop_custom_death_loot(i, src, false);
            let kind = self.mob_kind(i);
            kind.drop_custom_death_loot(self, i, src);
        }
        // `dropEquipment`, whatever the game rules.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.drop_equipment(self, i);
        }
        // `dropEquipment` drops nothing for a plain `LivingEntity`; `dropExperience` awards orbs
        // only after a player hurt it or for types that always drop them.
        let always = false;
        let last_hurt_by_player = false;
        if always || last_hurt_by_player {
            let at = self.entities[i].pos;
            self.drop_experience(at, 0);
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
        }
    }

    /// `LivingEntity.causeFallDamage`.
    pub(crate) fn living_cause_fall_damage(&mut self, i: usize, fall: f64, modifier: f32, src: &DamageSource) -> bool {
        let id = self.living(i).id.clone();
        // `Entity.causeFallDamage`: the passengers fall too.
        if !type_in_tag(&id, "minecraft:fall_damage_immune") {
            self.propagate_fall(i, fall, modifier, src);
        }
        let dmg = self.calculate_fall_damage(i, fall, modifier);
        let hurt = dmg > 0;
        if hurt {
            // The fall sounds and `playBlockFallSound` draw nothing.
            self.hurt_with(i, src, dmg as f32);
        }
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.after_cause_fall_damage(self, i, fall);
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
    fn calculate_fall_damage(&self, i: usize, fall: f64, modifier: f32) -> i32 {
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
        self.entities[i].alive = false;
        self.entity_stop_riding(i);
        let passengers = self.entities[i].passengers.clone();
        for p in passengers {
            if let Some(j) = self.entities.iter().position(|e| e.uid == p) {
                self.entity_stop_riding(j);
            }
        }
        if self.is_living(i) {
            // `onRemoval` then `triggerOnDeathMobEffects` for effects acting on death.
            for id in ["minecraft:wind_charged", "minecraft:weaving", "minecraft:oozing"] {
                if self.living(i).has_effect(id) {
                    let p = self.entities[i].block_pos();
                    self.note(
                        p,
                        format!("a dying entity with {id} sets off its effect, which the simulator does not copy"),
                    );
                }
            }
        }
    }

    /// `Entity.onBelowWorld` for a living entity: `fell_out_of_world` damage of 4.
    pub(crate) fn living_below_world(&mut self, i: usize) {
        self.living_hurt(i, &DamageSource::of("minecraft:out_of_world"), 4.0);
    }
}

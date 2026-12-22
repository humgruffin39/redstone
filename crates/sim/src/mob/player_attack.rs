//! A player hitting an entity: `ServerGamePacketListenerImpl.handleAttack` and the swing that
//! follows (`handlePunch`), `Player.attack` with its attack strength, critical hits, sprint
//! knockback and sword sweeps, and the attack strength ticker of `Player.tick`.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::placing::{cos, sin};

impl Sim {
    /// `LivingEntity.getLastHurtMob` and `getLastHurtMobTimestamp` of a mob or a player; a dead
    /// one is forgotten (`baseTick`).
    pub(crate) fn last_hurt_mob_of(&self, j: usize) -> (Option<u64>, u32) {
        let (hurt, ts) = if self.is_mob(j) {
            let m = self.mob(j);
            (m.last_hurt_mob, m.last_hurt_mob_timestamp)
        } else if let Some(p) = self.player_state(j) {
            (p.last_hurt_mob, p.last_hurt_mob_timestamp)
        } else {
            (None, 0)
        };
        (hurt.filter(|u| self.index_of(*u).is_some_and(|k| self.is_alive(k))), ts)
    }

    /// `Player.tick`'s attack strength part, after the living tick: the ticker counts up, and a
    /// different item in the main hand starts it again (`resetAttackStrengthTicker`).
    pub(crate) fn player_attack_strength_tick(&mut self, i: usize) {
        let main = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        p.attack_strength_ticker += 1;
        // `ItemStack.matches`, then `ItemStack.isSameItem`.
        if p.last_item_in_main_hand != main {
            let same_item = match (&p.last_item_in_main_hand, &main) {
                (Some(a), Some(b)) => a.item == b.item,
                (None, None) => true,
                _ => false,
            };
            if !same_item {
                p.attack_strength_ticker = 0;
            }
            p.last_item_in_main_hand = main;
        }
    }

    /// `Player.getCurrentItemAttackStrengthDelay`: ticks to full strength.
    fn attack_strength_delay(&self, i: usize) -> f32 {
        (1.0 / self.living(i).attributes.value("minecraft:attack_speed") * 20.0) as f32
    }

    /// `Player.getAttackStrengthScale(a)`.
    pub fn attack_strength_scale(&self, i: usize, a: f32) -> f32 {
        let ticker = self.player_state(i).map_or(0, |p| p.attack_strength_ticker);
        ((ticker as f32 + a) / self.attack_strength_delay(i)).clamp(0.0, 1.0)
    }

    /// `Player.cannotAttackWithItem(item, tolerance)`: the item's `minimum_attack_charge` not
    /// reached even with `tolerance` more ticks.
    fn cannot_attack_with_item(&self, i: usize, tolerance: i32) -> bool {
        let Some(st) = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0) else { return false };
        let required =
            self.item_component(&st, "minecraft:minimum_attack_charge").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let ticker = self.player_state(i).map_or(0, |p| p.attack_strength_ticker);
        let optimistic = (ticker + tolerance) as f32 / self.attack_strength_delay(i);
        required > 0.0 && optimistic < required
    }

    /// A player's left click on entity `target`: `handleAttack` (inside the world border, in reach of the eyes, by the
    /// main hand's `AttackRange` or the entity interaction range, plus 3; a spectator attacks
    /// nothing), then `handlePunch`'s swing, which starts the attack strength again. False when
    /// no attack was made.
    pub fn player_attack(&mut self, player: u64, target: u64) -> bool {
        let (Some(i), Some(j)) = (self.index_of(player), self.index_of(target)) else { return false };
        if !self.is_player(i) || !self.entities[i].alive || self.is_spectator(i) || i == j {
            return false;
        }
        let main = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let mut attacked = false;
        if self.border.contains_block(self.entities[j].block_pos()) && self.player_in_attack_range(i, j) {
            if main.as_ref().is_some_and(|m| self.item_component(m, "minecraft:piercing_weapon").is_some()) {
                let p = self.entities[i].block_pos();
                self.note(p, "a spear's thrust is not simulated");
            } else if matches!(self.entities[j].kind, EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. }) {
                // The game disconnects a client that attacks these.
            } else if !self.cannot_attack_with_item(i, 5) {
                self.player_attack_entity(i, j);
                attacked = true;
            }
        }
        // `handlePunch`: the swing resets the attack strength.
        if let Some(i) = self.index_of(player)
            && let Some(p) = self.living_mut(i).player.as_mut()
        {
            p.attack_strength_ticker = 0;
        }
        attacked
    }

    /// `Player.isWithinAttackRange(mainHand, box, 3.0)` with `AttackRange.defaultFor`: the
    /// target's box within the entity interaction range of the eyes, plus 3.
    fn player_in_attack_range(&self, i: usize, j: usize) -> bool {
        let range = self.living(i).attributes.value("minecraft:entity_interaction_range");
        let e = &self.entities[i];
        let eye = [e.pos[0], self.eye_y(i), e.pos[2]];
        let b = self.entities[j].aabb();
        let d = |v: f64, lo: f64, hi: f64| (lo - v).max(0.0).max(v - hi);
        let (dx, dy, dz) = (d(eye[0], b[0], b[3]), d(eye[1], b[1], b[4]), d(eye[2], b[2], b[5]));
        (dx * dx + dy * dy + dz * dz).sqrt() <= range + 3.0
    }

    /// `ServerPlayer.getEnchantedDamage`: the weapon's enchantments on `damage` against `j`.
    fn player_enchanted_damage(&mut self, i: usize, j: usize, damage: f32, src: &DamageSource) -> f32 {
        match self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0) {
            Some(w) => self.enchant_modify_damage(&w, j, src, damage),
            None => damage,
        }
    }

    /// `Player.canCriticalAttack`: falling, in the air, not climbing, in water, blind, riding or
    /// sprinting, at a living entity.
    fn player_can_crit(&mut self, i: usize, j: usize) -> bool {
        let e = &self.entities[i];
        let falling = e.fall_distance > 0.0 && !e.on_ground && !e.was_touching_water && e.vehicle.is_none();
        let sprinting = self.player_state(i).is_some_and(|p| p.sprinting);
        falling
            && !self.on_climbable(i)
            && !self.living(i).has_effect("minecraft:blindness")
            && self.is_living(j)
            && !sprinting
    }

    /// `Player.cannotAttack`: `isAttackable` and `skipAttackInteraction`. Falling blocks, eyes
    /// of ender, fireworks and arrows cannot be hit; an attached entity takes the hit as
    /// `hurtOrSimulate` of nothing, and an interaction entity that does not respond keeps it.
    fn player_cannot_attack(&mut self, i: usize, j: usize) -> bool {
        match self.entities[j].kind {
            EntityKind::FallingBlock { .. }
            | EntityKind::Item { .. }
            | EntityKind::ExperienceOrb { .. }
            | EntityKind::EyeOfEnder { .. }
            | EntityKind::Firework { .. }
            | EntityKind::Arrow { .. } => true,
            // `Level.mayInteract`: not beyond the world border.
            EntityKind::Attached(ref a) if !self.border.contains_block(a.pos) => true,
            EntityKind::Living(ref l) if l.armor_stand.is_some() => {
                !self.border.contains_block(self.entities[j].block_pos())
            }
            EntityKind::Attached(_) => {
                let by = Some(crate::vibration::Source::Entity(self.entities[i].uid));
                self.attached_hurt(j, "minecraft:player_attack", by)
            }
            EntityKind::Interaction { response, .. } => {
                let p = self.entities[j].block_pos();
                self.note(p, "an interaction entity's record of who attacked it is not kept");
                !response
            }
            _ => false,
        }
    }

    /// `Player.attack(entity)`.
    fn player_attack_entity(&mut self, i: usize, j: usize) {
        if self.player_cannot_attack(i, j) {
            return;
        }
        let uid = self.entities[i].uid;
        let target = self.entities[j].uid;
        let mut base = self.living(i).attributes.value("minecraft:attack_damage") as f32;
        let weapon = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let src = self.weapon_damage_source(i, weapon.as_ref());
        let scale = self.attack_strength_scale(i, 0.5);
        let magic = scale * (self.player_enchanted_damage(i, j, base, &src) - base);
        // `baseDamageScaleFactor`.
        base *= 0.2 + scale * scale * 0.8;
        if base <= 0.0 && magic <= 0.0 {
            self.ench_post_piercing_attack(i);
            return;
        }
        let full = scale > 0.9;
        let sprinting = self.player_state(i).is_some_and(|p| p.sprinting);
        let knockback_attack = sprinting && full;
        // `getAttackDamageBonus`: only the mace's, when falling.
        if weapon.as_ref().is_some_and(|w| w.item == "minecraft:mace") && self.entities[i].fall_distance > 1.5 {
            let p = self.entities[i].block_pos();
            self.note(p, "a falling player's mace smash bonus is not simulated");
        }
        // `deflectProjectile`: a fireball or wind charge is turned back the way the player looks.
        if matches!(self.entities[j].kind, EntityKind::LargeFireball { .. } | EntityKind::WindCharge { .. }) {
            let p = self.entities[j].block_pos();
            self.note(p, "a player turning back a fireball or wind charge is not simulated");
            self.ench_post_piercing_attack(i);
            return;
        }
        let crit = full && self.player_can_crit(i, j);
        if crit {
            base *= 1.5;
        }
        let total = base + magic;
        // `isSweepAttack`: a full, plain hit on the ground, not moving fast, with a sword.
        let sweep = full
            && !crit
            && !knockback_attack
            && self.entities[i].on_ground
            && {
                let v = self.entities[i].vel;
                let speed = self.living(i).attributes.value("minecraft:movement_speed") * 2.5;
                v[0] * v[0] + v[2] * v[2] < speed * speed
            }
            && weapon
                .as_ref()
                .is_some_and(|w| self.p.data.item(&w.item).is_some_and(|d| d.has_tag("minecraft:swords")));
        let target_is_player = self.is_player(j);
        let old_vel = self.entities[j].vel;
        let hurt = self.hurt_with(j, &src, total);
        let Some(i) = self.index_of(uid) else { return };
        if hurt {
            // `causeExtraKnockback(target, getKnockback + 0.5 for a sprint hit, ...)`.
            let base_kb = self.living(i).attributes.value("minecraft:attack_knockback") as f32;
            let kb = match (&weapon, self.index_of(target)) {
                (Some(w), Some(j)) => self.enchant_modify_knockback(w, j, &src, base_kb),
                _ => base_kb,
            } / 2.0
                + if knockback_attack { 0.5 } else { 0.0 };
            let y = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
            if kb > 0.0 {
                match self.index_of(target) {
                    Some(j) if self.is_living(j) => {
                        self.living_knockback(j, kb as f64, sin(y as f64) as f64, -cos(y as f64) as f64, &src, total, true)
                    }
                    // `Entity.push`.
                    Some(j) => {
                        let v = &mut self.entities[j].vel;
                        v[0] += (-sin(y as f64) * kb) as f64;
                        v[1] += 0.1;
                        v[2] += (cos(y as f64) * kb) as f64;
                    }
                    None => {}
                }
                let v = &mut self.entities[i].vel;
                v[0] *= 0.6;
                v[2] *= 0.6;
                if let Some(p) = self.living_mut(i).player.as_mut() {
                    p.sprinting = false;
                }
            }
            // A player hit keeps the movement its client gives it.
            if target_is_player && let Some(j) = self.index_of(target) {
                self.entities[j].vel = old_vel;
            }
            if sweep {
                self.player_sweep(i, target, base, &src, scale);
            }
            if let Some(j) = self.index_of(target) {
                self.set_last_hurt_mob(i, j);
            }
            // `itemAttackInteraction`: `hurtEnemy` for a weapon, the post-attack enchantment
            // effects, then `postHurtEnemy` wears the weapon.
            if let Some(j) = self.index_of(target) {
                self.ench_post_attack_effects(j, &src);
            }
            let wear = weapon
                .as_ref()
                .and_then(|w| self.item_component(w, "minecraft:weapon"))
                .map(|c| c.get("item_damage_per_attack").and_then(|v| v.as_i64()).unwrap_or(1) as i32);
            let living = self.index_of(target).is_some_and(|j| self.is_living(j));
            if let Some(n) = wear
                && n > 0
                && living
                && !self.is_creative(i)
                && self.living(i).item(Slot::MainHand) == weapon.as_ref()
            {
                self.mob_hurt_equipment(i, Slot::MainHand, n);
            }
            // `causeFoodExhaustion(0.1F)`.
            self.player_exhaust(i, 0.1);
        }
        if let Some(i) = self.index_of(uid)
            && self.entities[i].alive
        {
            self.ench_post_piercing_attack(i);
        }
    }

    /// `Player.doSweepAttack`: every other living entity within a block (and a quarter up and
    /// down) of the target and 3 of the player takes `1 + sweeping_damage_ratio * damage`,
    /// enchanted and scaled by the attack strength, and a knockback of 0.4.
    fn player_sweep(&mut self, i: usize, target: u64, damage: f32, src: &DamageSource, scale: f32) {
        let Some(t) = self.index_of(target) else { return };
        let ratio = self.living(i).attributes.value("minecraft:sweeping_damage_ratio") as f32;
        let sweep = 1.0 + ratio * damage;
        let b = self.entities[t].aabb();
        let area = [b[0] - 1.0, b[1] - 0.25, b[2] - 1.0, b[3] + 1.0, b[4] + 0.25, b[5] + 1.0];
        let me = self.entities[i].pos;
        let near = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)) && e.alive);
        let y = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
        for k in near {
            if k == i || k == t || self.living(k).is_marker() {
                continue;
            }
            let p = self.entities[k].pos;
            let d = [p[0] - me[0], p[1] - me[1], p[2] - me[2]];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= 9.0 {
                continue;
            }
            let dmg = self.player_enchanted_damage(i, k, sweep, src) * scale;
            let ku = self.entities[k].uid;
            if self.living_hurt(k, src, dmg)
                && let Some(k) = self.index_of(ku)
            {
                self.living_knockback(k, 0.4f32 as f64, sin(y as f64) as f64, -cos(y as f64) as f64, src, dmg, false);
                self.ench_post_attack_effects(k, src);
            }
        }
    }
}

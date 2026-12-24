use crate::Sim;
use crate::entity::{Aabb, EntityKind};
use crate::living::{DamageSource, Slot};
use crate::placing::{cos, sin};

impl Sim {
    /// A dead one is forgotten, as in `baseTick`.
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

    /// Runs after the living tick.
    pub(crate) fn player_attack_strength_tick(&mut self, i: usize) {
        let main = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        p.attack_strength_ticker += 1;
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

    /// Ticks to full strength.
    fn attack_strength_delay(&self, i: usize) -> f32 {
        (1.0 / self.living(i).attributes.value("minecraft:attack_speed") * 20.0) as f32
    }

    pub fn attack_strength_scale(&self, i: usize, a: f32) -> f32 {
        let ticker = self.player_state(i).map_or(0, |p| p.attack_strength_ticker);
        ((ticker as f32 + a) / self.attack_strength_delay(i)).clamp(0.0, 1.0)
    }

    pub(crate) fn reset_attack_strength(&mut self, i: usize) {
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.attack_strength_ticker = 0;
        }
    }

    /// Whether the item's `minimum_attack_charge` is not reached even with `tolerance` more ticks.
    pub(crate) fn cannot_attack_with_item(&self, i: usize, tolerance: i32) -> bool {
        let Some(st) = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0) else { return false };
        let own = self.item_component(&st, "minecraft:minimum_attack_charge").and_then(|v| v.as_f64());
        // `Item.Properties.spear` asks for a full charge.
        let required = own.unwrap_or(if super::melee::is_spear(&st.item) { 1.0 } else { 0.0 }) as f32;
        let ticker = self.player_state(i).map_or(0, |p| p.attack_strength_ticker);
        let optimistic = (ticker + tolerance) as f32 / self.attack_strength_delay(i);
        required > 0.0 && optimistic < required
    }

    /// Makes a player that was just added hit as one that has long held its weapon.
    pub fn ready_player_attack(&mut self, player: u64) {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return };
        self.detect_equipment_updates(i);
        let main = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.last_item_in_main_hand = main;
            p.attack_strength_ticker = 1000;
        }
    }

    /// `handleAttack` and then `handlePunch`. Returns false when no attack was made.
    pub fn player_attack(&mut self, player: u64, target: u64) -> bool {
        let (Some(i), Some((j, part))) = (self.index_of(player), self.entity_or_part(target)) else { return false };
        if !self.is_player(i) || !self.entities[i].alive || self.is_spectator(i) || i == j {
            return false;
        }
        let main = self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0);
        let mut attacked = false;
        let at = crate::projectile::containing(self.spot_of(j, part));
        if self.border.contains_block(at) && self.within_attack_range(i, main.as_ref(), &self.box_of(j, part), 3.0) {
            if main.as_ref().is_some_and(|m| self.piercing_weapon(m).is_some()) {
                // A spear hits only by its thrust, in [`Sim::player_stab`].
            } else if matches!(self.entities[j].kind, EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. }) {
                // The game disconnects a client that attacks these.
            } else if !self.cannot_attack_with_item(i, 5) {
                self.striking(j, part, |s| s.player_attack_entity(i, j));
                attacked = true;
            }
        }
        // The swing of `handlePunch` resets the attack strength.
        if let Some(i) = self.index_of(player)
            && let Some(p) = self.living_mut(i).player.as_mut()
        {
            p.attack_strength_ticker = 0;
        }
        attacked
    }

    fn player_enchanted_damage(&mut self, i: usize, j: usize, damage: f32, src: &DamageSource) -> f32 {
        match self.player_weapon(i) {
            Some(w) => self.enchant_modify_damage(&w, j, src, damage),
            None => damage,
        }
    }

    fn player_can_crit(&mut self, i: usize, j: usize) -> bool {
        let e = &self.entities[i];
        let falling = e.fall_distance > 0.0 && !e.on_ground && !e.was_touching_water && e.vehicle.is_none();
        let sprinting = self.player_state(i).is_some_and(|p| p.sprinting);
        falling
            && !self.on_climbable(i)
            && !self.living(i).has_effect("minecraft:blindness")
            && self.strikes_living(j)
            && !sprinting
    }

    /// `isAttackable` and `skipAttackInteraction`. An attached entity takes the hit here, and an
    /// interaction entity records it.
    pub(crate) fn player_cannot_attack(&mut self, i: usize, j: usize) -> bool {
        match self.entities[j].kind {
            EntityKind::FallingBlock { .. }
            | EntityKind::Item { .. }
            | EntityKind::ExperienceOrb { .. }
            | EntityKind::EyeOfEnder { .. }
            | EntityKind::Firework { .. }
            | EntityKind::Arrow { .. } => true,
            // `Level.mayInteract`.
            EntityKind::Attached(ref a) if !self.border.contains_block(a.pos) => true,
            EntityKind::Living(ref l) if l.armor_stand.is_some() => {
                !self.border.contains_block(self.entities[j].block_pos())
            }
            EntityKind::Attached(_) => {
                let by = Some(crate::vibration::Source::Entity(self.entities[i].uid));
                self.attached_hurt(j, "minecraft:player_attack", by)
            }
            EntityKind::Interaction { response, .. } => {
                let by = (self.entities[i].uid, self.game_time() as i64);
                if let EntityKind::Interaction { attack, .. } = &mut self.entities[j].kind {
                    *attack = Some(by);
                }
                !response
            }
            _ => false,
        }
    }

    /// `LivingEntity.checkAutoSpinAttack`.
    pub(crate) fn player_spin_attack_tick(&mut self, i: usize, before: Aabb) {
        let Some((ticks, ..)) = self.living_mut(i).player.as_mut().and_then(|p| p.spin_attack.as_mut()) else { return };
        *ticks -= 1;
        let mut over = *ticks <= 0;
        let uid = self.entities[i].uid;
        // What it touches on the way from `before` counts too.
        let now = self.entities[i].aabb();
        let area = std::array::from_fn(|k| if k < 3 { before[k].min(now[k]) } else { before[k].max(now[k]) });
        let touched: Vec<usize> = self
            .entities_in(&area, |e| e.uid != uid && e.alive)
            .into_iter()
            .filter(|&j| !(self.is_living(j) && self.is_spectator(j)))
            .collect();
        if touched.is_empty() {
            over |= self.entities[i].horizontal_collision;
        } else if let Some(&j) = touched.iter().find(|&&j| self.is_living(j)) {
            self.player_attack_entity(i, j);
            over = true;
            if let Some(i) = self.index_of(uid) {
                self.entities[i].vel = self.entities[i].vel.map(|c| c * -0.2);
            }
        }
        if over
            && let Some(i) = self.index_of(uid)
            && let Some(p) = self.living_mut(i).player.as_mut()
        {
            p.spin_attack = None;
        }
    }

    fn player_weapon(&self, i: usize) -> Option<crate::world::Stack> {
        match self.player_state(i).and_then(|p| p.spin_attack.as_ref()) {
            Some((_, _, st)) => Some(st.clone()),
            None => self.living(i).item(Slot::MainHand).cloned().filter(|s| s.count > 0),
        }
    }

    fn player_attack_entity(&mut self, i: usize, j: usize) {
        if self.player_cannot_attack(i, j) {
            return;
        }
        let uid = self.entities[i].uid;
        let target = self.entities[j].uid;
        let mut base = match self.player_state(i).and_then(|p| p.spin_attack.as_ref()) {
            Some(&(_, damage, _)) => damage,
            None => self.living(i).attributes.value("minecraft:attack_damage") as f32,
        };
        let weapon = self.player_weapon(i);
        let src = self.weapon_damage_source(i, weapon.as_ref());
        let scale = self.attack_strength_scale(i, 0.5);
        let magic = scale * (self.player_enchanted_damage(i, j, base, &src) - base);
        base *= 0.2 + scale * scale * 0.8;
        self.reset_attack_strength(i);
        if self.player_deflects(i, j) {
            return;
        }
        if base <= 0.0 && magic <= 0.0 {
            self.ench_post_piercing_attack(i);
            return;
        }
        let full = scale > 0.9;
        let sprinting = self.player_state(i).is_some_and(|p| p.sprinting);
        let knockback_attack = sprinting && full;
        base += self.attack_damage_bonus(i, j, weapon.as_ref(), &src);
        let crit = full && self.player_can_crit(i, j);
        if crit {
            base *= 1.5;
        }
        let total = base + magic;
        let sweep = full
            && !crit
            && !knockback_attack
            && self.entities[i].on_ground
            && {
                let v = self.known_movement(i);
                let speed = self.living(i).attributes.value("minecraft:movement_speed") * 2.5;
                v[0] * v[0] + v[2] * v[2] < speed * speed
            }
            && weapon
                .as_ref()
                .is_some_and(|w| self.p.data.item(&w.item).is_some_and(|d| d.has_tag("minecraft:swords")));
        let old_vel = self.entities[j].vel;
        let health = self.is_living(j).then(|| self.living(j).health);
        let hurt = self.hurt_with(j, &src, total);
        if hurt {
            let kb = self.knockback_of(uid, target, weapon.as_ref(), &src) + if knockback_attack { 0.5 } else { 0.0 };
            self.extra_knockback(uid, target, kb, old_vel, &src, total, true);
            let Some(i) = self.index_of(uid) else { return };
            if sweep {
                self.player_sweep(i, target, base, &src, scale);
            }
            if let Some(j) = self.index_of(target) {
                self.set_last_hurt_mob(i, j);
                self.item_attack_interaction(i, j, Slot::MainHand, weapon.as_ref(), &src, true);
            }
            if let Some(i) = self.index_of(uid) {
                if let (Some(health), Some(j)) = (health, self.find_entity(target)) {
                    let dealt = health - self.living(j).health;
                    self.award_custom(i, "damage_dealt", ((dealt * 10.0) as f64 + 0.5).floor() as i32);
                }
                self.player_exhaust(i, 0.1);
            }
        }
        if let Some(i) = self.index_of(uid)
            && self.entities[i].alive
        {
            self.ench_post_piercing_attack(i);
        }
    }

    fn player_sweep(&mut self, i: usize, target: u64, damage: f32, src: &DamageSource, scale: f32) {
        let Some(t) = self.index_of(target) else { return };
        let ratio = self.living(i).attributes.value("minecraft:sweeping_damage_ratio") as f32;
        let sweep = 1.0 + ratio * damage;
        let b = self.struck_part(t).map_or(self.entities[t].aabb(), |p| p.aabb());
        let area = [b[0] - 1.0, b[1] - 0.25, b[2] - 1.0, b[3] + 1.0, b[4] + 0.25, b[5] + 1.0];
        let me = self.entities[i].pos;
        let near = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)) && e.alive);
        let y = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
        for k in near {
            if k == i || k == t || self.is_allied_to(i, k) || self.living(k).is_marker() {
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

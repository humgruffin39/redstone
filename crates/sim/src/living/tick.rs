//! A living entity's tick: `LivingEntity.tick`, `baseTick` (air and drowning, suffocating in
//! walls, the void, burning), `aiStep` (jumping, `travel`, freezing in powder snow, pushing and
//! cramming), and turning the body toward where it walks.

use super::damage::DamageSource;
use super::{Slot, type_in_tag};
use crate::Sim;
use crate::entity::{EntityKind, cell, intersects};
use crate::minecart::{atan2, wrap_degrees};
use crate::world::Stack;
use rdk_core::Pos;
use serde_json::Value;

/// `LivingEntity.SPEED_MODIFIER_POWDER_SNOW_ID`.
const POWDER_SNOW_SLOW: &str = "minecraft:powder_snow";

/// Blocks `Blocks` makes with `isSuffocating(Blocks::never)` or `(Blocks::always)`; all others
/// suffocate when in `causes_suffocation` with a full collision shape.
fn suffocation_override(id: &str, classes_leaves: bool) -> Option<bool> {
    let id = id.trim_start_matches("minecraft:");
    if classes_leaves
        || matches!(id, "mangrove_roots" | "glass" | "tinted_glass" | "moving_piston")
        || id.ends_with("_stained_glass")
        || id.ends_with("copper_grate")
    {
        return Some(false);
    }
    if matches!(id, "farmland" | "soul_sand" | "dirt_path" | "mud") {
        return Some(true);
    }
    None
}

impl Sim {
    /// `LivingEntity.tick`, after `commonTick`.
    pub(crate) fn living_tick(&mut self, i: usize) {
        let mob = self.is_mob(i);
        if mob {
            self.mob_tick_pre(i);
        }
        let air_before = self.living(i).air;
        let i = self.living_base_tick(i);
        if !self.entities[i].alive {
            return;
        }
        if mob {
            self.mob_base_tick(i);
            if !self.entities[i].alive {
                return;
            }
            let kind = self.mob_kind(i);
            kind.base_tick_post(self, i, air_before);
            if !self.entities[i].alive || !self.is_living(i) {
                return;
            }
        }
        // `updatingUsingItem`.
        self.mob_updating_using_item(i);
        // Arrows and bee stingers stuck in it fall out one by one.
        let l = self.living_mut(i);
        if l.arrows > 0 {
            if l.remove_arrow_time <= 0 {
                l.remove_arrow_time = 20 * (30 - l.arrows);
            }
            l.remove_arrow_time -= 1;
            if l.remove_arrow_time <= 0 {
                l.arrows -= 1;
            }
        }
        if l.stingers > 0 {
            if l.remove_stinger_time <= 0 {
                l.remove_stinger_time = 20 * (30 - l.stingers);
            }
            l.remove_stinger_time -= 1;
            if l.remove_stinger_time <= 0 {
                l.stingers -= 1;
            }
        }
        self.detect_equipment_updates(i);
        // A sleeper whose bed has gone gets up.
        if self.is_sleeping(i) && !self.sleeping_bed_exists(i) {
            self.stop_sleeping(i);
        }
        if self.entities[i].alive {
            self.ai_step(i);
        }
        // The end of `aiStep`: a sleeper looks straight ahead.
        if self.is_living(i) && self.is_sleeping(i) {
            self.living_mut(i).x_rot = 0.0;
        }
        if !self.is_living(i) {
            return;
        }
        // The body turns toward where it walked.
        let e = &self.entities[i];
        let (xd, zd) = (e.pos[0] - e.old_pos[0], e.pos[2] - e.old_pos[2]);
        let side = (xd * xd + zd * zd) as f32;
        let l = self.living(i);
        let mut body_target = l.y_body_rot;
        if side > 0.0025000002f32 {
            let walk = atan2(zd, xd) as f32 * (180.0f32 / std::f32::consts::PI) - 90.0;
            let diff = (wrap_degrees(l.y_rot) - walk).abs();
            body_target = if 95.0 < diff && diff < 265.0 { walk - 180.0 } else { walk };
        }
        self.tick_head_turn(i, body_target);
        let l = self.living_mut(i);
        while l.y_rot - l.y_rot_o < -180.0 {
            l.y_rot_o -= 360.0;
        }
        while l.y_rot - l.y_rot_o >= 180.0 {
            l.y_rot_o += 360.0;
        }
        while l.y_body_rot - l.y_body_rot_o < -180.0 {
            l.y_body_rot_o -= 360.0;
        }
        while l.y_body_rot - l.y_body_rot_o >= 180.0 {
            l.y_body_rot_o += 360.0;
        }
        while l.x_rot - l.x_rot_o < -180.0 {
            l.x_rot_o -= 360.0;
        }
        while l.x_rot - l.x_rot_o >= 180.0 {
            l.x_rot_o += 360.0;
        }
        while l.y_head_rot - l.y_head_rot_o < -180.0 {
            l.y_head_rot_o -= 360.0;
        }
        while l.y_head_rot - l.y_head_rot_o >= 180.0 {
            l.y_head_rot_o += 360.0;
        }
        self.refresh_dirty_attributes(i);
        let l = self.living_mut(i);
        l.impulse_grace = (l.impulse_grace - 1).max(0);
        self.living_tick_hook(i);
    }

    /// A subclass's own `tick`, after `LivingEntity.tick`: `Mob.tick`'s.
    pub(crate) fn living_tick_hook(&mut self, i: usize) {
        if self.is_mob(i) {
            self.mob_tick_post(i);
        }
    }

    /// `LivingEntity.serverAiStep`: nothing for a plain living entity; `Mob.serverAiStep` for a
    /// mob, which sets the input `travel` reads.
    pub(crate) fn living_server_ai_step(&mut self, i: usize) {
        if self.is_mob(i) {
            self.mob_server_ai_step(i);
        }
    }

    /// `tickHeadTurn`, and `ArmorStand.tickHeadTurn`, which keeps the body on the yaw.
    fn tick_head_turn(&mut self, i: usize, target: f32) {
        if self.is_mob(i) {
            self.mob_tick_head_turn(i);
            return;
        }
        let l = self.living_mut(i);
        if l.armor_stand.is_some() {
            l.y_body_rot_o = l.y_rot_o;
            l.y_body_rot = l.y_rot;
            return;
        }
        let d = wrap_degrees(target - l.y_body_rot);
        l.y_body_rot += d * 0.3;
        let head = wrap_degrees(l.y_rot - l.y_body_rot);
        // `getMaxHeadRotationRelativeToBody`.
        let max = 50.0f32;
        if head.abs() > max {
            l.y_body_rot += head - head.signum() * max;
        }
    }

    /// `detectEquipmentUpdates` (`collectEquipmentChanges`): each changed slot's old item stops
    /// its location based enchantment effects and takes its attribute modifiers off, then each
    /// new item puts its modifiers on and runs its `location_changed` effects.
    pub(crate) fn detect_equipment_updates(&mut self, i: usize) {
        if self.is_mob(i) {
            let l = self.living(i);
            let before = l.last_equipment[Slot::Body as usize].clone().filter(|s| s.count > 0);
            if before.as_ref() != l.item(Slot::Body) {
                let kind = self.mob_kind(i);
                kind.body_item_changed(self, i, before.as_ref());
            }
        }
        let mut changed = Vec::new();
        let l = self.living(i);
        for slot in Slot::ALL {
            let now = l.equipment[slot as usize].clone().filter(|s| s.count > 0);
            let before = l.last_equipment[slot as usize].clone().filter(|s| s.count > 0);
            if now != before {
                changed.push((slot, before, now));
            }
        }
        for (slot, before, _) in &changed {
            if let Some(old) = before {
                // `stopLocationBasedEffects`: the old item's modifiers come off, then its
                // enchantments' active effects.
                for (attr, id, _, _) in self.item_modifiers(old, *slot) {
                    self.living_mut(i).attributes.remove_modifier(&attr, &id);
                }
                for (attr, m) in self.ench_attribute_modifiers(old, *slot) {
                    self.living_mut(i).attributes.remove_modifier(&attr, &m.id);
                }
                self.ench_stop_item(i, *slot, old);
            }
        }
        for (slot, _, now) in &changed {
            let Some(st) = now else { continue };
            // `isBroken`: worn down to its most.
            if crate::mob::equipment::damageable(self, st) && self.damage_value(st) >= self.max_damage(st) {
                continue;
            }
            for (attr, id, amount, op) in self.item_modifiers(st, *slot) {
                let m = super::Modifier { id: id.clone(), amount, op: super::Operation::parse(&op) };
                let l = self.living_mut(i);
                l.attributes.remove_modifier(&attr, &id);
                l.attributes.add_modifier(&attr, m);
            }
            for (attr, m) in self.ench_attribute_modifiers(st, *slot) {
                let l = self.living_mut(i);
                l.attributes.remove_modifier(&attr, &m.id);
                l.attributes.add_modifier(&attr, m);
            }
            self.ench_location_changed_item(i, *slot, st);
            if !self.entities[i].alive || !self.is_living(i) {
                return;
            }
        }
        // `handleEquipmentChanges`: the new items are remembered.
        for (slot, _, now) in changed {
            self.living_mut(i).last_equipment[slot as usize] = now;
        }
    }

    /// `LivingEntity.baseTick`, with `Entity.baseTick` inside it. Returns the index the
    /// entity goes on with: a player that takes a portal ticks on in the level it comes to.
    fn living_base_tick(&mut self, i: usize) -> usize {
        // `EnchantmentHelper.tickEffects`, before `Entity.baseTick`.
        self.ench_tick(i);
        if !self.entities[i].alive || !self.is_living(i) {
            return i;
        }
        // `Entity.baseTick`: off a vehicle that is gone.
        if let Some(v) = self.entities[i].vehicle
            && self.index_of(v).is_none()
        {
            self.entity_stop_riding(i);
        }
        if self.entities[i].boarding_cooldown > 0 {
            self.entities[i].boarding_cooldown -= 1;
        }
        let i = self.handle_portal(i);
        if !self.entities[i].alive {
            return i;
        }
        // `canSpawnSprintParticle`.
        let e = &self.entities[i];
        let crouches = self.player_state(i).is_some_and(|p| p.pose == crate::mob::PlayerPose::Crouching);
        let dry = e.in_water <= 0.0 && e.in_lava <= 0.0;
        if self.is_sprinting(i) && dry && !crouches && !self.is_spectator(i) && self.entity_is_alive(i) {
            self.spawn_sprint_particle(i);
        }
        let l = self.living_mut(i);
        l.was_in_powder_snow = l.in_powder_snow;
        l.in_powder_snow = false;
        self.fluid_interaction(i);
        if self.is_mob(i) {
            self.mob_kind(i).update_swimming(self, i);
        }
        // Burning.
        self.burn_tick(i);
        if !self.entities[i].alive {
            return i;
        }
        // `checkBelowWorld`.
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.living_below_world(i);
        }
        self.entities[i].first_tick = false;
        self.tick_leash(i);
        if !self.entities[i].alive {
            return i;
        }
        // `LivingEntity.baseTick`.
        // `isAlive`: not removed, with health left.
        if self.entities[i].alive && self.living(i).health > 0.0 {
            if self.is_in_wall(i) {
                self.living_hurt(i, &DamageSource::of("minecraft:in_wall"), 1.0);
            } else if self.is_player(i) && !self.border.contains_box(&self.entities[i].aabb()) {
                let p = self.entities[i].pos;
                let dist = self.border.distance(p[0], p[2]) + self.border.safe_zone;
                let per_block = self.border.damage_per_block;
                if dist < 0.0 && per_block > 0.0 {
                    let damage = ((-dist * per_block).floor() as i32).max(1) as f32;
                    self.living_hurt(i, &DamageSource::of("minecraft:outside_border"), damage);
                }
            }
            if !self.entities[i].alive {
                return i;
            }
            let e = &self.entities[i];
            let eye = Pos::new(cell(e.pos[0]), cell(e.pos[1] + e.eye_height() as f64), cell(e.pos[2]));
            let bubble = self.p.info(self.get(eye)).id == "minecraft:bubble_column";
            if self.entities[i].eye_in_water && !bubble {
                let own = if self.is_mob(i) { self.mob_kind(i).breathes_under_water(self, i) } else { None };
                let l = self.living(i);
                let breathes = own.unwrap_or_else(|| type_in_tag(&l.id, "minecraft:can_breathe_under_water"))
                    || l.has_effect("minecraft:water_breathing")
                    || l.has_effect("minecraft:conduit_power")
                    || l.has_effect("minecraft:breath_of_the_nautilus")
                    || self.abilities_invulnerable(i);
                if !breathes {
                    let air = self.decrease_air(i);
                    self.living_mut(i).air = air;
                    if self.living(i).air <= -20 {
                        self.living_mut(i).air = 0;
                        self.living_hurt(i, &DamageSource::of("minecraft:drown"), 2.0);
                    }
                } else if self.living(i).air < self.max_air_supply(i) {
                    // `MobEffectUtil.shouldEffectsRefillAirsupply`: breath of the nautilus alone
                    // only holds it.
                    let l = self.living(i);
                    if !l.has_effect("minecraft:breath_of_the_nautilus")
                        || l.has_effect("minecraft:water_breathing")
                        || l.has_effect("minecraft:conduit_power")
                    {
                        let air = self.increase_air_supply(i);
                        self.living_mut(i).air = air;
                    }
                }
                if !self.entities[i].alive {
                    return i;
                }
                if let Some(v) = self.entities[i].vehicle
                    && let Some(vi) = self.index_of(v)
                    && self.entity_type_is(vi, "minecraft:dismounts_underwater")
                {
                    self.entity_stop_riding(i);
                }
            } else if self.living(i).air < self.max_air_supply(i) {
                let air = self.increase_air_supply(i);
                self.living_mut(i).air = air;
            }
            let p = self.entities[i].block_pos();
            if self.living(i).last_pos != Some(p) {
                self.living_mut(i).last_pos = Some(p);
                self.location_changed(i);
            }
        }
        let l = self.living_mut(i);
        if l.hurt_time > 0 {
            l.hurt_time -= 1;
        }
        if l.damage_cooldown > 0 {
            l.damage_cooldown -= 1;
        }
        if l.dead_or_dying() {
            self.tick_death(i);
            if !self.entities[i].alive {
                return i;
            }
        }
        let l = self.living_mut(i);
        if l.last_hurt_by_player_time > 0 {
            l.last_hurt_by_player_time -= 1;
        } else {
            l.last_hurt_by_player = None;
        }
        let ticks = self.entities[i].ticks;
        if let Some(by) = self.living(i).last_hurt_by_mob {
            let gone = self.met(by).is_none_or(|j| !self.is_living(j) || self.living(j).dead_or_dying());
            if gone || ticks.wrapping_sub(self.living(i).last_hurt_by_mob_time) > 100 {
                self.living_mut(i).last_hurt_by_mob = None;
            }
        }
        self.tick_effects(i);
        if !self.entities[i].alive || !self.is_living(i) {
            return i;
        }
        let l = self.living_mut(i);
        l.y_head_rot_o = l.y_head_rot;
        l.y_body_rot_o = l.y_body_rot;
        l.y_rot_o = l.y_rot;
        l.x_rot_o = l.x_rot;
        i
    }

    /// `onChangedBlock`: `EnchantmentHelper.runLocationChangedEffects`, then the type's own.
    pub(crate) fn location_changed(&mut self, i: usize) {
        let uid = self.entities[i].uid;
        self.ench_location_changed(i);
        if let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) {
            self.mob_kind(i).changed_block(self, i);
        }
    }

    /// `getMaxAirSupply`: 300, or the mob type's own.
    pub(crate) fn max_air_supply(&self, i: usize) -> i32 {
        if self.is_mob(i) { self.mob_kind(i).max_air_supply() } else { 300 }
    }

    /// `increaseAirSupply(getAirSupply())`: four more up to the most, or the mob type's own.
    fn increase_air_supply(&self, i: usize) -> i32 {
        let air = self.living(i).air;
        if self.is_mob(i) { self.mob_kind(i).increase_air_supply(air) } else { (air + 4).min(300) }
    }

    /// `decreaseAirSupply`: respiration's oxygen bonus may spare a breath.
    fn decrease_air(&mut self, i: usize) -> i32 {
        if self.is_mob(i)
            && let Some(air) = self.mob_kind(i).decrease_air_supply(self.living(i).air)
        {
            return air;
        }
        let l = self.living(i);
        let air = l.air;
        let bonus = l.attributes.value("minecraft:oxygen_bonus");
        // `random.nextDouble() >= 1.0 / (oxygenBonus + 1.0)`, drawn only with a bonus.
        if bonus > 0.0 {
            let keep = self.entities[i].random.next_double() >= 1.0 / (bonus + 1.0);
            let p = self.entities[i].block_pos();
            self.chance(p, "whether respiration spares a breath under water is drawn by chance");
            if keep {
                return air;
            }
        }
        air - 1
    }

    /// `Entity.isInWall` (`LivingEntity.isInWall` adds not sleeping): a suffocating block's
    /// collision shape meets a thin box at the eyes.
    /// `isInWall` of an entity by its id.
    pub fn in_wall(&self, uid: u64) -> bool {
        self.entities.iter().position(|e| e.uid == uid).is_some_and(|i| self.is_in_wall(i))
    }

    pub(crate) fn is_in_wall(&self, i: usize) -> bool {
        let e = &self.entities[i];
        if e.no_physics {
            return false;
        }
        let w = (e.size().0 * 0.8f32) as f64;
        let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        let h = 1.0e-6;
        let b = [
            eye[0] - w / 2.0,
            eye[1] - h / 2.0,
            eye[2] - w / 2.0,
            eye[0] + w / 2.0,
            eye[1] + h / 2.0,
            eye[2] + w / 2.0,
        ];
        let ctx = self.coll_ctx(i);
        for x in cell(b[0])..=cell(b[3]) {
            for y in cell(b[1])..=cell(b[4]) {
                for z in cell(b[2])..=cell(b[5]) {
                    let p = Pos::new(x, y, z);
                    let s = self.get(p);
                    if self.p.is_air(s) || !self.suffocating(s, p) {
                        continue;
                    }
                    let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                    for c in self.collision_boxes(s, p, &ctx) {
                        let w = [c[0] + fx, c[1] + fy, c[2] + fz, c[3] + fx, c[4] + fy, c[5] + fz];
                        if intersects(&w, &b) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// `BlockState.isSuffocating`: the overrides in `Blocks`, else `#minecraft:causes_suffocation`
    /// with a full collision shape.
    pub(crate) fn suffocating(&self, s: rdk_core::data::StateId, p: Pos) -> bool {
        let info = self.p.info(s);
        if let Some(v) = suffocation_override(&info.id, info.is_a("LeavesBlock")) {
            return v;
        }
        // `NOT_CLOSED_SHULKER`.
        if info.is_a("ShulkerBoxBlock") {
            return self.shulker_box_closed(p);
        }
        // `NOT_EXTENDED_PISTON`.
        if info.is_a("PistonBaseBlock") {
            return self.p.data.get(s, "extended") != Some("true");
        }
        info.has_tag("minecraft:causes_suffocation") && self.p.has_flag(s, rdk_core::data::flags::FULL_COLLISION)
    }

    /// `LivingEntity.aiStep`, with what `Monster`, `Mob`, `AgeableMob` and `Animal` add around
    /// it for a mob.
    fn ai_step(&mut self, i: usize) {
        let mob = self.is_mob(i);
        if mob {
            let kind = self.mob_kind(i);
            if kind.ai_step(self, i) {
                return;
            }
        }
        let player = self.is_player(i);
        if mob {
            self.mob_ai_step_pre(i);
        }
        if player {
            // `Player.aiStep`: `tickRegeneration` first.
            self.player_tick_regeneration(i);
            self.player_inventory_tick(i);
            if self.is_flying(i) && self.entities[i].vehicle.is_none() {
                self.entities[i].fall_distance = 0.0;
            }
        }
        self.living_ai_step(i);
        if mob && self.entities[i].alive && self.is_living(i) {
            self.mob_ai_step_post(i);
        }
        if player && self.entities[i].alive && self.is_living(i) {
            // The end of `Player.aiStep`: the head turns with the body's yaw, and it touches
            // what is near it.
            let l = self.living_mut(i);
            l.y_head_rot = l.y_rot;
            self.player_touch_around(i);
            self.player_handle_shoulder_entities(i);
        }
    }

    /// `LivingEntity.aiStep` itself.
    fn living_ai_step(&mut self, i: usize) {
        let l = self.living_mut(i);
        if l.no_jump_delay > 0 {
            l.no_jump_delay -= 1;
        }
        // `equipment.tick`: `inventoryTick` of the worn items, which does nothing for what a
        // living entity that is not a player wears.
        let player = self.is_player(i);
        if player {
            self.player_equipment_tick(i);
        }
        let mut v = self.entities[i].vel;
        // `!canSimulateMovement()`: a mob a player steers.
        if !self.can_simulate_movement(i) {
            v = v.map(|c| c * 0.98);
        }
        let slow = player && v[0] * v[0] + v[2] * v[2] < 9.0e-6;
        let dx = if slow || !player && v[0].abs() < 0.003 { 0.0 } else { v[0] };
        let dz = if slow || !player && v[2].abs() < 0.003 { 0.0 } else { v[2] };
        let dy = if v[1].abs() < 0.003 { 0.0 } else { v[1] };
        self.entities[i].vel = [dx, dy, dz];
        // `applyInput`.
        let l = self.living_mut(i);
        l.xxa *= 0.98;
        l.zza *= 0.98;
        let mut immobile = l.dead_or_dying() || l.mannequin.as_ref().is_some_and(|m| m.immovable);
        // A mob's `isImmobile`, which a horse eating or rearing overrides.
        let rider = if self.is_mob(i) {
            let kind = self.mob_kind(i);
            immobile = kind.is_immobile(self, i);
            kind.controlling_player(self, i)
        } else {
            None
        };
        let effective_ai = self.effective_ai(i);
        if immobile {
            let l = self.living_mut(i);
            l.jumping = false;
            l.xxa = 0.0;
            l.zza = 0.0;
        } else if effective_ai {
            self.living_server_ai_step(i);
        }
        // `isAffectedByFluids`: not a flying player.
        if self.living(i).jumping && !self.is_flying(i) {
            self.living_jump(i);
        } else {
            self.living_mut(i).no_jump_delay = 0;
        }
        if player {
            self.player_glide_tick(i);
        }
        let before = self.entities[i].aabb();
        let l = self.living(i);
        let input = [l.xxa as f64, l.yya as f64, l.zza as f64];
        if l.has_effect("minecraft:slow_falling") || l.has_effect("minecraft:levitation") {
            self.entities[i].fall_distance = 0.0;
        }
        if let Some(p) = rider.filter(|_| self.is_alive(i)) {
            let kind = self.mob_kind(i);
            kind.travel_ridden(self, i, p);
        } else if effective_ai {
            self.living_travel(i, input);
        }
        if !self.entities[i].alive || !self.is_living(i) {
            return;
        }
        self.apply_block_effects(i);
        if !self.entities[i].alive || !self.is_living(i) {
            return;
        }
        // Freezing.
        let can_freeze = self.can_freeze(i);
        let l = self.living_mut(i);
        let effect = l.has_effect("minecraft:freezing");
        if !can_freeze || !l.in_powder_snow && !effect {
            l.ticks_frozen = (l.ticks_frozen - 2).max(0);
        }
        // `updateFrozenEffectMovementSpeedPenalty`.
        if l.ticks_frozen > 0 {
            let slow = -0.05f32 * (l.ticks_frozen.min(140) as f32 / 140.0);
            let m = super::Modifier {
                id: POWDER_SNOW_SLOW.into(),
                amount: slow as f64,
                op: super::Operation::AddValue,
            };
            l.attributes.add_or_update_modifier("minecraft:movement_speed", m);
        } else {
            l.attributes.remove_modifier("minecraft:movement_speed", POWDER_SNOW_SLOW);
        }
        let frozen = l.ticks_frozen >= 140;
        if self.entities[i].ticks.is_multiple_of(40) && frozen && can_freeze {
            // `FreezingMobEffect.DAMAGE_VALUE`.
            let damage = if effect { 1.5 } else { 1.0 };
            self.living_hurt(i, &DamageSource::of("minecraft:freeze"), damage);
        }
        if !self.entities[i].alive {
            return;
        }
        if self.is_mob(i) && !self.mob_kind(i).pushes_entities() {
            return;
        }
        if player {
            self.player_spin_attack_tick(i, before);
            if !self.entities[i].alive {
                return;
            }
        }
        self.push_living_entities(i);
        // `isSensitiveToWater() && isInWaterOrRain()`.
        if self.entities[i].alive
            && self.is_mob(i)
            && self.mob_kind(i).sensitive_to_water()
            && self.is_in_water_or_rain(i)
        {
            self.living_hurt(i, &DamageSource::of("minecraft:drown"), 1.0);
        }
    }

    /// `isEffectiveAi`: an armor stand only with physics, a mannequin only when it may move.
    pub(crate) fn effective_ai(&self, i: usize) -> bool {
        let l = self.living(i);
        if l.mannequin.as_ref().is_some_and(|m| m.immovable) {
            return false;
        }
        // `Mob.isEffectiveAi`: not `NoAI`.
        if l.mob.as_ref().is_some_and(|m| m.no_ai) {
            return false;
        }
        // `isLocalInstanceAuthoritative`: not while a player's client steers it.
        if let Some(m) = l.mob.as_ref()
            && m.kind.controlling_player(self, i).is_some()
        {
            return false;
        }
        l.has_physics()
    }

    /// `LivingEntity.canFreeze`: not a spectator, in freeze immune gear, on fire, nor of a freeze
    /// immune type.
    pub(crate) fn can_freeze(&self, i: usize) -> bool {
        if self.is_spectator(i) || self.on_fire(i) {
            return false;
        }
        let l = self.living(i);
        if l.mob.as_ref().is_some_and(|m| !m.kind.can_freeze(self, i)) {
            return false;
        }
        !self.wears_freeze_immune(i) && !type_in_tag(&l.id, "minecraft:immune_to_freezing")
    }

    /// `LivingEntity.isWearingFreezeImmuneWearables`.
    pub(crate) fn wears_freeze_immune(&self, i: usize) -> bool {
        [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::Body].into_iter().any(|slot| {
            let worn = self.living(i).item(slot).and_then(|st| self.p.data.item(&st.item));
            worn.is_some_and(|it| it.has_tag("minecraft:freeze_immune_wearables"))
        })
    }

    /// `freezeForTicks(1)`.
    pub(crate) fn freeze_for_a_tick(&mut self, i: usize) {
        if self.can_freeze(i) {
            let l = self.living_mut(i);
            l.ticks_frozen = (l.ticks_frozen + 1).min(140);
        }
    }

    /// `pushEntities`, and `ArmorStand.pushEntities`, which only nudges rideable minecarts.
    fn push_living_entities(&mut self, i: usize) {
        let b = self.entities[i].aabb();
        if self.living(i).armor_stand.is_some() {
            let found = self.entities_in(
                &b,
                |e| matches!(&e.kind, EntityKind::Minecart(c) if c.kind == crate::minecart::CartKind::Minecart),
            );
            for j in found {
                if j == i {
                    continue;
                }
                let (a, c) = (self.entities[i].pos, self.entities[j].pos);
                let d = (a[0] - c[0]).powi(2) + (a[1] - c[1]).powi(2) + (a[2] - c[2]).powi(2);
                if d <= 0.2 {
                    self.entity_pushed_by(j, i);
                }
            }
            return;
        }
        let found: Vec<usize> = self.entities_in(&b, |e| self.pushable(e)).into_iter().filter(|&j| j != i && self.teams_push(i, j)).collect();
        if found.is_empty() {
            return;
        }
        let max =
            self.game_rule("max_entity_cramming").and_then(|v| v.parse::<i32>().ok()).unwrap_or(24);
        if max > 0 && found.len() as i32 > max - 1 {
            // `random.nextInt(4) == 0`.
            let roll = self.entities[i].random.next_int(4);
            let p = self.entities[i].block_pos();
            self.chance(p, "whether a crammed entity is hurt this tick is drawn by chance");
            if roll == 0 {
                let count = found.iter().filter(|&&j| self.entities[j].vehicle.is_none()).count() as i32;
                if count > max - 1 {
                    self.living_hurt(i, &DamageSource::of("minecraft:cramming"), 6.0);
                }
            }
        }
        for j in found {
            if !self.entities[i].alive {
                return;
            }
            // `doPush`: the type's own, then `entity.push(this)`.
            if self.is_mob(i) {
                let kind = self.mob_kind(i);
                if !kind.pushes(self, j) {
                    continue;
                }
                kind.do_push(self, i, j);
            }
            self.entity_pushed_by(j, i);
            if self.is_mob(i) && self.entities[j].alive {
                let kind = self.mob_kind(i);
                kind.after_do_push(self, i, j);
            }
        }
    }

    /// Whether a box meets entity `i`'s box.
    #[allow(dead_code)]
    pub(crate) fn touches(&self, i: usize, b: &crate::entity::Aabb) -> bool {
        intersects(&self.entities[i].aabb(), b)
    }
}

/// The default attribute modifiers an item gives in a slot (`ItemStack.forEachModifier`).
fn gear_modifiers(item: &str, slot: Slot) -> Vec<(String, String, f64, String)> {
    super::tables::GEAR
        .iter()
        .filter(|g| g.item == item)
        .flat_map(|g| g.modifiers.iter())
        .filter(|m| slot.in_group(m.4))
        .map(|m| (m.0.to_string(), m.1.to_string(), m.2, m.3.to_string()))
        .collect()
}

impl Sim {
    /// `ItemStack.forEachModifier(slot)`: the stack's `ATTRIBUTE_MODIFIERS` (its own, else its
    /// item's from the game data) that apply in `slot`, as (attribute, modifier id, amount,
    /// operation). Game data dumped before items carried their components falls back to the
    /// gear table.
    pub(crate) fn item_modifiers(&self, st: &Stack, slot: Slot) -> Vec<(String, String, f64, String)> {
        let Some(v) = self.item_component(st, "minecraft:attribute_modifiers") else {
            let dumped = self.p.data.item("minecraft:shield").is_some_and(|i| !i.components.is_empty());
            let removed = st.components.as_deref().is_some_and(|c| c.contains("\"!minecraft:attribute_modifiers\""));
            return if dumped || removed { Vec::new() } else { gear_modifiers(&st.item, slot) };
        };
        let list = v.as_array().or_else(|| v.get("modifiers").and_then(Value::as_array)).cloned().unwrap_or_default();
        list.iter()
            .filter(|m| slot.in_group(m.get("slot").and_then(Value::as_str).unwrap_or("any")))
            .filter_map(|m| {
                Some((
                    m.get("type")?.as_str()?.to_string(),
                    m.get("id")?.as_str()?.to_string(),
                    m.get("amount")?.as_f64()?,
                    m.get("operation")?.as_str()?.to_string(),
                ))
            })
            .collect()
    }

    /// `ItemAttributeModifiers.compute(attribute, base, slot)`, as `Mob.getApproximateAttributeWith`
    /// uses it: each of the stack's modifiers to `attr` in `slot` in turn.
    pub(crate) fn item_attribute_with(&self, st: &Stack, attr: &str, base: f64, slot: Slot) -> f64 {
        let mut value = base;
        for (a, _, amount, op) in self.item_modifiers(st, slot) {
            if a != attr {
                continue;
            }
            value += match op.as_str() {
                "add_multiplied_base" => amount * base,
                "add_multiplied_total" => amount * value,
                _ => amount,
            };
        }
        value
    }
}

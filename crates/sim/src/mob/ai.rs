//! What `Mob` adds to `LivingEntity`'s tick, as hooks `living/` calls: `Mob.tick`,
//! `Mob.baseTick` (ambient sounds), `Mob.aiStep` (with `Monster`, `AgeableMob` and `Animal`
//! around it), `Mob.serverAiStep`, `Mob.checkDespawn`, `tickHeadTurn`, hurting; and the helpers
//! goals use: navigation, `doHurtTarget`, `isWithinMeleeAttackRange`, walk target values.

use super::util::{cos, dist_sqr, sin};
use crate::Sim;
use crate::entity::{Aabb, EntityKind, intersects};
use crate::living::DamageSource;
use crate::path::{Navigation, PathMob};
use crate::random::LegacyRandom;
use rdk_core::Pos;

/// The types `EntityType.Builder.notInPeaceful` marks, which `checkDespawn` discards on
/// peaceful (`EntityTypes`).
const NOT_IN_PEACEFUL: &[&str] = &[
    "blaze",
    "bogged",
    "breeze",
    "cave_spider",
    "creaking",
    "creeper",
    "drowned",
    "elder_guardian",
    "enderman",
    "endermite",
    "evoker",
    "frostbite",
    "ghast",
    "giant",
    "guardian",
    "hoglin",
    "husk",
    "illusioner",
    "magma_cube",
    "parched",
    "phantom",
    "piglin_brute",
    "pillager",
    "ravager",
    "silverfish",
    "skeleton",
    "slime",
    "spider",
    "stray",
    "vex",
    "vindicator",
    "warden",
    "witch",
    "wither",
    "wither_skeleton",
    "zoglin",
    "zombie",
    "zombie_villager",
    "zombified_piglin",
];

/// Whether `EntityType.Builder.notInPeaceful` marks the type.
pub(crate) fn not_in_peaceful(id: &str) -> bool {
    NOT_IN_PEACEFUL.contains(&id.trim_start_matches("minecraft:"))
}

impl Sim {
    /// The [`PathMob`] the path finder sees for mob `i`.
    pub fn path_mob(&self, i: usize) -> PathMob {
        let e = &self.entities[i];
        let (w, h) = e.size();
        let mut pm = PathMob::new(e.pos, w, h);
        pm.on_ground = e.on_ground;
        pm.in_water = self.is_in_water(i);
        pm.in_lava = e.in_lava > 0.0;
        pm.passenger = e.vehicle.is_some();
        pm.max_up_step = self.max_up_step(i);
        pm.max_fall_distance = self.mob_max_fall_distance(i);
        let l = self.living(i);
        // `LivingEntity.getSpeed`: what the move control last set, not the attribute.
        pm.speed = l.speed;
        pm.follow_range = l.attributes.value("minecraft:follow_range");
        pm.follow_range_base = l.attributes.base("minecraft:follow_range");
        pm.walks_on_powder_snow = self.walks_on_powder_snow(i);
        pm.fall_distance = e.fall_distance;
        if let Some(m) = l.mob.as_deref() {
            pm.malus = m.malus;
            pm.home_pos = m.home;
            pm.home_radius = m.home_radius;
            pm.stable_in_water = m.kind.stable_destination_in_water(self, i);
            pm.stable_in_lava = m.kind.stable_destination_in_lava();
            pm.stands_on_lava = m.kind.stands_on_lava();
            pm.water_free_while_pathing = m.kind.water_free_while_pathing(self, i);
            pm.creaking_home = m.kind.path_home(self, i);
            // `Mob.getPathfindingMalus`: the malus of the vehicle it steers, if that one's
            // passengers inherit it.
            if let Some(v) = self.mob_steered_vehicle(i)
                && self.mob_kind(v).passengers_inherit_malus()
            {
                pm.malus = self.mob(v).malus;
            }
        }
        pm
    }

    /// `Mob.getMaxFallDistance`.
    fn mob_max_fall_distance(&self, i: usize) -> i32 {
        if let Some(d) = self.mob_kind(i).max_fall_distance(self, i) {
            return d;
        }
        if self.mob_target(i).is_none() {
            return 3;
        }
        let l = self.living(i);
        let mut sacrifice = (l.health - l.max_health() * 0.33) as i32;
        sacrifice -= (3 - self.difficulty_id()) * 4;
        if sacrifice < 0 {
            sacrifice = 0;
        }
        (sacrifice as f32 + 3.0).floor() as i32
    }

    /// Runs `f` with mob `i`'s navigation, its [`PathMob`] and its own generator, then puts them
    /// back.
    pub fn with_nav<R>(
        &mut self,
        i: usize,
        f: impl FnOnce(&Sim, &mut Navigation, &mut PathMob, &mut LegacyRandom) -> R,
    ) -> R {
        let mut nav = self.mob_mut(i).nav.take().expect("mob has no navigation");
        let mut pm = self.path_mob(i);
        let mut random = self.entities[i].random.clone();
        let r = f(self, &mut nav, &mut pm, &mut random);
        self.entities[i].random = random;
        self.mob_mut(i).nav = Some(nav);
        r
    }

    /// `getNavigation().isDone()`.
    pub fn mob_nav_done(&self, i: usize) -> bool {
        let i = self.mob_steered(i);
        self.mob(i).nav.as_ref().is_none_or(|n| n.is_done())
    }

    /// `getNavigation().stop()`.
    pub fn mob_nav_stop(&mut self, i: usize) {
        let i = self.mob_steered(i);
        if let Some(n) = self.mob_mut(i).nav.as_mut() {
            n.stop();
        }
    }

    /// `getNavigation().moveTo(x, y, z, speed)`.
    pub fn mob_move_to(&mut self, i: usize, at: [f64; 3], speed: f64) -> bool {
        let i = self.mob_steered(i);
        self.with_nav(i, |sim, nav, pm, r| nav.move_to(sim, pm, r, at, 1, speed))
    }

    /// `getNavigation().moveTo(entity, speed)`.
    pub fn mob_move_to_entity(&mut self, i: usize, j: usize, speed: f64) -> bool {
        let i = self.mob_steered(i);
        let target = self.entities[j].block_pos();
        self.with_nav(i, |sim, nav, pm, r| nav.move_to_entity(sim, pm, r, target, speed))
    }

    /// `getWalkTargetValue` of mob `i`.
    pub fn walk_target_value(&self, i: usize, pos: Pos) -> f32 {
        self.mob_kind(i).walk_target_value(self, i, pos)
    }

    /// `getWalkTargetValue` by class: `Animal` likes grass, `Monster` the dark, and any other
    /// `PathfinderMob` has no preference.
    pub fn default_walk_target_value(&self, i: usize, pos: Pos) -> f32 {
        if self.entity_is_class(i, "Animal") {
            let below = self.get(pos.below());
            return if self.id_is(below, "minecraft:grass_block") {
                10.0
            } else {
                self.pathfinding_cost_from_light(pos)
            };
        }
        if self.entity_is_class(i, "Monster") {
            return -self.pathfinding_cost_from_light(pos);
        }
        0.0
    }

    /// `LevelReader.getLightLevelDependentMagicValue`: the curve lies between the dimension's
    /// ambient light and 1.
    pub fn light_magic_value(&self, pos: Pos) -> f32 {
        let br = if pos.x >= -30000000 && pos.z >= -30000000 && pos.x < 30000000 && pos.z < 30000000 {
            self.raw_brightness(pos, self.sky_darken())
        } else {
            15
        };
        let v = br as f32 / 15.0;
        let curved = v / (4.0 - 3.0 * v);
        curved + self.dimension_type().ambient_light * (1.0 - curved)
    }

    /// `LevelReader.getPathfindingCostFromLightLevels`.
    pub fn pathfinding_cost_from_light(&self, pos: Pos) -> f32 {
        self.light_magic_value(pos) - 0.5
    }

    /// `Entity.getLightLevelDependentMagicValue`: at the eyes.
    pub fn entity_light_magic_value(&self, i: usize) -> f32 {
        if self.is_mob(i)
            && let Some(v) = self.mob_kind(i).light_value()
        {
            return v;
        }
        let e = &self.entities[i];
        let p = crate::path::containing(e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]);
        if self.has_chunk_at(e.block_pos()) { self.light_magic_value(p) } else { 0.0 }
    }

    /// `isInLiquid`.
    pub(crate) fn in_liquid(&self, i: usize) -> bool {
        self.is_in_water(i) || self.entities[i].in_lava > 0.0
    }

    /// `Mob.tick` before `LivingEntity.tick`: the type's own start.
    pub(crate) fn mob_tick_pre(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        kind.tick_pre(self, i);
    }

    /// `Mob.tick` after `LivingEntity.tick`: every fifth tick, the goal flags a controlling
    /// passenger or a boat takes away (`updateControlFlags`); then the type's own.
    pub(crate) fn mob_tick_post(&mut self, i: usize) {
        if self.entities[i].ticks.is_multiple_of(5) {
            let no_controller = self.mob_controller(i).is_none();
            let in_boat = self.entities[i]
                .vehicle
                .and_then(|u| self.index_of(u))
                .is_some_and(|v| matches!(self.entities[v].kind, EntityKind::Boat(_)));
            let g = &mut self.mob_mut(i).goals;
            g.set_control_flag(super::Flags::MOVE, no_controller);
            g.set_control_flag(super::Flags::JUMP, no_controller && !in_boat);
            g.set_control_flag(super::Flags::LOOK, no_controller);
        }
        self.mob_mut(i).override_look_control = false;
        if self.entities[i].alive && self.is_living(i) {
            let kind = self.mob_kind(i);
            kind.tick_post(self, i);
        }
    }

    /// `Mob.baseTick`'s ambient sound: each tick a chance growing with the time since the last.
    pub(crate) fn mob_base_tick(&mut self, i: usize) {
        if !self.is_alive(i) {
            return;
        }
        let t = self.mob(i).ambient_sound_time;
        self.mob_mut(i).ambient_sound_time += 1;
        // RANDOM: `this.random.nextInt(1000) < this.ambientSoundTime++`.
        if self.entities[i].random.next_int(1000) < t {
            self.mob_reset_ambient_sound_time(i);
            // `playAmbientSound`: `makeSound` draws the pitch only for a sound that is not null.
            let kind = self.mob_kind(i);
            kind.play_ambient_sound(self, i);
        }
    }

    /// `resetAmbientSoundTime`, which `playHurtSound` also does.
    pub(crate) fn mob_reset_ambient_sound_time(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        let interval = kind.ambient_sound_interval(self, i);
        self.mob_mut(i).ambient_sound_time = -interval;
    }

    /// `Monster.aiStep`'s `updateNoActionTime` (a raider has its own) and the type's own start,
    /// before `LivingEntity.aiStep`.
    pub(crate) fn mob_ai_step_pre(&mut self, i: usize) {
        if self.entity_is_class(i, "Monster")
            && !self.entity_is_class(i, "Raider")
            && self.entity_light_magic_value(i) > 0.5
        {
            self.living_mut(i).no_action_time += 2;
        }
        let kind = self.mob_kind(i);
        kind.ai_step_pre(self, i);
    }

    /// `Mob.aiStep` after `LivingEntity.aiStep` (burning in daylight, picking up loot), then
    /// `AgeableMob.aiStep` and `Animal.aiStep`, then the type's own.
    pub(crate) fn mob_ai_step_post(&mut self, i: usize) {
        if self.entity_type_is(i, "minecraft:burn_in_daylight") {
            self.mob_burn_undead(i);
            if !self.entities[i].alive {
                return;
            }
        }
        if self.mob_kind(i).can_pick_up_loot(self, i)
            && self.is_alive(i)
            && !self.living(i).dead
            && self.rule_on("mob_griefing", true)
        {
            // `getPickupReach`.
            let reach = self.mob_kind(i).pickup_reach();
            let area = super::sensing::inflate(&self.entities[i].aabb(), reach[0], reach[1], reach[2]);
            let items = self.items_in(&area);
            let uids: Vec<u64> = items.iter().map(|&j| self.entities[j].uid).collect();
            for uid in uids {
                // `!isRemoved() && !getItem().isEmpty() && !hasPickUpDelay() && wantsToPickUp(...)`.
                let Some(j) = self.index_of(uid) else { continue };
                let EntityKind::Item { stack, pickup_delay, .. } = &self.entities[j].kind else { continue };
                if !self.entities[j].alive || stack.count == 0 || *pickup_delay > 0 {
                    continue;
                }
                let stack = stack.clone();
                let kind = self.mob_kind(i);
                if kind.wants_to_pick_up(self, i, &stack) {
                    kind.pick_up_item(self, i, j);
                }
            }
        }
        if self.mob(i).ageable {
            self.ageable_ai_step(i);
        }
        if self.entity_is_class(i, "Animal") {
            self.animal_ai_step(i);
        }
        if self.entities[i].alive && self.is_living(i) {
            let kind = self.mob_kind(i);
            kind.ai_step_post(self, i);
        }
    }

    /// `Mob.burnUndead` and `isSunBurnTick`.
    fn mob_burn_undead(&mut self, i: usize) {
        if !self.is_alive(i) {
            return;
        }
        let pos = self.entities[i].block_pos();
        if !self.monsters_burn(pos) {
            return;
        }
        let br = self.entity_light_magic_value(i);
        if br <= 0.5 {
            return;
        }
        // RANDOM: `this.random.nextFloat() * 30.0F < (br - 0.4F) * 2.0F`.
        let roll = self.entities[i].random.next_float() * 30.0 < (br - 0.4) * 2.0;
        let l = self.living(i);
        let wet = self.is_in_water_or_rain(i) || l.in_powder_snow || l.was_in_powder_snow;
        let e = &self.entities[i];
        let eye = crate::path::containing(e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]);
        if roll && !wet && self.can_see_sky(eye) {
            let slot = self.mob_kind(i).sun_protection_slot();
            if let Some(st) = self.living(i).item(slot) {
                if crate::mob::equipment::damageable(self, st) {
                    // RANDOM: `sunBlocker.hurtAndBreak(this.random.nextInt(2), this, slot)`.
                    let amount = self.entities[i].random.next_int(2);
                    self.mob_hurt_equipment(i, slot, amount);
                }
            } else {
                // `igniteForSeconds(8.0F)`.
                self.ignite(i, 160);
            }
        }
    }

    /// `Mob.serverAiStep`: sensing, the selectors (fully every other tick by id, else only the
    /// goals that update every tick), navigation, the type's step, and the controls.
    pub(crate) fn mob_server_ai_step(&mut self, i: usize) {
        self.count_entity(crate::meter::Work::MobThink, i);
        self.living_mut(i).no_action_time += 1;
        self.sensing_tick(i);
        let ticks = self.entities[i].ticks as i64;
        let id_based = ticks + self.entity_number(i) as i64;
        if id_based % 2 != 0 && ticks > 1 {
            self.tick_running_goals(i, super::Selector::Targets, false);
            self.tick_running_goals(i, super::Selector::Goals, false);
        } else {
            self.run_goal_selector(i, super::Selector::Targets);
            self.run_goal_selector(i, super::Selector::Goals);
        }
        if !self.entities[i].alive || !self.is_living(i) {
            return;
        }
        let kind = self.mob_kind(i);
        let wanted = if kind.nav_ticks(self, i) { self.with_nav(i, |sim, nav, pm, r| nav.tick(sim, pm, r)) } else { None };
        if let Some(w) = wanted {
            self.mob_set_wanted_position(i, [w.x, w.y, w.z], w.speed);
        }
        if self.entity_is_class(i, "Animal") && self.mob(i).age != 0 {
            self.mob_mut(i).in_love = 0;
        }
        let kind = self.mob_kind(i);
        kind.custom_server_ai_step(self, i);
        if !self.entities[i].alive || !self.is_living(i) {
            return;
        }
        self.move_control_tick(i);
        if !self.mob(i).override_look_control {
            self.look_control_tick(i);
        }
        self.jump_control_tick(i);
    }

    /// `Mob.tickHeadTurn`: the body rotation control, if the type has one working.
    pub(crate) fn mob_tick_head_turn(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        kind.body_tick(self, i);
    }

    /// `Mob.checkDespawn`: gone on peaceful if the type is not allowed there; else, with a player
    /// about, gone when far, and now and then when idle and not near.
    pub(crate) fn mob_check_despawn(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        if kind.check_despawn(self, i) {
            return;
        }
        let id = self.living(i).id.clone();
        if self.difficulty_id() == 0 && not_in_peaceful(&id) {
            self.remove_entity(i);
            return;
        }
        let persistent = self.mob(i).persistent || self.mob_requires_custom_persistence(i);
        let at = self.entities[i].pos;
        // `getNearestPlayer(this, -1.0)`: any player that is not a spectator.
        let Some(p) = self.nearest_player(at, -1.0, |s, j| !s.is_spectator(j)) else { return };
        let d = dist_sqr(self.entities[p].pos, at);
        let far = crate::natural_spawner::MobCategory::of(&id).despawn_distance();
        let kind = self.mob_kind(i);
        if !persistent && d > (far * far) as f64 && kind.removes_when_far_away(self, i, d) {
            self.remove_entity(i);
        }
        let near = 32 * 32;
        let idle = !persistent && self.living(i).no_action_time > 600 && {
            // RANDOM: `this.random.nextInt(800) == 0`.
            self.entities[i].random.next_int(800) == 0
        };
        if idle && d > near as f64 && kind.removes_when_far_away(self, i, d) {
            self.remove_entity(i);
        } else if d < near as f64 {
            self.living_mut(i).no_action_time = 0;
        }
    }

    /// `requiresCustomPersistence`: riding something, on a leash, or by the type's own.
    pub(crate) fn mob_requires_custom_persistence(&self, i: usize) -> bool {
        self.entities[i].vehicle.is_some()
            || self.mob(i).leash_holder.is_some()
            || self.mob_kind(i).requires_custom_persistence(self, i)
    }

    /// `hurtServer` of a mob or a player: by its type.
    pub(crate) fn mob_hurt(&mut self, i: usize, src: &DamageSource, amount: f32) -> bool {
        let kind = self.mob_kind(i);
        kind.hurt(self, i, src, amount)
    }

    /// What `actuallyHurt` does first for a mob: `Animal.resetLove`, then the type's own.
    pub(crate) fn mob_on_actually_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) {
        if self.entity_is_class(i, "Animal") {
            self.mob_mut(i).in_love = 0;
        }
        // A brain's `HurtBySensor` reads `getLastDamageSource().getEntity()`; the living entity
        // keeps only the last damage's type, so the brain keeps its entity.
        if let Some(b) = self.mob_mut(i).brain.as_mut() {
            b.last_damage_entity = src.causing;
        }
        let kind = self.mob_kind(i);
        kind.on_actually_hurt(self, i, src, damage);
    }

    /// What `actuallyHurt` does after `LivingEntity.actuallyHurt` for a mob: the type's own.
    pub(crate) fn mob_after_actually_hurt(&mut self, i: usize, src: &DamageSource, damage: f32) {
        let kind = self.mob_kind(i);
        kind.after_actually_hurt(self, i, src, damage);
    }

    /// `doHurtTarget`, as the mob's type overrides it.
    pub fn mob_do_hurt_target(&mut self, i: usize, j: usize) -> bool {
        let kind = self.mob_kind(i);
        kind.do_hurt_target(self, i, j)
    }

    /// `Mob.doHurtTarget`: the attack damage, changed by the weapon's enchantments, as the
    /// weapon's damage source; the extra knockback of `attack_knockback` and the weapon's
    /// enchantments along the mob's yaw; the post-attack enchantment effects; and the main
    /// hand's post-piercing ones whether it hit or not.
    pub fn mob_do_hurt_target_default(&mut self, i: usize, j: usize) -> bool {
        let mut dmg = self.living(i).attributes.value("minecraft:attack_damage") as f32;
        let weapon = self.living(i).item(crate::living::Slot::MainHand).cloned().filter(|s| s.count > 0);
        let src = self.weapon_damage_source(i, weapon.as_ref());
        if let Some(w) = &weapon {
            dmg = self.enchant_modify_damage(w, j, &src, dmg);
        }
        dmg += self.attack_damage_bonus(i, j, weapon.as_ref(), &src);
        let hurt = if self.is_living(j) { self.living_hurt(j, &src, dmg) } else { self.hurt_with(j, &src, dmg) };
        if hurt {
            // `causeExtraKnockback(target, getKnockback(target, source), ...)`.
            let base = self.living(i).attributes.value("minecraft:attack_knockback") as f32;
            let knockback = match &weapon {
                Some(w) => self.enchant_modify_knockback(w, j, &src, base),
                None => base,
            } / 2.0;
            if knockback > 0.0 && self.index_of(self.entities[j].uid).is_some() && self.is_living(j) {
                let y = self.living(i).y_rot * (std::f32::consts::PI / 180.0);
                self.living_knockback(j, knockback as f64, sin(y as f64) as f64, -cos(y as f64) as f64, &src, dmg, true);
                let v = &mut self.entities[i].vel;
                v[0] *= 0.6;
                v[2] *= 0.6;
            }
            self.weapon_hurt_enemy(i, j, weapon.as_ref());
            self.ench_post_attack_effects(j, &src);
            let target_uid = self.entities[j].uid;
            let ticks = self.entities[i].ticks;
            let m = self.mob_mut(i);
            m.last_hurt_mob = Some(target_uid);
            m.last_hurt_mob_timestamp = ticks;
            let kind = self.mob_kind(i);
            kind.play_attack_sound(self, i);
        }
        // `postPiercingAttack`.
        if self.entities[i].alive && self.is_living(i) {
            self.ench_post_piercing_attack(i);
        }
        hurt
    }

    /// `ItemStack.getDamageSource(attacker)`: the item's `damage_type`, the mace's smash when
    /// falling, else `player_attack` for a player and `mob_attack` for the rest.
    pub(crate) fn weapon_damage_source(&mut self, i: usize, weapon: Option<&crate::world::Stack>) -> DamageSource {
        let uid = self.entities[i].uid;
        let own = weapon.and_then(|w| w.components.as_deref()).and_then(|c| rdk_core::nbt::from_snbt(c).ok()).and_then(|c| {
            match rdk_core::nbt::path(&c, &["minecraft:damage_type"]) {
                Some(rdk_core::nbt::Nbt::String(t)) => Some(crate::enchant::intern(t)),
                _ => None,
            }
        });
        let kind = match own {
            Some(k) => k,
            None if weapon.is_some_and(|w| w.item == "minecraft:mace") && self.can_smash(i) => "minecraft:mace_smash",
            None if weapon.is_some_and(|w| super::melee::is_spear(&w.item)) => "minecraft:spear",
            None if self.is_player(i) => "minecraft:player_attack",
            None => "minecraft:mob_attack",
        };
        DamageSource { kind, direct: Some(uid), causing: Some(uid), at: None }
    }

    /// `getAttackBoundingBox(horizontalExpansion)`.
    pub fn mob_attack_box(&self, i: usize, expand: f64) -> Aabb {
        let b = self.mob_attack_box_default(i, expand);
        self.mob_kind(i).attack_bounding_box(self, i, b)
    }

    /// `Mob.getAttackBoundingBox(horizontalExpansion)`.
    pub fn mob_attack_box_default(&self, i: usize, expand: f64) -> Aabb {
        let own = self.entities[i].aabb();
        let b = match self.entities[i].vehicle.and_then(|v| self.index_of(v)) {
            Some(v) => {
                let m = self.entities[v].aabb();
                [own[0].min(m[0]), own[1], own[2].min(m[2]), own[3].max(m[3]), own[4], own[5].max(m[5])]
            }
            None => own,
        };
        super::sensing::inflate(&b, expand, 0.0, expand)
    }

    /// `Mob.isWithinMeleeAttackRange`: the reaches are those of the `ATTACK_RANGE` of the item
    /// in use or in the main hand (a spear's), else `DEFAULT_ATTACK_REACH`.
    pub fn mob_within_melee_range(&self, i: usize, j: usize) -> bool {
        let (min, max) = self.active_attack_range(i).unwrap_or((0.0, self.mob_kind(i).attack_reach()));
        // `LivingEntity.getHitbox`: one that rides is hit from its seat up.
        let mut hitbox = self.entities[j].aabb();
        if let Some(v) = self.entities[j].vehicle.and_then(|u| self.index_of(u)) {
            hitbox[1] = hitbox[1].max(self.passenger_riding_position(v, j)[1]);
        }
        intersects(&self.mob_attack_box(i, max), &hitbox)
            && (min <= 0.0 || !intersects(&self.mob_attack_box(i, min), &hitbox))
    }

    /// `PathfinderMob.isWithinHome(pos)`.
    pub fn mob_within_home(&self, i: usize, p: Pos) -> bool {
        let m = self.mob(i);
        if m.home_radius == -1 {
            return true;
        }
        let d = (m.home.x - p.x) as f64;
        let e = (m.home.y - p.y) as f64;
        let f = (m.home.z - p.z) as f64;
        d * d + e * e + f * f < (m.home_radius * m.home_radius) as f64
    }

    /// `Entity.getRandomX(spread)`, `getRandomY()` and `getRandomZ(spread)` in that order, from
    /// the entity's generator, as particle positions draw them.
    pub(crate) fn random_xyz(&mut self, i: usize, spread: f64) {
        let r = &mut self.entities[i].random;
        // RANDOM: `getRandomX(1.0)`, `getRandomY()`, `getRandomZ(1.0)`: one `nextDouble()` each.
        let _ = spread;
        r.next_double();
        r.next_double();
        r.next_double();
    }
}

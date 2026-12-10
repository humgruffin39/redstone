//! What the raiders share: `PatrollingMonster` (patrols, the patrol leader's banner),
//! `Raider` (its goals, which need a raid), `AbstractIllager`, and helpers the illagers, the
//! ravager and the witch use: `DifficultyInstance`, `Mob.populateDefaultEquipmentEnchantments`,
//! mob arrows (`ProjectileUtil.getMobArrow`) and crossbow shots (`CrossbowAttackMob`).
//!
//! Raids are not simulated: no raider ever has one (`hasActiveRaid` is false), so the goals that
//! need one never start, and what a raid would do is noted where the game would do it.

use crate::Sim;
use crate::entity::EntityKind;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::OpenDoorGoal;
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::{MobExt, SpawnReason};
use crate::projectile::Pickup;
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// The state every raider keeps (`PatrollingMonster` and `Raider`), with what each raider type
/// adds.
#[derive(Clone, Debug, Default)]
pub struct RaiderExt {
    /// `PatrollingMonster.patrolTarget`, `patrolLeader` and `patrolling`.
    pub patrol_target: Option<Pos>,
    pub patrol_leader: bool,
    pub patrolling: bool,
    /// `Raider.canJoinRaid`, `wave` and `IS_CELEBRATING`.
    pub can_join_raid: bool,
    pub wave: i32,
    pub celebrating: bool,
    /// `Pillager.IS_CHARGING_CROSSBOW`.
    pub charging_crossbow: bool,
    /// `Vindicator.isJohnny`.
    pub johnny: bool,
    /// `SpellcasterIllager.spellCastingTickCount` and `currentSpell` (`IllagerSpell` id).
    pub spell_ticks: i32,
    pub spell: i32,
    /// `Evoker.wololoTarget`, by entity id.
    pub wololo_target: Option<u64>,
    /// `Witch.usingTime` and `DATA_USING_ITEM`.
    pub using_time: i32,
    pub drinking: bool,
    /// `Ravager.attackTick`, `stunnedTick` and `roarTick`.
    pub attack_tick: i32,
    pub stunned_tick: i32,
    pub roar_tick: i32,
}

impl MobExt for RaiderExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A new raider's state.
pub(super) fn new_raider_ext() -> Option<Box<dyn MobExt>> {
    Some(Box::new(RaiderExt::default()))
}

impl Sim {
    /// The raider state of mob `i`, if it is a raider whose AI is copied.
    pub fn raider(&self, i: usize) -> Option<&RaiderExt> {
        self.mob_ext::<RaiderExt>(i)
    }

    /// The raider state of the mob with id `uid`.
    pub fn raider_by_id(&self, uid: u64) -> Option<&RaiderExt> {
        self.raider(self.index_of(uid)?)
    }

    /// The raider state of mob `i` to change.
    pub fn raider_mut(&mut self, i: usize) -> Option<&mut RaiderExt> {
        self.mob_ext_mut::<RaiderExt>(i)
    }

    /// `PatrollingMonster.setPatrolTarget`.
    pub fn raider_set_patrol_target(&mut self, i: usize, target: Pos) {
        if let Some(r) = self.raider_mut(i) {
            r.patrol_target = Some(target);
            r.patrolling = true;
        }
    }

    /// `PatrollingMonster.setPatrolLeader`.
    pub fn raider_set_patrol_leader(&mut self, i: usize, leader: bool) {
        if let Some(r) = self.raider_mut(i) {
            r.patrol_leader = leader;
            r.patrolling = true;
        }
    }

    /// `PatrollingMonster.findPatrolTarget`: somewhere up to 500 blocks off, from the mob's own
    /// generator.
    pub fn raider_find_patrol_target(&mut self, i: usize) {
        let r = &mut self.entities[i].random;
        // RANDOM: `-500 + this.random.nextInt(1000)` for x, then for z.
        let dx = -500 + r.next_int(1000);
        let dz = -500 + r.next_int(1000);
        let p = self.entities[i].block_pos();
        self.raider_set_patrol_target(i, Pos::new(p.x + dx, p.y, p.z + dz));
    }
}

/// `level.getCurrentDifficultyAt(pos).getEffectiveDifficulty()`. The simulator keeps no chunk
/// inhabited time, so the local part from it is 0; the moon's brightness counts by the phase of
/// the overworld clock (`MOON_BRIGHTNESS_PER_PHASE`).
pub(super) fn effective_difficulty(sim: &mut Sim, pos: Pos) -> f32 {
    let base = sim.difficulty_id();
    if base == 0 {
        return 0.0;
    }
    let total = sim.game_time() as i64;
    let phase = (sim.clock() / 24000).rem_euclid(8) as usize;
    let moon = [1.0f32, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75][phase];
    let mut scale = 0.75f32;
    let global = ((total as f32 + -72000.0) / 1440000.0).clamp(0.0, 1.0) * 0.25;
    scale += global;
    let mut local = 0.0f32;
    // `Mth.clamp(localGameTime / 3600000.0F, 0, 1)`: no inhabited time here.
    local += (moon * 0.25).clamp(0.0, global);
    if base == 1 {
        local *= 0.5;
    }
    scale += local;
    if total > 72000 {
        sim.note(pos, "local difficulty counts no chunk inhabited time, which the simulator does not keep");
    }
    base as f32 * scale
}

/// `DifficultyInstance.getSpecialMultiplier`.
pub(super) fn special_multiplier(effective: f32) -> f32 {
    if effective < 2.0 {
        0.0
    } else if effective > 4.0 {
        1.0
    } else {
        (effective - 2.0) / 2.0
    }
}

/// `Mob.enchantSpawnedEquipment(level, slot, random, chance, difficulty)`: a draw for an item in
/// the slot; enchanting it (`MOB_SPAWN_EQUIPMENT`) is noted.
fn enchant_spawned_equipment(sim: &mut Sim, i: usize, slot: Slot, chance: f32, special: f32) {
    if sim.living(i).item(slot).is_none() {
        return;
    }
    // RANDOM: `random.nextFloat() < chance * difficulty.getSpecialMultiplier()`, on
    // `level.getRandom()`.
    if sim.random.next_float() < chance * special {
        let p = sim.entities[i].block_pos();
        sim.note(p, "enchanting a spawned mob's equipment is not copied; the game would draw on from here");
    }
}

/// `Mob.populateDefaultEquipmentEnchantments`: the weapon (`enchantSpawnedWeapon`, with the
/// type's own extra), then each armor slot, feet first.
pub(super) fn populate_default_equipment_enchantments(sim: &mut Sim, i: usize, pillager: bool) {
    let p = sim.entities[i].block_pos();
    let special = special_multiplier(effective_difficulty(sim, p));
    enchant_spawned_equipment(sim, i, Slot::MainHand, 0.25, special);
    if pillager {
        // `Pillager.enchantSpawnedWeapon`.
        // RANDOM: `random.nextInt(300) == 0`, on `level.getRandom()`.
        if sim.random.next_int(300) == 0 && sim.living(i).item(Slot::MainHand).is_some_and(|s| s.item == "minecraft:crossbow")
        {
            sim.note(p, "a pillager's crossbow enchanted at spawn (`PILLAGER_SPAWN_CROSSBOW`) is not copied");
        }
    }
    for slot in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head] {
        enchant_spawned_equipment(sim, i, slot, 0.5, special);
    }
}

/// `Raid.getOminousBannerInstance`: a white banner with the ominous patterns and name.
pub(super) fn ominous_banner(sim: &Sim) -> Stack {
    let mut st = sim.stack_of("minecraft:white_banner");
    // `Raid.getOminousBannerTemplate`, written out by hand: its patterns, its name, the uncommon
    // rarity and the hidden pattern tooltip.
    st.components = Some(
        "{\"minecraft:banner_patterns\":[{color:\"cyan\",pattern:\"minecraft:rhombus\"},{color:\"light_gray\",pattern:\"minecraft:stripe_bottom\"},{color:\"gray\",pattern:\"minecraft:stripe_center\"},{color:\"light_gray\",pattern:\"minecraft:border\"},{color:\"black\",pattern:\"minecraft:stripe_middle\"},{color:\"light_gray\",pattern:\"minecraft:half_horizontal\"},{color:\"light_gray\",pattern:\"minecraft:circle\"},{color:\"black\",pattern:\"minecraft:border\"}],\"minecraft:item_name\":{translate:\"block.minecraft.ominous_banner\"},\"minecraft:rarity\":\"uncommon\",\"minecraft:tooltip_display\":{hidden_components:[\"minecraft:banner_patterns\"]}}"
            .to_string(),
    );
    st
}

/// `Raider.finalizeSpawn` and `PatrollingMonster.finalizeSpawn`, then `Mob`'s: whether it may
/// join a raid, a chance to lead a patrol (with the ominous banner), and `PATROL` spawns patrol.
pub(super) fn raider_finalize_spawn(sim: &mut Sim, i: usize, reason: SpawnReason, can_be_leader: bool) {
    let witch = sim.living(i).id == "minecraft:witch";
    let can_join = !witch || reason != SpawnReason::Natural;
    if let Some(r) = sim.raider_mut(i) {
        r.can_join_raid = can_join;
    }
    // RANDOM: `level.getRandom().nextFloat() < 0.06F`, unless spawned by a patrol, an event or a
    // structure; `canBeLeader` is asked after the draw.
    if !matches!(reason, SpawnReason::Patrol | SpawnReason::Event | SpawnReason::Structure)
        && sim.random.next_float() < 0.06
        && can_be_leader
        && let Some(r) = sim.raider_mut(i)
    {
        r.patrol_leader = true;
    }
    if sim.raider(i).is_some_and(|r| r.patrol_leader) {
        let banner = ominous_banner(sim);
        sim.living_mut(i).equipment[Slot::Head as usize] = Some(banner);
        sim.mob_mut(i).drop_chances[Slot::Head as usize] = 2.0;
    }
    if reason == SpawnReason::Patrol
        && let Some(r) = sim.raider_mut(i)
    {
        r.patrolling = true;
    }
    sim.mob_finalize_spawn(i, reason);
}

/// `Raider.updateNoActionTime` replaces `Monster`'s: two more ticks every tick, light or not.
/// `Monster`'s has already counted two in bright light.
pub(super) fn raider_no_action_time(sim: &mut Sim, i: usize) {
    if !(sim.entity_light_magic_value(i) > 0.5) {
        sim.living_mut(i).no_action_time += 2;
    }
}

/// `PatrollingMonster.removeWhenFarAway` (and `Raider`'s, which with no raid is the same).
pub(super) fn raider_removes_when_far_away(sim: &Sim, i: usize, dist_sqr: f64) -> bool {
    !sim.raider(i).is_some_and(|r| r.patrolling) || dist_sqr > 16384.0
}

/// `Mob.dropCustomDeathLoot` for the slots whose drop chance is over 1 (`isPreserved`): the
/// simulator's kills are never a player's, and only those drop then.
pub(super) fn drop_preserved_equipment(sim: &mut Sim, i: usize) {
    for slot in Slot::ALL {
        let chance = sim.mob(i).drop_chances[slot as usize];
        if chance <= 1.0 || sim.living(i).item(slot).is_none() {
            continue;
        }
        // RANDOM: `this.random.nextFloat() < dropChance`.
        if sim.entities[i].random.next_float() < chance {
            let Some(st) = sim.living_mut(i).equipment[slot as usize].take() else { continue };
            let at = sim.entities[i].pos;
            sim.spawn_item(at, st, 10);
        }
    }
}

/// `Enemy`: monsters and the other hostile types the game marks so.
pub(crate) fn is_enemy(sim: &Sim, j: usize) -> bool {
    ["Monster", "Slime", "MagmaCube", "Ghast", "Phantom", "Shulker", "Hoglin", "EnderDragon"]
        .iter()
        .any(|c| sim.entity_is_class(j, c))
}

/// `RangedAttackMob.rangedAttackUncertainty`: `14 - difficulty * 4`.
pub(super) fn ranged_uncertainty(sim: &Sim) -> f32 {
    (14 - sim.difficulty_id() * 4) as f32
}

/// `new Arrow(level, mob, arrow, weapon)` (`ArrowItem.createArrow`): an arrow at the mob's eyes
/// less 0.1 that nobody may pick up. The simulator's arrows keep no owner.
pub(super) fn mob_arrow(sim: &mut Sim, i: usize) -> usize {
    let p = sim.entities[i].pos;
    let at = [p[0], sim.eye_y(i) - 0.1f32 as f64, p[2]];
    let stack = sim.stack_of("minecraft:arrow");
    let kind = EntityKind::Arrow {
        spectral: false,
        trident: None,
        stack,
        in_ground: false,
        in_ground_time: 0,
        life: 0,
        shake: 0,
        pickup: Pickup::Disallowed,
        last_state: None,
    };
    let j = sim.add_entity(kind, at, [0.0; 3]);
    // OWNER: `this.setOwner(mob)`; the arrow's owner is mob `i`.
    let bp = sim.entities[i].block_pos();
    sim.note(bp, "a mob's arrow keeps no owner and no base damage of its own in the simulator");
    j
}

/// `AbstractArrow.setBaseDamageFromMob(power)`: drawn from the arrow's own generator.
pub(super) fn arrow_damage_from_mob(sim: &mut Sim, arrow: usize, power: f32) -> f64 {
    let d = sim.difficulty_id() as f64;
    // RANDOM: `this.random.triangle(difficulty.getId() * 0.11, 0.57425)` on the arrow.
    power as f64 * 2.0 + sim.entities[arrow].random.triangle(d * 0.11, 0.57425)
}

/// `CrossbowAttackMob.performCrossbowAttack(body, power)` with `CrossbowItem.performShooting`:
/// the charged arrow flies at the target (one projectile, no multishot, so no spread angle), and
/// the crossbow is emptied. The shot's sound pitch draws nothing for the first projectile.
pub(super) fn perform_crossbow_attack(sim: &mut Sim, i: usize, power: f32) {
    let hand = sim.mob_weapon_hand(i, "minecraft:crossbow");
    let Some(mut weapon) = sim.living(i).item(hand).cloned().filter(|s| s.item == "minecraft:crossbow") else {
        return;
    };
    if !crate::mob::using::crossbow_charged(&weapon) {
        return;
    }
    crate::mob::using::set_crossbow_charged(&mut weapon, false);
    sim.living_mut(i).equipment[hand as usize] = Some(weapon);
    let target = sim.mob_target(i);
    let arrow = mob_arrow(sim, i);
    let uncertainty = ranged_uncertainty(sim);
    let dir = match target {
        Some(t) => {
            // `shootProjectile` with a target: toward a third of its height, aimed up by a fifth
            // of the distance across.
            let (a, b) = (sim.entities[t].pos, sim.entities[i].pos);
            let xd = a[0] - b[0];
            let zd = a[2] - b[2];
            let dist = (xd * xd + zd * zd).sqrt();
            let h = sim.entities[t].size().1 as f64;
            let yd = a[1] + h * 0.3333333333333333 - sim.entities[arrow].pos[1] + dist * 0.2f32 as f64;
            // `getProjectileShotVector` with angle 0: the direction, normalized in floats.
            let v = [xd as f32, yd as f32, zd as f32];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [(v[0] / len) as f64, (v[1] / len) as f64, (v[2] / len) as f64]
        }
        None => {
            let l = sim.living(i);
            crate::mob::kinds::raider::view_vector(l.x_rot, l.y_rot)
        }
    };
    sim.shoot(arrow, dir, power, uncertainty);
    let p = sim.entities[i].block_pos();
    sim.note(p, "a mob's crossbow wears down as it shoots, which the simulator does not copy");
    // `onCrossbowAttackPerformed`: a pillager's resets `noActionTime`.
    sim.living_mut(i).no_action_time = 0;
}

/// `Entity.calculateViewVector(xRot, yRot)`.
pub(super) fn view_vector(x_rot: f32, y_rot: f32) -> [f64; 3] {
    let xr = x_rot * (std::f32::consts::PI / 180.0);
    let yr = -y_rot * (std::f32::consts::PI / 180.0);
    let ycos = yr.cos();
    let ysin = yr.sin();
    let xcos = xr.cos();
    let xsin = xr.sin();
    [(ysin * xcos) as f64, (-xsin) as f64, (ycos * xcos) as f64]
}

/// `PatrollingMonster.LongDistancePatrolGoal`: a patrolling mob with a patrol target walks there
/// ten blocks at a time, swerving, its leader picking new targets for the patrol.
#[derive(Clone, Debug)]
pub struct LongDistancePatrolGoal {
    pub speed_modifier: f64,
    pub leader_speed_modifier: f64,
    /// `cooldownUntil`, a game time.
    pub cooldown_until: i64,
}

impl LongDistancePatrolGoal {
    pub fn new(speed_modifier: f64, leader_speed_modifier: f64) -> LongDistancePatrolGoal {
        LongDistancePatrolGoal { speed_modifier, leader_speed_modifier, cooldown_until: -1 }
    }

    /// `findPatrolCompanions`: the patrolling monsters within 16 that may join, other than it.
    fn companions(sim: &Sim, me: usize) -> Vec<usize> {
        let area = inflate(&sim.entities[me].aabb(), 16.0, 16.0, 16.0);
        let mut found = sim.living_in(&area, EntityFilter::Class("PatrollingMonster"));
        // `canJoinPatrol`: a raider only without an active raid, which is always.
        found.retain(|&j| j != me);
        found
    }

    /// `moveRandomly`.
    fn move_randomly(&self, sim: &mut Sim, me: usize) -> bool {
        let r = &mut sim.entities[me].random;
        // RANDOM: `-8 + random.nextInt(16)` for x, then for z.
        let dx = -8 + r.next_int(16);
        let dz = -8 + r.next_int(16);
        let p = sim.entities[me].block_pos();
        let to = motion_blocking_no_leaves(sim, Pos::new(p.x + dx, p.y, p.z + dz));
        sim.mob_move_to(me, [to.x as f64, to.y as f64, to.z as f64], self.speed_modifier)
    }
}

impl Goal for LongDistancePatrolGoal {
    goal_basics!("LongDistancePatrolGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let cooling = (sim.game_time() as i64) < self.cooldown_until;
        let Some(r) = sim.raider(me) else { return false };
        r.patrolling
            && sim.mob(me).target.is_none()
            && !sim.mob_has_controlling_passenger(me)
            && r.patrol_target.is_some()
            && !cooling
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(r) = sim.raider(me).cloned() else { return };
        let leader = r.patrol_leader;
        if !sim.mob_nav_done(me) {
            return;
        }
        let companions = LongDistancePatrolGoal::companions(sim, me);
        let Some(target) = r.patrol_target else { return };
        let pos = sim.entities[me].pos;
        let center = [target.x as f64 + 0.5, target.y as f64 + 0.5, target.z as f64 + 0.5];
        let close = crate::mob::util::dist_sqr(center, pos) < 100.0;
        if r.patrolling && companions.is_empty() {
            if let Some(r) = sim.raider_mut(me) {
                r.patrolling = false;
            }
        } else if leader && close {
            sim.raider_find_patrol_target(me);
        } else {
            let t = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
            // `distance.yRot(90).scale(0.4).add(target)`: `Vec3.yRot` turns in floats.
            let d = [pos[0] - t[0], pos[1] - t[1], pos[2] - t[2]];
            let (c, s) = ((90.0f32).cos() as f64, (90.0f32).sin() as f64);
            let rot = [d[0] * c + d[2] * s, d[1], d[2] * c - d[0] * s];
            let lt = [rot[0] * 0.4 + t[0], rot[1] * 0.4 + t[1], rot[2] * 0.4 + t[2]];
            let v = [lt[0] - pos[0], lt[1] - pos[1], lt[2] - pos[2]];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let n = if len < 1.0e-5 { [0.0; 3] } else { [v[0] / len, v[1] / len, v[2] / len] };
            let mt = [n[0] * 10.0 + pos[0], n[1] * 10.0 + pos[1], n[2] * 10.0 + pos[2]];
            let path_target = motion_blocking_no_leaves(sim, crate::path::containing(mt[0], mt[1], mt[2]));
            let speed = if leader { self.leader_speed_modifier } else { self.speed_modifier };
            let at = [path_target.x as f64, path_target.y as f64, path_target.z as f64];
            if !sim.mob_move_to(me, at, speed) {
                self.move_randomly(sim, me);
                self.cooldown_until = sim.game_time() as i64 + 200;
            } else if leader {
                for c in companions {
                    sim.raider_set_patrol_target(c, path_target);
                }
            }
        }
    }
}

/// `Raider.HoldGroundAttackGoal`: a patrolling illager with a target it is not yet fighting
/// stands its ground, shouting to the raiders near; once the target comes within
/// `hostileRadius` it turns aggressive.
#[derive(Clone, Debug)]
pub struct HoldGroundAttackGoal {
    pub hostile_radius_sqr: f32,
}

impl HoldGroundAttackGoal {
    pub fn new(hostile_radius: f32) -> HoldGroundAttackGoal {
        HoldGroundAttackGoal { hostile_radius_sqr: hostile_radius * hostile_radius }
    }

    /// `shoutTargeting`: the raiders within 8.
    fn nearby_raiders(sim: &mut Sim, me: usize) -> Vec<usize> {
        let t = Targeting::non_combat().range(8.0).ignore_line_of_sight().ignore_invisibility_testing();
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        sim.nearby_targeted(EntityFilter::Class("Raider"), &t, me, &area)
    }
}

impl Goal for HoldGroundAttackGoal {
    goal_basics!("HoldGroundAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let by_player = sim.living(me).last_hurt_by_mob.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_player(j));
        sim.raider(me).is_some_and(|r| r.patrolling)
            && sim.mob(me).target.is_some()
            && !sim.mob(me).aggressive
            && !by_player
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        let target = sim.mob_target(me);
        for j in HoldGroundAttackGoal::nearby_raiders(sim, me) {
            sim.mob_set_target(j, target);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = sim.mob_target(me) {
            for j in HoldGroundAttackGoal::nearby_raiders(sim, me) {
                sim.mob_set_target(j, Some(t));
                sim.mob_mut(j).aggressive = true;
            }
            sim.mob_mut(me).aggressive = true;
        }
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        if sim.dist_sqr_between(me, t) > self.hostile_radius_sqr as f64 {
            sim.mob_look_at_entity_with(me, t, 30.0, 30.0);
            // RANDOM: `this.mob.random.nextInt(50) == 0`, then `playAmbientSound`.
            if sim.entities[me].random.next_int(50) == 0 {
                let kind = sim.mob_kind(me);
                if kind.has_ambient_sound(sim, me) {
                    sim.voice_pitch(me);
                }
            }
        } else {
            sim.mob_mut(me).aggressive = true;
        }
    }
}

/// A raider goal that needs a raid (`Raider.ObtainRaidLeaderBannerGoal`, `RaiderCelebration`,
/// `RaiderMoveThroughVillageGoal`, `VindicatorBreakDoorGoal`): with no raid its `canUse` is
/// false before it draws anything.
#[derive(Clone, Debug)]
pub struct RaidOnlyGoal {
    pub name: &'static str,
    pub flags: Flags,
}

impl RaidOnlyGoal {
    pub fn new(name: &'static str, flags: Flags) -> RaidOnlyGoal {
        RaidOnlyGoal { name, flags }
    }
}

impl Goal for RaidOnlyGoal {
    fn name(&self) -> &'static str {
        self.name
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn flags(&self) -> Flags {
        self.flags
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `hasActiveRaid` comes first in each of these goals.
        sim.mob_kind(me).has_active_raid(sim, me)
    }
}

/// `AbstractIllager.RaiderOpenDoorGoal`: an `OpenDoorGoal` that runs only in a raid; its own
/// `canUse` is asked first.
#[derive(Clone, Debug)]
pub struct RaiderOpenDoorGoal {
    pub base: OpenDoorGoal,
}

impl RaiderOpenDoorGoal {
    pub fn new() -> RaiderOpenDoorGoal {
        RaiderOpenDoorGoal { base: OpenDoorGoal::new(false) }
    }
}

impl Goal for RaiderOpenDoorGoal {
    goal_basics!("RaiderOpenDoorGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me) && sim.mob_kind(me).has_active_raid(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// `Raider.registerGoals` after `PatrollingMonster`'s: the patrol, then the raid goals.
pub(super) fn register_raider_goals(sim: &mut Sim, i: usize) {
    let g = &mut sim.mob_mut(i).goals;
    g.add(4, LongDistancePatrolGoal::new(0.7, 0.595));
    g.add(1, RaidOnlyGoal::new("ObtainRaidLeaderBannerGoal", Flags::MOVE));
    g.add(3, crate::mob::goals::PathfindToRaidGoal::new());
    g.add(4, RaidOnlyGoal::new("RaiderMoveThroughVillageGoal", Flags::MOVE));
    g.add(5, RaidOnlyGoal::new("RaiderCelebration", Flags::MOVE));
}

/// `AbstractIllager.canAttack`: never a baby villager.
pub(super) fn illager_can_attack(sim: &Sim, target: usize) -> bool {
    !(sim.entity_is_class(target, "AbstractVillager") && sim.living(target).is_baby())
}

/// `Level.getHeightmapPos(MOTION_BLOCKING_NO_LEAVES, pos)`, as the village goals compute it
/// (their copy is private to `mob/goals`).
pub(super) fn motion_blocking_no_leaves(sim: &Sim, pos: Pos) -> Pos {
    use crate::world::{MAX_Y, MIN_Y};
    let mut y = MAX_Y;
    while y >= MIN_Y {
        let p = Pos::new(pos.x, y, pos.z);
        let s = sim.get(p);
        let blocks = sim.p.has_flag(s, rdk_core::data::flags::SOLID)
            && !sim.id_is(s, "minecraft:cobweb")
            && !sim.id_is(s, "minecraft:bamboo_sapling");
        let leaves = sim.p.info(s).has_tag("minecraft:leaves");
        if (blocks || sim.fluid_at(p).is_some()) && !leaves {
            return Pos::new(pos.x, y + 1, pos.z);
        }
        y -= 1;
    }
    Pos::new(pos.x, MIN_Y, pos.z)
}

/// `Raider.hurtServer` updates a raid's boss bar first; with no raid it is `Mob`'s.
pub(super) fn raider_hurt(sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
    sim.living_hurt_server(i, src, amount)
}

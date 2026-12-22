//! `Axolotl`: an amphibian that hunts fish and the always-hostile mobs in water, plays dead when
//! hurt in water, dries out on land, helps the player who finishes its prey, and is scooped up
//! with a water bucket.

use super::fish::bucket_default_data;
use crate::Sim;
use crate::living::DamageSource;
use crate::living::Slot;
use crate::mob::group::{GroupData, GroupKind};
use crate::mob::brain::behavior::{GateBehavior, OrderPolicy, RunningPolicy};
use crate::mob::brain::behaviors::combat::{
    melee_attack, never, set_walk_target_from_attack_target_if_target_out_of_reach, start_attacking,
    stop_attacking_if_target_invalid,
};
use crate::mob::brain::behaviors::misc::{erase_memory_if, trigger_if};
use crate::mob::brain::behaviors::{
    animal_make_love, count_down_cooldown_ticks, follow_temptation, look_at_target_sink, move_to_target_sink,
    random_stroll_swim, set_entity_look_target_sometimes,
};
use crate::mob::brain::behaviors::{
    baby_follow_adult_with, random_stroll_from_water, set_walk_target_from_look_target_if,
};
use crate::mob::brain::sensors::NearestVisibleLivingEntitySensor;
use crate::mob::brain::{
    Activity, AdultSensor, Behavior, BehaviorControl, Brain, HurtBySensor, Memory, MemoryStatus, MemoryValue,
    NearestLivingEntitySensor, OneShot, PositionTracker, Task, TemptingSensor, Trigger, WalkTarget, priorities,
    run_one,
};
use crate::mob::control::LookKind;
use crate::mob::goals::item_in_tag;
use crate::mob::goals::water::fluid_in_tag;
use crate::mob::util::manhattan_ordered;
use crate::mob::{MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, to_snbt};
use std::any::Any;

/// `minecraft:axolotl`.
#[derive(Debug)]
pub struct Axolotl;

/// `Axolotl.Variant`: id, name and whether it is common.
pub const VARIANTS: [(&str, bool); 5] =
    [("lucy", true), ("wild", true), ("gold", true), ("cyan", true), ("blue", false)];

/// What an `Axolotl` keeps: `DATA_VARIANT`, `DATA_PLAYING_DEAD` and `FROM_BUCKET`.
#[derive(Clone, Debug, Default)]
pub struct AxolotlExt {
    pub variant: usize,
    pub playing_dead: bool,
    pub from_bucket: bool,
}

impl MobExt for AxolotlExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &AxolotlExt {
    sim.mob_ext::<AxolotlExt>(i).expect("an axolotl")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut AxolotlExt {
    sim.mob_ext_mut::<AxolotlExt>(i).expect("an axolotl")
}

fn playing_dead(sim: &Sim, i: usize) -> bool {
    sim.mob_ext::<AxolotlExt>(i).is_some_and(|a| a.playing_dead)
}

/// `Axolotl.Variant.getSpawnVariant`: `Util.getRandom` among the common or the rare ones.
fn spawn_variant(r: &mut crate::random::LegacyRandom, common: bool) -> usize {
    let valid: Vec<usize> = (0..VARIANTS.len()).filter(|&v| VARIANTS[v].1 == common).collect();
    valid[r.next_int(valid.len() as i32) as usize]
}

/// `AxolotlAi.ADULT_FOLLOW_RANGE`.
const ADULT_FOLLOW_RANGE: (i32, i32) = (5, 16);

/// `getSpeedModifierChasing` and `getSpeedModifierFollowingAdult`.
fn speed_chasing(sim: &Sim, i: usize) -> f32 {
    if sim.is_in_water(i) { 0.6 } else { 0.15 }
}

/// `getSpeedModifier`.
fn speed(sim: &Sim, i: usize) -> f32 {
    if sim.is_in_water(i) { 0.5 } else { 0.15 }
}

/// `BehaviorUtils.isBreeding`.
fn is_breeding(sim: &mut Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::BreedTarget)
}

/// `AxolotlAi.findNearestValidAttackTarget`.
fn nearest_valid_attack_target(sim: &mut Sim, i: usize) -> Option<usize> {
    if is_breeding(sim, i) {
        return None;
    }
    sim.brain_entity(i, Memory::NearestAttackable)
}

/// `AxolotlAi.canSetWalkTargetFromLookTarget`: only to where it is as wet as it is.
fn can_set_walk_target_from_look_target(sim: &Sim, i: usize) -> bool {
    let Some(t) = sim.brain(i).look_target() else { return false };
    let p = t.current_block_position(sim);
    fluid_in_tag(sim, p, "minecraft:water") == sim.is_in_water(i)
}

/// `AxolotlAttackablesSensor.isMatchingEntity`: within 8, in water, always hostile or (when not
/// resting from a hunt) prey, and attackable.
fn attackable(sim: &mut Sim, me: usize, j: usize) -> bool {
    if sim.dist_sqr_between(j, me) > 64.0 || !sim.is_in_water(j) {
        return false;
    }
    let hostile = sim.entity_type_is(j, "minecraft:axolotl_always_hostiles");
    let hunt = !sim.brain(me).has_memory(Memory::HasHuntingCooldown)
        && sim.entity_type_is(j, "minecraft:axolotl_hunt_targets");
    (hostile || hunt) && sim.sensor_entity_attackable(me, j)
}

/// `Axolotl.onStopAttacking`: when its target died at the hands of a player within 20 blocks,
/// that player gets its support.
fn on_stop_attacking(sim: &mut Sim, me: usize, target: Option<usize>) {
    let Some(t) = target else { return };
    if !sim.living(t).dead_or_dying() {
        return;
    }
    let Some(p) = sim.last_damage_entity(t).and_then(|u| sim.index_of(u)) else { return };
    if !sim.is_player(p) {
        return;
    }
    let area = crate::mob::sensing::inflate(&sim.entities[me].aabb(), 20.0, 20.0, 20.0);
    let near = sim.entities_in(&area, |e| e.alive);
    if near.contains(&p) {
        apply_supporting_effects(sim, p);
    }
}

/// `Axolotl.applySupportingEffects`: regeneration for five seconds more, up to two minutes, and
/// no more mining fatigue.
fn apply_supporting_effects(sim: &mut Sim, player: usize) {
    let regen = sim.living(player).effect("minecraft:regeneration").map(|e| e.duration);
    // `endsWithin(2399)`: an endless one never does.
    if regen.is_none_or(|d| d != -1 && d <= 2399) {
        let duration = 2400.min(100 + regen.unwrap_or(0));
        let uid = sim.entities[player].uid;
        sim.add_effect(uid, "minecraft:regeneration", duration, 0);
    }
    let uid = sim.entities[player].uid;
    sim.remove_effect(uid, "minecraft:mining_fatigue");
}

// --- behaviors ---------------------------------------------------------------------------------

/// `PlayDead`: an axolotl hurt by something in water lies still, regenerating, for up to ten
/// seconds.
#[derive(Clone, Debug)]
pub struct PlayDead;

pub fn play_dead() -> Box<dyn BehaviorControl> {
    let entry =
        vec![(Memory::PlayDeadTicks, MemoryStatus::ValuePresent), (Memory::HurtByEntity, MemoryStatus::ValuePresent)];
    Behavior::new(PlayDead, entry, 200, 200).boxed()
}

impl Task for PlayDead {
    fn name(&self) -> &'static str {
        "PlayDead"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.is_in_water(me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.is_in_water(me) && sim.brain(me).has_memory(Memory::PlayDeadTicks)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::LookTarget);
        let uid = sim.entities[me].uid;
        sim.add_effect(uid, "minecraft:regeneration", 200, 0);
    }
}

/// `ValidatePlayDead`: counts the play dead time down, and at its end forgets who hurt it and
/// goes back to its default activity.
#[derive(Clone, Debug)]
pub struct ValidatePlayDead;

impl Trigger for ValidatePlayDead {
    fn name(&self) -> &'static str {
        "ValidatePlayDead"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::PlayDeadTicks, Memory::HurtByEntity]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let Some(ticks) = sim.brain(me).get_int(Memory::PlayDeadTicks) else { return false };
        let b = sim.brain_mut(me);
        if ticks <= 0 {
            b.erase(Memory::PlayDeadTicks);
            b.erase(Memory::HurtByEntity);
            b.use_default_activity();
        } else {
            b.set(Memory::PlayDeadTicks, MemoryValue::Int(ticks - 1));
        }
        true
    }
}

/// `TryFindLiquid.create(range, speedModifier, fluidTag)`: a mob out of the fluid walks to the
/// first source of it with air above, by Manhattan distance (or else the first not right by it),
/// no more often than every two seconds.
#[derive(Clone, Debug)]
pub struct TryFindLiquid {
    range: i32,
    speed: f32,
    fluid_tag: &'static str,
    next_ok_start_time: i64,
}

pub fn try_find_liquid(range: i32, speed: f32, fluid_tag: &'static str) -> Box<dyn BehaviorControl> {
    OneShot::boxed(TryFindLiquid { range, speed, fluid_tag, next_ok_start_time: 0 })
}

impl Trigger for TryFindLiquid {
    fn name(&self) -> &'static str {
        "TryFindLiquid"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::WalkTarget, Memory::LookTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, time: i64) -> bool {
        let conds = [
            (Memory::AttackTarget, MemoryStatus::ValueAbsent),
            (Memory::WalkTarget, MemoryStatus::ValueAbsent),
            (Memory::LookTarget, MemoryStatus::Registered),
        ];
        let here = sim.entities[me].block_pos();
        if !sim.brain(me).check_all(&conds) || fluid_in_tag(sim, here, self.fluid_tag) {
            return false;
        }
        if time < self.next_ok_start_time {
            self.next_ok_start_time = time + 22;
            return true;
        }
        let r = self.range;
        let pos = sim.entities[me].pos;
        let mut found: Option<Pos> = None;
        for p in manhattan_ordered(here, r, r, r, 3 * r) {
            if p.x == here.x && p.z == here.z {
                continue;
            }
            // `state.getBlock() instanceof LiquidBlock && state.getFluidState().is(fluidTag)`.
            let s = sim.get(p);
            if !sim.p.info(s).is_a("LiquidBlock") || !fluid_in_tag(sim, p, self.fluid_tag) {
                continue;
            }
            if sim.p.is_air(sim.get(p.above())) {
                found = Some(p);
                break;
            }
            let c = [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
            let d = (c[0] - pos[0]).powi(2) + (c[1] - pos[1]).powi(2) + (c[2] - pos[2]).powi(2);
            if found.is_none() && d >= 1.5 * 1.5 {
                found = Some(p);
            }
        }
        if let Some(p) = found {
            let b = sim.brain_mut(me);
            b.set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(p)));
            let walk = WalkTarget { target: PositionTracker::block(p), speed: self.speed, close_enough: 0 };
            b.set(Memory::WalkTarget, MemoryValue::Walk(walk));
        }
        self.next_ok_start_time = time + 40;
        true
    }
}

fn on_ground(sim: &mut Sim, i: usize) -> bool {
    sim.entities[i].on_ground
}

fn in_water(sim: &mut Sim, i: usize) -> bool {
    sim.is_in_water(i)
}

impl MobKind for Axolotl {
    fn copied(&self) -> bool {
        true
    }

    /// `Axolotl.applyImplicitComponent`: its variant.
    fn apply_item_component(&self, sim: &mut Sim, i: usize, key: &str, value: &Nbt) -> bool {
        if key != "minecraft:axolotl/variant" {
            return false;
        }
        if let Nbt::String(name) = value
            && let Some(k) = VARIANTS.iter().position(|v| v.0 == name.trim_start_matches("minecraft:"))
        {
            ext_mut(sim, i).variant = k;
        }
        true
    }

    /// `Axolotl.loadFromBucketTag`: its age, age lock and hunting cooldown; then
    /// `setFromBucket(true)`.
    fn load_from_bucket(&self, sim: &mut Sim, i: usize, tag: &std::collections::HashMap<String, Nbt>) {
        let age = match tag.get("Age") {
            Some(Nbt::Int(a)) => *a,
            _ => 0,
        };
        sim.mob_set_age(i, age);
        sim.mob_mut(i).age_locked = matches!(tag.get("AgeLocked"), Some(Nbt::Byte(b)) if *b != 0);
        let b = sim.brain_mut(i);
        match tag.get("HuntingCooldown") {
            Some(Nbt::Long(t)) => b.set_with_expiry(Memory::HasHuntingCooldown, MemoryValue::Bool(true), *t),
            _ => b.erase(Memory::HasHuntingCooldown),
        }
        ext_mut(sim, i).from_bucket = true;
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(AxolotlExt::default()))
    }

    /// `Axolotl`'s constructor: water costs nothing.
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.mob_mut(i).set_malus(PathType::Water, 0.0);
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Amphibious
    }

    /// `AxolotlMoveControl`: `SmoothSwimmingMoveControl(85, 10, 0.1F, 0.5F, false)`, idle while
    /// it plays dead.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        if !playing_dead(sim, i) {
            sim.smooth_swimming_move_tick(i, 85, 10, 0.1, 0.5, false);
        }
    }

    /// `AxolotlLookControl`: `SmoothSwimmingLookControl(20)`, idle while it plays dead.
    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if !playing_dead(sim, i) {
            sim.smooth_swimming_look_tick(i, 20);
        }
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    /// `getWalkTargetValue`: everywhere the same.
    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    /// `BABY_DIMENSIONS`.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.375, 0.21, 0.09375))
    }

    /// `Axolotl.BRAIN_PROVIDER.makeBrain`: `AxolotlAi.getActivities()` (the `RunOne` and the
    /// `GateBehavior` each seeding a generator), then the sensors in order.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                OneShot::boxed(ValidatePlayDead),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
            ],
        );
        let look = set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60));
        let love = animal_make_love("minecraft:axolotl", 0.2, 2);
        let follow = run_one(
            sim,
            Vec::new(),
            vec![
                (follow_temptation(speed, |_, _| 2.5), 1),
                (baby_follow_adult_with(ADULT_FOLLOW_RANGE, speed_chasing, Memory::NearestVisibleAdult, false), 1),
            ],
        );
        let attack = start_attacking(|_, _| true, nearest_valid_attack_target);
        let liquid = try_find_liquid(6, 0.15, "minecraft:axolotl_tries_to_find");
        let gate = GateBehavior::new(
            sim,
            vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
            Vec::new(),
            OrderPolicy::Ordered,
            RunningPolicy::TryAll,
            vec![
                (random_stroll_swim(0.5), 2),
                (random_stroll_from_water(0.15, false), 2),
                (set_walk_target_from_look_target_if(can_set_walk_target_from_look_target, speed, 3), 3),
                (trigger_if(in_water, None), 5),
                (trigger_if(on_ground, None), 5),
            ],
        );
        let idle = vec![(0, look), (1, love), (2, follow.boxed()), (3, attack), (3, liquid), (4, gate.boxed())];
        let fight = priorities(
            0,
            vec![
                stop_attacking_if_target_invalid(|_, _, _| false, on_stop_attacking, true),
                set_walk_target_from_attack_target_if_target_out_of_reach(speed_chasing, never),
                melee_attack(|_, _| true, 20, never),
                erase_memory_if(is_breeding, Memory::AttackTarget),
            ],
        );
        let dead = vec![(0, play_dead()), (1, erase_memory_if(is_breeding, Memory::PlayDeadTicks))];
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(AdultSensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(
            r,
            Box::new(NearestVisibleLivingEntitySensor {
                name: "AxolotlAttackablesSensor",
                matching: attackable,
                memory: Memory::NearestAttackable,
            }),
        );
        b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
        b.register(Memory::HasHuntingCooldown);
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Fight,
            fight,
            vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
            vec![Memory::AttackTarget],
        );
        b.add_activity(
            Activity::PlayDead,
            dead,
            vec![(Memory::PlayDeadTicks, MemoryStatus::ValuePresent)],
            vec![Memory::PlayDeadTicks],
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "an axolotl picks how to follow (`RunOne`) and walks (`GateBehavior`) with generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `Axolotl.customServerAiStep`: the brain, `AxolotlAi.updateActivity`, then whether it
    /// plays dead.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        let b = sim.brain_mut(i);
        let old = b.active_non_core_activity();
        if old != Some(Activity::PlayDead) {
            b.set_active_activity_to_first_valid(&[Activity::PlayDead, Activity::Fight, Activity::Idle]);
            if old == Some(Activity::Fight) && b.active_non_core_activity() != Some(Activity::Fight) {
                b.set_with_expiry(Memory::HasHuntingCooldown, MemoryValue::Bool(true), 2400);
            }
        }
        if !sim.mob(i).no_ai {
            let dead = sim.brain(i).get_int(Memory::PlayDeadTicks).is_some_and(|t| t > 0);
            ext_mut(sim, i).playing_dead = dead;
        }
    }

    /// `Axolotl.finalizeSpawn`: nothing from a bucket; otherwise a group of two common variants
    /// (the second and later of a group a baby, which `/summon` never makes), one picked, then
    /// `AgeableMob`'s and `Mob`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if reason == SpawnReason::Bucket {
            return;
        }
        // RANDOM: `getCommonSpawnVariant` twice for a new group, then `getVariant(random)`, all
        // on the level's generator.
        let mut baby = false;
        let types = match sim.group_data() {
            Some(GroupData { kind: GroupKind::Axolotl(types), size, .. }) => {
                baby = size >= 2;
                types
            }
            _ => {
                let types = [spawn_variant(&mut sim.random, true), spawn_variant(&mut sim.random, true)];
                sim.start_group(GroupData::new(GroupKind::Axolotl(types), None));
                types
            }
        };
        let v = types[sim.random.next_int(2) as usize];
        ext_mut(sim, i).variant = v;
        if baby {
            sim.mob_set_age(i, -24000);
        }
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Axolotl.baseTick` after `Mob`'s: `handleAirSupply` unless it has no AI.
    fn base_tick_post(&self, sim: &mut Sim, i: usize, air_before: i32) {
        if sim.mob(i).no_ai {
            return;
        }
        if sim.entities[i].alive && sim.living(i).health > 0.0 && !sim.is_in_water_or_rain(i) {
            sim.living_mut(i).air = air_before - 1;
            // `shouldTakeDrowningDamage`.
            if sim.living(i).air <= -20 {
                sim.living_mut(i).air = 0;
                sim.living_hurt(i, &DamageSource::of("minecraft:dry_out"), 2.0);
            }
        } else {
            sim.living_mut(i).air = 6000;
        }
    }

    fn max_air_supply(&self) -> i32 {
        6000
    }

    /// `Axolotl.hurtServer`: hurt in water by something, it may play dead (drawn from its
    /// generator) unless the hit would kill it.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let health = sim.living(i).health;
        if !sim.mob(i).no_ai {
            // RANDOM: `random.nextInt(3) == 0`, then `random.nextInt(3) < damage`.
            let r = &mut sim.entities[i].random;
            if r.next_int(3) == 0 {
                let low = (r.next_int(3) as f32) < amount || health / sim.living(i).max_health() < 0.5;
                if low
                    && amount < health
                    && sim.is_in_water(i)
                    && (src.causing.is_some() || src.direct.is_some())
                    && !playing_dead(sim, i)
                {
                    sim.brain_mut(i).set(Memory::PlayDeadTicks, MemoryValue::Int(200));
                }
            }
        }
        sim.living_hurt_server(i, src, amount)
    }

    /// `playAmbientSound`: not while playing dead.
    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !playing_dead(sim, i)
    }

    /// `canBeSeenAsEnemy`: not while playing dead.
    fn can_be_seen_as_enemy(&self, sim: &Sim, i: usize) -> bool {
        !playing_dead(sim, i)
    }

    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:axolotl_food")
    }

    /// `getBreedOffspring`: a rare variant one time in 1200, else either parent's; kept for
    /// good.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, partner: usize) -> Option<usize> {
        // RANDOM: `useRareVariant`: `random.nextInt(1200) == 0`, then
        // `getRareSpawnVariant(random)` or `random.nextBoolean()`, on this parent's generator.
        let r = &mut sim.entities[i].random;
        let v = if r.next_int(1200) == 0 {
            spawn_variant(r, false)
        } else if r.next_bool() {
            ext(sim, i).variant
        } else {
            ext(sim, partner).variant
        };
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:axolotl", at, &MobOptions { reason: None, ..Default::default() })?;
        let j = sim.index_of(uid)?;
        ext_mut(sim, j).variant = v;
        sim.mob_mut(j).persistent = true;
        let p = sim.entities[i].block_pos();
        sim.chance(p, "a baby axolotl's variant is drawn, rarely blue");
        Some(j)
    }

    /// `Axolotl.usePlayerItem`: a bucket of tropical fish leaves a water bucket.
    fn use_player_item(&self, sim: &mut Sim, _i: usize, player: usize, hand: Slot) {
        if sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:tropical_fish_bucket") {
            let water = sim.stack_of("minecraft:water_bucket");
            sim.player_filled_result(player, hand, water, true);
        } else {
            sim.use_player_item(player, hand);
        }
    }

    /// `Bucketable.bucketMobPickup(...).orElse(super.mobInteract(...))`: the water bucket
    /// takes it, and `Animal.mobInteract` runs either way (Java works out `orElse`'s argument
    /// first), with whatever the hand then holds.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let held = sim.living(player).item(hand).cloned();
        let uid = sim.entities[i].uid;
        let bucketed = held.as_ref().and_then(|h| sim.bucket_axolotl(uid, h));
        if let Some(bucket) = bucketed {
            sim.player_filled_result(player, hand, bucket, false);
            return true;
        }
        sim.animal_mob_interact(i, player, hand)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !ext(sim, i).from_bucket && !sim.mob(i).named
    }

    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        ext(sim, i).from_bucket
    }

    /// `Axolotl.travelInWater`: it moves at its own speed and slows by a tenth.
    fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        let speed = sim.living(i).speed;
        sim.move_relative(i, speed, input);
        let v = sim.entities[i].vel;
        sim.entity_move(i, v);
        if sim.entities[i].alive {
            let v = &mut sim.entities[i].vel;
            *v = [v[0] * 0.9, v[1] * 0.9, v[2] * 0.9];
        }
        true
    }
}

impl Sim {
    /// Axolotl `uid`'s variant name, whether it plays dead and whether it came from a bucket.
    pub fn axolotl_state(&self, uid: u64) -> Option<(&'static str, bool, bool)> {
        let i = self.index_of(uid)?;
        let a = self.mob_ext::<AxolotlExt>(i)?;
        Some((VARIANTS[a.variant].0, a.playing_dead, a.from_bucket))
    }

    /// Sets axolotl `uid`'s variant by name (`Variant`).
    pub fn set_axolotl_variant(&mut self, uid: u64, name: &str) -> bool {
        let Some(v) = VARIANTS.iter().position(|(n, _)| *n == name) else { return false };
        let Some(i) = self.index_of(uid) else { return false };
        match self.mob_ext_mut::<AxolotlExt>(i) {
            Some(a) => {
                a.variant = v;
                true
            }
            None => false,
        }
    }

    /// Marks axolotl `uid` as let out of a bucket (`setFromBucket`).
    pub fn axolotl_set_from_bucket(&mut self, uid: u64, from_bucket: bool) {
        if let Some(i) = self.index_of(uid)
            && let Some(a) = self.mob_ext_mut::<AxolotlExt>(i)
        {
            a.from_bucket = from_bucket;
        }
    }

    /// `Bucketable.bucketMobPickup` for axolotl `uid` held up to a water bucket: the bucket of
    /// axolotl (`saveToBucketTag`), and the axolotl is gone.
    pub fn bucket_axolotl(&mut self, uid: u64, held: &Stack) -> Option<Stack> {
        let i = self.index_of(uid)?;
        self.mob_ext::<AxolotlExt>(i)?;
        if held.item != "minecraft:water_bucket" || held.count == 0 || !self.is_alive(i) {
            return None;
        }
        let mut bucket = self.stack_of("minecraft:axolotl_bucket");
        let mut data = bucket_default_data(self, i);
        let m = self.mob(i);
        data.insert("Age".to_string(), Nbt::Int(m.age));
        data.insert("AgeLocked".to_string(), Nbt::Byte(m.age_locked as i8));
        let b = self.brain(i);
        if b.has_memory(Memory::HasHuntingCooldown) {
            data.insert("HuntingCooldown".to_string(), Nbt::Long(b.time_until_expiry(Memory::HasHuntingCooldown)));
        }
        let mut comps = std::collections::HashMap::new();
        comps.insert("minecraft:bucket_entity_data".to_string(), Nbt::Compound(data));
        let v = VARIANTS[ext(self, i).variant].0;
        comps.insert("minecraft:axolotl/variant".to_string(), Nbt::String(v.into()));
        bucket.components = Some(to_snbt(&Nbt::Compound(comps)));
        self.remove_entity(i);
        Some(bucket)
    }

    /// `Axolotl.rehydrate`: half a minute and a half more air, up to its most.
    pub(crate) fn axolotl_rehydrate(&mut self, i: usize) {
        let air = (self.living(i).air + 1800).min(6000);
        self.living_mut(i).air = air;
    }
}

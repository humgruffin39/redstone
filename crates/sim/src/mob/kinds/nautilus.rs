//! `AbstractNautilus`, `Nautilus` and `ZombieNautilus`, with `NautilusAi` and
//! `ZombieNautilusAi`: tame water mounts. A wild nautilus is tamed with pufferfish, breeds on
//! fish, panics when hurt and, in water, now and then charges a pufferfish or whoever angered it.
//! A zombie nautilus never breeds nor is a baby, burns in daylight unless it wears armor, and
//! is what a drowned with a trident sometimes rides.
//!
//! A player who rides one steers it from the client and dashes with the jump key, which the
//! simulator does not have.

use super::horse::{equip, equippable, held, split_held};
use crate::Sim;
use crate::living::{DamageSource, Slot};
use crate::mob::brain::behavior::{GateBehavior, OrderPolicy, RunningPolicy};
use crate::mob::brain::behaviors::combat::start_attacking;
use crate::mob::brain::behaviors::{
    animal_make_love, animal_panic, charge_attack, count_down_cooldown_ticks, follow_temptation, look_at_target_sink,
    move_to_target_sink, random_stroll_swim, sample, set_walk_target_from_look_target,
};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, AdultSensor, Brain, HurtBySensor, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor,
    TemptingSensor, priorities,
};
use crate::mob::goals::item_in_tag;
use crate::mob::sensing::Targeting;
use crate::mob::{LookKind, MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// The two nautilus types.
#[derive(Debug)]
pub struct Nautilus {
    /// `ZombieNautilus`, not `Nautilus`.
    pub zombie: bool,
}

/// What an `AbstractNautilus` keeps: `dashCooldown` and `DASH`, and a zombie nautilus's
/// variant.
#[derive(Clone, Debug, Default)]
pub struct NautilusExt {
    pub dash_cooldown: i32,
    pub dashing: bool,
    /// `ZombieNautilusVariants.WARM` rather than `TEMPERATE`.
    pub warm: bool,
}

impl MobExt for NautilusExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `DASH_COOLDOWN_TICKS`.
const DASH_COOLDOWN_TICKS: i32 = 40;
/// `NautilusAi.TIME_BETWEEN_NON_PLAYER_ATTACKS`.
const TIME_BETWEEN_NON_PLAYER_ATTACKS: (i32, i32) = (2400, 3600);
/// `NautilusAi.ANGER_DURATION`.
const ANGER_DURATION: i64 = 400;
/// `EFFECT_DURATION`.
const EFFECT_DURATION: i32 = 60;

fn ext(sim: &Sim, i: usize) -> &NautilusExt {
    sim.mob_ext::<NautilusExt>(i).expect("a nautilus")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut NautilusExt {
    sim.mob_ext_mut::<NautilusExt>(i).expect("a nautilus")
}

fn is_nautilus(sim: &Sim, i: usize) -> bool {
    sim.is_mob(i) && sim.mob_ext::<NautilusExt>(i).is_some()
}

/// `isSaddled`: a saddle in the saddle slot.
fn saddled(sim: &Sim, i: usize) -> bool {
    sim.living(i).item(Slot::Saddle).is_some_and(|s| s.count > 0 && s.item == "minecraft:saddle")
}

/// `NautilusAi.getTemptations()`: the `nautilus_food` tag (fish and fish buckets).
fn nautilus_food(sim: &Sim, st: &Stack) -> bool {
    item_in_tag(sim, st, "minecraft:nautilus_food")
}

/// `setDashing`, with `onSyncedDataUpdated`: a change of `DASH` starts the cooldown if none
/// runs.
fn set_dashing(sim: &mut Sim, i: usize, dashing: bool) {
    let e = ext_mut(sim, i);
    if e.dashing != dashing {
        e.dashing = dashing;
        if e.dash_cooldown == 0 {
            e.dash_cooldown = DASH_COOLDOWN_TICKS;
        }
    }
}

/// `AbstractNautilus.canUseSlot`: the saddle and the body only alive, grown and tame.
fn can_use_slot(sim: &Sim, i: usize, slot: Slot) -> bool {
    if matches!(slot, Slot::Saddle | Slot::Body) {
        return sim.is_alive(i) && !sim.living(i).is_baby() && sim.is_tame(i);
    }
    true
}

/// `LivingEntity.isEquippableInSlot` for the equippables a nautilus may wear.
fn is_equippable_in_slot(sim: &Sim, i: usize, st: &Stack, slot: Slot) -> bool {
    match equippable(sim, st) {
        None => slot == Slot::MainHand && can_use_slot(sim, i, Slot::MainHand),
        Some((s, _, allowed)) => s == slot && can_use_slot(sim, i, s) && allowed.allows(sim, i),
    }
}

/// `TamableAnimal.feed(player, hand, stack, 2.0F, 1.0F)`: the item used up (a bucket leaves
/// water), healed by twice the food's nutrition or by one, and the eating sound.
fn feed(sim: &mut Sim, i: usize, p: usize, hand: Slot, st: &Stack) {
    let kind = sim.mob_kind(i);
    kind.use_player_item(sim, i, p, hand);
    let heal = super::tamable::food_nutrition(&st.item).map_or(1.0, |n| 2.0 * n as f32);
    sim.living_heal(i, heal);
    kind.play_eating_sound(sim, i);
}

/// `AbstractNautilus.tryToTame`: one in three tames it for the player and stops it.
fn try_to_tame(sim: &mut Sim, i: usize, p: usize) {
    // RANDOM: `this.random.nextInt(3) == 0`.
    if sim.entities[i].random.next_int(3) == 0 {
        sim.tamable_tame(i, p);
        sim.mob_nav_stop(i);
    }
    let at = sim.entities[i].block_pos();
    sim.chance(at, "a nautilus fed a pufferfish is tamed by chance, one in three");
    let kind = sim.mob_kind(i);
    kind.play_eating_sound(sim, i);
}

/// `AbstractNautilus.doPlayerRide`: the player gets on; if that failed, the home is let go.
fn do_player_ride(sim: &mut Sim, i: usize, p: usize) {
    sim.entity_start_riding(p, i, false);
    if sim.entities[i].passengers.is_empty() {
        sim.mob_mut(i).clear_home();
    }
}

/// `AbstractNautilus.mobInteract`.
fn mob_interact(sim: &mut Sim, i: usize, p: usize, hand: Slot) -> bool {
    if sim.living(i).is_baby() {
        return sim.animal_mob_interact(i, p, hand);
    }
    let tame = sim.is_tame(i);
    let crouching = sim.player_state(p).is_some_and(|s| s.crouching);
    if tame && crouching {
        let at = sim.entities[i].block_pos();
        sim.note(at, "the player opens the nautilus's inventory screen; players are not simulated");
        return true;
    }
    let st = held(sim, p, hand);
    let food = st.as_ref().is_some_and(|s| sim.animal_is_food(i, s));
    if let Some(st) = &st {
        if !tame && food {
            let kind = sim.mob_kind(i);
            kind.use_player_item(sim, i, p, hand);
            try_to_tame(sim, i, p);
            return true;
        }
        if food && sim.living(i).health < sim.living(i).max_health() {
            feed(sim, i, p, hand, st);
            return true;
        }
        // `ItemStack.interactLivingEntity`: an equippable put on when used on it (a saddle,
        // nautilus armor).
        if let Some((slot, true, _)) = equippable(sim, st)
            && is_equippable_in_slot(sim, i, st, slot)
            && sim.living(i).item(slot).is_none_or(|s| s.count == 0)
            && sim.is_alive(i)
        {
            split_held(sim, p, hand);
            equip(sim, i, slot, Stack { count: 1, ..st.clone() });
            return true;
        }
    }
    if tame && !crouching && !food {
        do_player_ride(sim, i, p);
        return true;
    }
    sim.animal_mob_interact(i, p, hand)
}

/// `AbstractNautilus.checkRestriction`: a tame one not led nor ridden keeps a home where it is,
/// 32 blocks round for a grown one without a saddle and 16 otherwise, moved when it strays 8
/// blocks past it.
fn check_restriction(sim: &mut Sim, i: usize) {
    if sim.mob(i).leash_holder.is_some() || !sim.entities[i].passengers.is_empty() || !sim.is_tame(i) {
        return;
    }
    let radius =
        if !sim.living(i).is_baby() && sim.living(i).item(Slot::Saddle).is_none_or(|s| s.count == 0) { 32 } else { 16 };
    let at = sim.entities[i].block_pos();
    let m = sim.mob(i);
    let near = {
        let (h, r) = (m.home, (radius + 8) as i64);
        let d = [(h.x - at.x) as i64, (h.y - at.y) as i64, (h.z - at.z) as i64];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < r * r
    };
    if !m.has_home() || !near || radius != m.home_radius {
        sim.mob_mut(i).restrict_to(at, radius);
    }
}

/// `AbstractNautilus.applyEffects`: a player riding it breathes with the breath of the
/// nautilus, renewed every two seconds.
fn apply_effects(sim: &mut Sim, i: usize) {
    let Some(p) = sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u)) else { return };
    if !sim.is_player(p) {
        return;
    }
    let has = sim.living(p).has_effect("minecraft:breath_of_the_nautilus");
    if !has || sim.time.is_multiple_of(40) {
        let mut e = crate::living::EffectInstance::new("minecraft:breath_of_the_nautilus", EFFECT_DURATION, 0);
        e.ambient = true;
        sim.living_add_effect(p, e);
    }
}

/// `AbstractNautilus.spawnBubbles`, run on the server too: the faster it goes, the likelier a
/// bubble, whose spread and speeds are drawn.
fn spawn_bubbles(sim: &mut Sim, i: usize) {
    let v = sim.entities[i].vel;
    let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let chance = (speed * 2.0).clamp(0.15f32 as f64, 1.0);
    let r = &mut sim.entities[i].random;
    // RANDOM: `this.random.nextFloat() < bubbleProbability`.
    if (r.next_float() as f64) < chance {
        // RANDOM: `this.random.nextDouble()` for the spread, then `nextFloat()` for each speed.
        r.next_double();
        r.next_float();
        r.next_float();
        r.next_float();
    }
}

/// `NautilusAi.initMemories`: a first wait before it looks for a pufferfish, from the level's
/// generator.
fn init_memories(sim: &mut Sim, i: usize) {
    // RANDOM: `TIME_BETWEEN_NON_PLAYER_ATTACKS.sample(random)`.
    let t = sample(&mut sim.random, TIME_BETWEEN_NON_PLAYER_ATTACKS.0, TIME_BETWEEN_NON_PLAYER_ATTACKS.1);
    if let Some(b) = sim.brain_of_mut(i) {
        b.set(Memory::AttackTargetCooldown, MemoryValue::Int(t));
    }
}

/// `NautilusAi.isHostileTarget`: a pufferfish in water.
fn is_hostile_target(sim: &mut Sim, j: usize) -> bool {
    sim.is_in_water(j) && sim.entity_type_is(j, "minecraft:nautilus_hostiles")
}

/// `NautilusAi.findNearestValidAttackTarget`: a wild grown one in water, not breeding, goes
/// for whoever angered it if they are in water; else, once its wait is over, it waits again
/// and half the time picks the nearest pufferfish in water it sees.
fn find_attack_target(sim: &mut Sim, i: usize) -> Option<usize> {
    if sim.brain(i).has_memory(Memory::BreedTarget) || !sim.is_in_water(i) || sim.living(i).is_baby() || sim.is_tame(i)
    {
        return None;
    }
    if let Some(j) = sim.brain_entity(i, Memory::AngryAt).filter(|&j| sim.is_living(j))
        && sim.is_in_water(j)
        && sim.sensor_entity_attackable_ignoring_line_of_sight(i, j)
    {
        return Some(j);
    }
    if sim.brain(i).has_memory(Memory::AttackTargetCooldown) {
        return None;
    }
    // RANDOM: `TIME_BETWEEN_NON_PLAYER_ATTACKS.sample(random)`, then `random.nextFloat() < 0.5F`,
    // from the level's generator.
    let t = sample(&mut sim.random, TIME_BETWEEN_NON_PLAYER_ATTACKS.0, TIME_BETWEEN_NON_PLAYER_ATTACKS.1);
    sim.brain_mut(i).set(Memory::AttackTargetCooldown, MemoryValue::Int(t));
    if sim.random.next_float() < 0.5 {
        return None;
    }
    sim.visible_find_closest(i, is_hostile_target)
}

/// `NautilusAi.setAngerTarget`: hurt by one it may attack, it stays angry at them for twenty
/// seconds.
fn set_anger_target(sim: &mut Sim, i: usize, target: usize) {
    if sim.sensor_entity_attackable_ignoring_line_of_sight(i, target) {
        let uid = sim.entities[target].uid;
        let b = sim.brain_mut(i);
        b.erase(Memory::CantReachWalkTargetSince);
        b.set_with_expiry(Memory::AngryAt, MemoryValue::Entity(uid), ANGER_DURATION);
    }
}

/// `NautilusAi.ATTACK_TARGET_CONDITIONS`: not an armor stand unless mobs may grief, and
/// inside the world border.
fn attack_target_conditions() -> Targeting {
    Targeting::combat().selector(|sim, _, j| {
        (sim.rule_on("mob_griefing", true) || sim.entity_type_id(j) != "minecraft:armor_stand")
            && sim.world_border().contains_box(&sim.entities[j].aabb())
    })
}

/// The swim about once nothing else wants it to go anywhere: `RandomStroll.swim(1.0F)` and
/// `SetWalkTargetFromLookTarget.create(1.0F, 3)`, tried in order.
fn wander(sim: &mut Sim) -> GateBehavior {
    GateBehavior::new(
        sim,
        vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
        Vec::new(),
        OrderPolicy::Ordered,
        RunningPolicy::TryAll,
        vec![(random_stroll_swim(1.0), 2), (set_walk_target_from_look_target(1.0, 3), 3)],
    )
}

/// `NautilusAi.getActivities()` or `ZombieNautilusAi.getActivities()`, then the sensors in the
/// brain provider's order.
fn make_brain(sim: &mut Sim, i: usize, zombie: bool) -> Brain {
    let mut core = Vec::new();
    if !zombie {
        core.push(animal_panic(1.6, "minecraft:panic_causes").boxed());
    }
    core.extend([
        look_at_target_sink(45, 90),
        move_to_target_sink(None),
        count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
        count_down_cooldown_ticks(Memory::ChargeCooldownTicks),
        count_down_cooldown_ticks(Memory::AttackTargetCooldown),
    ]);
    let tempt_range = |s: &Sim, i: usize| if s.living(i).is_baby() { 2.5 } else { 3.5 };
    let attack = start_attacking(|_, _| true, find_attack_target);
    let idle = if zombie {
        vec![(1, follow_temptation(|_, _| 0.9, tempt_range)), (2, attack), (3, wander(sim).boxed())]
    } else {
        vec![
            (1, animal_make_love("minecraft:nautilus", 0.4, 2)),
            (2, follow_temptation(|_, _| 1.3, tempt_range)),
            (3, attack),
            (4, wander(sim).boxed()),
        ]
    };
    let speed = if zombie { 0.5 } else { 0.6 };
    let fight = vec![(0, charge_attack(80, attack_target_conditions(), speed, 2.0, 12.0, 11.0))];
    let mut b = Brain::new();
    let r = &mut sim.entities[i].random;
    b.add_sensor(r, Box::new(NearestLivingEntitySensor));
    b.add_sensor(r, Box::new(AdultSensor));
    b.add_sensor(r, Box::new(PlayerSensor));
    b.add_sensor(r, Box::new(HurtBySensor));
    b.add_sensor(r, Box::new(TemptingSensor { temptations: |sim, _me, st| nautilus_food(sim, st) }));
    b.register(Memory::AngryAt);
    b.register(Memory::AttackTargetCooldown);
    b.add_activity(Activity::Core, priorities(0, core), Vec::new(), Vec::new());
    b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
    b.add_activity(
        Activity::Fight,
        fight,
        vec![
            (Memory::AttackTarget, MemoryStatus::ValuePresent),
            (Memory::TemptingPlayer, MemoryStatus::ValueAbsent),
            (Memory::BreedTarget, MemoryStatus::ValueAbsent),
            (Memory::ChargeCooldownTicks, MemoryStatus::ValueAbsent),
        ],
        Vec::new(),
    );
    b.finish();
    b
}

impl MobKind for Nautilus {
    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        can_use_slot(sim, i, slot)
    }

    /// `AbstractNautilus.canDispenserEquipIntoSlot`: the body and the saddle, else as `Mob`.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        matches!(slot, Slot::Body | Slot::Saddle) || self.can_pick_up_loot(sim, i)
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(NautilusExt::default()))
    }

    /// `AbstractNautilus`'s constructor: water costs nothing to its paths.
    fn construct(&self, sim: &mut Sim, i: usize) {
        sim.mob_mut(i).set_malus(PathType::Water, 0.0);
    }

    /// `WaterBoundPathNavigation`.
    fn nav_kind(&self) -> NavKind {
        NavKind::WaterBound { allow_breaching: false }
    }

    /// `SmoothSwimmingMoveControl(this, 85, 10, 0.011F, 0.0F, true)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::SmoothSwimming {
            max_turn_x: 85,
            max_turn_y: 10,
            in_water_speed: 0.011,
            outside_water_speed: 0.0,
            gravity: true,
        }
    }

    /// `SmoothSwimmingLookControl(this, 10)`.
    fn look_kind(&self) -> LookKind {
        LookKind::SmoothSwimming { max_y_rot_from_center: 10 }
    }

    fn walk_target_value(&self, _sim: &Sim, _i: usize, _pos: Pos) -> f32 {
        0.0
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        Some(make_brain(sim, i, self.zombie))
    }

    /// `ZombieNautilus.finalizeSpawn` draws its variant; then `AbstractNautilus`'s first wait
    /// before attacking, and `Animal`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if self.zombie {
            // RANDOM: `VariantUtils.selectVariantToSpawn` picks among the variants of the
            // highest priority that fit with `Util.getRandomSafe`: `random.nextInt(1)`. The
            // simulator has no biomes: only `temperate`, the fallback, fits.
            sim.random.next_int(1);
            let p = sim.entities[i].block_pos();
            sim.note(
                p,
                "a zombie nautilus's variant depends on the biome, which the simulator takes not to be a warm ocean",
            );
        }
        init_memories(sim, i);
        sim.mob_finalize_spawn(i, reason);
    }

    /// `customServerAiStep`: the brain, `updateActivity`, then `checkRestriction`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Idle]);
        check_restriction(sim, i);
    }

    /// `AbstractNautilus.tick` after `super.tick()`: the rider's breath, the dash's cooldown
    /// (and the ready sound), and the bubbles in water.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        apply_effects(sim, i);
        if ext(sim, i).dashing && ext(sim, i).dash_cooldown < 35 {
            set_dashing(sim, i, false);
        }
        if ext(sim, i).dash_cooldown > 0 {
            ext_mut(sim, i).dash_cooldown -= 1;
            if ext(sim, i).dash_cooldown == 0 {
                // `makeSound(getDashReadySound())`.
                sim.voice_pitch(i);
            }
        }
        if sim.is_in_water(i) {
            spawn_bubbles(sim, i);
        }
    }

    /// `AbstractNautilus.hurtServer`: a hurt that took from a living attacker angers it.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt
            && let Some(by) = src.causing.and_then(|u| sim.index_of(u))
            && sim.is_living(by)
            && sim.is_living(i)
        {
            set_anger_target(sim, i, by);
        }
        hurt
    }

    /// `AbstractNautilus.isFood`: a wild grown one takes only what tames it (pufferfish).
    fn is_food_of(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        if !sim.is_tame(i) && !sim.living(i).is_baby() {
            item_in_tag(sim, stack, "minecraft:nautilus_taming_items")
        } else {
            nautilus_food(sim, stack)
        }
    }

    /// `AbstractNautilus.usePlayerItem`: a fish bucket leaves a water bucket.
    fn use_player_item(&self, sim: &mut Sim, _i: usize, player: usize, hand: Slot) {
        if sim.living(player).item(hand).is_some_and(|s| item_in_tag(sim, s, "minecraft:nautilus_bucket_food")) {
            let water = sim.stack_of("minecraft:water_bucket");
            sim.player_fill_held(player, hand, water);
        } else {
            sim.use_player_item(player, hand);
        }
    }

    /// `playEatingSound`: `makeSound`.
    fn play_eating_sound(&self, sim: &mut Sim, i: usize) {
        sim.voice_pitch(i);
    }

    /// `AbstractNautilus.interact` keeps it, then `mobInteract`.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        sim.mob_mut(i).persistent = true;
        mob_interact(sim, i, player, hand)
    }

    /// `Nautilus.getBreedOffspring`: a nautilus, tame to the parent's owner; a zombie nautilus
    /// has none.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        if self.zombie {
            return None;
        }
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:nautilus", at, &opts)?;
        let c = sim.index_of(uid)?;
        if sim.is_tame(i) {
            sim.mob_mut(c).owner = sim.mob(i).owner;
        }
        Some(c)
    }

    fn can_be_a_baby(&self) -> bool {
        !self.zombie
    }

    fn can_attack(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.tamable_can_attack(i, target)
    }

    /// `TamableAnimal.considersEntityAsAlly`: its owner (players have no teams here).
    fn considers_entity_as_ally(&self, sim: &Sim, i: usize, other: usize) -> bool {
        sim.is_tame(i) && sim.tamable_is_owned_by(i, other)
    }

    /// `AbstractNautilus.removeWhenFarAway`: always, unless kept.
    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        true
    }

    /// `requiresCustomPersistence`: a tame one is kept.
    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        sim.is_tame(i)
    }

    /// `AbstractNautilus.canBeAffected`: no poison.
    fn can_be_affected(&self, _sim: &Sim, _i: usize, effect: &str) -> bool {
        effect != "minecraft:poison"
    }

    /// `isPushedByFluid`.
    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `AbstractNautilus.travelInWater`: no gravity, slowed by a tenth each tick.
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

    /// `Nautilus.handleAirSupply`, after `Mob.baseTick` unless it has no AI: out of water it
    /// dries out, two hearts a second once out of air.
    fn base_tick_post(&self, sim: &mut Sim, i: usize, air_before: i32) {
        if self.zombie || sim.mob(i).no_ai {
            return;
        }
        if sim.entities[i].alive && sim.living(i).health > 0.0 && !sim.is_in_water(i) {
            sim.living_mut(i).air = air_before - 1;
            if sim.living(i).air <= -20 {
                sim.living_mut(i).air = 0;
                sim.living_hurt(i, &DamageSource::of("minecraft:dry_out"), 2.0);
            }
        } else {
            sim.living_mut(i).air = 300;
        }
    }

    /// `ZombieNautilus.sunProtectionSlot`: its armor shades it.
    fn sun_protection_slot(&self) -> Slot {
        if self.zombie { Slot::Body } else { Slot::Head }
    }

    /// `getControllingPassenger`: a player on the saddle.
    fn controlling_player(&self, sim: &Sim, i: usize) -> Option<usize> {
        let p = sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u))?;
        (sim.is_player(p) && saddled(sim, i)).then_some(p)
    }

    /// `travelRidden` on the server: `tickRidden` turns it halfway to the rider's yaw and to
    /// half their pitch; the client moves it, so here it stands still.
    fn travel_ridden(&self, sim: &mut Sim, i: usize, player: usize) {
        let (ry, rx) = (sim.living(player).y_rot, sim.living(player).x_rot * 0.5);
        let y = sim.living(i).y_rot;
        let y = y + crate::mob::util::wrap_degrees(ry - y) * 0.5;
        let l = sim.living_mut(i);
        l.y_rot = y % 360.0;
        l.x_rot = rx % 360.0;
        l.y_rot_o = y;
        l.y_body_rot = y;
        l.y_head_rot = y;
        sim.entities[i].vel = [0.0; 3];
        let p = sim.entities[i].block_pos();
        sim.note(p, "a nautilus a player rides on the saddle moves and dashes as the player's client steers it");
    }
}

impl Sim {
    /// Whether the nautilus or zombie nautilus `uid` is dashing, and how long until it may dash
    /// again.
    pub fn nautilus_dash(&self, uid: u64) -> Option<(bool, i32)> {
        let i = self.index_of(uid)?;
        is_nautilus(self, i).then(|| (ext(self, i).dashing, ext(self, i).dash_cooldown))
    }

    /// Whether the zombie nautilus `uid` is the warm (coral) variant.
    pub fn zombie_nautilus_is_warm(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        is_nautilus(self, i).then(|| ext(self, i).warm)
    }
}

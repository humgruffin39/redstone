//! `AbstractPiglin`, `Piglin`, `PiglinAi`, `PiglinBrute` and `PiglinBruteAi`, with the piglin
//! behaviors and sensors: brain-driven nether folk that admire and pick up gold, barter for gold
//! ingots, eat, hunt hoglins, celebrate kills, ride baby hoglins, flee zombified ones and repellents,
//! fight with swords, spears and crossbows, and turn into zombified piglins where piglins
//! zombify. Brutes guard their home with axes.

use super::farm_util::mob_loot_params;
use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, EffectInstance, Slot};
use crate::mob::brain::behaviors::combat::{
    back_up_if_too_close, crossbow_attack, melee_attack, never, set_walk_target_from_attack_target_if_target_out_of_reach,
    start_attacking, start_celebrating_if_target_dead, stop_attacking_if_target_invalid,
    stop_being_angry_if_target_dead,
};
use crate::mob::brain::behaviors::misc::{
    LookFilter, copy_memory_with_expiry, dismount_or_skip_mounting, erase_memory_if, go_to_target_location,
    go_to_wanted_item, interact_with_type, mount, set_entity_look_target, set_look_and_interact,
    set_walk_target_away_from, trigger_if, trigger_one_shuffled,
};
use crate::mob::brain::behaviors::poi::{interact_with_door, stroll_around_poi, stroll_to_poi};
use crate::mob::brain::behaviors::spear::{spear_approach, spear_attack, spear_retreat};
use crate::mob::brain::behaviors::{
    look_at_target_sink, move_to_target_sink, random_stroll, random_stroll_within, sample, set_walk_target_from_look_target,
};
use crate::mob::brain::sensors::{NearestItemSensor, PlayerSensor};
use crate::mob::brain::{
    Activity, Brain, BehaviorControl, DoNothing, GateBehavior, HurtBySensor, Memory, MemoryStatus, MemoryValue,
    NearestLivingEntitySensor, OneShot, Sensor, Trigger, priorities, run_one,
};
use crate::mob::container::SimpleContainer;
use crate::mob::equipment::equippable_slot;
use crate::mob::goals::item_in_tag;
use crate::mob::util::manhattan_ordered;
use crate::mob::{MobExt, MobKind, SpawnReason};
use crate::random::LegacyRandom;
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:piglin`.
#[derive(Debug)]
pub struct Piglin;

/// `minecraft:piglin_brute`.
#[derive(Debug)]
pub struct PiglinBrute;

/// `PiglinAi.TIME_BETWEEN_HUNTS`: 30 to 120 seconds.
const TIME_BETWEEN_HUNTS: (i32, i32) = (600, 2400);
/// `PiglinAi.RETREAT_DURATION`: 5 to 20 seconds.
const RETREAT_DURATION: (i32, i32) = (100, 400);
/// `PiglinAi.AVOID_ZOMBIFIED_DURATION` and `BABY_AVOID_NEMESIS_DURATION`: 5 to 7 seconds.
const AVOID_DURATION: (i32, i32) = (100, 140);
/// `PiglinAi.RIDE_START_INTERVAL`: 10 to 40 seconds.
const RIDE_START_INTERVAL: (i32, i32) = (200, 800);
/// `PiglinAi.RIDE_DURATION`: 10 to 30 seconds.
const RIDE_DURATION: (i32, i32) = (200, 600);

/// What a piglin or brute keeps.
#[derive(Clone, Debug)]
pub struct PiglinExt {
    /// `timeInOverworld`.
    pub time_in_overworld: i32,
    /// `DATA_IMMUNE_TO_ZOMBIFICATION`.
    pub immune_to_zombification: bool,
    /// `cannotHunt` (piglins).
    pub cannot_hunt: bool,
    /// The piglin's eight-slot `inventory`.
    pub inventory: SimpleContainer,
    /// `DATA_IS_CHARGING_CROSSBOW`.
    pub charging_crossbow: bool,
    /// `DATA_IS_DANCING`.
    pub dancing: bool,
}

impl Default for PiglinExt {
    fn default() -> PiglinExt {
        PiglinExt {
            time_in_overworld: 0,
            immune_to_zombification: false,
            cannot_hunt: false,
            inventory: SimpleContainer::new(8),
            charging_crossbow: false,
            dancing: false,
        }
    }
}

impl MobExt for PiglinExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &PiglinExt {
    sim.mob_ext::<PiglinExt>(i).expect("a piglin")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut PiglinExt {
    sim.mob_ext_mut::<PiglinExt>(i).expect("a piglin")
}

impl Sim {
    /// Sets a piglin's or brute's `IsImmuneToZombification`, as its NBT does.
    pub fn piglin_set_immune_to_zombification(&mut self, uid: u64, immune: bool) {
        if let Some(i) = self.index_of(uid)
            && let Some(e) = self.mob_ext_mut::<PiglinExt>(i)
        {
            e.immune_to_zombification = immune;
        }
    }

    /// Sets a piglin's `CannotHunt`, as its NBT does.
    pub fn piglin_set_cannot_hunt(&mut self, uid: u64, cannot: bool) {
        if let Some(i) = self.index_of(uid)
            && let Some(e) = self.mob_ext_mut::<PiglinExt>(i)
        {
            e.cannot_hunt = cannot;
        }
    }

    /// A piglin's inventory, for tests.
    pub fn piglin_inventory(&self, uid: u64) -> Option<Vec<Option<Stack>>> {
        let i = self.index_of(uid)?;
        self.mob_ext::<PiglinExt>(i).map(|e| e.inventory.items.clone())
    }

    /// Whether a piglin is dancing (`isDancing`), for tests.
    pub fn piglin_dancing(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<PiglinExt>(i).map(|e| e.dancing)
    }

    /// `PiglinAi.angerNearbyPiglins(player, onlyIfTheySeeThePlayer)`: idle piglins within 16 of
    /// the player get angry at it (at the nearest player they could attack, with universal
    /// anger), if they see it when that is asked. Opening a container or breaking a block the
    /// piglins guard does this.
    pub fn piglins_anger_nearby(&mut self, player: u64, only_if_they_see: bool) {
        let Some(p) = self.index_of(player) else { return };
        let area = crate::mob::sensing::inflate(&self.entities[p].aabb(), 16.0, 16.0, 16.0);
        let found: Vec<u64> = self
            .living_in(&area, crate::mob::EntityFilter::Living)
            .into_iter()
            .filter(|&j| self.living(j).id == "minecraft:piglin")
            .map(|j| self.entities[j].uid)
            .collect();
        let universal = self.rule_on("universal_anger", false);
        for uid in found {
            let (Some(j), Some(p)) = (self.index_of(uid), self.index_of(player)) else { continue };
            if self.brain_of(j).is_none() || !is_idle(self, j) {
                continue;
            }
            if only_if_they_see && !self.brain_entity_is_visible(j, p) {
                continue;
            }
            if universal {
                set_anger_target_to_nearest_targetable_player_if_found(self, j, p);
            } else {
                set_anger_target(self, j, p);
            }
        }
    }
}

impl Sim {
    /// What the bench player opening or breaking a block that piglins guard would do: anger
    /// the idle piglins within 16 of the player, who stands nowhere here; noted when there are
    /// piglins. [`Sim::piglins_anger_nearby`] does it for a player entity.
    pub(crate) fn note_piglins_would_anger(&mut self, pos: Pos) {
        if self.entities.iter().any(|e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:piglin")) {
            self.note(pos, "this angers the idle piglins near the player, who has no place in the simulator");
        }
    }
}

// ---- Shared tests ----

fn is_piglin(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && sim.living(j).id == "minecraft:piglin"
}

fn is_abstract_piglin(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && matches!(sim.living(j).id.as_str(), "minecraft:piglin" | "minecraft:piglin_brute")
}

/// `AbstractPiglin.canHunt`: a piglin not marked `CannotHunt`; never a brute.
fn can_hunt(sim: &Sim, j: usize) -> bool {
    is_piglin(sim, j) && sim.mob_ext::<PiglinExt>(j).is_some_and(|e| !e.cannot_hunt)
}

fn is_loved(sim: &Sim, st: &Stack) -> bool {
    st.count > 0 && item_in_tag(sim, st, "minecraft:piglin_loved")
}

fn is_barter_currency(st: &Stack) -> bool {
    st.item == "minecraft:gold_ingot"
}

fn is_food(sim: &Sim, st: &Stack) -> bool {
    item_in_tag(sim, st, "minecraft:piglin_food")
}

fn offhand(sim: &Sim, i: usize) -> Option<Stack> {
    sim.living(i).item(Slot::OffHand).filter(|s| s.count > 0).cloned()
}

fn is_admiring_item(sim: &Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::AdmiringItem)
}

fn is_admiring_disabled(sim: &Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::AdmiringDisabled)
}

fn has_eaten_recently(sim: &Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::AteRecently)
}

fn not_holding_loved_in_offhand(sim: &mut Sim, i: usize) -> bool {
    offhand(sim, i).is_none_or(|s| !is_loved(sim, &s))
}

fn is_idle(sim: &Sim, i: usize) -> bool {
    sim.brain(i).is_active(Activity::Idle)
}

fn is_baby(sim: &mut Sim, i: usize) -> bool {
    sim.living(i).is_baby()
}

fn is_adult(sim: &mut Sim, i: usize) -> bool {
    !sim.living(i).is_baby()
}

fn is_dancing(sim: &mut Sim, i: usize) -> bool {
    ext(sim, i).dancing
}

fn not_dancing(sim: &mut Sim, i: usize) -> bool {
    !ext(sim, i).dancing
}

fn has_crossbow(sim: &mut Sim, i: usize) -> bool {
    sim.mob_is_holding(i, "minecraft:crossbow")
}

fn is_passenger(sim: &mut Sim, i: usize) -> bool {
    sim.entities[i].vehicle.is_some()
}

fn always(_sim: &mut Sim, _i: usize) -> bool {
    true
}

/// `Piglin.canUseNonMeleeWeapon` held in either hand (`isHolding`): a crossbow or a spear.
fn piglin_holds_non_melee(sim: &mut Sim, i: usize) -> bool {
    [Slot::MainHand, Slot::OffHand].iter().any(|&s| {
        sim.living(i).item(s).is_some_and(|st| {
            st.item == "minecraft:crossbow" || crate::mob::brain::behaviors::spear::kinetic_weapon_use_duration(&st.item).is_some()
        })
    })
}

/// `PiglinAi.isPlayerHoldingLovedItem`.
fn is_player_holding_loved_item(sim: &Sim, j: usize) -> bool {
    sim.is_player(j)
        && [Slot::MainHand, Slot::OffHand].iter().any(|&s| sim.living(j).item(s).is_some_and(|st| is_loved(sim, st)))
}

fn sees_player_holding_loved_item(sim: &Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::NearestPlayerHoldingWantedItem)
}

fn doesnt_see_player_holding_loved_item(sim: &mut Sim, i: usize) -> bool {
    !sees_player_holding_loved_item(sim, i)
}

/// `PiglinAi.isWearingSafeArmor`: gold armor in any armor slot.
fn is_wearing_safe_armor(sim: &Sim, j: usize) -> bool {
    [Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet, Slot::Body]
        .iter()
        .any(|&s| sim.living(j).item(s).is_some_and(|st| item_in_tag(sim, st, "minecraft:piglin_safe_armor")))
}

/// `PiglinAi.isZombified`.
fn is_zombified(sim: &Sim, j: usize) -> bool {
    sim.is_living(j) && matches!(sim.living(j).id.as_str(), "minecraft:zombified_piglin" | "minecraft:zoglin")
}

/// `PiglinAi.isNearZombified`: within 6 of the zombified one it sees.
fn is_near_zombified(sim: &mut Sim, i: usize) -> bool {
    match sim.brain_entity(i, Memory::NearestVisibleZombified) {
        Some(z) => sim.closer_than(i, z, 6.0),
        None => false,
    }
}

fn was_hurt_recently(sim: &Sim, j: usize) -> bool {
    sim.brain_of(j).is_some_and(|b| b.has_memory(Memory::HurtBy))
}

/// `PiglinAi.wantsToStopRiding`.
fn wants_to_stop_riding(sim: &mut Sim, i: usize, ridden: usize) -> bool {
    if !sim.is_mob(ridden) {
        return false;
    }
    !sim.living(ridden).is_baby()
        || !sim.is_alive(ridden)
        || was_hurt_recently(sim, i)
        || was_hurt_recently(sim, ridden)
        || is_piglin(sim, ridden) && sim.entities[ridden].vehicle.is_none()
}

/// `PiglinAi.wantsToDance`: after killing a hoglin, one in ten by a generator seeded with the
/// game time.
fn wants_to_dance(sim: &mut Sim, _i: usize, killed: usize) -> bool {
    if !sim.is_living(killed) || sim.living(killed).id != "minecraft:hoglin" {
        return false;
    }
    // RANDOM: `RandomSource.createThreadLocalInstance(level.getGameTime()).nextFloat() < 0.1F`.
    LegacyRandom::new(sim.game_time() as i64).next_float() < 0.1
}

/// `getAdultPiglins`: `NEARBY_ADULT_PIGLINS`.
fn adult_piglins(sim: &Sim, i: usize) -> Vec<usize> {
    match sim.brain_of(i).and_then(|b| b.get(Memory::NearbyAdultPiglins)) {
        Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
        _ => Vec::new(),
    }
}

/// `getVisibleAdultPiglins`: `NEAREST_VISIBLE_ADULT_PIGLINS`.
fn visible_adult_piglins(sim: &Sim, i: usize) -> Vec<usize> {
    match sim.brain_of(i).and_then(|b| b.get(Memory::NearestVisibleAdultPiglins)) {
        Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
        _ => Vec::new(),
    }
}

/// `BehaviorUtils.getLivingEntityFromUUIDMemory(body, ANGRY_AT)`.
fn anger_target(sim: &Sim, i: usize) -> Option<usize> {
    sim.brain_entity(i, Memory::AngryAt).filter(|&j| sim.is_living(j))
}

fn hoglins_outnumber_piglins(sim: &Sim, i: usize) -> bool {
    let b = sim.brain(i);
    let piglins = b.get_int(Memory::VisibleAdultPiglinCount).unwrap_or(0) + 1;
    let hoglins = b.get_int(Memory::VisibleAdultHoglinCount).unwrap_or(0);
    hoglins > piglins
}

// ---- Anger ----

/// `PiglinAi.dontKillAnyMoreHoglinsForAWhile`.
fn dont_kill_any_more_hoglins_for_a_while(sim: &mut Sim, i: usize) {
    // RANDOM: `TIME_BETWEEN_HUNTS.sample(body.level().getRandom())`.
    let ttl = sample(&mut sim.random, TIME_BETWEEN_HUNTS.0, TIME_BETWEEN_HUNTS.1);
    sim.brain_mut(i).set_with_expiry(Memory::HuntedRecently, MemoryValue::Bool(true), ttl as i64);
}

/// `PiglinAi.setAngerTarget`.
fn set_anger_target(sim: &mut Sim, i: usize, target: usize) {
    if !sim.sensor_entity_attackable_ignoring_line_of_sight(i, target) {
        return;
    }
    let uid = sim.entities[target].uid;
    let b = sim.brain_mut(i);
    b.erase(Memory::CantReachWalkTargetSince);
    b.set_with_expiry(Memory::AngryAt, MemoryValue::Entity(uid), 600);
    if sim.living(target).id == "minecraft:hoglin" && can_hunt(sim, i) {
        dont_kill_any_more_hoglins_for_a_while(sim, i);
    }
    if sim.is_player(target) && sim.rule_on("universal_anger", false) {
        sim.brain_mut(i).set_with_expiry(Memory::UniversalAnger, MemoryValue::Bool(true), 600);
    }
}

/// `PiglinAi.getNearestVisibleTargetablePlayer`.
fn nearest_visible_targetable_player(sim: &Sim, i: usize) -> Option<usize> {
    sim.brain_entity(i, Memory::NearestVisibleAttackablePlayer)
}

fn set_anger_target_to_nearest_targetable_player_if_found(sim: &mut Sim, i: usize, fallback: usize) {
    let t = nearest_visible_targetable_player(sim, i).unwrap_or(fallback);
    set_anger_target(sim, i, t);
}

/// `PiglinAi.setAngerTargetIfCloserThanCurrent`.
fn set_anger_target_if_closer_than_current(sim: &mut Sim, i: usize, new: usize) {
    let current = anger_target(sim, i);
    let nearest = sim.brain_nearest_target(i, current, new);
    if current != Some(nearest) {
        set_anger_target(sim, i, nearest);
    }
}

/// `PiglinAi.broadcastAngerTarget`: the nearby adult piglins, but those that may not hunt the
/// hoglin it is.
fn broadcast_anger_target(sim: &mut Sim, i: usize, target: usize) {
    let tuid = sim.entities[target].uid;
    for p in adult_piglins(sim, i).into_iter().map(|p| sim.entities[p].uid).collect::<Vec<_>>() {
        let (Some(p), Some(t)) = (sim.index_of(p), sim.index_of(tuid)) else { continue };
        if sim.brain_of(p).is_none() {
            continue;
        }
        let hoglin = sim.living(t).id == "minecraft:hoglin";
        if hoglin && (!can_hunt(sim, p) || !sim.hoglin_can_be_hunted(t)) {
            continue;
        }
        set_anger_target_if_closer_than_current(sim, p, t);
    }
}

/// `PiglinAi.broadcastUniversalAnger`.
fn broadcast_universal_anger(sim: &mut Sim, i: usize) {
    for p in adult_piglins(sim, i).into_iter().map(|p| sim.entities[p].uid).collect::<Vec<_>>() {
        let Some(p) = sim.index_of(p) else { continue };
        if sim.brain_of(p).is_none() {
            continue;
        }
        if let Some(t) = nearest_visible_targetable_player(sim, p) {
            set_anger_target(sim, p, t);
        }
    }
}

/// `PiglinAi.maybeRetaliate`.
fn maybe_retaliate(sim: &mut Sim, i: usize, attacker: usize) {
    if sim.brain(i).is_active(Activity::Avoid)
        || !sim.sensor_entity_attackable_ignoring_line_of_sight(i, attacker)
        || sim.brain_other_target_much_further(i, attacker, 4.0)
    {
        return;
    }
    if sim.is_player(attacker) && sim.rule_on("universal_anger", false) {
        set_anger_target_to_nearest_targetable_player_if_found(sim, i, attacker);
        broadcast_universal_anger(sim, i);
    } else {
        set_anger_target(sim, i, attacker);
        broadcast_anger_target(sim, i, attacker);
    }
}

/// `PiglinAi.setAvoidTargetAndDontHuntForAWhile`.
fn set_avoid_target_and_dont_hunt_for_a_while(sim: &mut Sim, i: usize, target: usize) {
    let uid = sim.entities[target].uid;
    {
        let b = sim.brain_mut(i);
        b.erase(Memory::AngryAt);
        b.erase(Memory::AttackTarget);
        b.erase(Memory::WalkTarget);
    }
    // RANDOM: `RETREAT_DURATION.sample(body.level().getRandom())`.
    let ttl = sample(&mut sim.random, RETREAT_DURATION.0, RETREAT_DURATION.1);
    sim.brain_mut(i).set_with_expiry(Memory::AvoidTarget, MemoryValue::Entity(uid), ttl as i64);
    dont_kill_any_more_hoglins_for_a_while(sim, i);
}

/// `PiglinAi.retreatFromNearestTarget`.
fn retreat_from_nearest_target(sim: &mut Sim, i: usize, new_avoid: usize) {
    let avoid = sim.brain_entity(i, Memory::AvoidTarget);
    let nearest = sim.brain_nearest_target(i, avoid, new_avoid);
    let attack = sim.brain_entity(i, Memory::AttackTarget);
    let nearest = sim.brain_nearest_target(i, attack, nearest);
    set_avoid_target_and_dont_hunt_for_a_while(sim, i, nearest);
}

/// `PiglinAi.wasHurtBy`.
fn piglin_was_hurt_by(sim: &mut Sim, i: usize, attacker: usize) {
    if is_piglin(sim, attacker) {
        return;
    }
    if offhand(sim, i).is_some() {
        stop_holding_off_hand_item(sim, i, false);
    }
    {
        let b = sim.brain_mut(i);
        b.erase(Memory::CelebrateLocation);
        b.erase(Memory::Dancing);
        b.erase(Memory::AdmiringItem);
    }
    if sim.is_player(attacker) {
        sim.brain_mut(i).set_with_expiry(Memory::AdmiringDisabled, MemoryValue::Bool(true), 400);
    }
    if let Some(avoid) = sim.brain_entity(i, Memory::AvoidTarget)
        && sim.entity_type_id(avoid) != sim.entity_type_id(attacker)
    {
        sim.brain_mut(i).erase(Memory::AvoidTarget);
    }
    if sim.living(i).is_baby() {
        let uid = sim.entities[attacker].uid;
        sim.brain_mut(i).set_with_expiry(Memory::AvoidTarget, MemoryValue::Entity(uid), 100);
        if sim.sensor_entity_attackable_ignoring_line_of_sight(i, attacker) {
            broadcast_anger_target(sim, i, attacker);
        }
    } else if sim.living(attacker).id == "minecraft:hoglin" && hoglins_outnumber_piglins(sim, i) {
        set_avoid_target_and_dont_hunt_for_a_while(sim, i, attacker);
        // `broadcastRetreat`.
        let tuid = sim.entities[attacker].uid;
        for p in visible_adult_piglins(sim, i).into_iter().map(|p| sim.entities[p].uid).collect::<Vec<_>>() {
            let (Some(p), Some(t)) = (sim.index_of(p), sim.index_of(tuid)) else { continue };
            if is_piglin(sim, p) && sim.brain_of(p).is_some() {
                retreat_from_nearest_target(sim, p, t);
            }
        }
    } else {
        maybe_retaliate(sim, i, attacker);
    }
}

/// `PiglinAi.findNearestValidAttackTarget`.
fn find_nearest_valid_attack_target(sim: &mut Sim, i: usize) -> Option<usize> {
    if is_near_zombified(sim, i) {
        return None;
    }
    if let Some(a) = anger_target(sim, i)
        && sim.sensor_entity_attackable_ignoring_line_of_sight(i, a)
    {
        return Some(a);
    }
    if sim.brain(i).has_memory(Memory::UniversalAnger)
        && let Some(p) = sim.brain_entity(i, Memory::NearestVisibleAttackablePlayer)
    {
        return Some(p);
    }
    if let Some(n) = sim.brain_entity(i, Memory::NearestVisibleNemesis) {
        return Some(n);
    }
    let p = sim.brain_entity(i, Memory::NearestTargetablePlayerNotWearingGold)?;
    sim.sensor_entity_attackable(i, p).then_some(p)
}

fn not_nearest_valid_attack_target(sim: &mut Sim, i: usize, target: usize) -> bool {
    find_nearest_valid_attack_target(sim, i) != Some(target)
}

/// `PiglinBruteAi.findNearestValidAttackTarget`.
fn brute_find_nearest_valid_attack_target(sim: &mut Sim, i: usize) -> Option<usize> {
    if let Some(a) = anger_target(sim, i)
        && sim.sensor_entity_attackable_ignoring_line_of_sight(i, a)
    {
        return Some(a);
    }
    sim.brain_entity(i, Memory::NearestVisibleAttackablePlayer)
        .or_else(|| sim.brain_entity(i, Memory::NearestVisibleNemesis))
}

fn brute_not_nearest_valid_attack_target(sim: &mut Sim, i: usize, target: usize) -> bool {
    brute_find_nearest_valid_attack_target(sim, i) != Some(target)
}

/// `PiglinAi.wantsToStopFleeing`.
fn wants_to_stop_fleeing(sim: &mut Sim, i: usize) -> bool {
    let Some(avoid) = sim.brain_entity(i, Memory::AvoidTarget) else { return true };
    if sim.is_living(avoid) && sim.living(avoid).id == "minecraft:hoglin" {
        return !hoglins_outnumber_piglins(sim, i);
    }
    if is_zombified(sim, avoid) {
        let uid = sim.entities[avoid].uid;
        return !sim.brain(i).is_memory_value(Memory::NearestVisibleZombified, &MemoryValue::Entity(uid));
    }
    false
}

// ---- Items ----

/// `PiglinAi.stopWalking`.
fn stop_walking(sim: &mut Sim, i: usize) {
    sim.brain_mut(i).erase(Memory::WalkTarget);
    sim.mob_nav_stop(i);
}

/// `spawnAtLocation(stack)`: an item where the mob stands, unless the stack is empty.
fn spawn_at_location(sim: &mut Sim, i: usize, st: Stack) {
    if st.count > 0 {
        let at = sim.entities[i].pos;
        sim.spawn_item(at, st, 10);
    }
}

/// `setItemSlotAndDropWhenKilled`.
fn set_item_slot_and_drop_when_killed(sim: &mut Sim, i: usize, slot: Slot, st: Stack) {
    sim.mob_set_item_slot(i, slot, Some(st));
    sim.mob_set_guaranteed_drop(i, slot);
}

/// `Piglin.holdInMainHand`.
fn hold_in_main_hand(sim: &mut Sim, i: usize, st: Stack) {
    set_item_slot_and_drop_when_killed(sim, i, Slot::MainHand, st);
    sim.mob_mut(i).persistent = true;
}

/// `PiglinAi.holdInOffhand`: what was in the off hand drops first.
fn hold_in_offhand(sim: &mut Sim, i: usize, st: Stack) {
    if let Some(old) = offhand(sim, i) {
        spawn_at_location(sim, i, old);
    }
    let currency = is_barter_currency(&st);
    set_item_slot_and_drop_when_killed(sim, i, Slot::OffHand, st);
    if !currency {
        sim.mob_mut(i).persistent = true;
    }
}

fn admire_gold_item(sim: &mut Sim, i: usize) {
    sim.brain_mut(i).set_with_expiry(Memory::AdmiringItem, MemoryValue::Bool(true), 119);
}

/// `PiglinAi.getRandomNearbyPos`: `LandRandomPos.getPos(body, 4, 2)`, or where it stands.
fn random_nearby_pos(sim: &mut Sim, i: usize) -> [f64; 3] {
    sim.mob_land_random_pos(i, 4, 2).unwrap_or(sim.entities[i].pos)
}

/// `throwItemsTowardPos`: each a meter above the point.
fn throw_items_toward_pos(sim: &mut Sim, i: usize, items: Vec<Stack>, at: [f64; 3]) {
    // `swing(OFF_HAND)`: only the arm's animation.
    for st in items {
        sim.behavior_throw_item(i, st, [at[0], at[1] + 1.0, at[2]]);
    }
}

/// `throwItemsTowardRandomPos`: the point is drawn even for no items.
fn throw_items_toward_random_pos(sim: &mut Sim, i: usize, items: Vec<Stack>) {
    let at = random_nearby_pos(sim, i);
    throw_items_toward_pos(sim, i, items, at);
}

/// `PiglinAi.throwItems`: toward the nearest player it sees, else a random point.
fn throw_items(sim: &mut Sim, i: usize, items: Vec<Stack>) {
    match sim.brain_entity(i, Memory::NearestVisiblePlayer) {
        Some(p) => {
            let at = sim.entities[p].pos;
            throw_items_toward_pos(sim, i, items, at);
        }
        None => throw_items_toward_random_pos(sim, i, items),
    }
}

/// `PiglinAi.putInInventory`: what does not fit (an empty stack if all does) is thrown away.
fn put_in_inventory(sim: &mut Sim, i: usize, st: Stack) {
    let empty = Stack { count: 0, ..st.clone() };
    let rest = ext_mut(sim, i).inventory.add_item(st).unwrap_or(empty);
    throw_items_toward_random_pos(sim, i, vec![rest]);
}

/// `equipItemIfPossible(...)` is not empty.
fn equip_if_possible(sim: &mut Sim, i: usize, st: Stack) -> bool {
    sim.mob_equip_item_if_possible(i, st).is_some_and(|s| s.count > 0)
}

/// `PiglinAi.stopHoldingOffHandItem(barteringEnabled)`.
fn stop_holding_off_hand_item(sim: &mut Sim, i: usize, bartering: bool) {
    let st = sim.living(i).item(Slot::OffHand).cloned().unwrap_or_else(|| Stack {
        item: "minecraft:air".into(),
        count: 0,
        max: 64,
        components: None,
    });
    sim.mob_set_item_slot(i, Slot::OffHand, None);
    if !sim.living(i).is_baby() {
        let currency = is_barter_currency(&st);
        if bartering && currency {
            // `getBarterResponseItems`: the `piglin_bartering` table, with the piglin as
            // `THIS_ENTITY`.
            let params = mob_loot_params(sim, i);
            let items = sim.loot_table("minecraft:gameplay/piglin_bartering", &params);
            throw_items(sim, i, items);
        } else if !currency && !equip_if_possible(sim, i, st.clone()) {
            put_in_inventory(sim, i, st);
        }
    } else if !equip_if_possible(sim, i, st.clone()) {
        let main = sim.living(i).item(Slot::MainHand).cloned();
        match main {
            Some(m) if is_loved(sim, &m) => put_in_inventory(sim, i, m),
            Some(m) => throw_items(sim, i, vec![m]),
            None => {
                let empty = Stack { count: 0, ..st.clone() };
                throw_items(sim, i, vec![empty]);
            }
        }
        hold_in_main_hand(sim, i, st);
    }
}

/// `PiglinAi.cancelAdmiring`: the admired item drops.
fn cancel_admiring(sim: &mut Sim, i: usize) {
    if is_admiring_item(sim, i)
        && let Some(st) = offhand(sim, i)
    {
        spawn_at_location(sim, i, st);
        sim.mob_set_item_slot(i, Slot::OffHand, None);
    }
}

/// `Piglin.canReplaceCurrentItem(newItemStack)`: against what is in the item's slot.
fn can_replace_current_item_in_slot(sim: &Sim, i: usize, new: &Stack) -> bool {
    let slot = equippable_slot(&new.item).unwrap_or(Slot::MainHand);
    match sim.living(i).item(slot).filter(|s| s.count > 0) {
        None => true,
        Some(current) => piglin_can_replace(sim, i, new, current, slot),
    }
}

/// `Piglin.canReplaceCurrentItem(new, current, slot)`: loved items and the preferred weapons
/// first, then `Mob`'s comparison.
fn piglin_can_replace(sim: &Sim, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
    if crate::loot::enchantment_level(Some(current), "minecraft:binding_curse") > 0 {
        return false;
    }
    let preferred = !sim.living(i).is_baby();
    let wanted = |st: &Stack| is_loved(sim, st) || preferred && item_in_tag(sim, st, "minecraft:piglin_preferred_weapons");
    let (new_wanted, current_wanted) = (wanted(new), wanted(current));
    if new_wanted && !current_wanted {
        true
    } else if !new_wanted && current_wanted {
        false
    } else {
        sim.mob_can_replace_current_item(i, new, current, slot)
    }
}

/// `PiglinAi.wantsToPickup`.
fn piglin_wants_to_pickup(sim: &Sim, i: usize, st: &Stack) -> bool {
    if sim.living(i).is_baby() && item_in_tag(sim, st, "minecraft:ignored_by_piglin_babies") {
        return false;
    }
    if item_in_tag(sim, st, "minecraft:piglin_repellents") {
        return false;
    }
    if is_admiring_disabled(sim, i) && sim.brain(i).has_memory(Memory::AttackTarget) {
        return false;
    }
    let not_loved_offhand = offhand(sim, i).is_none_or(|s| !is_loved(sim, &s));
    if is_barter_currency(st) {
        return not_loved_offhand;
    }
    let has_space = ext(sim, i).inventory.can_add_item(st);
    if st.item == "minecraft:gold_nugget" {
        has_space
    } else if is_food(sim, st) {
        !has_eaten_recently(sim, i) && has_space
    } else if !is_loved(sim, st) {
        can_replace_current_item_in_slot(sim, i, st)
    } else {
        not_loved_offhand && has_space
    }
}

/// `PiglinAi.pickUpItem`: a nugget stack whole, else one; loved items are admired, food eaten,
/// the rest worn or kept.
fn piglin_pick_up_item(sim: &mut Sim, i: usize, item: usize) {
    stop_walking(sim, i);
    let EntityKind::Item { stack, .. } = &sim.entities[item].kind else { return };
    let source = stack.clone();
    let taken = if source.item == "minecraft:gold_nugget" {
        sim.entities[item].alive = false;
        source
    } else {
        let left = source.count.saturating_sub(1);
        if let EntityKind::Item { stack, .. } = &mut sim.entities[item].kind {
            stack.count = left;
        }
        if left == 0 {
            sim.entities[item].alive = false;
        }
        Stack { count: 1, ..source }
    };
    if is_loved(sim, &taken) {
        sim.brain_mut(i).erase(Memory::TimeTryingToReachAdmireItem);
        hold_in_offhand(sim, i, taken);
        admire_gold_item(sim, i);
    } else if is_food(sim, &taken) && !has_eaten_recently(sim, i) {
        sim.brain_mut(i).set_with_expiry(Memory::AteRecently, MemoryValue::Bool(true), 200);
    } else if !equip_if_possible(sim, i, taken.clone()) {
        put_in_inventory(sim, i, taken);
    }
}

// ---- Behaviors ----

/// `StartAdmiringItemIfSeen`: admires a loved item it sees for a while.
#[derive(Clone, Debug)]
struct StartAdmiringItemIfSeen {
    duration: i32,
}

impl Trigger for StartAdmiringItemIfSeen {
    fn name(&self) -> &'static str {
        "StartAdmiringItemIfSeen"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleWantedItem, Memory::AdmiringItem, Memory::AdmiringDisabled, Memory::DisableWalkToAdmireItem]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::NearestVisibleWantedItem, MemoryStatus::ValuePresent),
            (Memory::AdmiringItem, MemoryStatus::ValueAbsent),
            (Memory::AdmiringDisabled, MemoryStatus::ValueAbsent),
            (Memory::DisableWalkToAdmireItem, MemoryStatus::ValueAbsent),
        ];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        let Some(j) = sim.brain_entity(me, Memory::NearestVisibleWantedItem) else { return false };
        let loved = match &sim.entities[j].kind {
            EntityKind::Item { stack, .. } => is_loved(sim, stack),
            _ => false,
        };
        if !loved {
            return false;
        }
        sim.brain_mut(me).set_with_expiry(Memory::AdmiringItem, MemoryValue::Bool(true), self.duration as i64);
        true
    }
}

/// `StartHuntingHoglin`: an adult that has not hunted lately, with no piglin about that has,
/// goes for a huntable hoglin it sees and brings the others.
#[derive(Clone, Debug)]
struct StartHuntingHoglin;

impl Trigger for StartHuntingHoglin {
    fn name(&self) -> &'static str {
        "StartHuntingHoglin"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![
            Memory::NearestVisibleHuntableHoglin,
            Memory::AngryAt,
            Memory::HuntedRecently,
            Memory::NearestVisibleAdultPiglins,
        ]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::NearestVisibleHuntableHoglin, MemoryStatus::ValuePresent),
            (Memory::AngryAt, MemoryStatus::ValueAbsent),
            (Memory::HuntedRecently, MemoryStatus::ValueAbsent),
            (Memory::NearestVisibleAdultPiglins, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) || sim.living(me).is_baby() {
            return false;
        }
        let others = visible_adult_piglins(sim, me);
        if others.iter().any(|&p| sim.brain_of(p).is_some_and(|b| b.has_memory(Memory::HuntedRecently))) {
            return false;
        }
        let Some(t) = sim.brain_entity(me, Memory::NearestVisibleHuntableHoglin) else { return false };
        set_anger_target(sim, me, t);
        dont_kill_any_more_hoglins_for_a_while(sim, me);
        broadcast_anger_target(sim, me, t);
        let others: Vec<u64> = visible_adult_piglins(sim, me).into_iter().map(|p| sim.entities[p].uid).collect();
        for p in others {
            if let Some(p) = sim.index_of(p)
                && sim.brain_of(p).is_some()
            {
                dont_kill_any_more_hoglins_for_a_while(sim, p);
            }
        }
        true
    }
}

/// `StopAdmiringIfItemTooFarAway`: with nothing in the off hand, admiring stops once the item is
/// gone or too far.
#[derive(Clone, Debug)]
struct StopAdmiringIfItemTooFarAway {
    max_distance: i32,
}

impl Trigger for StopAdmiringIfItemTooFarAway {
    fn name(&self) -> &'static str {
        "StopAdmiringIfItemTooFarAway"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AdmiringItem, Memory::NearestVisibleWantedItem]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::AdmiringItem, MemoryStatus::ValuePresent), (Memory::NearestVisibleWantedItem, MemoryStatus::Registered)];
        if !sim.brain(me).check_all(&conds) || offhand(sim, me).is_some() {
            return false;
        }
        if let Some(j) = sim.brain_entity(me, Memory::NearestVisibleWantedItem)
            && sim.closer_than(j, me, self.max_distance as f64)
        {
            return false;
        }
        sim.brain_mut(me).erase(Memory::AdmiringItem);
        true
    }
}

/// `StopAdmiringIfTiredOfTryingToReachItem`: counts the ticks spent going for the item, and
/// past the limit gives up and walks to no admired item for a while.
#[derive(Clone, Debug)]
struct StopAdmiringIfTiredOfTryingToReachItem {
    max_time: i32,
    disable_time: i32,
}

impl Trigger for StopAdmiringIfTiredOfTryingToReachItem {
    fn name(&self) -> &'static str {
        "StopAdmiringIfTiredOfTryingToReachItem"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![
            Memory::AdmiringItem,
            Memory::NearestVisibleWantedItem,
            Memory::TimeTryingToReachAdmireItem,
            Memory::DisableWalkToAdmireItem,
        ]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [
            (Memory::AdmiringItem, MemoryStatus::ValuePresent),
            (Memory::NearestVisibleWantedItem, MemoryStatus::ValuePresent),
            (Memory::TimeTryingToReachAdmireItem, MemoryStatus::Registered),
            (Memory::DisableWalkToAdmireItem, MemoryStatus::Registered),
        ];
        if !sim.brain(me).check_all(&conds) || offhand(sim, me).is_some() {
            return false;
        }
        let b = sim.brain_mut(me);
        match b.get_int(Memory::TimeTryingToReachAdmireItem) {
            None => b.set(Memory::TimeTryingToReachAdmireItem, MemoryValue::Int(0)),
            Some(t) if t > self.max_time => {
                b.erase(Memory::AdmiringItem);
                b.erase(Memory::TimeTryingToReachAdmireItem);
                b.set_with_expiry(Memory::DisableWalkToAdmireItem, MemoryValue::Bool(true), self.disable_time as i64);
            }
            Some(t) => b.set(Memory::TimeTryingToReachAdmireItem, MemoryValue::Int(t + 1)),
        }
        true
    }
}

/// `StopHoldingItemIfNoLongerAdmiring`: done admiring, it barters or keeps what is in its off
/// hand (but a shield).
#[derive(Clone, Debug)]
struct StopHoldingItemIfNoLongerAdmiring;

impl Trigger for StopHoldingItemIfNoLongerAdmiring {
    fn name(&self) -> &'static str {
        "StopHoldingItemIfNoLongerAdmiring"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AdmiringItem]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::AdmiringItem, MemoryStatus::ValueAbsent) {
            return false;
        }
        // `BLOCKS_ATTACKS`: a shield.
        if offhand(sim, me).is_none_or(|s| s.item == "minecraft:shield") {
            return false;
        }
        stop_holding_off_hand_item(sim, me, true);
        true
    }
}

/// `RememberIfHoglinWasKilled`: a hoglin attack target that is dead or dying means no hunting
/// for a while.
#[derive(Clone, Debug)]
struct RememberIfHoglinWasKilled;

impl Trigger for RememberIfHoglinWasKilled {
    fn name(&self) -> &'static str {
        "RememberIfHoglinWasKilled"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::AttackTarget, Memory::HuntedRecently]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::AttackTarget, MemoryStatus::ValuePresent), (Memory::HuntedRecently, MemoryStatus::Registered)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        if let Some(t) = sim.brain_entity(me, Memory::AttackTarget)
            && sim.living(t).id == "minecraft:hoglin"
            && sim.living(t).dead_or_dying()
        {
            // RANDOM: `TIME_BETWEEN_HUNTS.sample(body.level().getRandom())`.
            let ttl = sample(&mut sim.random, TIME_BETWEEN_HUNTS.0, TIME_BETWEEN_HUNTS.1);
            sim.brain_mut(me).set_with_expiry(Memory::HuntedRecently, MemoryValue::Bool(true), ttl as i64);
        }
        true
    }
}

/// `PiglinAi.babySometimesRideBabyHoglin`: `CopyMemoryWithExpiry` of the baby hoglin it sees
/// into `RIDE_TARGET`, for a baby whose ticker (`SetEntityLookTargetSometimes.Ticker`) comes up.
#[derive(Clone, Debug)]
struct BabySometimesRideBabyHoglin {
    ticks_until_next_start: i32,
}

impl BabySometimesRideBabyHoglin {
    fn tick_down_and_check(&mut self, r: &mut LegacyRandom) -> bool {
        if self.ticks_until_next_start == 0 {
            // RANDOM: `RIDE_START_INTERVAL.sample(e.level().getRandom())`.
            self.ticks_until_next_start = sample(r, RIDE_START_INTERVAL.0, RIDE_START_INTERVAL.1) - 1;
            false
        } else {
            self.ticks_until_next_start -= 1;
            self.ticks_until_next_start == 0
        }
    }
}

impl Trigger for BabySometimesRideBabyHoglin {
    fn name(&self) -> &'static str {
        "CopyMemoryWithExpiry"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleBabyHoglin, Memory::RideTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let conds = [(Memory::NearestVisibleBabyHoglin, MemoryStatus::ValuePresent), (Memory::RideTarget, MemoryStatus::ValueAbsent)];
        if !sim.brain(me).check_all(&conds) {
            return false;
        }
        if !(sim.living(me).is_baby() && self.tick_down_and_check(&mut sim.random)) {
            return false;
        }
        let Some(v) = sim.brain(me).get(Memory::NearestVisibleBabyHoglin).cloned() else { return false };
        // RANDOM: `RIDE_DURATION.sample(level.getRandom())`.
        let ttl = sample(&mut sim.random, RIDE_DURATION.0, RIDE_DURATION.1);
        sim.brain_mut(me).set_with_expiry(Memory::RideTarget, v, ttl as i64);
        true
    }
}

// ---- Sensors ----

/// `PiglinSpecificSensor.isValidRepellent`: a piglin repellent, a soul campfire only lit.
fn is_valid_repellent(sim: &Sim, p: Pos) -> bool {
    let s = sim.get(p);
    let info = sim.p.info(s);
    if !info.has_tag("minecraft:piglin_repellents") {
        return false;
    }
    info.id != "minecraft:soul_campfire" || sim.p.data.get(s, "lit") == Some("true")
}

/// `PiglinAi.findNearbyAdultPiglins`: the adult piglins and brutes among the living near it.
fn find_nearby_adult_piglins(sim: &Sim, me: usize) -> Vec<u64> {
    let near = sim.brain(me).get_entities(Memory::NearestLivingEntities).cloned().unwrap_or_default();
    near.into_iter()
        .filter(|&u| sim.index_of(u).is_some_and(|j| is_abstract_piglin(sim, j) && !sim.living(j).is_baby()))
        .collect()
}

/// `PiglinSpecificSensor`.
#[derive(Clone, Debug, Default)]
pub struct PiglinSpecificSensor;

impl Sensor for PiglinSpecificSensor {
    fn name(&self) -> &'static str {
        "PiglinSpecificSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![
            Memory::NearestVisibleLivingEntities,
            Memory::NearestLivingEntities,
            Memory::NearestVisibleNemesis,
            Memory::NearestTargetablePlayerNotWearingGold,
            Memory::NearestPlayerHoldingWantedItem,
            Memory::NearestVisibleHuntableHoglin,
            Memory::NearestVisibleBabyHoglin,
            Memory::NearestVisibleAdultPiglins,
            Memory::NearbyAdultPiglins,
            Memory::VisibleAdultPiglinCount,
            Memory::VisibleAdultHoglinCount,
            Memory::NearestRepellent,
        ]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let at = sim.entities[me].block_pos();
        let repellent = manhattan_ordered(at, 8, 4, 8, 20).into_iter().find(|&p| is_valid_repellent(sim, p));
        sim.brain_mut(me).set_opt(Memory::NearestRepellent, repellent.map(MemoryValue::Pos));
        let mut nemesis = None;
        let mut huntable = None;
        let mut baby_hoglin = None;
        let mut zombified = None;
        let mut not_wearing_gold = None;
        let mut holding_wanted = None;
        let mut hoglins = 0;
        let mut piglins: Vec<u64> = Vec::new();
        for j in sim.visible_find_all(me, |_, _| true) {
            let uid = sim.entities[j].uid;
            let id = sim.living(j).id.clone();
            match id.as_str() {
                "minecraft:hoglin" => {
                    if sim.living(j).is_baby() {
                        baby_hoglin.get_or_insert(uid);
                    } else {
                        hoglins += 1;
                        if huntable.is_none() && sim.hoglin_can_be_hunted(j) {
                            huntable = Some(uid);
                        }
                    }
                }
                "minecraft:piglin_brute" => piglins.push(uid),
                "minecraft:piglin" => {
                    // A baby piglin it sees counts for nothing.
                    if !sim.living(j).is_baby() {
                        piglins.push(uid);
                    }
                }
                "minecraft:player" => {
                    if not_wearing_gold.is_none() && !is_wearing_safe_armor(sim, j) && sim.can_attack(me, j) {
                        not_wearing_gold = Some(uid);
                    }
                    if holding_wanted.is_none() && !sim.is_spectator(j) && is_player_holding_loved_item(sim, j) {
                        holding_wanted = Some(uid);
                    }
                }
                _ => {
                    let nemesis_kind = matches!(id.as_str(), "minecraft:wither_skeleton" | "minecraft:wither");
                    if nemesis.is_none() && nemesis_kind {
                        nemesis = Some(uid);
                    } else if zombified.is_none() && is_zombified(sim, j) {
                        zombified = Some(uid);
                    }
                }
            }
        }
        let adults = find_nearby_adult_piglins(sim, me);
        let n = piglins.len() as i32;
        let b = sim.brain_mut(me);
        b.set_opt(Memory::NearestVisibleNemesis, nemesis.map(MemoryValue::Entity));
        b.set_opt(Memory::NearestVisibleHuntableHoglin, huntable.map(MemoryValue::Entity));
        b.set_opt(Memory::NearestVisibleBabyHoglin, baby_hoglin.map(MemoryValue::Entity));
        b.set_opt(Memory::NearestVisibleZombified, zombified.map(MemoryValue::Entity));
        b.set_opt(Memory::NearestTargetablePlayerNotWearingGold, not_wearing_gold.map(MemoryValue::Entity));
        b.set_opt(Memory::NearestPlayerHoldingWantedItem, holding_wanted.map(MemoryValue::Entity));
        b.set(Memory::NearbyAdultPiglins, MemoryValue::Entities(adults));
        b.set(Memory::NearestVisibleAdultPiglins, MemoryValue::Entities(piglins));
        b.set(Memory::VisibleAdultPiglinCount, MemoryValue::Int(n));
        b.set(Memory::VisibleAdultHoglinCount, MemoryValue::Int(hoglins));
    }
}

/// `PiglinBruteSpecificSensor`: the nearest wither skeleton or wither it sees, and the adult
/// piglins near it.
#[derive(Clone, Debug, Default)]
pub struct PiglinBruteSpecificSensor;

impl Sensor for PiglinBruteSpecificSensor {
    fn name(&self) -> &'static str {
        "PiglinBruteSpecificSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleLivingEntities, Memory::NearestVisibleNemesis, Memory::NearbyAdultPiglins]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let nemesis = sim.visible_find_closest(me, |s, j| {
            matches!(s.living(j).id.as_str(), "minecraft:wither_skeleton" | "minecraft:wither")
        });
        let nemesis = nemesis.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        let adults = find_nearby_adult_piglins(sim, me);
        let b = sim.brain_mut(me);
        b.set_opt(Memory::NearestVisibleNemesis, nemesis);
        b.set(Memory::NearbyAdultPiglins, MemoryValue::Entities(adults));
    }
}

// ---- Brains ----

/// `createLookBehaviors` and `DoNothing(30, 60)` (`createIdleLookBehaviors`).
fn idle_look(sim: &mut Sim, brute: bool) -> GateBehavior {
    let mut list = vec![
        (set_entity_look_target(LookFilter::Type("minecraft:player"), 8.0), 1),
        (set_entity_look_target(LookFilter::Type("minecraft:piglin"), 8.0), 1),
    ];
    if brute {
        list.push((set_entity_look_target(LookFilter::Type("minecraft:piglin_brute"), 8.0), 1));
    }
    list.push((set_entity_look_target(LookFilter::Any, 8.0), 1));
    list.push((DoNothing::boxed(30, 60), 1));
    run_one(sim, Vec::new(), list)
}

/// `PiglinAi.createIdleMovementBehaviors`.
fn piglin_idle_movement(sim: &mut Sim) -> GateBehavior {
    run_one(
        sim,
        Vec::new(),
        vec![
            (random_stroll(0.6), 2),
            (interact_with_type("minecraft:piglin", 8, Memory::InteractionTarget, 0.6, 2), 2),
            (trigger_if(doesnt_see_player_holding_loved_item, Some(set_walk_target_from_look_target(0.6, 3))), 2),
            (DoNothing::boxed(30, 60), 1),
        ],
    )
}

fn avoid_repellent() -> Box<dyn BehaviorControl> {
    set_walk_target_away_from(Memory::NearestRepellent, 1.0, 8, false)
}

fn look_at_player_holding_loved_item(dist: f32) -> Box<dyn BehaviorControl> {
    set_entity_look_target(LookFilter::Pred(is_player_holding_loved_item), dist)
}

fn make_piglin_brain(sim: &mut Sim, i: usize) -> Brain {
    let core = priorities(
        0,
        vec![
            look_at_target_sink(45, 90),
            move_to_target_sink(None),
            interact_with_door(),
            copy_memory_with_expiry(is_baby, Memory::NearestVisibleNemesis, Memory::AvoidTarget, AVOID_DURATION),
            copy_memory_with_expiry(is_near_zombified, Memory::NearestVisibleZombified, Memory::AvoidTarget, AVOID_DURATION),
            OneShot::boxed(StopHoldingItemIfNoLongerAdmiring),
            OneShot::boxed(StartAdmiringItemIfSeen { duration: 119 }),
            start_celebrating_if_target_dead(300, wants_to_dance),
            stop_being_angry_if_target_dead(),
        ],
    );
    let idle_look_1 = idle_look(sim, false);
    let idle_move_1 = piglin_idle_movement(sim);
    let idle = priorities(
        10,
        vec![
            look_at_player_holding_loved_item(14.0),
            start_attacking(is_adult, find_nearest_valid_attack_target),
            trigger_if(|s, i| can_hunt(s, i), Some(OneShot::boxed(StartHuntingHoglin))),
            avoid_repellent(),
            OneShot::boxed(BabySometimesRideBabyHoglin { ticks_until_next_start: 0 }),
            idle_look_1.boxed(),
            idle_move_1.boxed(),
            set_look_and_interact("minecraft:player", 4),
        ],
    );
    let admire = priorities(
        10,
        vec![
            go_to_wanted_item(not_holding_loved_in_offhand, 1.0, true, 9),
            OneShot::boxed(StopAdmiringIfItemTooFarAway { max_distance: 9 }),
            OneShot::boxed(StopAdmiringIfTiredOfTryingToReachItem { max_time: 200, disable_time: 200 }),
        ],
    );
    let fight = priorities(
        10,
        vec![
            stop_attacking_if_target_invalid(not_nearest_valid_attack_target, |_, _, _| {}, true),
            trigger_if(has_crossbow, Some(back_up_if_too_close(5, 0.75))),
            set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.0, piglin_holds_non_melee),
            spear_approach(1.0, 10.0),
            spear_attack(1.0, 1.0, 2.0),
            spear_retreat(1.0),
            melee_attack(|_, _| true, 20, piglin_holds_non_melee),
            crossbow_attack(piglin_holds_non_melee),
            OneShot::boxed(RememberIfHoglinWasKilled),
            erase_memory_if(is_near_zombified, Memory::AttackTarget),
        ],
    );
    let celebrate_move = run_one(
        sim,
        Vec::new(),
        vec![
            (set_entity_look_target(LookFilter::Type("minecraft:piglin"), 8.0), 1),
            (random_stroll_within(0.6, 2, 1), 1),
            (DoNothing::boxed(10, 20), 1),
        ],
    );
    let celebrate = priorities(
        10,
        vec![
            avoid_repellent(),
            look_at_player_holding_loved_item(14.0),
            start_attacking(is_adult, find_nearest_valid_attack_target),
            trigger_if(not_dancing, Some(go_to_target_location(Memory::CelebrateLocation, 2, 1.0))),
            trigger_if(is_dancing, Some(go_to_target_location(Memory::CelebrateLocation, 4, 0.6))),
            celebrate_move.boxed(),
        ],
    );
    let idle_look_2 = idle_look(sim, false);
    let idle_move_2 = piglin_idle_movement(sim);
    let avoid = priorities(
        10,
        vec![
            set_walk_target_away_from(Memory::AvoidTarget, 1.0, 12, true),
            idle_look_2.boxed(),
            idle_move_2.boxed(),
            erase_memory_if(wants_to_stop_fleeing, Memory::AvoidTarget),
        ],
    );
    let ride_look = trigger_one_shuffled(
        sim,
        vec![
            (set_entity_look_target(LookFilter::Type("minecraft:player"), 8.0), 1),
            (set_entity_look_target(LookFilter::Type("minecraft:piglin"), 8.0), 1),
            (set_entity_look_target(LookFilter::Any, 8.0), 1),
            (trigger_if(always, None), 1),
        ],
    );
    let ride = priorities(
        10,
        vec![
            mount(0.8),
            look_at_player_holding_loved_item(8.0),
            trigger_if(is_passenger, Some(ride_look)),
            dismount_or_skip_mounting(8, wants_to_stop_riding),
        ],
    );
    let mut b = Brain::new();
    for m in [
        Memory::UniversalAnger,
        Memory::AteRecently,
        Memory::SpearFleeingTime,
        Memory::SpearFleeingPosition,
        Memory::SpearChargePosition,
        Memory::SpearEngageTime,
    ] {
        b.register(m);
    }
    let r = &mut sim.entities[i].random;
    b.add_sensor(r, Box::new(NearestLivingEntitySensor));
    b.add_sensor(r, Box::new(PlayerSensor));
    b.add_sensor(r, Box::new(NearestItemSensor));
    b.add_sensor(r, Box::new(HurtBySensor));
    b.add_sensor(r, Box::new(PiglinSpecificSensor));
    b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
    b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
    b.add_activity(
        Activity::AdmireItem,
        admire,
        vec![(Memory::AdmiringItem, MemoryStatus::ValuePresent)],
        vec![Memory::AdmiringItem],
    );
    b.add_activity(
        Activity::Fight,
        fight,
        vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
        vec![Memory::AttackTarget],
    );
    b.add_activity(
        Activity::Celebrate,
        celebrate,
        vec![(Memory::CelebrateLocation, MemoryStatus::ValuePresent)],
        vec![Memory::CelebrateLocation],
    );
    b.add_activity(
        Activity::Avoid,
        avoid,
        vec![(Memory::AvoidTarget, MemoryStatus::ValuePresent)],
        vec![Memory::AvoidTarget],
    );
    b.add_activity(Activity::Ride, ride, vec![(Memory::RideTarget, MemoryStatus::ValuePresent)], vec![Memory::RideTarget]);
    b.finish();
    b
}

fn make_brute_brain(sim: &mut Sim, i: usize) -> Brain {
    let core = priorities(
        0,
        vec![look_at_target_sink(45, 90), move_to_target_sink(None), interact_with_door(), stop_being_angry_if_target_dead()],
    );
    let look = idle_look(sim, true);
    let movement = run_one(
        sim,
        Vec::new(),
        vec![
            (random_stroll(0.6), 2),
            (interact_with_type("minecraft:piglin", 8, Memory::InteractionTarget, 0.6, 2), 2),
            (interact_with_type("minecraft:piglin_brute", 8, Memory::InteractionTarget, 0.6, 2), 2),
            (stroll_to_poi(Memory::Home, 0.6, 2, 100), 2),
            (stroll_around_poi(Memory::Home, 0.6, 5), 2),
            (DoNothing::boxed(30, 60), 1),
        ],
    );
    let idle = priorities(
        10,
        vec![
            start_attacking(always, brute_find_nearest_valid_attack_target),
            look.boxed(),
            movement.boxed(),
            set_look_and_interact("minecraft:player", 4),
        ],
    );
    let fight = priorities(
        10,
        vec![
            stop_attacking_if_target_invalid(brute_not_nearest_valid_attack_target, |_, _, _| {}, true),
            set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.0, never),
            melee_attack(|_, _| true, 20, never),
        ],
    );
    let mut b = Brain::new();
    b.register(Memory::NearestVisibleAdultPiglins);
    let r = &mut sim.entities[i].random;
    b.add_sensor(r, Box::new(NearestLivingEntitySensor));
    b.add_sensor(r, Box::new(PlayerSensor));
    b.add_sensor(r, Box::new(NearestItemSensor));
    b.add_sensor(r, Box::new(HurtBySensor));
    b.add_sensor(r, Box::new(PiglinBruteSpecificSensor));
    b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
    b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
    b.add_activity(
        Activity::Fight,
        fight,
        vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
        vec![Memory::AttackTarget],
    );
    b.finish();
    b
}

// ---- AbstractPiglin ----

/// `AbstractPiglin`'s constructor: it picks up loot and opens doors, and keeps out of fire.
fn abstract_piglin_construct(sim: &mut Sim, i: usize) {
    let m = sim.mob_mut(i);
    m.can_pick_up_loot = true;
    m.set_malus(crate::path::PathType::FireInNeighbor, 16.0);
    m.set_malus(crate::path::PathType::Fire, -1.0);
    if let Some(n) = m.nav.as_mut() {
        n.set_can_open_doors(true);
    }
}

/// `AbstractPiglin.isConverting`.
fn is_converting(sim: &Sim, i: usize) -> bool {
    !ext(sim, i).immune_to_zombification && !sim.mob(i).no_ai && sim.rules.piglins_zombify
}

/// `AbstractPiglin.customServerAiStep`: the time to turn into a zombified piglin, with a
/// sound (a drawn pitch) off peaceful.
fn abstract_piglin_server_ai_step(sim: &mut Sim, i: usize) {
    if !sim.is_alive(i) {
        return;
    }
    if is_converting(sim, i) {
        ext_mut(sim, i).time_in_overworld += 1;
    } else {
        ext_mut(sim, i).time_in_overworld = 0;
    }
    if ext(sim, i).time_in_overworld > 300 {
        if sim.difficulty_id() != 0 {
            // `playConvertedSound`: `makeSound(...)`.
            sim.voice_pitch(i);
        }
        if is_piglin(sim, i) {
            // `Piglin.finishConversion`.
            cancel_admiring(sim, i);
            let items = ext_mut(sim, i).inventory.remove_all_items();
            for st in items {
                spawn_at_location(sim, i, st);
            }
        }
        // `AbstractPiglin.finishConversion`.
        let Some(j) = sim.mob_convert_to(i, "minecraft:zombified_piglin", true, true) else { return };
        sim.living_add_effect(j, EffectInstance::new("minecraft:nausea", 200, 0));
        let (from, to) = (sim.entities[i].uid, sim.entities[j].uid);
        sim.mob_finish_conversion(from, to);
    }
}

/// The note a piglin's brain leaves about its shuffled choices.
fn note_run_one(sim: &mut Sim, i: usize) {
    let p = sim.entities[i].block_pos();
    sim.note(
        p,
        "a piglin picks what to do when idle (`RunOne`) in an order drawn from generators the game seeds uniquely, \
         which the simulator cannot know",
    );
}

impl MobKind for Piglin {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PiglinExt::default()))
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        abstract_piglin_construct(sim, i);
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let b = make_piglin_brain(sim, i);
        note_run_one(sim, i);
        Some(b)
    }

    /// `Piglin.customServerAiStep`: the brain, `PiglinAi.updateActivity`, then
    /// `AbstractPiglin`'s.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        let old = sim.brain(i).active_non_core_activity();
        sim.brain_mut(i).set_active_activity_to_first_valid(&[
            Activity::AdmireItem,
            Activity::Fight,
            Activity::Avoid,
            Activity::Celebrate,
            Activity::Ride,
            Activity::Idle,
        ]);
        let new = sim.brain(i).active_non_core_activity();
        if old != new && new.is_some() {
            // `getSoundForCurrentActivity(body).ifPresent(body::makeSound)`.
            sim.voice_pitch(i);
        }
        let aggressive = sim.brain(i).has_memory(Memory::AttackTarget);
        sim.mob_mut(i).aggressive = aggressive;
        if !sim.brain(i).has_memory(Memory::RideTarget) && is_baby_riding_baby(sim, i) {
            sim.entity_stop_riding(i);
        }
        if !sim.brain(i).has_memory(Memory::CelebrateLocation) {
            sim.brain_mut(i).erase(Memory::Dancing);
        }
        let dancing = sim.brain(i).has_memory(Memory::Dancing);
        ext_mut(sim, i).dancing = dancing;
        abstract_piglin_server_ai_step(sim, i);
    }

    /// `Piglin.finalizeSpawn`: a fifth are babies (the level's generator) and the rest get a
    /// weapon (their own), then the first hunt is put off, gold armor is drawn for an adult, and
    /// the equipment may be enchanted.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        if reason != SpawnReason::Structure {
            // RANDOM: `random.nextFloat() < 0.2F` on `level.getRandom()`.
            if sim.random.next_float() < 0.2 {
                self.set_baby(sim, i, true);
            } else if !sim.living(i).is_baby() {
                // `createSpawnWeapon`.
                // RANDOM: `this.random.nextFloat() < 0.5`, then `this.random.nextInt(10) == 0`.
                let r = &mut sim.entities[i].random;
                let item = if (r.next_float() as f64) < 0.5 {
                    "minecraft:crossbow"
                } else if r.next_int(10) == 0 {
                    "minecraft:golden_spear"
                } else {
                    "minecraft:golden_sword"
                };
                let st = sim.stack_of(item);
                sim.mob_set_item_slot(i, Slot::MainHand, Some(st));
            }
        }
        // `PiglinAi.initMemories`.
        // RANDOM: `TIME_BETWEEN_HUNTS.sample(level.getRandom())`.
        let ttl = sample(&mut sim.random, TIME_BETWEEN_HUNTS.0, TIME_BETWEEN_HUNTS.1);
        if sim.brain_of(i).is_some() {
            sim.brain_mut(i).set_with_expiry(Memory::HuntedRecently, MemoryValue::Bool(true), ttl as i64);
        }
        if !sim.living(i).is_baby() {
            for (slot, item) in [
                (Slot::Head, "minecraft:golden_helmet"),
                (Slot::Chest, "minecraft:golden_chestplate"),
                (Slot::Legs, "minecraft:golden_leggings"),
                (Slot::Feet, "minecraft:golden_boots"),
            ] {
                // RANDOM: `random.nextFloat() < 0.1F` on `level.getRandom()`.
                if sim.random.next_float() < 0.1 {
                    let st = sim.stack_of(item);
                    sim.mob_set_item_slot(i, slot, Some(st));
                }
            }
        }
        let pos = sim.entities[i].block_pos();
        let diff = sim.current_difficulty_at(pos);
        sim.mob_populate_default_enchantments(i, &diff);
        sim.mob_finalize_spawn(i, reason);
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.49, 0.98, 0.78))
    }

    /// `Piglin.setBaby`: the flag and a baby's speed boost.
    fn set_baby(&self, sim: &mut Sim, i: usize, baby: bool) {
        sim.mob_mut(i).flag_baby = baby;
        let a = &mut sim.living_mut(i).attributes;
        a.remove_modifier("minecraft:movement_speed", "minecraft:baby");
        if baby {
            a.add_modifier(
                "minecraft:movement_speed",
                crate::living::Modifier {
                    id: "minecraft:baby".into(),
                    amount: 0.2f32 as f64,
                    op: crate::living::Operation::AddMultipliedBase,
                },
            );
        }
    }

    /// `hurtServer`: then `PiglinAi.wasHurtBy` a living attacker.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt
            && sim.brain_of(i).is_some()
            && let Some(a) = src.causing.and_then(|u| sim.index_of(u))
            && sim.is_living(a)
        {
            piglin_was_hurt_by(sim, i, a);
        }
        hurt
    }

    /// `Piglin.mobInteract`: an adult not admiring takes one gold ingot from the hand.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let Some(held) = sim.living(player).item(hand).cloned() else { return false };
        let can_admire = !is_admiring_disabled(sim, i)
            && !is_admiring_item(sim, i)
            && !sim.living(i).is_baby()
            && is_barter_currency(&held);
        if !can_admire {
            return false;
        }
        let taken = Stack { count: 1, ..held };
        sim.use_player_item(player, hand);
        hold_in_offhand(sim, i, taken);
        admire_gold_item(sim, i);
        stop_walking(sim, i);
        true
    }

    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        sim.rule_on("mob_griefing", true)
            && sim.mob(i).can_pick_up_loot
            && sim.brain_of(i).is_some()
            && piglin_wants_to_pickup(sim, i, stack)
    }

    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        piglin_pick_up_item(sim, i, item);
    }

    fn can_replace_current_item(&self, sim: &Sim, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
        piglin_can_replace(sim, i, new, current, slot)
    }

    /// `Piglin.getPreferredWeaponType`: none for a baby.
    fn preferred_weapon_tag(&self, sim: &Sim, i: usize) -> Option<&'static str> {
        (!sim.living(i).is_baby()).then_some("minecraft:piglin_preferred_weapons")
    }

    /// `Piglin.dropCustomDeathLoot`: then everything in its inventory.
    fn drop_custom_death_loot(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        let items = ext_mut(sim, i).inventory.remove_all_items();
        for st in items {
            spawn_at_location(sim, i, st);
        }
    }

    /// `performRangedAttack`: `performCrossbowAttack(this, 1.6F)`.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, _target: usize, _power: f32) {
        let target = sim.mob_target(i);
        sim.mob_crossbow_attack(i, target, 1.6);
        // `onCrossbowAttackPerformed`: `noActionTime = 0`.
        sim.living_mut(i).no_action_time = 0;
    }

    fn set_charging_crossbow(&self, sim: &mut Sim, i: usize, charging: bool) {
        ext_mut(sim, i).charging_crossbow = charging;
    }

    /// `Piglin.startRiding`: a baby climbs to the top of up to three riders on a hoglin.
    fn vehicle_to_ride(&self, sim: &Sim, i: usize, vehicle: usize) -> usize {
        if !sim.living(i).is_baby() || !sim.is_living(vehicle) || sim.living(vehicle).id != "minecraft:hoglin" {
            return vehicle;
        }
        let mut v = vehicle;
        for _ in 0..2 {
            match sim.entities[v].passengers.first().and_then(|&u| sim.index_of(u)) {
                Some(p) => v = p,
                None => break,
            }
        }
        v
    }

    /// `AbstractPiglin.playAmbientSound`: only when idle.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if sim.brain_of(i).is_some_and(|b| b.is_active(Activity::Idle)) {
            sim.voice_pitch(i);
        }
    }
}

/// `PiglinAi.isBabyRidingBaby`.
fn is_baby_riding_baby(sim: &Sim, i: usize) -> bool {
    if !sim.living(i).is_baby() {
        return false;
    }
    let Some(v) = sim.entities[i].vehicle.and_then(|u| sim.index_of(u)) else { return false };
    sim.is_living(v)
        && matches!(sim.living(v).id.as_str(), "minecraft:piglin" | "minecraft:hoglin")
        && sim.living(v).is_baby()
}

impl MobKind for PiglinBrute {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(PiglinExt::default()))
    }

    fn construct(&self, sim: &mut Sim, i: usize) {
        abstract_piglin_construct(sim, i);
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let b = make_brute_brain(sim, i);
        note_run_one(sim, i);
        Some(b)
    }

    /// `PiglinBrute.customServerAiStep`: the brain, `updateActivity` (a growl, a drawn pitch, on
    /// starting a fight), a growl now and then while fighting, then `AbstractPiglin`'s.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        let old = sim.brain(i).active_non_core_activity();
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Idle]);
        let new = sim.brain(i).active_non_core_activity();
        if old != new && new == Some(Activity::Fight) {
            // `playActivitySound`: `playAngrySound`.
            sim.voice_pitch(i);
        }
        let aggressive = sim.brain(i).has_memory(Memory::AttackTarget);
        sim.mob_mut(i).aggressive = aggressive;
        // `maybePlayActivitySound`.
        // RANDOM: `body.level().getRandom().nextFloat() < 0.0125`.
        if (sim.random.next_float() as f64) < 0.0125 && sim.brain(i).active_non_core_activity() == Some(Activity::Fight) {
            sim.voice_pitch(i);
        }
        abstract_piglin_server_ai_step(sim, i);
    }

    /// `PiglinBrute.finalizeSpawn`: home where it spawns and a golden axe.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let home = sim.entities[i].block_pos();
        if sim.brain_of(i).is_some() {
            sim.brain_mut(i).set(Memory::Home, MemoryValue::Pos(home));
        }
        let st = sim.stack_of("minecraft:golden_axe");
        sim.mob_set_item_slot(i, Slot::MainHand, Some(st));
        sim.mob_finalize_spawn(i, reason);
    }

    /// `hurtServer`: then `PiglinBruteAi.wasHurtBy`, which retaliates against all but piglins.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt
            && sim.brain_of(i).is_some()
            && let Some(a) = src.causing.and_then(|u| sim.index_of(u))
            && sim.is_living(a)
            && !is_abstract_piglin(sim, a)
        {
            maybe_retaliate(sim, i, a);
        }
        hurt
    }

    /// `PiglinBrute.wantsToPickUp`: only a golden axe, which it may hold.
    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        stack.item == "minecraft:golden_axe" && self.can_hold_item(sim, i, stack)
    }

    /// `AbstractPiglin.playAmbientSound`: only when idle.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if sim.brain_of(i).is_some_and(|b| b.is_active(Activity::Idle)) {
            sim.voice_pitch(i);
        }
    }
}

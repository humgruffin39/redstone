//! `Sensor` and the sensors the ported brains use: `NearestLivingEntitySensor`, `HurtBySensor`,
//! `TemptingSensor`, `AdultSensor` and `MobSensor`; and the tests
//! `NearestVisibleLivingEntities` puts the entities it holds to.
//!
//! `Sensor`'s targeting conditions are static, shared by every sensor in the game: each sensor,
//! when it ticks, sets their range to its own mob's follow range. A
//! `NearestVisibleLivingEntities` tests an entity the first time it is asked about it, with the
//! range as it is then, which may be another mob's. The simulator finds that range from when
//! each brain's sensors last ranged them ([`Sim::sensor_targeting_range`]).

use super::memory::{HurtBy, Memory, MemoryValue, NearestVisible};
use crate::Sim;
use crate::living::Slot;
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::world::Stack;
use std::fmt::Debug;

/// `Sensor.DEFAULT_SCAN_RATE`.
pub const DEFAULT_SCAN_RATE: i32 = 20;

/// `Sensor`: what a sensor does when its time comes.
pub trait Sensor: Debug + SensorClone {
    /// The class name, for debugging.
    fn name(&self) -> &'static str;

    /// `scanRate`.
    fn scan_rate(&self) -> i32 {
        DEFAULT_SCAN_RATE
    }

    /// `requires`: the memories it sets, which the brain registers.
    fn requires(&self) -> Vec<Memory>;

    /// `doTick`.
    fn do_tick(&mut self, sim: &mut Sim, me: usize);
}

pub trait SensorClone {
    fn box_clone(&self) -> Box<dyn Sensor>;
}

impl<T: Sensor + Clone + 'static> SensorClone for T {
    fn box_clone(&self) -> Box<dyn Sensor> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn Sensor> {
    fn clone(&self) -> Box<dyn Sensor> {
        self.box_clone()
    }
}

/// A sensor in a brain, with its `scanRate` and `timeToTick`.
#[derive(Clone, Debug)]
pub struct SensorSlot {
    pub scan_rate: i32,
    pub time_to_tick: i64,
    pub sensor: Box<dyn Sensor>,
}

impl SensorSlot {
    /// `Sensor.tick`: every `scanRate` ticks, ranges the shared targeting conditions to the
    /// mob's follow range and senses.
    pub fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.time_to_tick -= 1;
        if self.time_to_tick <= 0 {
            self.time_to_tick = self.scan_rate as i64;
            sim.update_targeting_condition_ranges(me);
            self.sensor.do_tick(sim, me);
        }
    }
}

impl Sim {
    /// `Sensor.updateTargetingConditionRanges`, kept as when and to what this brain ranged them.
    pub(crate) fn update_targeting_condition_ranges(&mut self, me: usize) {
        let range = self.living(me).attributes.value("minecraft:follow_range");
        let time = self.time;
        if let Some(b) = self.brain_of_mut(me) {
            b.sensor_stamp = Some((time, range));
        }
    }

    /// The range `Sensor`'s shared targeting conditions have now: the follow range of the mob
    /// whose sensor ranged them last (the latest tick, and in it the mob that ticked last), or
    /// `DEFAULT_TARGETING_RANGE` (16) if none has yet. Mobs that are gone are forgotten, and
    /// mobs are taken to tick in the order the simulator keeps them.
    pub fn sensor_targeting_range(&self) -> f64 {
        let mut best: Option<(u64, usize, f64)> = None;
        for j in 0..self.entities.len() {
            if !self.entities[j].alive {
                continue;
            }
            if let Some((t, r)) = self.brain_of(j).and_then(|b| b.sensor_stamp)
                && best.is_none_or(|(bt, bj, _)| (t, j) > (bt, bj))
            {
                best = Some((t, j, r));
            }
        }
        best.map_or(16.0, |b| b.2)
    }

    /// `Sensor.isEntityTargetable`: `TARGET_CONDITIONS`, or without testing invisibility for the
    /// mob's attack target.
    pub fn sensor_entity_targetable(&mut self, me: usize, j: usize) -> bool {
        let uid = self.entities[j].uid;
        let attacking =
            self.brain_of(me).is_some_and(|b| b.is_memory_value(Memory::AttackTarget, &MemoryValue::Entity(uid)));
        let mut t = Targeting::non_combat().range(self.sensor_targeting_range());
        if attacking {
            t = t.ignore_invisibility_testing();
        }
        self.targeting_test(&t, Some(me), j)
    }

    /// `NearestVisibleLivingEntities.lineOfSightTest` of mob `me`'s memory for entity `uid`:
    /// tested the first time, then remembered with the memory. False with no such memory.
    pub fn visible_test(&mut self, me: usize, uid: u64) -> bool {
        match self.brain_of(me).and_then(|b| b.get(Memory::NearestVisibleLivingEntities)) {
            Some(MemoryValue::Visible(v)) => {
                if let Some(&(_, r)) = v.cache.iter().find(|(u, _)| *u == uid) {
                    return r;
                }
            }
            _ => return false,
        }
        // A removed entity is not alive, so `canBeSeenByAnyone` is false.
        let r = match self.index_of(uid) {
            Some(j) => self.sensor_entity_targetable(me, j),
            None => false,
        };
        if let Some(b) = self.brain_of_mut(me)
            && let Some(slot) = b.slot_mut(Memory::NearestVisibleLivingEntities)
            && let Some(MemoryValue::Visible(v)) = slot.value.as_mut()
        {
            v.cache.push((uid, r));
        }
        r
    }

    /// The entities of mob `me`'s `NEAREST_VISIBLE_LIVING_ENTITIES`, nearest first.
    pub fn visible_entities(&self, me: usize) -> Option<Vec<u64>> {
        match self.brain_of(me)?.get(Memory::NearestVisibleLivingEntities)? {
            MemoryValue::Visible(v) => Some(v.entities.clone()),
            _ => None,
        }
    }

    /// `NearestVisibleLivingEntities.findClosest(filter)`: the first entity passing the filter
    /// and then the line of sight test, in that order. An entity that is gone cannot pass the
    /// test, so it is skipped without the filter.
    pub fn visible_find_closest(
        &mut self,
        me: usize,
        mut filter: impl FnMut(&mut Sim, usize) -> bool,
    ) -> Option<usize> {
        for uid in self.visible_entities(me)? {
            let Some(j) = self.index_of(uid) else { continue };
            if filter(self, j) && self.visible_test(me, uid) {
                return Some(j);
            }
        }
        None
    }

    /// `NearestVisibleLivingEntities.contains(entity)`.
    pub fn visible_contains(&mut self, me: usize, uid: u64) -> bool {
        self.visible_entities(me).is_some_and(|l| l.contains(&uid)) && self.visible_test(me, uid)
    }
}

/// `NearestLivingEntitySensor`: the living entities within the follow range, nearest first.
#[derive(Clone, Debug, Default)]
pub struct NearestLivingEntitySensor;

impl Sensor for NearestLivingEntitySensor {
    fn name(&self) -> &'static str {
        "NearestLivingEntitySensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestLivingEntities, Memory::NearestVisibleLivingEntities]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let r = sim.living(me).attributes.value("minecraft:follow_range");
        let area = inflate(&sim.entities[me].aabb(), r, r, r);
        let mut list: Vec<usize> =
            sim.living_in(&area, EntityFilter::Living).into_iter().filter(|&j| j != me && sim.is_alive(j)).collect();
        // `List.sort` is stable.
        list.sort_by(|&a, &b| sim.dist_sqr_between(me, a).total_cmp(&sim.dist_sqr_between(me, b)));
        let uids: Vec<u64> = list.iter().map(|&j| sim.entities[j].uid).collect();
        let b = sim.brain_mut(me);
        b.set(Memory::NearestLivingEntities, MemoryValue::Entities(uids.clone()));
        b.set(Memory::NearestVisibleLivingEntities, MemoryValue::Visible(NearestVisible::new(uids)));
    }
}

/// `HurtBySensor`: the last damage source, and the living entity behind it while it lives.
#[derive(Clone, Debug, Default)]
pub struct HurtBySensor;

impl Sensor for HurtBySensor {
    fn name(&self) -> &'static str {
        "HurtBySensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::HurtBy, Memory::HurtByEntity]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        match sim.last_damage_source(me).map(str::to_string) {
            Some(kind) => {
                let causing = sim.brain(me).last_damage_entity;
                // `getEntity() instanceof LivingEntity`: an entity gone since cannot be told,
                // but it would be erased below at once as not alive.
                let living = causing.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_living(j));
                let b = sim.brain_mut(me);
                b.set(Memory::HurtBy, MemoryValue::HurtBy(HurtBy { kind, causing }));
                if living && let Some(u) = causing {
                    b.set(Memory::HurtByEntity, MemoryValue::Entity(u));
                }
            }
            None => sim.brain_mut(me).erase(Memory::HurtBy),
        }
        if let Some(u) = sim.brain(me).get_entity(Memory::HurtByEntity)
            && !sim.index_of(u).is_some_and(|j| sim.is_alive(j))
        {
            sim.brain_mut(me).erase(Memory::HurtByEntity);
        }
    }
}

/// `TemptingSensor`'s test of an item: given the simulator, the mob and the stack.
pub type Temptation = fn(&Sim, usize, &Stack) -> bool;

/// `TemptingSensor`: the nearest player within the tempt range holding something tempting.
#[derive(Clone, Debug)]
pub struct TemptingSensor {
    pub temptations: Temptation,
}

impl TemptingSensor {
    /// `TemptingSensor.forAnimal` (`FOOD_TEMPTATIONS`): the animal's food.
    pub fn for_animal() -> TemptingSensor {
        TemptingSensor { temptations: |sim, me, st| sim.entity_is_class(me, "Animal") && sim.animal_is_food(me, st) }
    }

    fn holding_temptation(&self, sim: &Sim, me: usize, player: usize) -> bool {
        [Slot::MainHand, Slot::OffHand]
            .into_iter()
            .any(|s| sim.item_in_slot(player, s).is_some_and(|st| (self.temptations)(sim, me, st)))
    }
}

impl Sensor for TemptingSensor {
    fn name(&self) -> &'static str {
        "TemptingSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::TemptingPlayer]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        // `TEMPT_TARGETING.copy().range((float)getAttributeValue(TEMPT_RANGE))`.
        let range = sim.living(me).attributes.value("minecraft:tempt_range") as f32 as f64;
        let t = Targeting::non_combat().ignore_line_of_sight().range(range);
        let mut players = Vec::new();
        for j in sim.player_indices() {
            if sim.is_spectator(j) || !sim.targeting_test(&t, Some(me), j) || !self.holding_temptation(sim, me, j) {
                continue;
            }
            if sim.entities[me].passengers.contains(&sim.entities[j].uid) {
                continue;
            }
            players.push(j);
        }
        players.sort_by(|&a, &b| sim.dist_sqr_between(me, a).total_cmp(&sim.dist_sqr_between(me, b)));
        match players.first() {
            Some(&p) => {
                let uid = sim.entities[p].uid;
                sim.brain_mut(me).set(Memory::TemptingPlayer, MemoryValue::Entity(uid));
            }
            None => sim.brain_mut(me).erase(Memory::TemptingPlayer),
        }
    }
}

/// `AdultSensor` (`NEAREST_ADULT`): the nearest visible adult of the mob's own type.
#[derive(Clone, Debug, Default)]
pub struct AdultSensor;

impl Sensor for AdultSensor {
    fn name(&self) -> &'static str {
        "AdultSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleAdult, Memory::NearestVisibleLivingEntities]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.visible_entities(me).is_none() {
            return;
        }
        let ty = sim.entity_type_id(me);
        let adult = sim.visible_find_closest(me, |sim, j| sim.entity_type_id(j) == ty && !sim.living(j).is_baby());
        let v = adult.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(Memory::NearestVisibleAdult, v);
    }
}

/// `MobSensor`: when the mob is ready, sets a flag for a while if any nearby living entity
/// passes a test; when it is not, clears it.
#[derive(Clone, Debug)]
pub struct MobSensor {
    pub name: &'static str,
    pub scan_rate: i32,
    /// `mobTest`: given the simulator, the mob and the other entity.
    pub mob_test: fn(&Sim, usize, usize) -> bool,
    /// `readyTest`.
    pub ready_test: fn(&Sim, usize) -> bool,
    pub to_set: Memory,
    pub ttl: i64,
}

impl Sensor for MobSensor {
    fn name(&self) -> &'static str {
        self.name
    }

    fn scan_rate(&self) -> i32 {
        self.scan_rate
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestLivingEntities]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        if !(self.ready_test)(sim, me) {
            sim.brain_mut(me).erase(self.to_set);
            return;
        }
        // `checkForMobsNearby`: an entity gone since is not tested.
        let Some(MemoryValue::Entities(list)) = sim.brain(me).get(Memory::NearestLivingEntities).cloned() else {
            return;
        };
        if list.iter().any(|&u| sim.index_of(u).is_some_and(|j| (self.mob_test)(sim, me, j))) {
            sim.brain_mut(me).set_with_expiry(self.to_set, MemoryValue::Bool(true), self.ttl);
        }
    }
}

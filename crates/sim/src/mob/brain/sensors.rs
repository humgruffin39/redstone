//! More sensors (`net.minecraft.world.entity.ai.sensing`): `PlayerSensor`, `NearestItemSensor`,
//! `NearestBedSensor`, `SecondaryPoiSensor`, `NearestVisibleLivingEntitySensor` and its
//! `VillagerHostilesSensor`, `VillagerBabiesSensor`, `GolemSensor`, `AdultSensorAnyType`,
//! `IsInWaterSensor` and `DummySensor`; and `Sensor.isEntityAttackable`.

use super::memory::{Memory, MemoryValue};
use super::sensor::Sensor;
use crate::Sim;
use crate::entity::EntityKind;
use crate::mob::sensing::{Targeting, inflate};
use crate::poi::{Occupancy, PoiType};
use rdk_core::Pos;

impl Sim {
    /// `Sensor.isEntityAttackable`: `ATTACK_TARGET_CONDITIONS` at the shared range, without
    /// testing invisibility for the mob's attack target.
    pub fn sensor_entity_attackable(&mut self, me: usize, j: usize) -> bool {
        let uid = self.entities[j].uid;
        let attacking =
            self.brain_of(me).is_some_and(|b| b.is_memory_value(Memory::AttackTarget, &MemoryValue::Entity(uid)));
        let mut t = Targeting::combat().range(self.sensor_targeting_range());
        if attacking {
            t = t.ignore_invisibility_testing();
        }
        self.targeting_test(&t, Some(me), j)
    }

    /// `Sensor.isEntityAttackableIgnoringLineOfSight`.
    pub fn sensor_entity_attackable_ignoring_line_of_sight(&mut self, me: usize, j: usize) -> bool {
        let uid = self.entities[j].uid;
        let attacking =
            self.brain_of(me).is_some_and(|b| b.is_memory_value(Memory::AttackTarget, &MemoryValue::Entity(uid)));
        let mut t = Targeting::combat().range(self.sensor_targeting_range()).ignore_line_of_sight();
        if attacking {
            t = t.ignore_invisibility_testing();
        }
        self.targeting_test(&t, Some(me), j)
    }

    /// `NearestVisibleLivingEntities.findAll(predicate)`: those passing the predicate and then
    /// the line of sight test, nearest first.
    pub fn visible_find_all(&mut self, me: usize, mut filter: impl FnMut(&mut Sim, usize) -> bool) -> Vec<usize> {
        let mut out = Vec::new();
        for uid in self.visible_entities(me).unwrap_or_default() {
            let Some(j) = self.index_of(uid) else { continue };
            if filter(self, j) && self.visible_test(me, uid) {
                out.push(j);
            }
        }
        out
    }

    /// `Mob.wantsToPickUp` of mob `i`, false for a type whose own is not copied.
    pub fn mob_wants_to_pick_up(&self, i: usize, stack: &crate::world::Stack) -> bool {
        self.mob_kind(i).wants_to_pick_up(self, i, stack).unwrap_or(false)
    }
}

/// `PlayerSensor`: the players within the follow range (not spectators), nearest first; the
/// nearest the mob can see, and those it could attack.
#[derive(Clone, Debug, Default)]
pub struct PlayerSensor;

impl Sensor for PlayerSensor {
    fn name(&self) -> &'static str {
        "PlayerSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![
            Memory::NearestPlayers,
            Memory::NearestVisiblePlayer,
            Memory::NearestVisibleAttackablePlayer,
            Memory::NearestVisibleAttackablePlayers,
        ]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let range = sim.living(me).attributes.value("minecraft:follow_range");
        let mut players: Vec<usize> = sim
            .player_indices()
            .into_iter()
            .filter(|&j| !sim.is_spectator(j) && sim.closer_than(me, j, range))
            .collect();
        players.sort_by(|&a, &b| sim.dist_sqr_between(me, a).total_cmp(&sim.dist_sqr_between(me, b)));
        let uids: Vec<u64> = players.iter().map(|&j| sim.entities[j].uid).collect();
        sim.brain_mut(me).set(Memory::NearestPlayers, MemoryValue::Entities(uids));
        let visible: Vec<usize> = players.into_iter().filter(|&j| sim.sensor_entity_targetable(me, j)).collect();
        let v = visible.first().map(|&j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(Memory::NearestVisiblePlayer, v);
        let attackable: Vec<usize> = visible.into_iter().filter(|&j| sim.sensor_entity_attackable(me, j)).collect();
        let attackable: Vec<u64> = attackable.into_iter().map(|j| sim.entities[j].uid).collect();
        let first = attackable.first().map(|&u| MemoryValue::Entity(u));
        let b = sim.brain_mut(me);
        b.set(Memory::NearestVisibleAttackablePlayers, MemoryValue::Entities(attackable));
        b.set_opt(Memory::NearestVisibleAttackablePlayer, first);
    }
}

/// `NearestItemSensor`: the nearest item entity within 32 blocks that the mob wants and can see.
#[derive(Clone, Debug, Default)]
pub struct NearestItemSensor;

impl Sensor for NearestItemSensor {
    fn name(&self) -> &'static str {
        "NearestItemSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleWantedItem]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let area = inflate(&sim.entities[me].aabb(), 32.0, 16.0, 32.0);
        let mut items = sim.entities_in(&area, |e| matches!(e.kind, EntityKind::Item { .. }));
        items.sort_by(|&a, &b| sim.dist_sqr_between(me, a).total_cmp(&sim.dist_sqr_between(me, b)));
        let found = items.into_iter().find(|&j| {
            let EntityKind::Item { stack, .. } = &sim.entities[j].kind else { return false };
            sim.mob_wants_to_pick_up(me, stack) && sim.closer_than(j, me, 32.0) && sim.has_line_of_sight(me, j)
        });
        let v = found.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(Memory::NearestVisibleWantedItem, v);
    }
}

/// `NearestBedSensor`: a baby's nearest reachable bed, asking about at most four beds a scan
/// and not asking again about one for 40 ticks.
#[derive(Clone, Debug, Default)]
pub struct NearestBedSensor {
    /// `batchCache`: when each bed asked about may be asked about again.
    batch_cache: Vec<(Pos, i64)>,
    tried_count: i32,
    last_update: i64,
}

impl Sensor for NearestBedSensor {
    fn name(&self) -> &'static str {
        "NearestBedSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestBed]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        if !sim.living(me).is_baby() {
            return;
        }
        self.tried_count = 0;
        // RANDOM: `level.getGameTime() + level.getRandom().nextInt(20)`.
        self.last_update = sim.time as i64 + sim.random.next_int(20) as i64;
        let center = sim.entities[me].block_pos();
        let mut pois = Vec::new();
        for r in sim.poi_in_range(|t| t == PoiType::Home, center, 48, Occupancy::Any) {
            // `cacheTest`.
            if self.batch_cache.iter().any(|(p, _)| *p == r.pos) {
                continue;
            }
            self.tried_count += 1;
            if self.tried_count >= 5 {
                continue;
            }
            self.batch_cache.push((r.pos, self.last_update + 40));
            pois.push((r.kind, r.pos));
        }
        let path = super::behaviors::poi::find_path_to_pois(sim, me, &pois);
        if let Some(path) = path.filter(|p| p.can_reach()) {
            let target = path.target();
            if sim.poi_type_at(target).is_some() {
                sim.brain_mut(me).set(Memory::NearestBed, MemoryValue::Pos(target));
            }
        } else if self.tried_count < 5 {
            let last = self.last_update;
            self.batch_cache.retain(|&(_, t)| t >= last);
        }
    }
}

/// `SecondaryPoiSensor`: the blocks of the villager's profession's `secondaryPoi` within 4
/// blocks across and 2 up or down (a farmer's farmland), every 40 ticks.
#[derive(Clone, Debug)]
pub struct SecondaryPoiSensor {
    /// The profession's secondary blocks, given the simulator and the villager.
    pub secondary: fn(&Sim, usize) -> &'static [&'static str],
}

impl Sensor for SecondaryPoiSensor {
    fn name(&self) -> &'static str {
        "SecondaryPoiSensor"
    }

    fn scan_rate(&self) -> i32 {
        40
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::SecondaryJobSite]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let center = sim.entities[me].block_pos();
        let blocks = (self.secondary)(sim, me);
        let mut sites = Vec::new();
        for x in -4..=4 {
            for y in -2..=2 {
                for z in -4..=4 {
                    let p = Pos::new(center.x + x, center.y + y, center.z + z);
                    let s = sim.get(p);
                    if blocks.iter().any(|b| sim.id_is(s, b)) {
                        sites.push(p);
                    }
                }
            }
        }
        if sites.is_empty() {
            sim.brain_mut(me).erase(Memory::SecondaryJobSite);
        } else {
            sim.brain_mut(me).set(Memory::SecondaryJobSite, MemoryValue::Positions(sites));
        }
    }
}

/// `NearestVisibleLivingEntitySensor`: the nearest visible living entity that matches, or none.
#[derive(Clone, Debug)]
pub struct NearestVisibleLivingEntitySensor {
    pub name: &'static str,
    /// `isMatchingEntity`: given the simulator, the mob and the other entity.
    pub matching: fn(&mut Sim, usize, usize) -> bool,
    /// `getMemoryToSet`.
    pub memory: Memory,
}

impl Sensor for NearestVisibleLivingEntitySensor {
    fn name(&self) -> &'static str {
        self.name
    }

    fn requires(&self) -> Vec<Memory> {
        vec![self.memory, Memory::NearestVisibleLivingEntities]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let f = self.matching;
        let found = if sim.visible_entities(me).is_some() { sim.visible_find_closest(me, |s, j| f(s, me, j)) } else { None };
        let v = found.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(self.memory, v);
    }
}

/// `VillagerHostilesSensor.ACCEPTABLE_DISTANCE_FROM_HOSTILES`.
pub const VILLAGER_HOSTILES: &[(&str, f32)] = &[
    ("minecraft:drowned", 8.0),
    ("minecraft:evoker", 12.0),
    ("minecraft:husk", 8.0),
    ("minecraft:illusioner", 12.0),
    ("minecraft:pillager", 15.0),
    ("minecraft:ravager", 12.0),
    ("minecraft:vex", 8.0),
    ("minecraft:vindicator", 10.0),
    ("minecraft:zoglin", 10.0),
    ("minecraft:zombie", 8.0),
    ("minecraft:zombie_villager", 8.0),
];

/// `VillagerHostilesSensor` (`NEAREST_HOSTILE`): the nearest visible hostile within its type's
/// distance.
pub fn villager_hostiles_sensor() -> NearestVisibleLivingEntitySensor {
    NearestVisibleLivingEntitySensor {
        name: "VillagerHostilesSensor",
        matching: |sim, me, j| {
            let ty = sim.entity_type_id(j);
            match VILLAGER_HOSTILES.iter().find(|(t, _)| *t == ty) {
                Some(&(_, d)) => sim.dist_sqr_between(j, me) <= (d * d) as f64,
                None => false,
            }
        },
        memory: Memory::NearestHostile,
    }
}

/// `VillagerBabiesSensor`: the visible baby villagers.
#[derive(Clone, Debug, Default)]
pub struct VillagerBabiesSensor;

impl Sensor for VillagerBabiesSensor {
    fn name(&self) -> &'static str {
        "VillagerBabiesSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::VisibleVillagerBabies]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let babies = sim.visible_find_all(me, |s, j| s.entity_type_id(j) == "minecraft:villager" && s.living(j).is_baby());
        let uids = babies.into_iter().map(|j| sim.entities[j].uid).collect();
        sim.brain_mut(me).set(Memory::VisibleVillagerBabies, MemoryValue::Entities(uids));
    }
}

/// `GolemSensor`: remembers for 599 ticks that an iron golem is among the nearby entities.
#[derive(Clone, Debug)]
pub struct GolemSensor {
    pub scan_rate: i32,
}

impl Default for GolemSensor {
    /// `new GolemSensor()`: every 200 ticks.
    fn default() -> GolemSensor {
        GolemSensor { scan_rate: 200 }
    }
}

impl Sim {
    /// `GolemSensor.checkForNearbyGolem`.
    pub fn check_for_nearby_golem(&mut self, me: usize) {
        let Some(list) = self.brain(me).get_entities(Memory::NearestLivingEntities).cloned() else { return };
        let present = list
            .iter()
            .any(|&u| self.index_of(u).is_some_and(|j| self.entity_type_id(j) == "minecraft:iron_golem"));
        if present {
            self.golem_detected(me);
        }
    }

    /// `GolemSensor.golemDetected`.
    pub fn golem_detected(&mut self, me: usize) {
        if let Some(b) = self.brain_of_mut(me) {
            b.set_with_expiry(Memory::GolemDetectedRecently, MemoryValue::Bool(true), 599);
        }
    }
}

impl Sensor for GolemSensor {
    fn name(&self) -> &'static str {
        "GolemSensor"
    }

    fn scan_rate(&self) -> i32 {
        self.scan_rate
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestLivingEntities, Memory::GolemDetectedRecently]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        sim.check_for_nearby_golem(me);
    }
}

/// `AdultSensorAnyType`: the nearest visible adult of any type in
/// `followable_friendly_mobs`.
#[derive(Clone, Debug, Default)]
pub struct AdultSensorAnyType;

impl Sensor for AdultSensorAnyType {
    fn name(&self) -> &'static str {
        "AdultSensorAnyType"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::NearestVisibleAdult, Memory::NearestVisibleLivingEntities]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.visible_entities(me).is_none() {
            return;
        }
        let adult = sim.visible_find_closest(me, |s, j| {
            s.entity_type_is(j, "minecraft:followable_friendly_mobs") && !s.living(j).is_baby()
        });
        let v = adult.map(|j| MemoryValue::Entity(sim.entities[j].uid));
        sim.brain_mut(me).set_opt(Memory::NearestVisibleAdult, v);
    }
}

/// `IsInWaterSensor`.
#[derive(Clone, Debug, Default)]
pub struct IsInWaterSensor;

impl Sensor for IsInWaterSensor {
    fn name(&self) -> &'static str {
        "IsInWaterSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![Memory::IsInWater]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        if sim.is_in_water(me) {
            sim.brain_mut(me).set(Memory::IsInWater, MemoryValue::Unit);
        } else {
            sim.brain_mut(me).erase(Memory::IsInWater);
        }
    }
}

/// `DummySensor`: senses nothing.
#[derive(Clone, Debug, Default)]
pub struct DummySensor;

impl Sensor for DummySensor {
    fn name(&self) -> &'static str {
        "DummySensor"
    }

    fn requires(&self) -> Vec<Memory> {
        Vec::new()
    }

    fn do_tick(&mut self, _sim: &mut Sim, _me: usize) {}
}

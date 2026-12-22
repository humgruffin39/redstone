//! `Raid` and `Raids`: how a raid starts from a player's raid omen, counts down, picks where a
//! wave comes from, spawns it, loses track of raiders, and ends won, lost or stopped.
//!
//! The boss bar and the horn only reach players: the simulator keeps neither, nor the
//! `totalHealth` the bar shows, but makes the horn's draw. A raid draws from a generator of its own, which the game seeds uniquely.

use crate::Sim;
use crate::living::EffectInstance;
use crate::mob::{MobOptions, SpawnReason};
use crate::placing::{cos, sin};
use crate::poi::{Occupancy, PoiType};
use crate::random::LegacyRandom;
use rdk_core::Pos;
use std::collections::BTreeMap;

/// `Raid.VALID_RAID_RADIUS_SQR`: how far from its center a raid counts as there.
const VALID_RAID_RADIUS_SQR: f64 = 9216.0;
/// `Raid.RAID_REMOVAL_THRESHOLD_SQR`: how far from the center a raider is lost.
const RAID_REMOVAL_THRESHOLD_SQR: f64 = 12544.0;
/// `Raid.MAX_NO_ACTION_TIME`.
const MAX_NO_ACTION_TIME: i32 = 2400;
/// `Raid.DEFAULT_MAX_RAID_OMEN_LEVEL`.
pub const MAX_RAID_OMEN_LEVEL: i32 = 5;

/// `Raid.RaidStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaidStatus {
    Ongoing,
    Victory,
    Loss,
    Stopped,
}

/// `Raid.RaiderType`: the entity type and `spawnsPerWaveBeforeBonus`, in the game's order.
const RAIDER_TYPES: [(&str, [i32; 8]); 5] = [
    ("minecraft:vindicator", [0, 0, 2, 0, 1, 4, 2, 5]),
    ("minecraft:evoker", [0, 0, 0, 0, 0, 1, 1, 2]),
    ("minecraft:pillager", [0, 4, 3, 3, 4, 4, 4, 2]),
    ("minecraft:witch", [0, 0, 0, 0, 3, 0, 0, 1]),
    ("minecraft:ravager", [0, 0, 0, 1, 0, 1, 0, 2]),
];

/// `Raid.getNumGroups` of a difficulty, by its id.
pub(crate) fn num_groups(difficulty: i32) -> i32 {
    match difficulty {
        1 => 3,
        2 => 5,
        3 => 7,
        _ => 0,
    }
}

/// A raider in a wave: its entity id, and its `isPatrolLeader`, which is still asked of one that
/// has left the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Member {
    uid: u64,
    patrol_leader: bool,
}

/// `Raid`.
#[derive(Clone, Debug)]
pub struct Raid {
    /// `groupToLeaderMap` and `groupRaiderMap`, by wave.
    leaders: BTreeMap<i32, u64>,
    groups: BTreeMap<i32, Vec<Member>>,
    /// `heroesOfTheVillage`, by entity id.
    heroes: Vec<u64>,
    pub ticks_active: i64,
    pub center: Pos,
    pub started: bool,
    pub raid_omen_level: i32,
    pub active: bool,
    pub groups_spawned: i32,
    pub post_raid_ticks: i32,
    /// `raidCooldownTicks`.
    pub cooldown: i32,
    random: LegacyRandom,
    /// `numGroups`, set by the difficulty the raid began on.
    pub num_groups: i32,
    pub status: RaidStatus,
    pub celebration_ticks: i32,
    pub wave_spawn_pos: Option<Pos>,
}

impl Raid {
    pub fn is_stopped(&self) -> bool {
        self.status == RaidStatus::Stopped
    }

    pub fn is_victory(&self) -> bool {
        self.status == RaidStatus::Victory
    }

    pub fn is_loss(&self) -> bool {
        self.status == RaidStatus::Loss
    }

    pub fn is_over(&self) -> bool {
        self.is_victory() || self.is_loss()
    }

    /// `getTotalRaidersAlive`: the raiders not yet known to be gone.
    pub fn raiders_alive(&self) -> usize {
        self.groups.values().map(Vec::len).sum()
    }

    /// `getAllRaiders`, by entity id.
    pub fn raiders(&self) -> Vec<u64> {
        self.groups.values().flatten().map(|m| m.uid).collect()
    }

    /// `getLeader(wave)`, by entity id.
    pub fn leader(&self, wave: i32) -> Option<u64> {
        self.leaders.get(&wave).copied()
    }

    /// The raid's own generator, as it stands.
    pub fn random(&self) -> LegacyRandom {
        self.random.clone()
    }

    /// `hasFirstWaveSpawned`.
    pub fn has_first_wave_spawned(&self) -> bool {
        self.groups_spawned > 0
    }

    /// `isBetweenWaves`.
    pub fn is_between_waves(&self) -> bool {
        self.has_first_wave_spawned() && self.raiders_alive() == 0 && self.cooldown > 0
    }

    /// `getEnchantOdds`.
    pub fn enchant_odds(&self) -> f32 {
        match self.raid_omen_level {
            2 => 0.1,
            3 => 0.25,
            4 => 0.5,
            5 => 0.75,
            _ => 0.0,
        }
    }

    /// `hasBonusWave`.
    fn has_bonus_wave(&self) -> bool {
        self.raid_omen_level > 1
    }

    /// `hasMoreWaves`.
    fn has_more_waves(&self) -> bool {
        if self.has_bonus_wave() {
            self.groups_spawned <= self.num_groups
        } else {
            self.groups_spawned != self.num_groups
        }
    }

    /// `shouldSpawnBonusGroup`.
    fn should_spawn_bonus_group(&self) -> bool {
        self.groups_spawned == self.num_groups && self.raiders_alive() == 0 && self.has_bonus_wave()
    }

    /// `shouldSpawnGroup`.
    fn should_spawn_group(&self) -> bool {
        self.cooldown == 0
            && (self.groups_spawned < self.num_groups || self.should_spawn_bonus_group())
            && self.raiders_alive() == 0
    }

    /// `stop`.
    fn stop(&mut self) {
        self.active = false;
        self.status = RaidStatus::Stopped;
    }

    /// `getDefaultNumSpawns` and `getPotentialBonusSpawns`: how many of a raider type a wave has.
    fn num_spawns(&mut self, kind: usize, wave: i32, bonus: bool, difficulty: i32) -> i32 {
        let (id, table) = RAIDER_TYPES[kind];
        let fixed = table[if bonus { self.num_groups } else { wave } as usize];
        let easy = difficulty == 1;
        let extra = match id {
            "minecraft:vindicator" | "minecraft:pillager" => match difficulty {
                // RANDOM: `random.nextInt(2)` on the raid's generator, on easy.
                1 => self.random.next_int(2),
                2 => 1,
                _ => 2,
            },
            "minecraft:witch" if !(easy || wave <= 2 || wave == 4) => 1,
            "minecraft:ravager" if !easy && bonus => 1,
            _ => 0,
        };
        // RANDOM: `random.nextInt(bonusSpawns + 1)` on the raid's generator, for more than none.
        fixed + if extra > 0 { self.random.next_int(extra + 1) } else { 0 }
    }
}

/// `Raids`: every raid made, which raiders point into, and the ones in `raidMap`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Raids {
    all: Vec<Raid>,
    /// The raids of `raidMap`, in the order they were added.
    map: Vec<usize>,
}

impl Raids {
    /// `Raids.CODEC`: the raids of the map, without their raiders, who join again as they load,
    /// their celebrations and the place found for the next wave.
    pub(crate) fn reload(&mut self, mut seeds: Option<&mut LegacyRandom>) {
        for r in &mut self.all {
            r.leaders.clear();
            r.groups.clear();
            if let Some(seeds) = &mut seeds {
                r.random = LegacyRandom::new(seeds.next_long());
            }
            r.celebration_ticks = 0;
            r.wave_spawn_pos = None;
        }
    }
}

/// `BlockPos.distSqr`.
fn dist_sqr(a: Pos, b: Pos) -> f64 {
    let (dx, dy, dz) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
    dx * dx + dy * dy + dz * dz
}

impl Sim {
    /// `ServerLevel.getRaidAt(pos)`: the nearest active raid with its center within 96.
    pub fn raid_at(&self, pos: Pos) -> Option<&Raid> {
        self.raid_key_at(pos).map(|k| &self.raids.all[k])
    }

    /// `ServerLevel.isRaided(pos)`.
    pub fn is_raided(&self, pos: Pos) -> bool {
        self.raid_key_at(pos).is_some()
    }

    /// The raid of key `k`, which [`crate::mob::kinds::RaiderExt::raid`] holds.
    pub(crate) fn raid(&self, k: usize) -> &Raid {
        &self.raids.all[k]
    }

    /// `Raids.getNearbyRaid(pos, 9216)`, as a key.
    pub(crate) fn raid_key_at(&self, pos: Pos) -> Option<usize> {
        let mut closest = None;
        let mut best = VALID_RAID_RADIUS_SQR;
        for &k in &self.raids.map {
            let r = &self.raids.all[k];
            let d = dist_sqr(r.center, pos);
            if r.active && d < best {
                closest = Some(k);
                best = d;
            }
        }
        closest
    }

    /// `Raids.canJoinRaid(raider)`.
    pub(crate) fn can_join_raid(&self, i: usize) -> bool {
        self.is_alive(i)
            && self.raider(i).is_some_and(|r| r.can_join_raid)
            && self.living(i).no_action_time <= MAX_NO_ACTION_TIME
    }

    /// Starts a raid at `at` as a raid omen of `level` running out on player `player` does, or
    /// makes the one there worse. Returns whether a raid is there.
    pub fn start_raid(&mut self, player: u64, at: Pos, level: i32) -> bool {
        self.add_effect(player, "raid_omen", 600, level - 1);
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i)) else { return false };
        self.create_or_extend_raid(i, at);
        self.remove_effect(player, "raid_omen");
        self.is_raided(at)
    }

    /// `Raids.createOrExtendRaid(player, raidPosition)`: a raid centered on the village about, or
    /// more of the one there, takes in the player's raid omen.
    pub(crate) fn create_or_extend_raid(&mut self, player: usize, at: Pos) {
        if self.is_spectator(player) || !self.rule_on("raids", true) || !self.dimension_type().can_start_raid {
            return;
        }
        let found = self.poi_in_range(PoiType::is_village, at, 64, Occupancy::IsOccupied);
        let center = if found.is_empty() {
            at
        } else {
            let scale = 1.0 / found.len() as f64;
            let sum = |f: fn(Pos) -> i32| found.iter().map(|r| f(r.pos) as f64).sum::<f64>() * scale;
            crate::path::containing(sum(|p| p.x), sum(|p| p.y), sum(|p| p.z))
        };
        let k = match self.raid_key_at(center) {
            Some(k) => k,
            None => self.new_raid(center),
        };
        if !self.raids.all[k].started && !self.raids.map.contains(&k) {
            self.raids.map.push(k);
            if self.raids.map.len() > 1 {
                self.note(center, "several raids tick in the order of the game's hash map; the simulator takes the order they began in");
            }
        }
        let r = &mut self.raids.all[k];
        if !r.started || r.raid_omen_level < MAX_RAID_OMEN_LEVEL {
            // `absorbRaidOmen`.
            if let Some(e) = self.living(player).effect("minecraft:raid_omen") {
                let amp = e.amplifier;
                let r = &mut self.raids.all[k];
                r.raid_omen_level = (r.raid_omen_level + amp + 1).clamp(0, MAX_RAID_OMEN_LEVEL);
            }
        }
    }

    /// `new Raid(center, difficulty)`.
    fn new_raid(&mut self, center: Pos) -> usize {
        // RANDOM: `RandomSource.create()`, then two `nextLong()` for the boss bar's
        // `Mth.createInsecureUUID`.
        let mut random = LegacyRandom::new(self.entity_seeds.next_long());
        random.next_long();
        random.next_long();
        self.raids.all.push(Raid {
            leaders: BTreeMap::new(),
            groups: BTreeMap::new(),
            heroes: Vec::new(),
            ticks_active: 0,
            center,
            started: false,
            raid_omen_level: 0,
            active: true,
            groups_spawned: 0,
            post_raid_ticks: 0,
            cooldown: 300,
            random,
            num_groups: num_groups(self.difficulty_id()),
            status: RaidStatus::Ongoing,
            celebration_ticks: 0,
            wave_spawn_pos: None,
        });
        self.raids.all.len() - 1
    }

    /// `Raids.tick`, between the fluid ticks and the chunks' random ticks.
    pub(crate) fn raids_tick(&mut self) {
        for k in self.raids.map.clone() {
            if !self.rule_on("raids", true) {
                self.raids.all[k].stop();
            }
            if self.raids.all[k].is_stopped() {
                self.raids.map.retain(|&x| x != k);
            } else {
                self.raid_tick(k);
            }
        }
    }

    /// `Raid.tick`.
    fn raid_tick(&mut self, k: usize) {
        if self.raids.all[k].is_over() {
            let r = &mut self.raids.all[k];
            r.celebration_ticks += 1;
            if r.celebration_ticks >= 600 {
                r.stop();
            }
            return;
        }
        if self.difficulty_id() == 0 {
            self.raids.all[k].stop();
            return;
        }
        // The raid stands still while its center is not loaded.
        if !self.has_chunk_at(self.raids.all[k].center) {
            return;
        }
        if !self.poi_is_village(self.raids.all[k].center) {
            self.raid_move_center(k);
        }
        // A raid with no village left is lost or stopped, but still finishes this tick.
        if !self.poi_is_village(self.raids.all[k].center) {
            let r = &mut self.raids.all[k];
            if r.groups_spawned > 0 {
                r.status = RaidStatus::Loss;
            } else {
                r.stop();
            }
        }
        let r = &mut self.raids.all[k];
        r.ticks_active += 1;
        if r.ticks_active >= 48000 {
            r.stop();
            return;
        }
        let alive = r.raiders_alive();
        if alive == 0 && r.has_more_waves() {
            if r.cooldown <= 0 {
                if r.cooldown == 0 && r.groups_spawned > 0 {
                    r.cooldown = 300;
                    return;
                }
            } else {
                // One found is given up once entities no longer tick there.
                let (found, due) = (r.wave_spawn_pos, r.cooldown % 5 == 0);
                if found.map_or(due, |p| !self.entities_tick_at(p)) {
                    let at = self.raid_find_spawn_pos(k, 8);
                    self.raids.all[k].wave_spawn_pos = at;
                }
                self.raids.all[k].cooldown -= 1;
            }
        }
        if self.raids.all[k].ticks_active % 20 == 0 {
            self.raid_update_raiders(k);
        }
        let mut sound_played = false;
        let mut attempt = 0;
        while self.raids.all[k].should_spawn_group() {
            let at = match self.raids.all[k].wave_spawn_pos {
                Some(p) => Some(p),
                None => self.raid_find_spawn_pos(k, 20),
            };
            if let Some(at) = at {
                self.raids.all[k].started = true;
                self.raid_spawn_group(k, at);
                if !sound_played {
                    // RANDOM: `this.random.nextLong()`, the horn's seed.
                    self.raids.all[k].random.next_long();
                    sound_played = true;
                }
            } else {
                attempt += 1;
            }
            if attempt > 5 {
                self.raids.all[k].stop();
                break;
            }
        }
        let r = &mut self.raids.all[k];
        if r.started && !r.has_more_waves() && alive == 0 {
            if r.post_raid_ticks < 40 {
                r.post_raid_ticks += 1;
            } else {
                r.status = RaidStatus::Victory;
                let amp = r.raid_omen_level - 1;
                for uid in r.heroes.clone() {
                    let Some(j) = self.index_of(uid).filter(|&j| self.is_living(j) && !self.is_spectator(j)) else {
                        continue;
                    };
                    let mut e = EffectInstance::new("minecraft:hero_of_the_village", 48000, amp);
                    e.visible = false;
                    self.living_add_effect(j, e);
                }
            }
        }
    }

    /// `Raid.moveRaidCenterToNearbyVillageSection`: to the middle of the nearest section within
    /// 2 that is close to a village, the first of equals in `SectionPos.cube`'s order.
    fn raid_move_center(&mut self, k: usize) {
        let c = self.raids.all[k].center;
        let s = (c.x >> 4, c.y >> 4, c.z >> 4);
        let mut best: Option<(f64, Pos)> = None;
        for z in s.2 - 2..=s.2 + 2 {
            for y in s.1 - 2..=s.1 + 2 {
                for x in s.0 - 2..=s.0 + 2 {
                    if self.poi_section_distance_to_village((x, y, z)) > 1 {
                        continue;
                    }
                    let p = Pos::new(x * 16 + 8, y * 16 + 8, z * 16 + 8);
                    let d = dist_sqr(p, c);
                    if best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, p));
                    }
                }
            }
        }
        if let Some((_, p)) = best {
            self.raids.all[k].center = p;
        }
    }

    /// `Raid.findRandomSpawnPos(level, maxTries)`: on a circle that closes in as the countdown
    /// runs, a surface a ravager may spawn on, outside the village until the last 7 seconds.
    fn raid_find_spawn_pos(&mut self, k: usize, max_tries: i32) -> Option<Pos> {
        let center = self.raids.all[k].center;
        self.chance(center, "where a raid's waves come from is drawn from a generator the game seeds uniquely");
        let seconds = self.raids.all[k].cooldown / 20;
        let how_far = 0.22f32 * seconds as f32 - 0.24;
        let step = how_far.floor() as i32;
        // RANDOM: `this.random.nextFloat() * (float) (Math.PI * 2)` on the raid's generator.
        let start = self.raids.all[k].random.next_float() * (std::f64::consts::PI * 2.0) as f32;
        for i in 0..max_tries {
            let angle = (start + std::f32::consts::PI * i as f32 / 8.0) as f64;
            let r = &mut self.raids.all[k].random;
            // RANDOM: `this.random.nextInt(3)` for x, then for z.
            let x = center.x + (cos(angle) * 32.0 * how_far).floor() as i32 + r.next_int(3) * step;
            let z = center.z + (sin(angle) * 32.0 * how_far).floor() as i32 + r.next_int(3) * step;
            let y = self.heightmap_world_surface(x, z);
            if (y - center.y).abs() > 96 {
                continue;
            }
            let p = Pos::new(x, y, z);
            if self.poi_is_village(p) && seconds > 7 {
                continue;
            }
            if !self.has_chunks_at(Pos::new(x - 10, 0, z - 10), Pos::new(x + 10, 0, z + 10)) || !self.entities_tick_at(p) {
                continue;
            }
            if self.spawn_position_ok("minecraft:ravager", p)
                || self.id_is(self.get(p.below()), "minecraft:snow") && self.is_air(self.get(p))
            {
                return Some(p);
            }
        }
        None
    }

    /// `Raid.updateRaiders`: drops the raiders that are gone, too far off, or idle outside the
    /// village for 30 of these checks.
    fn raid_update_raiders(&mut self, k: usize) {
        let center = self.raids.all[k].center;
        let members: Vec<(i32, Member)> =
            self.raids.all[k].groups.iter().flat_map(|(&w, g)| g.iter().map(move |&m| (w, m))).collect();
        for (wave, m) in members {
            let lost = match self.index_of(m.uid) {
                None => true,
                Some(i) => {
                    let at = self.entities[i].block_pos();
                    if dist_sqr(center, at) >= RAID_REMOVAL_THRESHOLD_SQR {
                        true
                    } else if self.entities[i].ticks > 600 {
                        let idle = !self.poi_is_village(at) && self.living(i).no_action_time > MAX_NO_ACTION_TIME;
                        self.raider_mut(i).is_some_and(|r| {
                            r.ticks_outside_raid += idle as i32;
                            r.ticks_outside_raid >= 30
                        })
                    } else {
                        false
                    }
                }
            };
            if lost {
                self.raid_remove(k, wave, m.uid);
                if m.patrol_leader {
                    self.raids.all[k].leaders.remove(&wave);
                }
            }
        }
    }

    /// `Raid.removeFromRaid(level, raider, ...)`.
    fn raid_remove(&mut self, k: usize, wave: i32, uid: u64) {
        let Some(g) = self.raids.all[k].groups.get_mut(&wave) else { return };
        let before = g.len();
        g.retain(|m| m.uid != uid);
        if g.len() < before
            && let Some(i) = self.index_of(uid)
            && let Some(r) = self.raider_mut(i)
        {
            r.raid = None;
        }
    }

    /// What `Raider.die` tells the raid of dying raider `i`: its wave loses its leader if it was
    /// one, a player who killed it is a hero, and it is out of the raid.
    pub(crate) fn raid_raider_died(&mut self, i: usize, killer: Option<u64>) {
        let Some((k, wave, leader)) = self.raider(i).and_then(|r| Some((r.raid?, r.wave, r.patrol_leader))) else {
            return;
        };
        if leader {
            self.raids.all[k].leaders.remove(&wave);
        }
        if let Some(j) = killer.and_then(|u| self.index_of(u)).filter(|&j| self.is_player(j)) {
            let uid = self.entities[j].uid;
            let heroes = &mut self.raids.all[k].heroes;
            if !heroes.contains(&uid) {
                heroes.push(uid);
            }
        }
        let uid = self.entities[i].uid;
        self.raid_remove(k, wave, uid);
    }

    /// `Raid.joinRaid(level, groupNumber, raider, null, true)`: a raider already in the world
    /// joins wave `wave`.
    pub(crate) fn raid_join(&mut self, k: usize, wave: i32, i: usize) {
        let uid = self.entities[i].uid;
        let Some(r) = self.raider_mut(i) else { return };
        let m = Member { uid, patrol_leader: r.patrol_leader };
        r.raid = Some(k);
        r.wave = wave;
        r.can_join_raid = true;
        r.ticks_outside_raid = 0;
        self.raid_add_wave_mob(k, wave, m);
    }

    /// `Raid.addWaveMob`: a wave is a set of raiders.
    fn raid_add_wave_mob(&mut self, k: usize, wave: i32, m: Member) {
        let g = self.raids.all[k].groups.entry(wave).or_default();
        g.retain(|x| x.uid != m.uid);
        g.push(m);
    }

    /// `Raids.getId`: the id of the raid of key `k`, until `Raids.tick` drops it. The ids count
    /// up from 1.
    pub(crate) fn raid_id(&self, k: usize) -> Option<i32> {
        self.raids.map.contains(&k).then_some(k as i32 + 1)
    }

    /// The raid of `Raider.readAdditionalSaveData`: `RaidId`'s, if there is one, which counts the
    /// raider in the wave it was in and takes a patrol leader for the wave's.
    pub(crate) fn raid_load_raider(&mut self, i: usize, id: i32) {
        let k = usize::try_from(id - 1).ok().filter(|&k| self.raid_id(k).is_some());
        let uid = self.entities[i].uid;
        let Some(r) = self.raider_mut(i) else { return };
        r.raid = k;
        let Some(k) = k else { return };
        let (wave, leads) = (r.wave, r.patrol_leader);
        self.raid_add_wave_mob(k, wave, Member { uid, patrol_leader: leads });
        if leads {
            self.raid_set_leader(k, wave, i);
        }
    }

    /// `Raid.setLeader(wave, raider)`: it wears the ominous banner, which always drops.
    pub(crate) fn raid_set_leader(&mut self, k: usize, wave: i32, i: usize) {
        let uid = self.entities[i].uid;
        let raid = &mut self.raids.all[k];
        raid.leaders.insert(wave, uid);
        if let Some(m) = raid.groups.values_mut().flatten().find(|m| m.uid == uid) {
            m.patrol_leader = true;
        }
        let banner = crate::mob::kinds::ominous_banner(self);
        self.mob_set_item_slot(i, crate::living::Slot::Head, Some(banner));
        self.mob_set_drop_chance(i, crate::living::Slot::Head, 2.0);
    }

    /// A new raider of `id` in wave `wave`: `EntityType.create`, the wave's lead if it takes it,
    /// and `Raid.joinRaid(level, groupNumber, raider, pos, false)`.
    fn raid_spawn(&mut self, k: usize, wave: i32, id: &str, pos: Pos, leader: bool) -> Option<usize> {
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5];
        let uid = self.summon_mob(id, at, &MobOptions { reason: None, ..Default::default() })?;
        let i = self.index_of(uid)?;
        if leader {
            self.raider_set_patrol_leader(i, true);
            self.raid_set_leader(k, wave, i);
        }
        self.raid_join(k, wave, i);
        let kind = self.mob_kind(i);
        kind.finalize_spawn(self, i, SpawnReason::Event);
        self.raider_apply_raid_buffs(i, k, wave);
        self.entities[i].on_ground = true;
        Some(i)
    }

    /// `Raid.spawnGroup(level, pos)`: the next wave, all in one place, its first illager leading;
    /// ravagers of waves 5 and from 7 on come with riders.
    fn raid_spawn_group(&mut self, k: usize, pos: Pos) {
        let difficulty = self.difficulty_id();
        self.chance(pos, "how many extra raiders a wave has is drawn from a generator the game seeds uniquely");
        let wave = self.raids.all[k].groups_spawned + 1;
        let bonus = self.raids.all[k].should_spawn_bonus_group();
        let mut leader_set = false;
        for (kind, (id, _)) in RAIDER_TYPES.into_iter().enumerate() {
            let n = self.raids.all[k].num_spawns(kind, wave, bonus, difficulty);
            let mut ravagers = 0;
            for _ in 0..n {
                // `canBeLeader`: any but witches and ravagers.
                let leads = !leader_set && !matches!(id, "minecraft:witch" | "minecraft:ravager");
                let Some(i) = self.raid_spawn(k, wave, id, pos, leads) else { break };
                leader_set |= leads;
                if id != "minecraft:ravager" {
                    continue;
                }
                let rider = if wave == num_groups(2) {
                    Some("minecraft:pillager")
                } else if wave >= num_groups(3) {
                    Some(if ravagers == 0 { "minecraft:evoker" } else { "minecraft:vindicator" })
                } else {
                    None
                };
                ravagers += 1;
                let vehicle = self.entities[i].uid;
                if let Some(rider) = rider
                    && let Some(r) = self.raid_spawn(k, wave, rider, pos, false)
                    && let Some(v) = self.index_of(vehicle)
                {
                    self.mob_snap_to_block(r, pos);
                    self.entity_start_riding_with(r, v, false, false);
                }
            }
        }
        let r = &mut self.raids.all[k];
        r.wave_spawn_pos = None;
        r.groups_spawned += 1;
    }

    /// `Entity.snapTo(pos, 0.0F, 0.0F)`.
    pub(crate) fn mob_snap_to_block(&mut self, i: usize, pos: Pos) {
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        self.set_entity_pos(i, at);
        self.entities[i].old_pos = at;
        let l = self.living_mut(i);
        l.y_rot = 0.0;
        l.x_rot = 0.0;
        l.y_rot_o = 0.0;
        l.x_rot_o = 0.0;
    }
}

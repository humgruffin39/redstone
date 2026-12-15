//! Monster spawners (`BaseSpawner` as `SpawnerBlockEntity` runs it): with a player near, the
//! delay counts down, then up to `SpawnCount` mobs of the next spawn data are tried at random
//! spots around the block, as many as the spawn rules and the crowd near allow.

use crate::Sim;
use crate::entity::CollCtx;
use crate::mob::{MobOptions, SpawnReason};
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

fn nbt_int(v: &Nbt) -> Option<i32> {
    match v {
        Nbt::Byte(n) => Some(*n as i32),
        Nbt::Short(n) => Some(*n as i32),
        Nbt::Int(n) => Some(*n),
        Nbt::Long(n) => Some(*n as i32),
        _ => None,
    }
}

fn nbt_f64(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Float(n) => Some(*n as f64),
        Nbt::Double(n) => Some(*n),
        n => nbt_int(n).map(|n| n as f64),
    }
}

/// An `InclusiveRange<Integer>` as `InclusiveRange.INT` reads it: one number, or
/// `min_inclusive` and `max_inclusive`. Missing, it is 0 to 15.
fn light_range(v: Option<&Nbt>) -> (i32, i32) {
    match v {
        Some(Nbt::Compound(m)) => (
            m.get("min_inclusive").and_then(nbt_int).unwrap_or(0),
            m.get("max_inclusive").and_then(nbt_int).unwrap_or(15),
        ),
        Some(n) => nbt_int(n).map_or((0, 15), |n| (n, n)),
        None => (0, 15),
    }
}

/// The types of `MobCategory.MONSTER`, the one category that is not `isFriendly`.
const MONSTERS: &[&str] = &[
    "blaze", "bogged", "breeze", "camel_husk", "cave_spider", "creaking", "creeper", "drowned", "elder_guardian",
    "ender_dragon", "enderman", "endermite", "evoker", "ghast", "giant", "guardian", "hoglin", "husk", "illusioner",
    "magma_cube", "parched", "phantom", "piglin", "piglin_brute", "pillager", "ravager", "shulker", "silverfish",
    "skeleton", "slime", "spider", "stray", "sulfur_cube", "vex", "vindicator", "warden", "witch", "wither",
    "wither_skeleton", "zoglin", "zombie", "zombie_horse", "zombie_nautilus", "zombie_villager", "zombified_piglin",
];

/// `EntityType.Builder.spawnDimensionsScale`: only slimes, magma cubes and sulfur cubes set it.
fn spawn_dimensions_scale(id: &str) -> f32 {
    match id {
        "minecraft:slime" | "minecraft:magma_cube" => 4.0,
        "minecraft:sulfur_cube" => 2.0,
        _ => 1.0,
    }
}

impl Sim {
    /// A number field of the spawner's tag, as `ValueInput.getIntOr` reads it.
    fn spawner_int(&self, pos: Pos, key: &str, default: i32) -> i32 {
        self.be_tag(pos, key).as_ref().and_then(nbt_int).unwrap_or(default)
    }

    /// `SpawnPotentials` with their weights; missing, the one entry `load` makes of the saved
    /// `SpawnData` (or an empty one).
    fn spawner_potentials(&self, pos: Pos) -> Vec<(Nbt, i32)> {
        match self.be_tag(pos, "SpawnPotentials") {
            Some(Nbt::List(l)) => l
                .into_iter()
                .filter_map(|e| match e {
                    Nbt::Compound(m) => {
                        let w = m.get("weight").and_then(nbt_int).unwrap_or(1);
                        m.get("data").cloned().map(|d| (d, w))
                    }
                    _ => None,
                })
                .filter(|(_, w)| *w > 0)
                .collect(),
            _ => {
                let empty = || Nbt::Compound([("entity".to_string(), Nbt::Compound(Default::default()))].into_iter().collect());
                vec![(self.be_tag(pos, "SpawnData").unwrap_or_else(empty), 1)]
            }
        }
    }

    /// `WeightedList.getRandom` of the spawn potentials.
    fn spawner_pick(&mut self, pos: Pos) -> Option<Nbt> {
        let list = self.spawner_potentials(pos);
        let total: i32 = list.iter().map(|(_, w)| w).sum();
        if total <= 0 {
            return None;
        }
        // RANDOM: `random.nextInt(totalWeight)` on the level's generator.
        let mut n = self.random.next_int(total);
        if list.len() > 1 {
            self.chance(pos, "which mob a spawner spawns next is drawn by chance");
        }
        for (d, w) in list {
            n -= w;
            if n < 0 {
                return Some(d);
            }
        }
        None
    }

    /// `BaseSpawner.getOrCreateNextSpawnData`.
    fn spawner_next_spawn_data(&mut self, pos: Pos) -> Nbt {
        if let Some(d) = self.be_tag(pos, "SpawnData") {
            return d;
        }
        let d = self.spawner_pick(pos).unwrap_or_else(|| Nbt::Compound(Default::default()));
        self.set_be_tag(pos, "SpawnData", Some(d.clone()));
        d
    }

    /// `BaseSpawner.delay`: a new delay between the minimum and maximum, the next spawn data
    /// drawn, and block event 1, which only the client acts on.
    fn spawner_delay(&mut self, pos: Pos) {
        let min = self.spawner_int(pos, "MinSpawnDelay", 200);
        let max = self.spawner_int(pos, "MaxSpawnDelay", 800);
        let delay = if max <= min {
            min
        } else {
            // RANDOM: `random.nextInt(maxSpawnDelay - minSpawnDelay)` on the level's generator.
            let d = min + self.random.next_int(max - min);
            self.chance(pos, "a spawner's next delay is drawn by chance");
            d
        };
        self.set_be_tag(pos, "Delay", Some(Nbt::Short(delay as i16)));
        if let Some(d) = self.spawner_pick(pos) {
            self.set_be_tag(pos, "SpawnData", Some(d));
        }
        let s = self.get(pos);
        let block = self.block(s);
        self.block_event(pos, block, 1, 0);
    }

    /// `Level.hasNearbyAlivePlayer`: a living player that is no spectator closer than `range`
    /// to `at`, or anywhere for a negative range.
    pub(crate) fn has_nearby_alive_player(&self, at: [f64; 3], range: f64) -> bool {
        self.player_indices().into_iter().any(|j| {
            if self.is_spectator(j) || !self.entities[j].alive || self.living(j).health <= 0.0 {
                return false;
            }
            let p = self.entities[j].pos;
            let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
            range < 0.0 || d < range * range
        })
    }

    /// `BaseSpawner.serverTick`.
    pub(crate) fn spawner_tick(&mut self, pos: Pos) {
        let centre = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let range = self.spawner_int(pos, "RequiredPlayerRange", 16) as f64;
        if !self.has_nearby_alive_player(centre, range) || self.p.data.settings.game_rule("spawner_blocks_work") == Some("false") {
            return;
        }
        if self.spawner_int(pos, "Delay", 20) == -1 {
            self.spawner_delay(pos);
        }
        let delay = self.spawner_int(pos, "Delay", 20);
        if delay > 0 {
            self.set_be_tag(pos, "Delay", Some(Nbt::Short((delay - 1) as i16)));
            return;
        }
        let data = self.spawner_next_spawn_data(pos);
        let Nbt::Compound(data) = data else { return self.spawner_delay(pos) };
        let entity = match data.get("entity") {
            Some(Nbt::Compound(e)) => e.clone(),
            _ => Default::default(),
        };
        let custom = match data.get("custom_spawn_rules") {
            Some(Nbt::Compound(r)) => Some((light_range(r.get("block_light_limit")), light_range(r.get("sky_light_limit")))),
            _ => None,
        };
        let count = self.spawner_int(pos, "SpawnCount", 4);
        let spawn_range = self.spawner_int(pos, "SpawnRange", 4) as f64;
        let max_nearby = self.spawner_int(pos, "MaxNearbyEntities", 6) as usize;
        let mut delayed = false;
        for _ in 0..count {
            // `EntityType.by`: no known type puts it off.
            let id = match entity.get("id") {
                Some(Nbt::String(id)) => format!("minecraft:{}", id.trim_start_matches("minecraft:")),
                _ => return self.spawner_delay(pos),
            };
            let Some(info) = crate::living::type_info(&id) else { return self.spawner_delay(pos) };
            let at = match entity.get("Pos") {
                Some(Nbt::List(l)) if l.len() == 3 => {
                    [nbt_f64(&l[0]).unwrap_or(0.0), nbt_f64(&l[1]).unwrap_or(0.0), nbt_f64(&l[2]).unwrap_or(0.0)]
                }
                _ => {
                    // RANDOM: on the level's generator, `nextDouble() - nextDouble()` for x, then
                    // `nextInt(3)` for y, then the two doubles for z.
                    let x = pos.x as f64 + (self.random.next_double() - self.random.next_double()) * spawn_range + 0.5;
                    let y = (pos.y + self.random.next_int(3) - 1) as f64;
                    let z = pos.z as f64 + (self.random.next_double() - self.random.next_double()) * spawn_range + 0.5;
                    self.chance(pos, "where a spawner tries to put a mob is drawn by chance");
                    [x, y, z]
                }
            };
            // `EntityType.getSpawnAABB`.
            let scale = spawn_dimensions_scale(&id);
            let half = (scale * info.width / 2.0) as f64;
            let height = (scale * info.height) as f64;
            let spawn_box = [at[0] - half, at[1], at[2] - half, at[0] + half, at[1] + height, at[2] + half];
            let empty = CollCtx { bottom: -f64::MAX, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false, stands_on_lava: false };
            if !self.no_collision(&spawn_box, &empty) {
                continue;
            }
            let block_pos = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            if let Some((block_light, sky_light)) = custom {
                // `getCategory().isFriendly()`: only monsters are kept off peaceful.
                if MONSTERS.contains(&id.trim_start_matches("minecraft:")) && self.difficulty_id() == 0 {
                    continue;
                }
                let b = self.block_light(block_pos);
                let s = (self.sky_light(block_pos) - self.sky_darken()).max(0);
                if !(block_light.0..=block_light.1).contains(&b) || !(sky_light.0..=sky_light.1).contains(&s) {
                    continue;
                }
            } else if !self.check_spawn_rules(&id, SpawnReason::Spawner, block_pos) {
                continue;
            }
            // `EntityType.loadEntityRecursive`: the simulator makes mobs, from their type alone.
            let opts = MobOptions { reason: None, ..Default::default() };
            let Some(uid) = self.summon_mob(&id, at, &opts) else {
                self.note(pos, format!("a spawner spawning {id}, which is not a mob, is not simulated"));
                return self.spawner_delay(pos);
            };
            let Some(i) = self.index_of(uid) else { return self.spawner_delay(pos) };
            if entity.keys().any(|k| k != "id" && k != "Pos") {
                self.note(pos, "a spawner's mob is made from its type alone; the rest of its saved data is not applied");
            }
            // The mobs of its type, but for spectators, near the spawner.
            let r = spawn_range;
            let area = [pos.x as f64 - r, pos.y as f64 - r, pos.z as f64 - r, pos.x as f64 + 1.0 + r, pos.y as f64 + 1.0 + r, pos.z as f64 + 1.0 + r];
            let near = self
                .entities_in(&area, |e| e.uid != uid)
                .into_iter()
                .filter(|&j| self.entity_type_id(j) == id && !(self.is_player(j) && self.is_spectator(j)))
                .count();
            if near >= max_nearby {
                self.entities[i].alive = false;
                return self.spawner_delay(pos);
            }
            // RANDOM: `random.nextFloat() * 360.0F` on the level's generator, its yaw.
            let yaw = self.random.next_float() * 360.0;
            {
                let l = self.living_mut(i);
                l.y_rot = yaw;
                l.x_rot = 0.0;
            }
            if custom.is_none() && !self.mob_check_spawn_rules(i, SpawnReason::Spawner) || !self.mob_check_spawn_obstruction(i) {
                self.entities[i].alive = false;
                continue;
            }
            // Only a spawn data naming nothing but the type gets `finalizeSpawn`.
            if entity.len() == 1 {
                let kind = self.mob_kind(i);
                kind.finalize_spawn(self, i, SpawnReason::Spawner);
            }
            if data.contains_key("equipment") {
                self.note(pos, "a spawner's equipment table is not applied to the mob it spawns");
            }
            // `levelEvent(2004)` and `spawnAnim` only show particles.
            let ctx = Context::of(Some(Source::Entity(uid)), None);
            self.game_event_at(GameEvent::EntityPlace, block_pos, ctx);
            delayed = true;
        }
        if delayed {
            self.spawner_delay(pos);
        }
    }
}

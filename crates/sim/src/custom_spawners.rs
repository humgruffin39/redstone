//! The overworld's custom spawners, in the order `ServerLevel.tickCustomSpawners` ticks them:
//! `PhantomSpawner`, `PatrolSpawner`, `CatSpawner`, `VillageSiege` and `WanderingTraderSpawner`.
//!
//! Like [natural spawning](crate::natural_spawner) they run only with
//! [`Rules::natural_spawning`](crate::Rules::natural_spawning).

use crate::Sim;
use crate::mob::goals::bright_outside;
use crate::mob::goals::village::{is_close_to_village, is_village, motion_blocking_no_leaves};
use crate::mob::item_spawn::FromItem;
use crate::mob::kinds::ZombieGroupData;
use crate::mob::{EntityFilter, MobOptions, SpawnReason};
use crate::poi::{Occupancy, PoiType};
use crate::random::LegacyRandom;
use rdk_core::Pos;

/// `VillageSiege.State`, without `SIEGE_CAN_ACTIVATE`, which nothing sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SiegeState {
    Tonight,
    #[default]
    Done,
}

/// `VillageSiege`'s fields.
#[derive(Clone, Copy, Debug, Default)]
struct Siege {
    set_up: bool,
    state: SiegeState,
    zombies_to_spawn: i32,
    next_spawn_time: i32,
    spawn: Pos,
}

/// `WanderingTraderSpawner`'s fields and its saved `WanderingTraderData`.
#[derive(Clone, Debug)]
struct TraderSpawner {
    random: LegacyRandom,
    tick_delay: i32,
    spawn_delay: i32,
    spawn_chance: i32,
}

/// The state of the custom spawners.
#[derive(Clone, Debug)]
pub(crate) struct CustomSpawners {
    phantom_next_tick: i32,
    patrol_next_tick: i32,
    cat_next_tick: i32,
    siege: Siege,
    trader: TraderSpawner,
}

impl Default for CustomSpawners {
    fn default() -> CustomSpawners {
        CustomSpawners {
            phantom_next_tick: 0,
            patrol_next_tick: 0,
            cat_next_tick: 0,
            siege: Siege::default(),
            trader: TraderSpawner {
                random: LegacyRandom::new(0),
                tick_delay: 1200,
                spawn_delay: 24000,
                spawn_chance: 25,
            },
        }
    }
}

impl CustomSpawners {
    /// As a new server makes them: only `WanderingTraderData` is saved.
    pub(crate) fn reload(&mut self, seed: Option<i64>) {
        let old = std::mem::take(self);
        self.trader.random = seed.map_or(old.trader.random, LegacyRandom::new);
        self.trader.spawn_delay = old.trader.spawn_delay;
        self.trader.spawn_chance = old.trader.spawn_chance;
    }

    /// Starts `WanderingTraderSpawner.random`, a generator of its own, from `seed`.
    pub(crate) fn seed(&mut self, seed: i64) {
        self.trader.random = LegacyRandom::new(seed);
    }
}

impl Sim {
    /// `ServerLevel.tickCustomSpawners`, which `ServerChunkCache.tickChunks` calls while the game
    /// rule `spawn_mobs` holds.
    pub(crate) fn tick_custom_spawners(&mut self) {
        // `MinecraftServer.createLevels` gives the other dimensions none.
        if !self.rule_on("spawn_mobs", true) || self.dimension() != crate::Dimension::Overworld {
            return;
        }
        let enemies = self.spawning_monsters();
        self.anchored(|sim| {
            sim.phantom_spawner_tick(enemies);
            sim.patrol_spawner_tick(enemies);
            sim.cat_spawner_tick();
            sim.village_siege_tick(enemies);
            sim.trader_spawner_tick();
        });
    }

    /// Sets how many ticks ago player `uid` last slept or died (the statistic
    /// `time_since_rest`), which brings phantoms from 72000 on. False when it is no player.
    pub fn set_player_time_since_rest(&mut self, uid: u64, ticks: i32) -> bool {
        let Some(p) = self.player_by_id_mut(uid) else { return false };
        p.time_since_rest = ticks;
        p.stats.insert("minecraft.custom:minecraft.time_since_rest".to_string(), ticks);
        true
    }

    /// Sets the wandering trader's saved spawn delay and chance (`WanderingTraderData`): by
    /// default 24000 ticks and 25 per cent, as in a new world.
    pub fn set_wandering_trader_data(&mut self, spawn_delay: i32, spawn_chance: i32) {
        self.custom_spawners.trader.spawn_delay = spawn_delay;
        self.custom_spawners.trader.spawn_chance = spawn_chance;
    }

    /// The wandering trader's saved spawn delay and chance.
    pub fn wandering_trader_data(&self) -> (i32, i32) {
        let t = &self.custom_spawners.trader;
        (t.spawn_delay, t.spawn_chance)
    }

    /// A mob of type `id` as its constructor leaves it, at `at`.
    fn create_mob(&mut self, id: &str, at: [f64; 3]) -> Option<usize> {
        let uid = self.summon_mob(id, at, &MobOptions { reason: None, ..Default::default() })?;
        self.index_of(uid)
    }

    /// `ServerLevel.getRandomPlayer`: any living player, spectators too.
    fn random_player(&mut self) -> Option<usize> {
        let living: Vec<usize> =
            self.player_indices().into_iter().filter(|&p| self.living(p).health > 0.0).collect();
        if living.is_empty() {
            return None;
        }
        // RANDOM: `this.random.nextInt(players.size())`.
        Some(living[self.random.next_int(living.len() as i32) as usize])
    }

    /// `(base + random.nextInt(24)) * (random.nextBoolean() ? -1 : 1)` on the level's generator.
    fn offset_either_way(&mut self, base: i32) -> i32 {
        // RANDOM: the distance, then the side.
        let d = base + self.random.next_int(24);
        if self.random.next_bool() { -d } else { d }
    }

    /// `PhantomSpawner.tick`: every one to two minutes of the night, over each player under the
    /// open sky who has not slept for three days, by a draw that grows with the time.
    fn phantom_spawner_tick(&mut self, enemies: bool) {
        if !enemies || !self.rule_on("spawn_phantoms", true) {
            return;
        }
        self.custom_spawners.phantom_next_tick -= 1;
        if self.custom_spawners.phantom_next_tick > 0 {
            return;
        }
        // RANDOM: `(60 + random.nextInt(60)) * 20`.
        self.custom_spawners.phantom_next_tick += (60 + self.random.next_int(60)) * 20;
        if self.sky_darken() < 5 {
            return;
        }
        let players: Vec<u64> = self.player_indices().into_iter().map(|p| self.entities[p].uid).collect();
        for uid in players {
            let Some(p) = self.index_of(uid) else { continue };
            if self.is_spectator(p) {
                continue;
            }
            let at = self.entities[p].block_pos();
            if at.y < self.sea_level() || !self.can_see_sky(at) {
                continue;
            }
            // RANDOM: `difficulty.isHarderThan(random.nextFloat() * 3.0F)`.
            let required = self.random.next_float() * 3.0;
            if self.effective_difficulty(at) <= required {
                continue;
            }
            let rest = self.player_state(p).map_or(0, |s| s.time_since_rest).max(1);
            // RANDOM: `random.nextInt(value) >= 72000`.
            if self.random.next_int(rest) < 72000 {
                continue;
            }
            // RANDOM: `nextInt(15)` up, then `nextInt(21)` east and south.
            let up = 20 + self.random.next_int(15);
            let east = -10 + self.random.next_int(21);
            let south = -10 + self.random.next_int(21);
            let spawn = Pos::new(at.x + east, at.y + up, at.z + south);
            if !self.is_valid_empty_spawn_block("minecraft:phantom", spawn) {
                continue;
            }
            // RANDOM: `1 + random.nextInt(difficulty.getDifficulty().getId() + 1)`.
            let size = 1 + self.random.next_int(self.difficulty_id() + 1);
            let mut group = None;
            for _ in 0..size {
                let middle = [spawn.x as f64 + 0.5, spawn.y as f64, spawn.z as f64 + 0.5];
                let Some(i) = self.create_mob("minecraft:phantom", middle) else { break };
                self.mob_snap_to_block(i, spawn);
                group = self.finalize_in_group(i, SpawnReason::Natural, group);
            }
            self.chance(at, "phantoms came for a player who has not slept, by chance");
        }
    }

    /// `PatrolSpawner.tick`: every ten to eleven minutes, by day and one time in five, pillagers
    /// 24 to 47 blocks across from a player away from any village.
    fn patrol_spawner_tick(&mut self, enemies: bool) {
        if !enemies || !self.rule_on("spawn_patrols", true) {
            return;
        }
        self.custom_spawners.patrol_next_tick -= 1;
        if self.custom_spawners.patrol_next_tick > 0 {
            return;
        }
        // RANDOM: `12000 + random.nextInt(1200)`.
        self.custom_spawners.patrol_next_tick += 12000 + self.random.next_int(1200);
        // RANDOM: `random.nextInt(5) != 0`, only by day.
        if !bright_outside(self) || self.random.next_int(5) != 0 {
            return;
        }
        let players = self.player_indices();
        if players.is_empty() {
            return;
        }
        // RANDOM: `random.nextInt(playerCount)`.
        let p = players[self.random.next_int(players.len() as i32) as usize];
        let at = self.entities[p].block_pos();
        if self.is_spectator(p) || is_close_to_village(self, at, 2) {
            return;
        }
        let x = at.x + self.offset_either_way(24);
        let z = at.z + self.offset_either_way(24);
        let mut spawn = Pos::new(x, at.y, z);
        if !self.chunks_loaded_around(spawn) || !self.can_pillager_patrol_spawn() {
            return;
        }
        let size = self.effective_difficulty(spawn).ceil() as i32 + 1;
        for k in 0..size {
            spawn.y = motion_blocking_no_leaves(self, spawn).y;
            if !self.spawn_patrol_member(spawn, k == 0) && k == 0 {
                break;
            }
            // RANDOM: `nextInt(5) - nextInt(5)` for x, then for z.
            spawn.x += self.random.next_int(5) - self.random.next_int(5);
            spawn.z += self.random.next_int(5) - self.random.next_int(5);
        }
    }

    /// `getValue(CAN_PILLAGER_PATROL_SPAWN)`: the biome's say, and not in the clock's first
    /// 120000 ticks (`Timelines.EARLY_GAME`).
    fn can_pillager_patrol_spawn(&self) -> bool {
        self.biome_flag("can_pillager_patrol_spawn", true) && self.clock() >= 120000
    }

    /// `hasChunksAt` for the 10 blocks around `p`.
    fn chunks_loaded_around(&self, p: Pos) -> bool {
        self.has_chunks_at(Pos::new(p.x - 10, 0, p.z - 10), Pos::new(p.x + 10, 0, p.z + 10))
    }

    /// `PatrolSpawner.spawnPatrolMember`.
    fn spawn_patrol_member(&mut self, pos: Pos, leader: bool) -> bool {
        let id = "minecraft:pillager";
        if !self.is_valid_empty_spawn_block(id, pos) || !self.check_spawn_rules(id, SpawnReason::Patrol, pos) {
            return false;
        }
        // The leader picks its target while it is still where its constructor left it.
        let Some(i) = self.create_mob(id, [0.0; 3]) else { return false };
        if leader {
            self.raider_set_patrol_leader(i, true);
            self.raider_find_patrol_target(i);
        }
        let at = [pos.x as f64, pos.y as f64, pos.z as f64];
        self.set_entity_pos(i, at);
        self.entities[i].old_pos = at;
        let kind = self.mob_kind(i);
        kind.finalize_spawn(self, i, SpawnReason::Patrol);
        self.chance(pos, "a pillager patrol came, by chance");
        true
    }

    /// `CatSpawner.tick`: every minute, 8 to 31 blocks across from a player, a cat for a village
    /// or a swamp hut that has too few.
    fn cat_spawner_tick(&mut self) {
        self.custom_spawners.cat_next_tick -= 1;
        if self.custom_spawners.cat_next_tick > 0 {
            return;
        }
        self.custom_spawners.cat_next_tick = 1200;
        let Some(p) = self.random_player() else { return };
        let at = self.entities[p].block_pos();
        let x = self.offset_either_way(8);
        let z = self.offset_either_way(8);
        let spawn = Pos::new(at.x + x, at.y, at.z + z);
        if !self.chunks_loaded_around(spawn) || !self.spawn_position_ok("minecraft:cat", spawn) {
            return;
        }
        let cats = |sim: &Sim, across: f64| {
            let block = [
                spawn.x as f64,
                spawn.y as f64,
                spawn.z as f64,
                spawn.x as f64 + 1.0,
                spawn.y as f64 + 1.0,
                spawn.z as f64 + 1.0,
            ];
            sim.living_in(&crate::mob::sensing::inflate(&block, across, 8.0, across), EntityFilter::Class("Cat")).len()
        };
        if is_close_to_village(self, spawn, 2) {
            let homes = self.poi_count_in_range(|t| t == PoiType::Home, spawn, 48, Occupancy::IsOccupied);
            if homes > 4 && cats(self, 48.0) < 5 {
                self.spawn_cat(spawn, false);
            }
        } else if self.in_structure_piece(spawn, "minecraft:cats_spawn_in") && cats(self, 16.0) == 0 {
            self.spawn_cat(spawn, true);
        }
    }

    /// `CatSpawner.spawnCat`: finalized before it is put in place, so where the world's middle is.
    fn spawn_cat(&mut self, pos: Pos, persistent: bool) {
        let Some(i) = self.create_mob("minecraft:cat", [0.0; 3]) else { return };
        let kind = self.mob_kind(i);
        kind.finalize_spawn(self, i, SpawnReason::Natural);
        if persistent {
            self.mob_mut(i).persistent = true;
        }
        self.mob_snap_to_block(i, pos);
        self.chance(pos, "a stray cat came, by chance");
    }

    /// `VillageSiege.tick`: one midnight in ten, twenty zombies in the village a player is in.
    fn village_siege_tick(&mut self, enemies: bool) {
        if bright_outside(self) || !enemies {
            self.custom_spawners.siege.state = SiegeState::Done;
            self.custom_spawners.siege.set_up = false;
            return;
        }
        // `ClockTimeMarkers.ROLL_VILLAGE_SIEGE`: 18000 of every 24000.
        if self.clock().rem_euclid(24000) == 18000 {
            // RANDOM: `level.getRandom().nextInt(10) == 0`.
            let tonight = self.random.next_int(10) == 0;
            self.custom_spawners.siege.state = if tonight { SiegeState::Tonight } else { SiegeState::Done };
        }
        if self.custom_spawners.siege.state == SiegeState::Done {
            return;
        }
        if !self.custom_spawners.siege.set_up {
            if !self.try_to_set_up_siege() {
                return;
            }
            self.custom_spawners.siege.set_up = true;
        }
        let siege = &mut self.custom_spawners.siege;
        if siege.next_spawn_time > 0 {
            siege.next_spawn_time -= 1;
            return;
        }
        siege.next_spawn_time = 2;
        if siege.zombies_to_spawn > 0 {
            siege.zombies_to_spawn -= 1;
            self.siege_try_spawn();
        } else {
            siege.state = SiegeState::Done;
        }
    }

    /// `VillageSiege.tryToSetupSiege`: a place 32 blocks from the first player in a village.
    fn try_to_set_up_siege(&mut self) -> bool {
        for p in self.player_indices() {
            if self.is_spectator(p) {
                continue;
            }
            let center = self.entities[p].block_pos();
            if !is_village(self, center)
                || self.biome_is(center, "minecraft:without_zombie_sieges", "whether zombies besiege a village")
            {
                continue;
            }
            for _ in 0..10 {
                // RANDOM: `random.nextFloat() * (Math.PI * 2)`.
                let angle = self.random.next_float() * (std::f64::consts::PI * 2.0) as f32;
                let across = |v: f32| (v * 32.0).floor() as i32;
                self.custom_spawners.siege.spawn = Pos::new(
                    center.x + across(crate::placing::cos(angle as f64)),
                    center.y,
                    center.z + across(crate::placing::sin(angle as f64)),
                );
                if self.siege_find_spawn_pos().is_some() {
                    self.custom_spawners.siege.next_spawn_time = 0;
                    self.custom_spawners.siege.zombies_to_spawn = 20;
                    self.chance(center, "zombies besiege the village, by chance");
                    break;
                }
            }
            return true;
        }
        false
    }

    /// `VillageSiege.findRandomSpawnPos`.
    fn siege_find_spawn_pos(&mut self) -> Option<Pos> {
        let from = self.custom_spawners.siege.spawn;
        for _ in 0..10 {
            // RANDOM: `random.nextInt(16) - 8` for x, then for z.
            let x = from.x + self.random.next_int(16) - 8;
            let z = from.z + self.random.next_int(16) - 8;
            let pos = Pos::new(x, self.heightmap_world_surface(x, z), z);
            if is_village(self, pos) && self.check_monster_spawn_rules("minecraft:zombie", SpawnReason::Event, pos) {
                return Some(pos);
            }
        }
        None
    }

    /// `VillageSiege.trySpawn`: the zombie is finalized where its constructor leaves it.
    fn siege_try_spawn(&mut self) {
        let Some(pos) = self.siege_find_spawn_pos() else { return };
        let Some(i) = self.create_mob("minecraft:zombie", [0.0; 3]) else { return };
        let uid = self.entities[i].uid;
        self.zombie_finalize_spawn(i, SpawnReason::Event, None::<ZombieGroupData>);
        let Some(i) = self.index_of(uid) else { return };
        // RANDOM: `level.getRandom().nextFloat() * 360.0F`.
        let yaw = self.random.next_float() * 360.0;
        self.mob_snap_to_block(i, pos);
        self.snap_rotation(i, yaw);
    }

    /// `WanderingTraderSpawner.tick`: once a day, by a chance that grows until one comes. The
    /// draws are on a generator of its own.
    fn trader_spawner_tick(&mut self) {
        if !self.rule_on("spawn_wandering_traders", true) {
            return;
        }
        let t = &mut self.custom_spawners.trader;
        t.tick_delay -= 1;
        if t.tick_delay > 0 {
            return;
        }
        t.tick_delay = 1200;
        t.spawn_delay -= 1200;
        if t.spawn_delay > 0 {
            return;
        }
        t.spawn_delay = 24000;
        let chance = t.spawn_chance;
        t.spawn_chance = (chance + 25).clamp(25, 75);
        // RANDOM: `this.random.nextInt(100) <= chanceToSpawn`.
        if t.random.next_int(100) <= chance && self.spawn_wandering_trader() {
            self.custom_spawners.trader.spawn_chance = 25;
        }
    }

    /// `WanderingTraderSpawner.spawn`: near a bell within 48 of a player, or near the player.
    fn spawn_wandering_trader(&mut self) -> bool {
        let Some(p) = self.random_player() else { return true };
        // RANDOM: `this.random.nextInt(10) != 0`.
        if self.custom_spawners.trader.random.next_int(10) != 0 {
            return false;
        }
        let at = self.entities[p].block_pos();
        let reference =
            self.poi_find(|t| t == PoiType::Meeting, |_, _| true, at, 48, Occupancy::Any).unwrap_or(at);
        let Some(pos) = self.trader_spawn_position_near(reference, 48) else { return false };
        if !self.trader_has_enough_space(pos)
            || self.biome_is(pos, "minecraft:without_wandering_trader_spawns", "whether a wandering trader comes")
        {
            return false;
        }
        let trader = "minecraft:wandering_trader";
        let Some(i) = self.spawn_mob_from_item(trader, pos, SpawnReason::Event, false, false, FromItem::Nothing) else {
            return false;
        };
        let uid = self.entities[i].uid;
        for _ in 0..2 {
            let Some(i) = self.index_of(uid) else { break };
            // `tryToSpawnLlamaFor`.
            let near = self.entities[i].block_pos();
            let Some(pos) = self.trader_spawn_position_near(near, 4) else { continue };
            let llama = "minecraft:trader_llama";
            if let Some(l) = self.spawn_mob_from_item(llama, pos, SpawnReason::Event, false, false, FromItem::Nothing) {
                let Some(t) = self.index_of(uid) else { break };
                self.leash_to(l, t);
            }
        }
        self.trader_set_despawn_delay(uid, 48000);
        self.trader_set_wander_target(uid, Some(reference));
        if let Some(i) = self.index_of(uid) {
            self.mob_mut(i).restrict_to(reference, 16);
        }
        self.chance(pos, "a wandering trader came, by chance");
        true
    }

    /// `findSpawnPositionNear`.
    fn trader_spawn_position_near(&mut self, reference: Pos, radius: i32) -> Option<Pos> {
        for _ in 0..10 {
            // RANDOM: `this.random.nextInt(radius * 2) - radius` for x, then for z.
            let r = &mut self.custom_spawners.trader.random;
            let x = reference.x + r.next_int(radius * 2) - radius;
            let z = reference.z + r.next_int(radius * 2) - radius;
            let pos = motion_blocking_no_leaves(self, Pos::new(x, 0, z));
            if self.spawn_position_ok("minecraft:wandering_trader", pos) {
                return Some(pos);
            }
        }
        None
    }

    /// `hasEnoughSpace`: nothing to collide with in the two by three by two blocks from `pos` on.
    fn trader_has_enough_space(&self, pos: Pos) -> bool {
        let mut cells = (0..2).flat_map(|x| (0..3).flat_map(move |y| (0..2).map(move |z| Pos::new(x, y, z))));
        cells.all(|d| {
            let at = pos + d;
            self.collision_boxes(self.get(at), at, &crate::entity::CollCtx::EMPTY).is_empty()
        })
    }
}

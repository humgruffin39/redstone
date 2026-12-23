//! Natural spawning (`NaturalSpawner`, and the spawning half of `ServerChunkCache.tickChunks`):
//! each tick, the chunks around the players are shuffled, and in each a mob group of every
//! category still under its caps is tried at a random spot.
//!
//! It runs only with [`Rules::natural_spawning`]. The simulator holds a build and not the land
//! around it, so mobs come only where blocks are: every chunk in range counts as loaded, unless
//! [`Rules::chunks`](crate::Rules::chunks) says otherwise, and one
//! with no blocks is a chunk of the void, where the spot drawn is below the world and nothing
//! spawns. In a world with land there, mobs would spawn on it and fill the caps.
//!
//! What spawns is the biome's `natural_mob_spawns` in the game data
//! ([`Rules::biome_id`]), or that of a structure told of with
//! [`Sim::add_generated_structure`].
//!
//! [`Rules::natural_spawning`]: crate::Rules::natural_spawning
//! [`Rules::biome_id`]: crate::Rules::biome_id

use crate::Sim;
use crate::fluids::FluidKind;
use crate::mob::{MobOptions, SpawnReason};
use rdk_core::Pos;
use rdk_core::data::flags;
use rdk_core::Area;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// `MobCategory`, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MobCategory {
    Monster,
    Creature,
    Ambient,
    Axolotls,
    UndergroundWaterCreature,
    WaterCreature,
    WaterAmbient,
    Misc,
}

impl MobCategory {
    /// `NaturalSpawner.SPAWNING_CATEGORIES`: all but `MISC`.
    pub const SPAWNING: [MobCategory; 7] = [
        MobCategory::Monster,
        MobCategory::Creature,
        MobCategory::Ambient,
        MobCategory::Axolotls,
        MobCategory::UndergroundWaterCreature,
        MobCategory::WaterCreature,
        MobCategory::WaterAmbient,
    ];

    /// `getSerializedName`.
    pub fn name(self) -> &'static str {
        match self {
            MobCategory::Monster => "monster",
            MobCategory::Creature => "creature",
            MobCategory::Ambient => "ambient",
            MobCategory::Axolotls => "axolotls",
            MobCategory::UndergroundWaterCreature => "underground_water_creature",
            MobCategory::WaterCreature => "water_creature",
            MobCategory::WaterAmbient => "water_ambient",
            MobCategory::Misc => "misc",
        }
    }

    /// `getMaxInstancesPerChunk`: the cap for 289 chunks, and for each player.
    pub fn max_per_chunk(self) -> i32 {
        match self {
            MobCategory::Monster => 70,
            MobCategory::Creature => 10,
            MobCategory::Ambient => 15,
            MobCategory::Axolotls | MobCategory::UndergroundWaterCreature | MobCategory::WaterCreature => 5,
            MobCategory::WaterAmbient => 20,
            MobCategory::Misc => -1,
        }
    }

    /// `isFriendly`: all but monsters.
    pub fn friendly(self) -> bool {
        self != MobCategory::Monster
    }

    /// `isPersistent`: spawned only every 400th tick.
    pub fn persistent(self) -> bool {
        matches!(self, MobCategory::Creature | MobCategory::Misc)
    }

    /// `getDespawnDistance`.
    pub fn despawn_distance(self) -> i32 {
        if self == MobCategory::WaterAmbient { 64 } else { 128 }
    }

    /// `EntityType.getCategory` of the type `id`, as `EntityTypes` registers it.
    pub fn of(id: &str) -> MobCategory {
        match id.trim_start_matches("minecraft:") {
            "blaze" | "bogged" | "breeze" | "camel_husk" | "cave_spider" | "creaking" | "creeper" | "drowned"
            | "elder_guardian" | "enderman" | "endermite" | "ender_dragon" | "evoker" | "frostbite" | "ghast" | "giant" | "guardian"
            | "hoglin" | "husk" | "illusioner" | "magma_cube" | "parched" | "phantom" | "piglin" | "piglin_brute"
            | "pillager" | "ravager" | "shulker" | "silverfish" | "skeleton" | "slime" | "spider" | "stray"
            | "sulfur_cube" | "vex" | "vindicator" | "warden" | "witch" | "wither" | "wither_skeleton" | "zoglin"
            | "zombie" | "zombie_horse" | "zombie_nautilus" | "zombie_villager" | "zombified_piglin" => {
                MobCategory::Monster
            }
            "allay" | "armadillo" | "bee" | "camel" | "cat" | "chicken" | "cow" | "donkey" | "fox" | "frog"
            | "happy_ghast" | "goat" | "horse" | "llama" | "mooshroom" | "mule" | "ocelot" | "panda" | "parrot"
            | "pig" | "polar_bear" | "rabbit" | "sheep" | "skeleton_horse" | "sniffer" | "strider" | "tadpole"
            | "trader_llama" | "turtle" | "wandering_trader" | "wolf" => MobCategory::Creature,
            "bat" => MobCategory::Ambient,
            "axolotl" => MobCategory::Axolotls,
            "glow_squid" => MobCategory::UndergroundWaterCreature,
            "dolphin" | "nautilus" | "squid" => MobCategory::WaterCreature,
            "cod" | "pufferfish" | "salmon" | "tropical_fish" => MobCategory::WaterAmbient,
            _ => MobCategory::Misc,
        }
    }
}

/// `EntityType.canSpawnFarFromPlayer`.
fn can_spawn_far_from_player(id: &str) -> bool {
    matches!(MobCategory::of(id), MobCategory::Creature | MobCategory::Misc)
        || matches!(id, "minecraft:pillager" | "minecraft:shulker")
}

/// `MobSpawnSettings.SpawnerData` with its weight; `count` is an `IntProvider` as its codec
/// writes it.
#[derive(Clone, Debug)]
struct SpawnerData {
    id: String,
    count: Value,
    weight: i32,
}

impl SpawnerData {
    /// The record's equality, which leaves the weight out.
    fn same(&self, o: &SpawnerData) -> bool {
        self.id == o.id && self.count == o.count
    }
}

/// `Identifier.parse`: an id without a namespace is one of the game's.
fn full_id(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") }
}

/// A `WeightedList<SpawnerData>` as its codec writes it. A type of `MISC` becomes a pig, as
/// `SpawnerData`'s constructor has it; the category of a mod's type is not known here.
fn spawner_list(v: &Value) -> Vec<SpawnerData> {
    let entry = |e: &Value| {
        let id = e.get("type")?.as_str()?;
        let id = full_id(id);
        let misc = id.starts_with("minecraft:") && MobCategory::of(&id) == MobCategory::Misc;
        let id = if misc { "minecraft:pig".to_string() } else { id };
        Some(SpawnerData {
            id,
            count: e.get("count")?.clone(),
            weight: e.get("weight").and_then(Value::as_i64)? as i32,
        })
    };
    v.as_array().map(|l| l.iter().filter_map(entry).collect()).unwrap_or_default()
}

/// `MobSpawnSettings`.
#[derive(Clone, Debug, Default)]
struct MobSpawnSettings {
    by_category: BTreeMap<MobCategory, Arc<Vec<SpawnerData>>>,
    /// `MobSpawnCost` by type: `energyBudget` and `charge`.
    costs: BTreeMap<String, (f64, f64)>,
}

impl MobSpawnSettings {
    /// The settings of a biome's `natural_mob_spawns` attribute: a value alone, or the
    /// `argument` of the `overlay` modifier, which over the default of no spawns is the same.
    fn from_attribute(v: &Value) -> MobSpawnSettings {
        let v = v.get("argument").unwrap_or(v);
        let mut out = MobSpawnSettings::default();
        for c in MobCategory::SPAWNING {
            if let Some(l) = v.get("spawns_by_category").and_then(|m| m.get(c.name())) {
                out.by_category.insert(c, Arc::new(spawner_list(l)));
            }
        }
        for (id, cost) in v.get("spawn_costs").and_then(Value::as_object).into_iter().flatten() {
            let num = |k: &str| cost.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            out.costs.insert(full_id(id), (num("energy_budget"), num("charge")));
        }
        out
    }
}

/// Where a structure's spawns hold: `StructureSpawnOverride.BoundingBoxType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoxType {
    Piece,
    Full,
}

/// A structure generated in the world, as far as spawning asks: `StructureStart`.
#[derive(Clone, Debug)]
pub struct Structure {
    /// The structure's id, such as `minecraft:fortress`.
    pub id: String,
    /// The bounding boxes of its pieces.
    pub pieces: Vec<Area>,
    /// `StructureStart.getBoundingBox`.
    pub bounds: Area,
    overrides: BTreeMap<MobCategory, (BoxType, Arc<Vec<SpawnerData>>)>,
}

impl Structure {
    /// `StructureManager.structureHasPieceAt`.
    pub fn has_piece_at(&self, pos: Pos) -> bool {
        self.pieces.iter().any(|p| p.contains(pos))
    }
}

/// `NetherFortressStructure.FORTRESS_ENEMIES`.
fn fortress_enemies() -> Arc<Vec<SpawnerData>> {
    let uniform = |lo: i32, hi: i32| json!({ "type": "minecraft:uniform", "min_inclusive": lo, "max_inclusive": hi });
    Arc::new(spawner_list(&json!([
        { "type": "minecraft:blaze", "count": uniform(2, 3), "weight": 10 },
        { "type": "minecraft:zombified_piglin", "count": 4, "weight": 5 },
        { "type": "minecraft:wither_skeleton", "count": 5, "weight": 8 },
        { "type": "minecraft:skeleton", "count": 5, "weight": 2 },
        { "type": "minecraft:magma_cube", "count": 4, "weight": 3 },
    ])))
}

/// `Structure.spawnOverrides` and what `adjustBoundingBox` adds, from the game data's structure
/// (`Structure.DIRECT_CODEC`).
fn dumped_structure(v: &Value) -> (BTreeMap<MobCategory, (BoxType, Arc<Vec<SpawnerData>>)>, i32) {
    let overrides = v.get("spawn_overrides").and_then(Value::as_object).into_iter().flatten().filter_map(|(name, o)| {
        let category = MobCategory::SPAWNING.into_iter().chain([MobCategory::Misc]).find(|c| c.name() == name)?;
        let full = o.get("bounding_box").and_then(Value::as_str) == Some("full");
        Some((category, (if full { BoxType::Full } else { BoxType::Piece }, Arc::new(spawner_list(o.get("spawns")?)))))
    });
    let shapes = v.get("terrain_adaptation").and_then(Value::as_str).is_some_and(|t| t != "none");
    (overrides.collect(), if shapes { 12 } else { 0 })
}

/// `Structure.spawnOverrides` as `Structures.bootstrap` registers them, for game data without the
/// structures.
fn spawn_overrides(id: &str) -> BTreeMap<MobCategory, (BoxType, Arc<Vec<SpawnerData>>)> {
    let list = |v: Value| Arc::new(spawner_list(&v));
    let one = |id: &str| list(json!([{ "type": id, "count": 1, "weight": 1 }]));
    let none = || Arc::new(Vec::new());
    match id {
        "minecraft:pillager_outpost" => [(MobCategory::Monster, (BoxType::Full, one("minecraft:pillager")))].into(),
        "minecraft:swamp_hut" => [
            (MobCategory::Monster, (BoxType::Piece, one("minecraft:witch"))),
            (MobCategory::Creature, (BoxType::Piece, one("minecraft:cat"))),
        ]
        .into(),
        "minecraft:monument" => [
            (
                MobCategory::Monster,
                (
                    BoxType::Full,
                    list(json!([{
                        "type": "minecraft:guardian",
                        "count": { "type": "minecraft:uniform", "min_inclusive": 2, "max_inclusive": 4 },
                        "weight": 1,
                    }])),
                ),
            ),
            (MobCategory::UndergroundWaterCreature, (BoxType::Full, none())),
            (MobCategory::Axolotls, (BoxType::Full, none())),
        ]
        .into(),
        "minecraft:fortress" => [(MobCategory::Monster, (BoxType::Piece, fortress_enemies()))].into(),
        "minecraft:ancient_city" => MobCategory::SPAWNING.map(|c| (c, (BoxType::Full, none()))).into(),
        "minecraft:trial_chambers" => MobCategory::SPAWNING.map(|c| (c, (BoxType::Piece, none()))).into(),
        _ => BTreeMap::new(),
    }
}

/// `Structure.adjustBoundingBox`: how far the box of a structure that shapes the land around it
/// (`TerrainAdjustment`) reaches past its pieces.
fn bounds_margin(id: &str) -> i32 {
    match id.trim_start_matches("minecraft:") {
        "pillager_outpost" | "stronghold" | "nether_fossil" | "ancient_city" | "trail_ruins" | "trial_chambers" => 12,
        s if s.starts_with("village_") || s.starts_with("abandoned_camp_") => 12,
        _ => 0,
    }
}

/// `PotentialCalculator`.
#[derive(Clone, Debug, Default)]
struct PotentialCalculator {
    charges: Vec<(Pos, f64)>,
}

impl PotentialCalculator {
    fn add_charge(&mut self, pos: Pos, charge: f64) {
        if charge != 0.0 {
            self.charges.push((pos, charge));
        }
    }

    /// `getPotentialEnergyChange`: what a charge at `pos` would add to the potential energy.
    fn energy_change(&self, pos: Pos, charge: f64) -> f64 {
        if charge == 0.0 {
            return 0.0;
        }
        let mut change = 0.0;
        for &(at, c) in &self.charges {
            let d = at - pos;
            let sqr = (d.x as f64).powi(2) + (d.y as f64).powi(2) + (d.z as f64).powi(2);
            change += if sqr == 0.0 { f64::INFINITY } else { c / sqr.sqrt() };
        }
        change * charge
    }
}

/// `NaturalSpawner.SpawnState`, with its `LocalMobCapCalculator`.
#[derive(Clone, Debug)]
struct SpawnState {
    settings: Arc<MobSpawnSettings>,
    /// `spawnableChunkCount`.
    chunks: i32,
    counts: HashMap<MobCategory, i32>,
    potential: PotentialCalculator,
    /// The players who are no spectators, where they stand, and the mobs near each.
    players: Vec<[f64; 3]>,
    local: Vec<HashMap<MobCategory, i32>>,
    /// `lastCheckedPos`, `lastCheckedType` and `lastCharge`.
    last: Option<(Pos, String, f64)>,
}

/// `ChunkMap.playerIsCloseEnoughForSpawning`: the middle of the chunk is within 128 blocks.
fn close_enough_for_spawning(player: &[f64; 3], (cx, cz): (i32, i32)) -> bool {
    let (dx, dz) = ((cx * 16 + 8) as f64 - player[0], (cz * 16 + 8) as f64 - player[2]);
    dx * dx + dz * dz < 16384.0
}

fn chunk_of(pos: Pos) -> (i32, i32) {
    (pos.x >> 4, pos.z >> 4)
}

impl SpawnState {
    /// `LocalMobCapCalculator.addMob`.
    fn add_local(&mut self, chunk: (i32, i32), category: MobCategory) {
        for (p, counts) in self.players.iter().zip(&mut self.local) {
            if close_enough_for_spawning(p, chunk) {
                *counts.entry(category).or_insert(0) += 1;
            }
        }
    }

    /// `canSpawnForCategoryLocal`: some player near the chunk has room for more.
    fn can_spawn_local(&self, category: MobCategory, chunk: (i32, i32)) -> bool {
        self.players.iter().zip(&self.local).any(|(p, counts)| {
            close_enough_for_spawning(p, chunk)
                && counts.get(&category).copied().unwrap_or(0) < category.max_per_chunk()
        })
    }

    /// `canSpawnForCategoryGlobal`.
    fn can_spawn_global(&self, category: MobCategory) -> bool {
        self.counts.get(&category).copied().unwrap_or(0) < category.max_per_chunk() * self.chunks / 289
    }

    /// `canSpawn`: the spawn costs allow a mob of the type there.
    fn can_spawn(&mut self, id: &str, pos: Pos) -> bool {
        let (ok, charge) = match self.settings.costs.get(id) {
            None => (true, 0.0),
            Some(&(budget, charge)) => (self.potential.energy_change(pos, charge) <= budget, charge),
        };
        self.last = Some((pos, id.to_string(), charge));
        ok
    }

    /// `afterSpawn`.
    fn after_spawn(&mut self, id: &str, pos: Pos) {
        let charge = match &self.last {
            Some((at, of, charge)) if *at == pos && of == id => *charge,
            _ => self.settings.costs.get(id).map_or(0.0, |c| c.1),
        };
        self.potential.add_charge(pos, charge);
        let category = MobCategory::of(id);
        *self.counts.entry(category).or_insert(0) += 1;
        self.add_local(chunk_of(pos), category);
    }
}

/// What natural spawning keeps from tick to tick.
#[derive(Clone, Debug, Default)]
pub(crate) struct Natural {
    /// The spawn settings of the biome they were read for.
    settings: Option<(String, Arc<MobSpawnSettings>)>,
    pub(crate) structures: Vec<Structure>,
    /// Where its notes are put, so that each is made once.
    anchor: Option<Pos>,
    /// While it runs, where every note goes; see [`Sim::anchored`].
    pub(crate) notes_at: Option<Pos>,
}

impl Sim {
    /// Tells the simulator that a structure `id` (such as `minecraft:fortress`) stands in the
    /// world, by the bounding boxes of its pieces: natural spawning then takes the structure's
    /// spawns there over the biome's. False for no pieces.
    pub fn add_generated_structure(&mut self, id: &str, pieces: Vec<Area>) -> bool {
        let Some(&first) = pieces.first() else { return false };
        let id = full_id(id);
        let all = pieces.iter().skip(1).fold(first, |a, b| a.union(b));
        let dumped = self.p.data.structures.iter().find(|(s, _)| *s == id).map(|(_, v)| dumped_structure(v));
        if dumped.is_none() {
            let what = format!("the game data does not have the structure {id}, so what spawns in it is vanilla's, if it is one of vanilla's");
            self.note(first.min, what);
        }
        let (overrides, m) = dumped.unwrap_or_else(|| (spawn_overrides(&id), bounds_margin(&id)));
        let m = Pos::new(m, m, m);
        let bounds = Area::new(all.min - m, all.max + m);
        self.natural.structures.push(Structure { id, pieces, bounds, overrides });
        true
    }

    /// The structures told of with [`Sim::add_generated_structure`].
    pub fn generated_structures(&self) -> &[Structure] {
        &self.natural.structures
    }

    /// Whether `pos` is in a piece of a structure of the holder set `set`
    /// (`StructureManager.getStructureWithPieceAt`), with a note that `what` asks when the
    /// simulator is told of no structures.
    pub(crate) fn in_structure_of(&mut self, set: Option<&Value>, pos: Pos, what: &str) -> bool {
        if self.natural.structures.is_empty() {
            self.note(pos, format!("{what} depends on the structure a place is in; the simulator is told of none, so it is in none"));
            return false;
        }
        let ids = self.holder_list(set, "minecraft:worldgen/structure");
        self.natural.structures.iter().any(|s| ids.contains(&s.id) && s.has_piece_at(pos))
    }

    /// Runs `f` with every note it makes put at one place, for spawning that tries many spots a
    /// tick.
    pub(crate) fn anchored<R>(&mut self, f: impl FnOnce(&mut Sim) -> R) -> R {
        if self.natural.anchor.is_none() {
            self.natural.anchor = self.player_indices().first().map(|&p| self.entities[p].block_pos());
        }
        let outer = std::mem::replace(&mut self.natural.notes_at, Some(self.natural.anchor.unwrap_or_default()));
        let r = f(self);
        self.natural.notes_at = outer;
        r
    }

    /// `ServerLevel.isSpawningMonsters`: the game rules `spawn_mobs` and `spawn_monsters`.
    pub(crate) fn spawning_monsters(&self) -> bool {
        self.rule_on("spawn_mobs", true) && self.rule_on("spawn_monsters", true)
    }

    /// The biome's `natural_mob_spawns`; none, with a note, when the game data does not have
    /// them.
    fn mob_spawn_settings(&mut self) -> Arc<MobSpawnSettings> {
        if let Some((id, s)) = &self.natural.settings
            && *id == self.rules.biome_id
        {
            return s.clone();
        }
        let id = self.rules.biome_id.clone();
        let settings = match self.p.data.biomes.get(&id) {
            Some(def) => def
                .get("attributes")
                .and_then(|a| a.get("minecraft:gameplay/natural_mob_spawns"))
                .map(MobSpawnSettings::from_attribute)
                .unwrap_or_default(),
            None => {
                self.note(Pos::default(), format!("the game data does not have the biome {id}, so its natural spawns are not made"));
                MobSpawnSettings::default()
            }
        };
        let settings = Arc::new(settings);
        self.natural.settings = Some((id, settings.clone()));
        settings
    }

    /// The spawning half of `ServerChunkCache.tickChunks`: the caps are counted, then the chunks
    /// near players, shuffled, are lived in, struck by lightning and spawned in.
    pub(crate) fn tick_spawning_chunks(&mut self) {
        self.anchored(|sim| {
            let mut state = sim.create_spawn_state();
            let spawning = sim.rules.natural_spawning;
            let categories = if !spawning {
                Vec::new()
            } else if sim.rule_on("spawn_mobs", true) {
                let persistent = sim.time % 400 == 0;
                let enemies = sim.spawning_monsters();
                MobCategory::SPAWNING
                    .into_iter()
                    .filter(|c| (enemies || c.friendly()) && (persistent || !c.persistent()) && state.can_spawn_global(*c))
                    .collect()
            } else {
                sim.note(Pos::default(), "natural spawning is on, but the game rule spawn_mobs is off: nothing spawns");
                Vec::new()
            };
            let mut chunks: Vec<(i32, i32)> = Vec::new();
            let near = if sim.chunks.on { sim.chunks.spawning().0 } else { sim.chunks_around(&state.players).into_iter().collect() };
            for (cx, cz) in near {
                if state.players.iter().any(|p| close_enough_for_spawning(p, (cx, cz))) {
                    chunks.push((cx, cz));
                }
            }
            let held: BTreeSet<(i32, i32)> = sim.world.chunks().into_iter().collect();
            if spawning && chunks.iter().any(|c| !held.contains(c)) {
                sim.note(
                    Pos::default(),
                    "natural spawning takes the chunks around the players that hold no blocks for the void: in a world \
                     with land there, mobs would spawn on it too and count towards the caps",
                );
            }
            // RANDOM: `Util.shuffle(spawningChunks, level.getRandom())`: `nextInt(i)` from the
            // size down to 2. The game's list follows a hash map; where every chunk is loaded, the
            // simulator's goes by coordinates.
            for i in (2..=chunks.len()).rev() {
                let to = sim.random.next_int(i as i32) as usize;
                chunks.swap(i - 1, to);
            }
            for chunk in chunks {
                *sim.inhabited.entry(chunk).or_insert(0) += 1;
                if sim.chunks.in_entity_ticking_range(chunk) {
                    sim.as_work("thunder", |s| s.tick_thunder(chunk.0, chunk.1));
                }
                if !categories.is_empty() && sim.chunks.spawns_entities(chunk) && sim.border.contains_chunk(chunk.0, chunk.1) {
                    sim.spawn_for_chunk(chunk, &mut state, &categories);
                }
            }
        });
    }

    /// The chunks up to 8 from the chunk of any of `players` (`naturalSpawnChunkCounter`).
    fn chunks_around(&self, players: &[[f64; 3]]) -> BTreeSet<(i32, i32)> {
        let mut out = BTreeSet::new();
        for p in players {
            let (cx, cz) = ((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
            for x in cx - 8..=cx + 8 {
                for z in cz - 8..=cz + 8 {
                    out.insert((x, z));
                }
            }
        }
        out
    }

    /// `NaturalSpawner.createState`: the mobs that may despawn, counted by category for the level
    /// and near each player.
    fn create_spawn_state(&mut self) -> SpawnState {
        let settings = self.mob_spawn_settings();
        // A spectator loads chunks too unless `spectators_generate_chunks` is off.
        let spectators = self.rule_on("spectators_generate_chunks", true);
        let all = self.player_indices();
        let at = |sim: &Sim, keep: &dyn Fn(usize) -> bool| -> Vec<[f64; 3]> {
            all.iter().copied().filter(|&j| keep(j)).map(|j| sim.entities[j].pos).collect()
        };
        let players = at(self, &|j| !self.is_spectator(j));
        let loading = at(self, &|j| spectators || !self.is_spectator(j));
        let mut state = SpawnState {
            settings,
            chunks: if self.chunks.on { self.chunks.spawning().1 } else { self.chunks_around(&loading).len() } as i32,
            counts: HashMap::new(),
            potential: PotentialCalculator::default(),
            local: vec![HashMap::new(); players.len()],
            players,
            last: None,
        };
        for i in 0..self.entities.len() {
            if !self.entities[i].alive || !self.is_mob(i) {
                continue;
            }
            if self.mob(i).persistent || self.mob_requires_custom_persistence(i) {
                continue;
            }
            let id = self.entity_type_id(i);
            let category = MobCategory::of(&id);
            if category == MobCategory::Misc {
                continue;
            }
            let pos = self.entities[i].block_pos();
            if let Some(&(_, charge)) = state.settings.costs.get(id.as_str()) {
                state.potential.add_charge(pos, charge);
            }
            state.add_local(chunk_of(pos), category);
            *state.counts.entry(category).or_insert(0) += 1;
        }
        state
    }

    /// `NaturalSpawner.spawnForChunk` and `spawnCategoryForChunk`.
    fn spawn_for_chunk(&mut self, chunk: (i32, i32), state: &mut SpawnState, categories: &[MobCategory]) {
        for &category in categories {
            if !state.can_spawn_local(category, chunk) {
                continue;
            }
            // RANDOM: `getRandomPosWithin`: `nextInt(16)` for x and z, then
            // `nextInt(top - minY + 1)` for y, from the bottom to the first air above the ground.
            let x = chunk.0 * 16 + self.random.next_int(16);
            let z = chunk.1 * 16 + self.random.next_int(16);
            let min_y = self.dimension_type().min_y;
            let top = self.heightmap_world_surface(x, z).max(min_y);
            let y = self.random.next_int(top - min_y + 1) + min_y;
            if y > min_y {
                self.spawn_category_for_position(category, chunk, Pos::new(x, y, z), state);
            }
        }
    }

    /// `NaturalSpawner.spawnCategoryForPosition`: three groups, each wandering off from `start`
    /// as it is made.
    fn spawn_category_for_position(&mut self, category: MobCategory, chunk: (i32, i32), start: Pos, state: &mut SpawnState) {
        if self.conductor(self.get(start)) {
            return;
        }
        let mut cluster = 0;
        for _ in 0..3 {
            let (mut x, mut z) = (start.x, start.z);
            let mut data: Option<SpawnerData> = None;
            let mut group = None;
            // RANDOM: `Mth.ceil(level.random.nextFloat() * 4.0F)`.
            let mut max = (self.random.next_float() * 4.0).ceil() as i32;
            let mut ll = 0;
            while ll < max {
                ll += 1;
                // RANDOM: `nextInt(6) - nextInt(6)` for x, then for z.
                x += self.random.next_int(6) - self.random.next_int(6);
                z += self.random.next_int(6) - self.random.next_int(6);
                let pos = Pos::new(x, start.y, z);
                let at = [x as f64 + 0.5, start.y as f64, z as f64 + 0.5];
                let Some(player) = self.nearest_player(at, -1.0, |sim, j| !sim.is_spectator(j)) else { continue };
                let p = self.entities[player].pos;
                let dist = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
                if !self.right_distance_to_player_and_spawn(chunk, pos, dist) {
                    continue;
                }
                let d = match &data {
                    Some(d) => d.clone(),
                    None => {
                        let Some(d) = self.random_spawn_mob_at(category, pos, state) else { break };
                        // RANDOM: `count().sample(level.random)`: no draw for a constant.
                        max = self.ench_int_provider(&d.count, crate::enchant::Rng::Level, pos);
                        data.insert(d).clone()
                    }
                };
                if !self.valid_spawn_position(category, &d, pos, dist, state) || !state.can_spawn(&d.id, pos) {
                    continue;
                }
                let opts = MobOptions { reason: None, ..Default::default() };
                let Some(uid) = self.summon_mob(&d.id, at, &opts) else {
                    self.note(pos, format!("{} spawns naturally, which the simulator does not make", d.id));
                    return;
                };
                let Some(i) = self.index_of(uid) else { return };
                // RANDOM: its yaw, `level.random.nextFloat() * 360.0F`.
                let yaw = self.random.next_float() * 360.0;
                self.snap_rotation(i, yaw);
                if !self.valid_position_for_mob(i, &d.id, dist) {
                    self.entities[i].alive = false;
                    continue;
                }
                group = self.finalize_in_group(i, SpawnReason::Natural, group);
                self.chance(pos, format!("{} spawned naturally, by chance", d.id));
                cluster += 1;
                let Some(i) = self.index_of(uid) else { return };
                state.after_spawn(&d.id, self.entities[i].block_pos());
                if cluster >= self.max_spawn_cluster_size(i) {
                    return;
                }
                // `isMaxGroupSizeReached`, which only a tropical fish of no school says yes to.
                if self.fish_ext(uid).is_some_and(|f| !f.is_school) {
                    break;
                }
            }
        }
    }

    /// `Mob.getMaxSpawnClusterSize`: how many of its kind one attempt in a chunk makes at most.
    fn max_spawn_cluster_size(&self, i: usize) -> i32 {
        if self.entity_is_class(i, "AbstractSchoolingFish") {
            self.mob_kind(i).max_school_size()
        } else if self.entity_is_class(i, "AbstractHorse") {
            6
        } else if self.entity_is_class(i, "Wolf") || self.entity_is_class(i, "AbstractFish") {
            8
        } else if ["HappyGhast", "Ghast", "Pillager"].iter().any(|c| self.entity_is_class(i, c)) {
            1
        } else {
            4
        }
    }

    /// `snapTo` where it is, facing `yaw` and level.
    pub(crate) fn snap_rotation(&mut self, i: usize, yaw: f32) {
        let l = self.living_mut(i);
        l.y_rot = yaw;
        l.y_rot_o = yaw;
        l.x_rot = 0.0;
        l.x_rot_o = 0.0;
    }

    /// `isRightDistanceToPlayerAndSpawnPoint`: over 24 blocks from both, and in the chunk being
    /// spawned in or another inside the border.
    fn right_distance_to_player_and_spawn(&mut self, chunk: (i32, i32), pos: Pos, dist: f64) -> bool {
        if dist <= 576.0 {
            return false;
        }
        match self.world_spawn() {
            Some(spawn) if spawn.dimension != self.dimension() => {}
            Some(crate::levels::WorldSpawn { pos: r, .. }) => {
                // `closerToCenterThan`.
                let d = |a: i32, b: f64| (a as f64 + 0.5 - b).powi(2);
                if d(r.x, pos.x as f64 + 0.5) + d(r.y, pos.y as f64) + d(r.z, pos.z as f64 + 0.5) < 576.0 {
                    return false;
                }
            }
            // `respawnData.dimension()` is the overworld, unless set elsewhere.
            None if self.dimension() != crate::Dimension::Overworld => {}
            None => self.note(
                pos,
                "no mob spawns within 24 blocks of the world's spawn point, which the simulator is not told: it is taken \
                 to be far away",
            ),
        }
        let own = chunk_of(pos);
        // `canSpawnEntitiesInChunk`.
        own == chunk || self.chunks.spawns_entities(own) && self.border.contains_chunk(own.0, own.1)
    }

    /// `getRandomSpawnMobAt`.
    fn random_spawn_mob_at(&mut self, category: MobCategory, pos: Pos, state: &SpawnState) -> Option<SpawnerData> {
        // RANDOM: `random.nextFloat() < 0.98F`, only for `WATER_AMBIENT` in a river.
        if category == MobCategory::WaterAmbient
            && self.biome_is(pos, "minecraft:reduce_water_ambient_spawns", "how often fish spawn")
            && self.random.next_float() < 0.98
        {
            return None;
        }
        let list = self.mobs_at(category, pos, state);
        let total: i32 = list.iter().map(|d| d.weight).sum();
        if total == 0 {
            return None;
        }
        // RANDOM: `WeightedList.getRandom`: `random.nextInt(totalWeight)`.
        let mut n = self.random.next_int(total);
        for d in list.iter() {
            n -= d.weight;
            if n < 0 {
                return Some(d.clone());
            }
        }
        None
    }

    /// `mobsAt`: a fortress's own on nether bricks anywhere in its box, else the first structure
    /// there that overrides the category, else the biome's.
    fn mobs_at(&self, category: MobCategory, pos: Pos, state: &SpawnState) -> Arc<Vec<SpawnerData>> {
        if self.in_nether_fortress_bounds(category, pos) {
            return fortress_enemies();
        }
        for s in &self.natural.structures {
            if let Some((kind, spawns)) = s.overrides.get(&category)
                && match kind {
                    BoxType::Piece => s.has_piece_at(pos),
                    BoxType::Full => s.bounds.contains(pos),
                }
            {
                return spawns.clone();
            }
        }
        state.settings.by_category.get(&category).cloned().unwrap_or_default()
    }

    /// `isInNetherFortressBounds`.
    fn in_nether_fortress_bounds(&self, category: MobCategory, pos: Pos) -> bool {
        category == MobCategory::Monster
            && self.p.info(self.get(pos.below())).id == "minecraft:nether_bricks"
            && self.natural.structures.iter().any(|s| s.id == "minecraft:fortress" && s.bounds.contains(pos))
    }

    /// `isValidSpawnPostitionForType`.
    fn valid_spawn_position(&mut self, category: MobCategory, d: &SpawnerData, pos: Pos, dist: f64, state: &SpawnState) -> bool {
        let far = MobCategory::of(&d.id).despawn_distance();
        if !can_spawn_far_from_player(&d.id) && dist > (far * far) as f64 {
            return false;
        }
        self.mobs_at(category, pos, state).iter().any(|o| o.same(d))
            && self.spawn_position_ok(&d.id, pos)
            && self.check_spawn_rules(&d.id, SpawnReason::Natural, pos)
            && self.spawn_box_clear(&d.id, pos)
    }

    /// Whether `pos` is in a piece of a structure of the tag `tag`
    /// (`StructureManager.getStructureWithPieceAt`). Game data without the structure tags is
    /// taken to have the game's own.
    pub(crate) fn in_structure_piece(&self, pos: Pos, tag: &str) -> bool {
        let tags = self.p.data.registry_tags.get("minecraft:worldgen/structure");
        self.natural.structures.iter().any(|s| {
            let tagged = match tags {
                Some(tags) => tags.get(tag).is_some_and(|ids| ids.contains(&s.id)),
                None => {
                    matches!(tag, "minecraft:cats_spawn_in" | "minecraft:cats_spawn_as_black")
                        && s.id == "minecraft:swamp_hut"
                }
            };
            tagged && s.has_piece_at(pos)
        })
    }

    /// `isValidPositionForMob`.
    fn valid_position_for_mob(&mut self, i: usize, id: &str, dist: f64) -> bool {
        let far = MobCategory::of(id).despawn_distance();
        if dist > (far * far) as f64 && self.mob_kind(i).removes_when_far_away(self, i, dist) {
            return false;
        }
        self.mob_check_spawn_rules(i, SpawnReason::Natural) && self.mob_check_spawn_obstruction(i)
    }

    /// `SpawnPlacements.isSpawnPositionOk`: by the type's `SpawnPlacementType`, in water, in
    /// lava, on the ground or anywhere.
    pub(crate) fn spawn_position_ok(&self, id: &str, pos: Pos) -> bool {
        let fluid = |k: FluidKind| self.fluid_at(pos).is_some_and(|f| f.kind == k);
        match id.trim_start_matches("minecraft:") {
            "axolotl" | "cod" | "dolphin" | "drowned" | "elder_guardian" | "glow_squid" | "guardian" | "nautilus"
            | "pufferfish" | "salmon" | "squid" | "tropical_fish" => {
                self.border.contains_block(pos) && fluid(FluidKind::Water) && !self.conductor(self.get(pos.above()))
            }
            "strider" => self.border.contains_block(pos) && fluid(FluidKind::Lava),
            // `NO_RESTRICTIONS`, named so or by being registered nowhere.
            "evoker" | "fox" | "illusioner" | "panda" | "phantom" | "shulker" | "trader_llama" | "vex" | "vindicator"
            | "warden" | "allay" | "bee" | "copper_golem" | "sniffer" | "tadpole" | "piglin_brute"
            | "zombie_nautilus" => true,
            _ => {
                self.border.contains_block(pos)
                    && self.is_valid_spawn(self.get(pos.below()), id)
                    && self.is_valid_empty_spawn_block(id, pos)
                    && self.is_valid_empty_spawn_block(id, pos.above())
            }
        }
    }

    /// `NaturalSpawner.isValidEmptySpawnBlock` of the block at `pos`, with
    /// `EntityType.isBlockDangerous`.
    pub(crate) fn is_valid_empty_spawn_block(&self, id: &str, pos: Pos) -> bool {
        let s = self.get(pos);
        let info = self.p.info(s);
        let dangerous = || {
            let immune = match id.trim_start_matches("minecraft:") {
                "fox" => "minecraft:fox_immune_to",
                "polar_bear" => "minecraft:polar_bear_immune_to",
                "snow_golem" => "minecraft:snow_golem_immune_to",
                "stray" => "minecraft:stray_immune_to",
                "wither" => "minecraft:wither_immune_to",
                "wither_skeleton" => "minecraft:wither_skeleton_immune_to",
                _ => "",
            };
            if !immune.is_empty() && info.has_tag(immune) {
                return false;
            }
            let fire_immune = crate::living::type_info(id).is_some_and(|t| t.fire_immune);
            !fire_immune && crate::path::is_burning(self, s)
                || matches!(
                    info.id.as_str(),
                    "minecraft:wither_rose" | "minecraft:sweet_berry_bush" | "minecraft:cactus" | "minecraft:powder_snow"
                )
        };
        !self.p.has_flag(s, flags::FULL_COLLISION)
            && !self.signal_source(s)
            && self.fluid(s).is_none()
            && !info.has_tag("minecraft:prevent_mob_spawning_inside")
            && !dangerous()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mod's type keeps its namespace, in the spawns and in their costs.
    #[test]
    fn a_mods_type_keeps_its_id() {
        let entry = |id: &str| serde_json::json!({ "type": id, "count": 1, "weight": 5 });
        let list = spawner_list(&Value::Array(["example:troll", "zombie", "minecraft:cow", "armor_stand"].map(entry).to_vec()));
        let ids: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["example:troll", "minecraft:zombie", "minecraft:cow", "minecraft:pig"]);
        let cost = serde_json::json!({ "energy_budget": 1.0, "charge": 0.5 });
        let v = serde_json::json!({ "spawn_costs": { "example:troll": cost, "zombie": cost } });
        let costs = MobSpawnSettings::from_attribute(&v).costs;
        assert_eq!(costs.keys().collect::<Vec<_>>(), ["example:troll", "minecraft:zombie"]);
    }
}

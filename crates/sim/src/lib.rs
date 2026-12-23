//! A fast copy of the game's redstone, driven by the game data a bench server dumps.
//!
//! The simulator mirrors the game's code paths and their order: block setting, neighbour and
//! shape updates, scheduled ticks, block events and block entity ticks. Blocks it does not copy
//! are reported in [`Sim::notes`] so the result can be checked on the real game.

mod ac;
mod act;
mod actor;
mod aim;
mod attached;
mod beacon;
mod conduit;
mod beblock;
mod behave;
mod biome;
mod noise;
mod breaking;
mod brew;
mod bubble;
mod brush;
mod burn;
pub mod blocks;
mod causes;
mod history;
mod chance;
mod chunks;
mod command;
mod commands;
mod custom_spawners;
mod container;
mod cook;
mod crafting;
mod steer;
mod tripwire;
pub mod coverage;
mod diode;
mod dispense;
mod dispense_behaviors;
mod enchant;
mod entity;
mod entity_list;
mod experimental_wire;
mod explosion;
mod falling;
mod fire;
mod fishing;
mod fluids;
mod golem;
mod held;
mod hit;
mod inside;
mod item_entity;
mod jhash;
mod joml;
mod kept;
mod items;
mod leash;
mod lectern;
mod level;
mod component_check;
mod own_components;
pub mod dimension;
pub mod dragon_fight;
mod load;
mod load_tag;
mod structures;
mod loot;
mod loot_check;
mod loot_items;
mod saved;
mod saved_mob;
mod boat;
pub mod border;
mod bonemeal;
mod bundle;
mod player_slots;
mod recipe_book;
mod feature;
mod nature;
pub mod natural_spawner;
mod offset;
mod orb;
pub mod path;
mod levels;
mod light;
mod lightning;
mod living;
pub mod menu;
mod merchant;
pub mod meter;
mod minecart;
mod mining;
pub mod maps;
mod orientation;
mod outline;
pub mod mob;
mod piston;
mod portal;
mod projectile;
mod placing;
mod placement;
pub mod poi;
mod using;
mod use_item;
mod use_on;
mod push;
mod shapes;
mod shulker_box;
mod shooter;
mod shot;
mod shelf;
mod spawner;
mod statistics;
mod spawn_rules;
mod trial_spawner;
mod vault;
pub use commands::{CommandError, ErrorKind, ItemTest};
pub use causes::{Happening, Start, Step, Via, describe};
pub use chunks::{ChunkRules, ChunkSystem, FullStatus, TicketType};
pub use entity::{Entity, EntityKind};
pub use attached::{Attached, AttachedKind, PAINTING_VARIANTS, painting_size};
pub use boat::{Boat, Status as BoatStatus};
pub use minecart::{Cart, CartKind};
pub use living::{
    ArmorStandState, AttributeMap, DamageSource, EffectInstance, Living, LivingOptions, MannequinState, MobState, Modifier,
    Operation, Slot,
};
pub use placing::Click;
pub use portal::Departure;
pub use raid::{Raid, RaidStatus};
pub use restart::{Forgotten, Restart};
pub use random::LegacyRandom;
pub use projectile::{ArrowState, Deflection, Pickup, Throwable};
pub use fishing::Hook;
pub use history::{Elsewhere, History, Linked, Made, Side, Split, split};
pub use levels::Levels;
pub use shot::{Bullet, Trident};
pub use still::{Cloud, Shown};
pub use using::Player;
pub use actor::UseResult;
pub use aim::{Eyes, Sight};
pub use mob::{MobKind, MobOptions, PlayerInput, PlayerOptions, PlayerPose, PlayerState, SpawnReason};
pub use poi::{Occupancy, PoiRandom, PoiRecord, PoiType};
pub use dimension::{Dimension, DimensionType};
pub use structures::StructureUpdate;
pub use biome::{Climate, Precipitation, TemperatureModifier};
pub use weather::{Forecast, Weather};
mod pos_table;
mod raid;
mod rail;
mod random;
mod restart;
mod rod;
mod sculk;
mod sculk_spread;
mod sign;
mod solid;
mod signal;
mod sponge;
mod settings;
mod settle;
mod slot_access;
mod still;
mod survive;
mod tnt;
mod vibration;
pub mod ticks;
mod time;
mod travel;
mod tree;
mod treeparts;
mod wire;
mod weather;
mod workstation;
pub mod world;

use blocks::{Kind, Props};
use rdk_core::data::{GameData, StateId};
use rdk_core::{Area, Pos};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use ticks::Ticks;
use world::{Entities, Fx};

/// Which part of a game tick a change happened in, named as the real-mode trace names it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Action,
    Tick,
    BlockTick,
    FluidTick,
    RandomTick,
    BlockEvent,
    Entity,
    BlockEntity,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Action => "action",
            Phase::Tick => "tick",
            Phase::BlockTick => "block_tick",
            Phase::FluidTick => "fluid_tick",
            Phase::RandomTick => "random_tick",
            Phase::BlockEvent => "block_event",
            Phase::Entity => "entity",
            Phase::BlockEntity => "block_entity",
        }
    }
}

/// One recorded block change.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    pub tick: u64,
    pub phase: Phase,
    pub pos: Pos,
    pub from: StateId,
    pub to: StateId,
    /// The step to ask [`Sim::why`] about, when causes are traced.
    pub cause: Option<u32>,
}

/// Something to know about a result: a chance it drew, or a part of the game it does not copy.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Note {
    pub pos: Pos,
    pub block: String,
    pub what: String,
    pub kind: NoteKind,
    /// The tick it came up in, counted as [`Change::tick`] is.
    #[serde(skip)]
    pub tick: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    /// The game decides this by chance; the simulator drew it with the game's own odds, so the
    /// real game may well differ here.
    Random,
    /// The simulator does not copy this; check it on the real game.
    NotCopied,
}

/// A block that broke and dropped as an item.
#[derive(Clone, Debug, Serialize)]
pub struct Dropped {
    pub tick: u64,
    pub pos: Pos,
    pub state: String,
    /// The stacks its loot table gave, by item id and count.
    pub items: Vec<(String, u32)>,
}

/// How redstone wire computes power.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Wires {
    /// The game's `DefaultRedstoneWireEvaluator`.
    Vanilla,
    /// Alternate Current with its default update order.
    AlternateCurrent,
}

/// Rules that change mechanics, read from the loaded mods and the settings the server ran with.
#[derive(Clone, Debug, Serialize)]
pub struct Rules {
    pub wires: Wires,
    /// The feature flag `redstone_experiments`: neighbour updates carry a direction, and wire
    /// that is [`Wires::Vanilla`] runs the game's `ExperimentalRedstoneWireEvaluator`. A mod's own
    /// wire stays in place of either evaluator.
    pub redstone_experiments: bool,
    /// The feature flag `minecart_improvements`: minecarts move as `NewMinecartBehavior` has them
    /// instead of `OldMinecartBehavior`.
    pub minecart_improvements: bool,
    /// The game rule `max_minecart_speed`, in blocks a second, which only counts with
    /// [`minecart_improvements`](Rules::minecart_improvements).
    pub max_minecart_speed: i32,
    /// Josanism's door sync: using a door, trapdoor or fence gate also moves its twin.
    pub double_doors: bool,
    /// How many blocks above a piston or dispenser can power it (Carpet `quasiConnectivity`).
    pub quasi_connectivity: u32,
    /// The most blocks a piston moves (Carpet `pushLimit`).
    pub push_limit: usize,
    /// How far power runs along powered rails (Carpet `railPowerLimit`).
    pub rail_power_limit: u32,
    /// Whether placed TNT checks for power (Carpet `tntDoNotUpdate` turns it off).
    pub tnt_checks_power: bool,
    /// `max-chained-neighbor-updates` from `server.properties`.
    pub max_chained: u32,
    /// The `water_source_conversion` and `lava_source_conversion` game rules.
    pub water_source_conversion: bool,
    pub lava_source_conversion: bool,
    /// The game rule `random_tick_speed`: random ticks per section each tick.
    pub random_tick_speed: i32,
    /// The game rule `spread_vines`.
    pub spread_vines: bool,
    /// The dimension the world is; the overworld by default. Set it with
    /// [`Rules::set_dimension`], which sets what follows from it too; see
    /// [`dimension`](crate::dimension) for which setting wins.
    pub dimension: Dimension,
    /// The biome's `increased_fire_burnout` (jungles, swamps and other wet biomes); off by
    /// default.
    pub increased_fire_burnout: bool,
    /// The environment attribute `snow_golem_melts` (deserts, savannas, badlands and the
    /// nether); off by default.
    pub snow_golem_melts: bool,
    /// The environment attribute `piglins_zombify` (true but in the nether): whether piglins
    /// and hoglins turn into zombified piglins and zoglins; on by default, as in the overworld.
    pub piglins_zombify: bool,
    /// The game rule `advance_time`: whether the clock runs.
    pub advance_time: bool,
    /// The game rule `advance_weather`: whether the weather changes by itself.
    pub advance_weather: bool,
    /// The game rule `natural_health_regeneration`: whether players heal as their food lets
    /// them.
    pub natural_health_regeneration: bool,
    /// The game rule `max_snow_accumulation_height`: the most layers snowfall builds up.
    pub max_snow_accumulation_height: i32,
    /// The biome's climate (`Biome.ClimateSettings`), which the simulator cannot see and takes
    /// to hold everywhere: whether and what it rains, and what freezes; plains' by default. See
    /// [`biome`](crate::biome).
    pub biome: Climate,
    /// The biome's id, for what asks for it by name; it holds everywhere too.
    pub biome_id: String,
    /// Whether mobs spawn by themselves, by the biome and the caps, and phantoms, patrols, cats,
    /// sieges and wandering traders come, as the game rules that govern them allow; off by
    /// default, since the simulator holds a build and not the land around it. See
    /// [`natural_spawner`](crate::natural_spawner).
    pub natural_spawning: bool,
    /// The world's spawn point, within 24 blocks of which no mob spawns by itself; not known by
    /// default, and then taken to be far away.
    pub respawn_point: Option<Pos>,
    /// How chunks load and unload; `None`, the default, keeps every chunk loaded and running. See
    /// [`ChunkRules`].
    pub chunks: Option<ChunkRules>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            wires: Wires::Vanilla,
            redstone_experiments: false,
            minecart_improvements: false,
            max_minecart_speed: 8,
            double_doors: false,
            quasi_connectivity: 1,
            push_limit: 12,
            rail_power_limit: 9,
            tnt_checks_power: true,
            max_chained: 1_000_000,
            water_source_conversion: true,
            lava_source_conversion: false,
            random_tick_speed: 3,
            spread_vines: true,
            dimension: Dimension::Overworld,
            increased_fire_burnout: false,
            snow_golem_melts: false,
            piglins_zombify: true,
            advance_time: true,
            advance_weather: true,
            natural_health_regeneration: true,
            max_snow_accumulation_height: 1,
            biome: Climate::default(),
            biome_id: "minecraft:plains".to_string(),
            natural_spawning: false,
            respawn_point: None,
            chunks: None,
        }
    }
}

/// Settings that change machines but that the simulator does not follow, with the value that is safe.
const UNMODELLED: &[(&str, &str)] = &[
    ("fastRedstoneDust", "false"),
    ("movableBlockEntities", "false"),
    ("movableAmethyst", "false"),
    ("chainStone", "false"),
    ("updateSuppressionBlock", "-1"),
    ("doubleRetraction", "false"),
    ("repeaterPriorityFix", "false"),
    ("variableWoodDelays", "false"),
    ("pistonRedirectsRedstone", "false"),
    ("comparatorReadsClock", "false"),
    ("comparatorBetterItemFrames", "vanilla"),
    ("autoCraftingDropper", "false"),
    ("dispenserPlacesBlocks", "false"),
    ("dispensersToggleThings", "false"),
    ("hopperCounters", "false"),
    ("rotatorBlock", "false"),
    ("tntPrimerMomentumRemoved", "false"),
    ("hardcodeTNTangle", "-1.0"),
    ("tntRandomRange", "-1.0"),
    ("optimizedTNT", "false"),
    ("explosionNoBlockDamage", "false"),
    ("carpets", "false"),
    ("largeBarrel", "false"),
    ("renewableDragonEgg", "false"),
];

impl Rules {
    /// The rules the loaded mods and their settings imply.
    pub fn detect(data: &GameData) -> Rules {
        let s = &data.settings;
        let d = Rules::default();
        let carpet = |name: &str| s.carpet_rule(name);
        let num = |name: &str, or: u32| carpet(name).and_then(|v| v.parse().ok()).unwrap_or(or);
        Rules {
            wires: if data.has_mod("alternate-current") { Wires::AlternateCurrent } else { Wires::Vanilla },
            redstone_experiments: data.redstone_experiments,
            minecart_improvements: data.minecart_improvements,
            max_minecart_speed: s
                .game_rule("max_minecart_speed")
                .and_then(|v| v.parse().ok())
                .unwrap_or(d.max_minecart_speed),
            double_doors: data.has_mod("josanism")
                && s.option("josanism", "doubleDoors").and_then(|v| v.as_bool()).unwrap_or(true),
            quasi_connectivity: num("quasiConnectivity", d.quasi_connectivity),
            push_limit: num("pushLimit", d.push_limit as u32) as usize,
            rail_power_limit: num("railPowerLimit", d.rail_power_limit),
            tnt_checks_power: carpet("tntDoNotUpdate") != Some("true"),
            max_chained: s.max_chained_neighbor_updates,
            water_source_conversion: s.game_rule("water_source_conversion") != Some("false"),
            lava_source_conversion: s.game_rule("lava_source_conversion") == Some("true"),
            random_tick_speed: s.game_rule("random_tick_speed").and_then(|v| v.parse().ok()).unwrap_or(3),
            spread_vines: s.game_rule("spread_vines").is_none_or(|v| v == "true"),
            dimension: d.dimension,
            increased_fire_burnout: false,
            snow_golem_melts: false,
            piglins_zombify: true,
            advance_time: s.game_rule("advance_time") != Some("false"),
            advance_weather: s.game_rule("advance_weather") != Some("false"),
            natural_health_regeneration: s.game_rule("natural_health_regeneration") != Some("false"),
            max_snow_accumulation_height: s
                .game_rule("max_snow_accumulation_height")
                .and_then(|v| v.parse().ok())
                .unwrap_or(1),
            biome: Climate::default(),
            biome_id: d.biome_id,
            natural_spawning: d.natural_spawning,
            respawn_point: d.respawn_point,
            chunks: d.chunks,
        }
    }

    /// Settings in `data` that change machines in ways the simulator does not follow.
    /// Results that depend on them need the real game.
    pub fn unmodelled(data: &GameData) -> Vec<String> {
        let mut out: Vec<String> = UNMODELLED
            .iter()
            .filter_map(|&(name, safe)| {
                let v = data.settings.carpet_rule(name)?;
                (v != safe).then(|| format!("Carpet rule {name} = {v}"))
            })
            .collect();
        // What Alternate Current does with an update's direction is not copied.
        if data.redstone_experiments && data.has_mod("alternate-current") {
            out.push("the redstone experiment is on with Alternate Current".to_string());
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct BlockEvent {
    pub pos: Pos,
    pub block: u32,
    pub a: i32,
    pub b: i32,
}

/// The neighbour update queue, as `CollectingNeighborUpdater`.
#[derive(Clone, Default)]
pub(crate) struct Updater {
    pub stack: Vec<(level::Update, causes::Ctx)>,
    pub added: Vec<(level::Update, causes::Ctx)>,
    pub count: u32,
    /// Every `neighborChanged` run, for tests: where, from which block, and its orientation.
    #[cfg(test)]
    pub heard: Vec<(Pos, u32, Option<orientation::Orientation>)>,
}

/// What to do wrong on purpose, to check that a comparison with the game would find it.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Faults {
    /// Times the speed `DefaultDispenseItemBehavior.spawnItem` throws at.
    pub throw: f64,
    /// Ticks more a hopper waits after it moved an item.
    pub hopper: i32,
}

impl Default for Faults {
    fn default() -> Faults {
        Faults { throw: 1.0, hopper: 0 }
    }
}

/// One simulated world.
#[derive(Clone)]
pub struct Sim {
    pub(crate) p: Arc<Props>,
    /// `Level.random`.
    pub(crate) random: random::LegacyRandom,
    /// `Level.randValue`, for random tick positions.
    pub(crate) tick_positions: random::TickPositions,
    /// Seeds for each new entity's own generator, which the game takes from the clock.
    pub(crate) entity_seeds: random::LegacyRandom,
    /// The game rules and the difficulty that commands changed.
    pub(crate) changed: settings::Changed,
    /// `CustomBossEvents`.
    pub(crate) boss_bars: Vec<commands::bossbar::BossBar>,
    /// The level's chunk tickets.
    pub(crate) chunks: chunks::Chunks,
    /// `RandomSequences.setSeedDefaults`: the salt, and whether the world's seed and the
    /// sequence's id go in.
    pub(crate) sequence_seeds: (i32, bool, bool),
    /// The world seed, which each loot table's own generator starts from.
    pub(crate) world_seed: i64,
    /// `MinecraftServer.getRandomSequence`: each loot table's generator, made on first use.
    pub(crate) loot: std::collections::HashMap<String, random::Xoroshiro>,
    /// The generator of a loot table run with a seed of its own (`RandomSource.create(seed)`).
    pub(crate) loot_seeded: random::LegacyRandom,
    /// The state of each `CreakingHeartBlockEntity`, by block entity.
    pub(crate) hearts: world::FxMap<u64, mob::kinds::Heart>,
    /// Opener count and widest interaction range by chest, barrel or ender chest block entity id.
    /// `BrushableBlockEntity`, by its id, while it is being brushed.
    pub(crate) brushing: world::FxMap<u64, brush::Brushing>,
    pub(crate) chest_openers: world::FxMap<u64, (i32, f64)>,
    /// The beam of each beacon that has ticked, by block entity id.
    pub(crate) beacons: world::FxMap<u64, beacon::Beacon>,
    pub(crate) conduits: world::FxMap<u64, conduit::Conduit>,
    /// `SignBlockEntity.playerWhoMayEdit`: the player's entity id, by block entity id.
    pub(crate) sign_editors: world::FxMap<u64, u64>,
    /// The lid of each shulker box that is not at rest closed, by block entity id.
    pub(crate) shulker_lids: world::FxMap<u64, shulker_box::Lid>,
    /// The vault block entities whose `isDirty` is set outside their tick, by id: their next
    /// tick calls `setChanged`.
    pub(crate) vaults_dirty: world::FxMap<u64, ()>,
    /// `PistonMovingBlockEntity.NOCLIP`: the direction of the push in progress, if any.
    pub(crate) noclip: Option<rdk_core::Dir>,
    pub(crate) rules: Rules,
    pub(crate) world: world::Blocks,
    /// In a cell, so light can be read where the world is only read, as the game's light is.
    pub(crate) light: std::cell::RefCell<light::Light>,
    pub(crate) bes: Entities,
    pub(crate) ticks: Ticks,
    pub(crate) fluid_ticks: Ticks,
    pub(crate) events: VecDeque<(BlockEvent, causes::Ctx)>,
    pub(crate) event_set: HashSet<BlockEvent, std::hash::BuildHasherDefault<Fx>>,
    pub(crate) up: Updater,
    /// Game time; scheduled ticks are due by it.
    pub(crate) time: u64,
    sub: i64,
    /// Game ticks run so far, the trace's clock.
    pub(crate) ran: u64,
    pub(crate) phase: Phase,
    pub(crate) should_signal: bool,
    pub(crate) torch_toggles: Vec<(Pos, u64)>,
    pub(crate) ac: ac::Handler,
    watch: Vec<Area>,
    changes: Vec<Change>,
    pub(crate) nodes: Vec<causes::Node>,
    /// How many steps before the first of `nodes` were let go.
    pub(crate) forgotten: u32,
    pub(crate) ctx: causes::Ctx,
    pub(crate) made: causes::Made,
    pub(crate) tracing: bool,
    pub(crate) entities: entity_list::EntityList,
    /// The range of the targeting conditions all of `Sensor`'s share.
    pub(crate) sensor_range: f64,
    pub(crate) faults: Faults,
    pub(crate) next_entity: u64,
    /// See [`Sim::crossing_ids`].
    pub(crate) crossing_ids: std::collections::VecDeque<u64>,
    pub(crate) arrivals: u64,
    notes: Vec<Note>,
    note_set: HashSet<(Pos, String)>,
    dropped: Vec<Dropped>,
    pub(crate) player: using::Player,
    /// The player entity whose click or break is being handled; `None` for the bench player.
    pub(crate) acting: Option<actor::Acting>,
    /// The overworld clock and what follows it.
    pub(crate) day: time::Day,
    /// `WeatherData` and the level's rain and thunder levels.
    pub(crate) weather: weather::Weather,
    /// `ServerLevel.pathTypesByPosCache`, in a cell so a search can fill it while the world is
    /// only read.
    pub(crate) path_types: std::cell::RefCell<path::PathTypeCache>,
    /// `ServerLevel.getPoiManager()`.
    pub(crate) poi: poi::PoiManager,
    /// `ChunkAccess.inhabitedTime`, by chunk.
    pub(crate) inhabited: HashMap<(i32, i32), i64>,
    /// `ServerLevel.getWorldBorder()`.
    pub(crate) border: border::WorldBorder,
    /// `ServerLevel.getRaids()`.
    pub(crate) raids: raid::Raids,
    /// The `SpawnGroupData` passing through `finalizeSpawn`; `None` outside a natural group. See
    /// [`mob::group`].
    pub(crate) spawn_group: Option<Option<mob::group::GroupData>>,
    /// The structures saved and loaded (`StructureTemplateManager`).
    pub(crate) structures: structures::Structures,
    /// The names of the players, by entity id. See [`Sim::set_player_name`].
    pub(crate) player_names: HashMap<u64, String>,
    /// The functions commands may run, and when `/schedule` runs them.
    pub(crate) functions: commands::Functions,
    /// The UUIDs from saved data, with the entity ids they stand for. See [`Sim::meet_uuids`].
    pub(crate) uuids: HashMap<[i32; 4], u64>,
    /// `CommandStorage`, by id.
    pub(crate) command_storage: HashMap<String, rdk_core::nbt::Nbt>,
    /// `MinecraftServer.getScoreboard`.
    pub(crate) scoreboard: commands::Scoreboard,
    /// The End's `EnderDragonFight`.
    pub(crate) dragon_fight: Option<dragon_fight::DragonFight>,
    /// The entities that went to another dimension.
    pub(crate) departed: Vec<portal::Departure>,
    /// The maps drawn (`MapItemSavedData`).
    pub(crate) maps: maps::Maps,
    pub(crate) recipe_cache: crafting::RecipeCache,
    /// What natural spawning keeps, and the structures it asks for.
    pub(crate) natural: natural_spawner::Natural,
    pub(crate) custom_spawners: custom_spawners::CustomSpawners,
    /// The state of each `BellBlockEntity`, by block entity.
    pub(crate) bells: world::FxMap<u64, beblock::Bell>,
    /// The server's other levels, if it has any, in no order. See [`levels`].
    pub(crate) others: Vec<Box<Sim>>,
    /// The dimensions in the order they tick, when there are other levels.
    pub(crate) level_order: Vec<Dimension>,
    /// The yaw and pitch of the world's spawn point.
    pub(crate) spawn_rot: (f32, f32),
    /// What [`Sim::measure`] counts, in a cell for the work done where the world is only read.
    pub(crate) meter: Option<Box<std::cell::RefCell<meter::Meter>>>,
}

impl Sim {
    pub fn new(data: Arc<GameData>, rules: Rules) -> Sim {
        Sim::with_props(Arc::new(Props::new(data)), rules)
    }

    /// An empty level over block properties already worked out.
    pub(crate) fn with_props(p: Arc<Props>, rules: Rules) -> Sim {
        let random_ticks: Arc<[bool]> =
            p.data.states.iter().map(|s| s.flags & rdk_core::data::flags::RANDOM_TICKS != 0).collect();
        let world = world::Blocks::new(p.t.air, p.t.void_air, random_ticks, rules.dimension.kind());
        let day = time::Day::new(rules.dimension);
        let dragon_fight = rules.dimension.kind().has_ender_dragon_fight.then(|| dragon_fight::DragonFight::won(0));
        let light = light::Light::new(&p.data, p.t.air, rules.dimension.kind().has_skylight);
        let chunks = chunks::Chunks::new(rules.chunks.as_ref(), &p.data);
        let mut ticks = Ticks::default();
        if chunks.system == ChunkSystem::Moonrise {
            ticks.keep_changes();
        }
        Sim {
            p,
            rules,
            world,
            light: std::cell::RefCell::new(light),
            bes: Entities::default(),
            fluid_ticks: ticks.clone(),
            ticks,
            events: VecDeque::new(),
            nodes: Vec::new(),
            forgotten: 0,
            ctx: (None, causes::Via::Action),
            made: causes::Made::default(),
            tracing: false,
            entities: Default::default(),
            sensor_range: mob::brain::sensor::DEFAULT_TARGETING_RANGE,
            faults: Faults::default(),
            next_entity: 0,
            crossing_ids: Default::default(),
            arrivals: 0,
            event_set: HashSet::default(),
            up: Updater::default(),
            time: 0,
            sub: 0,
            ran: 0,
            phase: Phase::Action,
            should_signal: true,
            torch_toggles: Vec::new(),
            ac: ac::Handler::default(),
            watch: Vec::new(),
            changes: Vec::new(),
            notes: Vec::new(),
            note_set: HashSet::new(),
            dropped: Vec::new(),
            random: random::LegacyRandom::new(0),
            tick_positions: random::TickPositions::new(0),
            entity_seeds: random::LegacyRandom::new(1),
            changed: settings::Changed::default(),
            boss_bars: Vec::new(),
            chunks,
            sequence_seeds: (0, true, true),
            world_seed: 0,
            loot: std::collections::HashMap::new(),
            loot_seeded: random::LegacyRandom::new(0),
            hearts: Default::default(),
            brushing: Default::default(),
            chest_openers: Default::default(),
            inhabited: HashMap::new(),
            beacons: Default::default(),
            conduits: Default::default(),
            sign_editors: Default::default(),
            shulker_lids: Default::default(),
            vaults_dirty: Default::default(),
            noclip: None,
            player: using::Player::default(),
            acting: None,
            day,
            weather: weather::Weather::default(),
            path_types: Default::default(),
            poi: Default::default(),
            border: Default::default(),
            raids: Default::default(),
            spawn_group: None,
            structures: Default::default(),
            player_names: Default::default(),
            functions: Default::default(),
            uuids: Default::default(),
            command_storage: Default::default(),
            scoreboard: Default::default(),
            dragon_fight,
            departed: Vec::new(),
            maps: maps::Maps::default(),
            recipe_cache: Default::default(),
            natural: Default::default(),
            custom_spawners: Default::default(),
            bells: Default::default(),
            others: Vec::new(),
            level_order: Vec::new(),
            spawn_rot: (0.0, 0.0),
            meter: None,
        }
    }

    /// Runs with these [`Faults`] from here on.
    #[doc(hidden)]
    pub fn break_for_tests(&mut self, faults: Faults) {
        self.faults = faults;
    }

    /// Starts the simulator's randomness from `seed`; see [`random`](crate::random).
    pub fn seed(&mut self, seed: u64) {
        // The game seeds its level's generator from the clock. Java's generator gives nearly the
        // same first draws for seeds close together, so the seed is mixed first, and seeds 1, 2, 3
        // start unrelated runs.
        self.seed_from(seed, random::mix(seed as i64));
    }

    /// Starts the level's generators from `mixed` in the world whose seed is `seed`.
    pub(crate) fn seed_from(&mut self, seed: u64, mixed: i64) {
        self.start_generators(mixed);
        self.world_seed = seed as i64;
        self.custom_spawners.seed(random::mix(!mixed));
        if let Some(f) = self.dragon_fight.as_mut() {
            f.gateways = dragon_fight::DragonFight::won(self.world_seed).gateways;
        }
        self.loot.clear();
    }

    /// `Level.random` and the other generators the game seeds from the clock.
    pub(crate) fn start_generators(&mut self, mixed: i64) {
        self.random = random::LegacyRandom::new(mixed);
        let mut seeds = random::LegacyRandom::new(!mixed);
        self.tick_positions = random::TickPositions::new(seeds.next_int_any());
        self.entity_seeds = random::LegacyRandom::new(seeds.next_long());
    }

    /// The generator of the loot table `table` (`server.getRandomSequence`), made from the world
    /// seed and the table's id the first time it is asked for.
    pub(crate) fn loot_random(&mut self, table: &str) -> &mut random::Xoroshiro {
        if !self.loot.contains_key(table) {
            let made = self.new_sequence(table, self.sequence_seeds);
            self.loot.insert(table.to_string(), made);
        }
        self.loot.get_mut(table).expect("just made")
    }

    /// `RandomSequences.createSequence`.
    pub(crate) fn new_sequence(&self, key: &str, seeds: (i32, bool, bool)) -> random::Xoroshiro {
        let (salt, world, id) = seeds;
        let seed = if world { self.world_seed } else { 0 } ^ salt as i64;
        random::Xoroshiro::sequence(seed, id.then_some(key))
    }

    /// Runs `f` with `nextInt` on a fresh copy of the random sequence `key`, as
    /// `getRandomSequence` makes it from the world seed (for checking draws).
    pub fn with_random_sequence<R>(&self, key: &str, f: impl FnOnce(&mut dyn FnMut(i32) -> i32) -> R) -> R {
        let mut r = random::Xoroshiro::sequence(self.world_seed, Some(key));
        f(&mut |bound| r.next_int(bound))
    }

    pub fn data(&self) -> &GameData {
        &self.p.data
    }

    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// Game ticks run so far.
    pub fn ticks_run(&self) -> u64 {
        self.ran
    }

    /// `Level.getBlockState`, which loads the chunk of `pos` when chunks are not all loaded
    /// ([`Rules::chunks`]); [`Sim::peek`] does not.
    pub fn get(&self, pos: Pos) -> StateId {
        if self.chunks.on {
            self.touch_chunk(pos);
        }
        self.world.get(pos)
    }

    /// Every non-air block.
    pub fn blocks(&self) -> impl Iterator<Item = (Pos, StateId)> + '_ {
        self.world.iter()
    }

    pub fn kind(&self, s: StateId) -> Kind {
        self.p.kind(s)
    }

    /// Records every change inside these areas from now on, clearing what was recorded.
    pub fn watch(&mut self, areas: Vec<Area>) {
        self.watch = areas;
        self.changes.clear();
    }

    /// The changes recorded since the last call.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Everything the simulator could not copy so far.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn take_notes(&mut self) -> Vec<Note> {
        self.note_set.clear();
        std::mem::take(&mut self.notes)
    }

    pub fn take_dropped(&mut self) -> Vec<Dropped> {
        std::mem::take(&mut self.dropped)
    }

    /// Waiting scheduled ticks, in the order they will run.
    pub fn scheduled(&self) -> Vec<ticks::Tick> {
        self.ticks.all()
    }

    /// Where a scheduled tick of a block or a fluid or a block event waits, which a copy of the
    /// blocks would lose.
    pub fn unsettled(&self) -> Vec<Pos> {
        let ticks = self.ticks.all().into_iter().chain(self.fluid_ticks.all()).map(|t| t.pos);
        ticks.chain(self.events.iter().map(|(e, _)| e.pos)).collect()
    }

    /// Delay of a scheduled tick from now.
    pub fn delay(&self, t: &ticks::Tick) -> i64 {
        t.trigger as i64 - self.time as i64
    }

    pub fn block_entity(&self, pos: Pos) -> Option<&world::BlockEntity> {
        self.bes.get(pos)
    }

    /// Notes a part of the game the simulator does not copy.
    pub(crate) fn note(&mut self, pos: Pos, what: impl Into<String>) {
        self.add_note(pos, what.into(), NoteKind::NotCopied);
    }

    /// Notes a result the game decides by chance.
    pub(crate) fn chance(&mut self, pos: Pos, what: impl Into<String>) {
        self.add_note(pos, what.into(), NoteKind::Random);
    }

    fn add_note(&mut self, pos: Pos, what: String, kind: NoteKind) {
        let pos = self.natural.notes_at.unwrap_or(pos);
        if self.note_set.insert((pos, what.clone())) {
            let block = self.p.info(self.world.get(pos)).id.trim_start_matches("minecraft:").to_string();
            let tick = if self.phase == Phase::Action { self.ran } else { self.ran + 1 };
            self.notes.push(Note { pos, block, what, kind, tick });
        }
    }

    pub(crate) fn record(&mut self, pos: Pos, from: StateId, to: StateId, cause: Option<u32>) {
        if from != to && self.watch.iter().any(|a| a.contains(pos)) {
            let tick = if self.phase == Phase::Action { self.ran } else { self.ran + 1 };
            self.changes.push(Change { tick, phase: self.phase, pos, from, to, cause });
        }
    }

    /// `Block.dropResources` with no tool and no entity breaking the block.
    pub(crate) fn drop_at(&mut self, pos: Pos, state: StateId) {
        self.drop_resources_with(pos, state, None, false);
    }

    /// Records that the block at `pos` broke and dropped `stacks`.
    pub(crate) fn record_drop(&mut self, pos: Pos, state: StateId, stacks: &[world::Stack]) {
        let tick = if self.phase == Phase::Action { self.ran } else { self.ran + 1 };
        let state = self.p.data.name(state).to_string();
        let items = stacks.iter().filter(|s| s.count > 0).map(|s| (s.item.clone(), s.count)).collect();
        self.dropped.push(Dropped { tick, pos, state, items });
    }

    pub(crate) fn next_sub(&mut self) -> i64 {
        self.sub += 1;
        self.sub - 1
    }
}

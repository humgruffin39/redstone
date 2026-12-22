//! The bottom and the top of the world in each dimension (`LevelHeightAccessor`). The heights are
//! read from `DimensionTypes.bootstrap`.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Dimension, EntityKind, MobOptions, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn load() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(load())).clone()
}

fn rules(dimension: Dimension) -> Rules {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    rules.set_dimension(&data(), dimension);
    rules
}

use Dimension::{Overworld, TheEnd, TheNether};

/// The lowest and the highest layer.
const HEIGHTS: [(Dimension, i32, i32); 3] = [(Overworld, -64, 319), (TheNether, 0, 255), (TheEnd, 0, 255)];

fn sim(dimension: Dimension) -> Sim {
    let mut sim = Sim::new(data(), rules(dimension));
    sim.seed(5);
    sim
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn set(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.set(Pos::new(at.0, at.1, at.2), s);
}

fn name(sim: &Sim, at: (i32, i32, i32)) -> String {
    sim.data().name(sim.get(Pos::new(at.0, at.1, at.2))).to_string()
}

fn mob(sim: &mut Sim, id: &str, at: [f64; 3]) -> u64 {
    sim.summon_mob(id, at, &MobOptions { no_ai: true, ..Default::default() }).expect("a mob")
}

fn stone() -> Stack {
    Stack { item: "minecraft:stone".into(), count: 1, max: 64, components: None }
}

fn there(sim: &Sim, uid: u64) -> bool {
    sim.entities().iter().any(|e| e.uid == uid && e.alive)
}

/// `LevelHeightAccessor`: from 0 to 255 outside the overworld, with void air beyond, and
/// `PistonBaseBlock.isPushable` stops at the top.
#[test]
fn the_nether_and_the_end_are_256_blocks_high() {
    for (d, low, high) in HEIGHTS {
        let mut s = sim(d);
        assert_eq!((s.min_y(), s.max_y()), (low, high));
        for y in [low, high] {
            set(&mut s, (0, y, 0), "stone");
            assert_eq!(name(&s, (0, y, 0)), "stone", "{d:?} {y}");
        }
        for y in [low - 1, high + 1] {
            set(&mut s, (0, y, 0), "stone");
            assert_eq!(name(&s, (0, y, 0)), "void_air", "{d:?} {y}");
        }
        for (x, y) in [(3, high - 1), (6, high - 2)] {
            put(&mut s, (x, y - 1, 0), "redstone_block");
            put(&mut s, (x, y + 1, 0), "white_wool");
            set(&mut s, (x, y, 0), "piston[facing=up]");
        }
        s.run(4);
        assert!(name(&s, (3, high - 1, 0)).contains("extended=false"), "{d:?}: nothing goes over the top");
        assert_eq!(name(&s, (6, high, 0)), "white_wool", "{d:?}");
    }
}

/// `PistonBaseBlock.isPushable`: a block in the lowest layer is not pushed down; one above it is.
#[test]
fn a_piston_pushes_nothing_out_of_the_bottom() {
    for (d, low, _) in HEIGHTS {
        let mut s = sim(d);
        for (x, wool) in [(3, low), (6, low + 1)] {
            put(&mut s, (x, wool, 0), "white_wool");
            put(&mut s, (x, wool + 2, 0), "redstone_block");
            set(&mut s, (x, wool + 1, 0), "piston[facing=down]");
        }
        s.run(4);
        assert!(name(&s, (3, low + 1, 0)).contains("extended=false"), "{d:?}");
        assert_eq!(name(&s, (3, low, 0)), "white_wool", "{d:?}");
        assert!(name(&s, (6, low + 2, 0)).contains("extended=true"), "{d:?}");
        assert_eq!(name(&s, (6, low, 0)), "white_wool", "{d:?}");
    }
}

/// `FallingBlock.tick` lets sand in the lowest layer fall into the void. `FallingBlockEntity.tick`
/// never comes to `checkBelowWorld`: the sand gives up in its 101st tick, as it is under the world,
/// and drops an item, which `checkBelowWorld` then discards.
#[test]
fn sand_falls_out_of_the_bottom() {
    for (d, low, high) in HEIGHTS {
        let mut s = sim(d);
        set(&mut s, (3, low, 0), "sand");
        s.run(3);
        assert_eq!(name(&s, (3, low, 0)), "air", "{d:?}");
        let sand = s.entities()[0].uid;
        let time = |s: &Sim| s.entities().iter().filter(|e| e.uid == sand && e.alive).find_map(|e| match e.kind {
            EntityKind::FallingBlock { time, .. } => Some(time),
            _ => None,
        });
        while time(&s).is_some_and(|t| t < 100) {
            s.run(1);
        }
        assert_eq!(time(&s), Some(100), "{d:?}");
        s.run(1);
        assert_eq!(time(&s), None, "{d:?}");
        s.run(1);
        assert!(s.entities().iter().all(|e| !e.alive), "{d:?}: the item is gone too");

        // From the highest layer it lands as anywhere.
        put(&mut s, (3, high - 2, 0), "stone");
        set(&mut s, (3, high, 0), "sand");
        s.run(20);
        assert_eq!(name(&s, (3, high - 1, 0)), "sand", "{d:?}");
    }
}

/// `BlockItem.place` and `Level.setBlock`: a block goes into the lowest and the highest layer and
/// not beyond.
#[test]
fn blocks_are_placed_up_to_the_limits() {
    for (d, low, high) in HEIGHTS {
        let mut s = sim(d);
        for (x, y, face, placed) in [
            (3, high - 1, Dir::Up, true),
            (5, high, Dir::Up, false),
            (3, low + 1, Dir::Down, true),
            (5, low, Dir::Down, false),
        ] {
            put(&mut s, (x, y, 0), "obsidian");
            let to = if face == Dir::Up { y + 1 } else { y - 1 };
            let hit = [x as f64 + 0.5, if face == Dir::Up { y + 1 } else { y } as f64, 0.5];
            s.use_item_on(Pos::new(x, y, 0), &stone(), face, hit, Dir::North);
            assert_eq!(name(&s, (x, to, 0)), if placed { "stone" } else { "void_air" }, "{d:?} {y} {face:?}");
        }
    }
}

/// `Entity.checkBelowWorld`: more than 64 blocks under the lowest layer, a mob is hurt by 4 and
/// anything else is discarded.
#[test]
fn the_void_hurts_64_blocks_down() {
    for (d, low, _) in HEIGHTS {
        let mut s = sim(d);
        let line = (low - 64) as f64;
        let (over, under) = (mob(&mut s, "minecraft:cow", [3.5, line + 0.5, 0.5]), mob(&mut s, "minecraft:cow", [6.5, line - 0.5, 0.5]));
        let item = |s: &mut Sim, y: f64| s.summon_stack([9.5, y, 0.5], [0.0; 3], stone());
        let (kept, lost) = (item(&mut s, line + 2.0), item(&mut s, line - 0.5));
        s.run(1);
        let health = |uid| s.living_by_id(uid).unwrap().health;
        assert_eq!((health(over), health(under)), (10.0, 6.0), "{d:?}");
        assert!(there(&s, kept) && !there(&s, lost), "{d:?}");
    }
}

/// `LevelLightEngine`: light reaches the lowest and the highest layer, and a block in the highest
/// one keeps the sky off what is under it.
#[test]
fn light_reaches_both_ends() {
    for (d, low, high) in [HEIGHTS[0], HEIGHTS[2]] {
        let mut s = sim(d);
        put(&mut s, (3, low, 0), "torch");
        put(&mut s, (3, high, 0), "stone");
        assert_eq!(s.block_light(Pos::new(4, low, 0)), 13, "{d:?}");
        assert!(s.can_see_sky(Pos::new(4, high, 0)), "{d:?}");
        assert!(!s.can_see_sky(Pos::new(3, high - 1, 0)), "{d:?}");
        assert_eq!(s.sky_light(Pos::new(3, high - 1, 0)), 14, "{d:?}");
    }
}

/// `ChunkSkyLightSources.findLowestSourceY`, which lights a loaded world, looks no lower than the
/// lowest layer: under a bottom slab there, whose lower face is closed, the sky's sources go on.
/// One layer up the slab ends them, and the air under it has only its neighbours' light.
#[test]
fn a_loaded_slab_on_the_lowest_layer_leaves_the_sky_below_it() {
    for (d, low, _) in [HEIGHTS[0], HEIGHTS[2]] {
        for (y, below) in [(low, 15), (low + 1, 14)] {
            let mut s = sim(d);
            put(&mut s, (3, y, 3), "smooth_stone_slab[type=bottom,waterlogged=false]");
            assert_eq!(s.sky_light(Pos::new(3, y - 1, 3)), below, "{d:?} {y}");
        }
    }
}

/// `BeaconBlockEntity.applyEffects`: the box ends the level's height over the beacon's range.
#[test]
fn a_beacon_reaches_the_level_s_height_over_its_range() {
    for (d, height) in [(Overworld, 384.0), (TheNether, 256.0), (TheEnd, 256.0)] {
        let mut s = sim(d);
        for x in -1..=1 {
            for z in -1..=1 {
                put(&mut s, (x, 1, z), "iron_block");
            }
        }
        assert!(s.run_command(Pos::new(0, 1, 0), "setblock 0 2 0 beacon{primary_effect:\"minecraft:speed\"}").is_empty());
        let top = 2.0 + 1.0 + 20.0 + height;
        let flying = PlayerOptions { creative: true, flying: true, ..Default::default() };
        let [inside, outside] = [top - 0.5, top + 0.5].map(|y| s.add_player([0.5, y, 0.5], &flying));
        s.run(170);
        let fast = |uid| s.living_by_id(uid).unwrap().has_effect("minecraft:speed");
        assert_eq!((fast(inside), fast(outside)), (true, false), "{d:?}");
    }
}

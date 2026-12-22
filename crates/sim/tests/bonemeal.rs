//! Bone meal used by a player or fired from a dispenser: `BoneMealItem.growCrop` and
//! `growWaterPlant`, and each block's `performBonemeal`, with every draw the level's generator.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim};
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

/// Game data dumped before the biomes and their tags were.
fn without_biomes() -> Arc<GameData> {
    let mut d = load();
    d.biomes.clear();
    d.registry_tags.remove("minecraft:worldgen/biome");
    Arc::new(d)
}

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

struct T {
    sim: Sim,
}

impl T {
    /// A floor of `floor` at y 0 from -6 to 6.
    fn new(floor: &str, seed: u64) -> T {
        T::on(data(), floor, seed)
    }

    fn on(data: Arc<GameData>, floor: &str, seed: u64) -> T {
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(seed);
        let mut t = T { sim };
        for x in -6..=6 {
            for z in -6..=6 {
                t.put((x, 0, z), floor);
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(p(at), s);
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(p(at))).to_string()
    }

    fn id(&self, at: (i32, i32, i32)) -> String {
        let n = self.name(at);
        format!("minecraft:{}", n.split('[').next().unwrap())
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(p(at)), key).unwrap_or("-").to_string()
    }

    /// Bone meal on the top of `at`.
    fn meal(&mut self, at: (i32, i32, i32)) -> bool {
        let c = p(at);
        let held = self.sim.held("minecraft:bone_meal");
        self.sim.use_item_on(c, &held, Dir::Up, [c.x as f64 + 0.5, c.y as f64 + 1.0, c.z as f64 + 0.5], Dir::North)
    }

    fn count(&self, id: &str, r: i32, ys: std::ops::RangeInclusive<i32>) -> usize {
        let mut n = 0;
        for x in -r..=r {
            for y in ys.clone() {
                for z in -r..=r {
                    if self.id((x, y, z)) == id {
                        n += 1;
                    }
                }
            }
        }
        n
    }

    fn noted(&self, what: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(what))
    }
}

#[test]
fn a_crop_grows_two_to_five_stages_and_the_same_seed_grows_it_the_same() {
    let ages = |seed| {
        let mut t = T::new("farmland", seed);
        t.put((0, 1, 0), "wheat[age=0]");
        assert!(t.meal((0, 1, 0)));
        t.prop((0, 1, 0), "age").parse::<i32>().unwrap()
    };
    for seed in 0..20 {
        let a = ages(seed);
        assert!((2..=5).contains(&a), "{a}");
        assert_eq!(a, ages(seed));
    }
    let mut t = T::new("farmland", 1);
    t.put((0, 1, 0), "wheat[age=7]");
    assert!(!t.meal((0, 1, 0)), "a grown crop takes none");
    t.put((1, 1, 0), "beetroots[age=0]");
    t.meal((1, 1, 0));
    assert!(["0", "1"].contains(&t.prop((1, 1, 0), "age").as_str()), "a third, rounded down");
    assert!(t.noted("how far bone meal grows a crop is drawn by chance"));
}

#[test]
fn simple_growth_takes_no_draws() {
    let mut t = T::new("stone", 1);
    t.put((0, 1, 0), "cave_vines[age=0,berries=false]");
    assert!(t.meal((0, 1, 0)));
    assert_eq!(t.prop((0, 1, 0), "berries"), "true");
    t.put((2, 1, 0), "short_grass");
    t.put((2, 0, 0), "grass_block");
    assert!(t.meal((2, 1, 0)));
    assert_eq!(t.name((2, 1, 0)), "tall_grass[half=lower]");
    assert_eq!(t.name((2, 2, 0)), "tall_grass[half=upper]");
    t.put((4, 1, 0), "pink_petals[facing=north,flower_amount=1]");
    t.meal((4, 1, 0));
    assert_eq!(t.prop((4, 1, 0), "flower_amount"), "2");
}

#[test]
fn a_sapling_grows_into_a_tree_after_some_bone_meal() {
    let mut t = T::new("dirt", 4);
    t.put((0, 1, 0), "oak_sapling[stage=0]");
    for _ in 0..30 {
        if t.id((0, 1, 0)) != "minecraft:oak_sapling" {
            break;
        }
        assert!(t.meal((0, 1, 0)));
    }
    assert_eq!(t.id((0, 1, 0)), "minecraft:oak_log");
    assert!(t.count("minecraft:oak_leaves", 3, 2..=9) > 10);
    assert!(t.noted("whether bone meal grows a tree is drawn by chance"));
}

#[test]
fn grass_grows_short_grass_around_and_flowers_are_left_to_the_biome() {
    let mut t = T::on(without_biomes(), "grass_block", 2);
    assert!(t.meal((0, 0, 0)));
    let grass = t.count("minecraft:short_grass", 6, 1..=1) + t.count("minecraft:tall_grass", 6, 1..=2);
    assert!(grass > 3, "{grass}");
    assert!(t.noted("depends on the biome"));
}

#[test]
fn a_mushroom_and_a_fungus_grow_huge() {
    let mut t = T::new("dirt", 3);
    t.put((0, 1, 0), "red_mushroom");
    for _ in 0..30 {
        if t.id((0, 1, 0)) != "minecraft:red_mushroom" {
            break;
        }
        t.meal((0, 1, 0));
    }
    assert_eq!(t.id((0, 1, 0)), "minecraft:mushroom_stem");
    assert!(t.count("minecraft:red_mushroom_block", 3, 4..=13) > 8);

    let mut t = T::new("crimson_nylium", 3);
    t.put((0, 1, 0), "crimson_fungus");
    for _ in 0..30 {
        if t.id((0, 1, 0)) != "minecraft:crimson_fungus" {
            break;
        }
        t.meal((0, 1, 0));
    }
    assert_eq!(t.id((0, 1, 0)), "minecraft:crimson_stem");
    assert!(t.count("minecraft:nether_wart_block", 3, 2..=27) > 5);
}

#[test]
fn moss_spreads_over_stone_and_nylium_grows_roots() {
    let mut t = T::new("stone", 5);
    t.put((0, 0, 0), "moss_block");
    assert!(t.meal((0, 0, 0)));
    assert!(t.count("minecraft:moss_block", 3, 0..=0) > 5);

    let mut t = T::new("netherrack", 5);
    t.put((0, 0, 0), "crimson_nylium");
    for x in -2..=2 {
        for z in -2..=2 {
            t.put((x, 0, z), "crimson_nylium");
        }
    }
    assert!(t.meal((0, 0, 0)));
    let grown = t.count("minecraft:crimson_roots", 2, 1..=1) + t.count("minecraft:crimson_fungus", 2, 1..=1);
    assert!(grown > 2, "{grown}");
}

#[test]
fn bone_meal_in_water_grows_seagrass() {
    let mut t = T::on(without_biomes(), "sand", 6);
    for x in -4..=4 {
        for z in -4..=4 {
            t.put((x, 1, z), "water[level=0]");
            t.put((x, 2, z), "water[level=0]");
        }
    }
    let c = p((0, 0, 0));
    let held = t.sim.held("minecraft:bone_meal");
    assert!(t.sim.use_item_on(c, &held, Dir::Up, [0.5, 1.0, 0.5], Dir::North));
    assert!(t.count("minecraft:seagrass", 4, 1..=2) + t.count("minecraft:tall_seagrass", 4, 1..=2) > 3);
    assert!(t.noted("whether bone meal grows coral depends on the biome tag"));
}

#[test]
fn a_dispenser_uses_bone_meal_on_the_crop_in_front() {
    let mut t = T::new("farmland", 7);
    t.put((0, 1, 0), "dispenser[facing=east,triggered=false]");
    t.sim.load_block_entity(p((0, 1, 0)), from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:bone_meal",count:3}]}"#).unwrap());
    t.put((1, 1, 0), "wheat[age=0]");
    t.put((0, 1, -1), "lever[face=floor,facing=east,powered=false]");
    assert!(t.sim.use_block(p((0, 1, -1)), Dir::North));
    t.sim.run(5);
    assert_ne!(t.prop((1, 1, 0), "age"), "0");
    match t.sim.block_entity(p((0, 1, 0))).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => {
            assert_eq!(inv.items.iter().flatten().map(|s| s.count).sum::<u32>(), 2);
        }
        _ => panic!("no dispenser"),
    }
}

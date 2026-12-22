//! Random ticks: what grows and decays by chance, drawn the way the game draws.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{NoteKind, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn sim(seed: u64) -> Sim {
    let mut s = Sim::new(data(), Rules::detect(&data()));
    s.seed(seed);
    s
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let id = s.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    s.put(Pos::new(at.0, at.1, at.2), id);
}

/// Sets a block as the game would, with its `onPlace`.
fn set(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let id = s.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    s.set(Pos::new(at.0, at.1, at.2), id);
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(Pos::new(at.0, at.1, at.2))).to_string()
}

fn cane(seed: u64) -> Sim {
    let mut s = sim(seed);
    for x in -1..=2 {
        for z in -1..=1 {
            put(&mut s, (x, -1, z), "stone");
        }
    }
    put(&mut s, (0, 0, 0), "sand");
    put(&mut s, (1, 0, 0), "water[level=0]");
    put(&mut s, (0, 1, 0), "sugar_cane[age=0]");
    s
}

#[test]
fn sugar_cane_grows_to_three_and_stops() {
    let mut s = cane(7);
    s.run(200_000);
    assert!(name(&s, (0, 2, 0)).starts_with("sugar_cane"));
    assert!(name(&s, (0, 3, 0)).starts_with("sugar_cane"));
    assert_eq!(name(&s, (0, 4, 0)), "air");
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("sugar cane grew")));
}

#[test]
fn the_same_seed_gives_the_same_run_and_another_seed_another() {
    let grown_at = |seed| {
        let mut s = cane(seed);
        (1..).find(|_| {
            s.run(100);
            name(&s, (0, 2, 0)).starts_with("sugar_cane")
        })
    };
    let a = grown_at(1);
    assert_eq!(a, grown_at(1));
    assert_ne!(a, grown_at(2));
}

#[test]
fn leaves_without_a_log_decay_and_lit_redstone_ore_goes_dark() {
    let mut s = sim(3);
    put(&mut s, (0, 1, 0), "oak_leaves[distance=7,persistent=false,waterlogged=false]");
    put(&mut s, (2, 1, 0), "oak_leaves[distance=7,persistent=true,waterlogged=false]");
    put(&mut s, (4, 1, 0), "redstone_ore[lit=true]");
    s.run(20_000);
    assert_eq!(name(&s, (0, 1, 0)), "air");
    assert!(name(&s, (2, 1, 0)).starts_with("oak_leaves"), "persistent leaves stay");
    assert_eq!(name(&s, (4, 1, 0)), "redstone_ore[lit=false]");
}

#[test]
fn copper_weathers_one_stage_at_a_time() {
    let mut s = sim(5);
    put(&mut s, (0, 1, 0), "copper_block");
    let mut seen = vec![name(&s, (0, 1, 0))];
    for _ in 0..400 {
        s.run(2_000);
        let n = name(&s, (0, 1, 0));
        if seen.last() != Some(&n) {
            seen.push(n);
        }
    }
    assert_eq!(seen, ["copper_block", "exposed_copper", "weathered_copper", "oxidized_copper"]);
}

/// A stone shell from `lo` to `hi`, hollow inside.
fn shell(s: &mut Sim, lo: (i32, i32, i32), hi: (i32, i32, i32)) {
    for x in lo.0..=hi.0 {
        for y in lo.1..=hi.1 {
            for z in lo.2..=hi.2 {
                let edge = x == lo.0 || x == hi.0 || y == lo.1 || y == hi.1 || z == lo.2 || z == hi.2;
                if edge {
                    put(s, (x, y, z), "stone");
                }
            }
        }
    }
}

fn wheat_field(seed: u64, roofed: bool) -> Sim {
    let mut s = sim(seed);
    if roofed {
        shell(&mut s, (-2, -1, -2), (2, 3, 2));
    }
    put(&mut s, (0, 0, 0), "water[level=0]");
    put(&mut s, (1, 0, 0), "farmland[moisture=7]");
    put(&mut s, (1, 1, 0), "wheat[age=0]");
    s
}

#[test]
fn wheat_grows_in_light_and_waits_in_the_dark() {
    let mut s = wheat_field(11, false);
    s.run(60_000);
    assert_eq!(name(&s, (1, 1, 0)), "wheat[age=7]");
    let mut s = wheat_field(11, true);
    s.run(60_000);
    assert_eq!(name(&s, (1, 1, 0)), "wheat[age=0]", "no light in a closed box");
}

#[test]
fn a_ripe_stem_grows_its_fruit_beside_it() {
    let mut s = sim(4);
    put(&mut s, (0, 0, 0), "water[level=0]");
    for x in -1..=1 {
        for z in 1..=3 {
            if (x, z) != (0, 2) {
                put(&mut s, (x, 0, z), "dirt");
            }
        }
    }
    put(&mut s, (0, 0, 2), "farmland[moisture=7]");
    put(&mut s, (0, 1, 2), "pumpkin_stem[age=7]");
    s.run(100_000);
    let stem = name(&s, (0, 1, 2));
    assert!(stem.starts_with("attached_pumpkin_stem[facing="), "{stem}");
    let pumpkins = s.blocks().filter(|(_, st)| s.data().name(*st) == "pumpkin").count();
    assert_eq!(pumpkins, 1);
}

#[test]
fn ice_by_a_light_melts_and_ice_in_the_dark_stays() {
    let mut s = sim(9);
    put(&mut s, (0, 0, 0), "stone");
    put(&mut s, (0, 1, 0), "ice");
    put(&mut s, (1, 1, 0), "glowstone");
    put(&mut s, (14, 0, 0), "stone");
    put(&mut s, (14, 1, 0), "ice");
    s.run(40_000);
    assert!(name(&s, (0, 1, 0)).starts_with("water"), "{}", name(&s, (0, 1, 0)));
    assert_eq!(name(&s, (14, 1, 0)), "ice", "sky light does not melt ice");
}

#[test]
fn mushrooms_spread_in_the_dark_up_to_five() {
    let mut s = sim(21);
    shell(&mut s, (-5, 0, -5), (5, 4, 5));
    put(&mut s, (0, 1, 0), "brown_mushroom");
    s.run(400_000);
    let count = s.blocks().filter(|(_, st)| s.data().name(*st) == "brown_mushroom").count();
    assert!((2..=5).contains(&count), "{count}");
    assert!(s.notes().iter().any(|n| n.what.contains("mushroom spread")));
}

fn count(s: &Sim, name: &str) -> usize {
    s.blocks().filter(|(_, st)| s.data().name(*st).split('[').next() == Some(name)).count()
}

#[test]
fn a_vine_on_a_wall_spreads() {
    let mut s = sim(5);
    for x in -3..=3 {
        for y in 1..=6 {
            put(&mut s, (x, y, -1), "stone");
        }
    }
    put(&mut s, (0, 3, 0), "vine[north=true]");
    s.run(200_000);
    assert!(count(&s, "vine") > 1, "{}", count(&s, "vine"));
}

#[test]
fn a_chorus_flower_grows_a_plant_and_dies_in_the_end() {
    let mut s = sim(8);
    put(&mut s, (0, 0, 0), "end_stone");
    put(&mut s, (0, 1, 0), "chorus_flower[age=0]");
    s.run(1_000_000);
    assert!(count(&s, "chorus_plant") >= 1);
    let flowers: Vec<_> = s.blocks().filter(|(_, st)| s.data().name(*st).starts_with("chorus_flower")).collect();
    assert!(!flowers.is_empty());
    assert!(flowers.iter().all(|(_, st)| s.data().name(*st) == "chorus_flower[age=5]"), "all have stopped");
}

/// Dripstone under a dripstone block, with `above` held over it, and a cauldron far below.
fn dripping(seed: u64, above: &str) -> Sim {
    let mut s = sim(seed);
    for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        put(&mut s, (x, 5, z), "stone");
    }
    put(&mut s, (0, 5, 0), above);
    put(&mut s, (0, 4, 0), "dripstone_block");
    put(&mut s, (0, 3, 0), "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
    put(&mut s, (0, -1, 0), "stone");
    put(&mut s, (0, 0, 0), "cauldron");
    s
}

#[test]
fn dripstone_under_water_fills_a_cauldron() {
    let mut s = dripping(3, "water[level=0]");
    s.run(150_000);
    assert_eq!(name(&s, (0, 0, 0)), "water_cauldron[level=3]");
}

#[test]
fn dripstone_under_mud_dries_it_to_clay() {
    let mut s = dripping(3, "mud");
    s.run(100_000);
    assert_eq!(name(&s, (0, 5, 0)), "clay");
    assert_eq!(name(&s, (0, 0, 0)), "cauldron", "mud gives no drops to a cauldron once it is clay");
}

#[test]
fn lava_sets_fire_by_planks_above_it() {
    let mut s = sim(12);
    put(&mut s, (0, 0, 0), "stone");
    for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        put(&mut s, (x, 1, z), "stone");
    }
    put(&mut s, (0, 1, 0), "lava[level=0]");
    put(&mut s, (1, 2, 0), "oak_planks");
    s.run(50_000);
    assert!(s.notes().iter().any(|n| n.what.contains("lava set fire")));
}

#[test]
fn grass_spreads_by_day_and_dies_under_stone() {
    let mut s = sim(6);
    s.set_clock(1000);
    for x in -1..=1 {
        for z in -1..=1 {
            put(&mut s, (x, 0, z), "dirt");
        }
    }
    put(&mut s, (0, 0, 0), "grass_block[snowy=false]");
    put(&mut s, (5, 0, 0), "grass_block[snowy=false]");
    put(&mut s, (5, 1, 0), "stone");
    s.run(20_000);
    assert!(count(&s, "grass_block") > 1, "it spread");
    assert_eq!(name(&s, (5, 0, 0)), "dirt", "no light under stone");
}

#[test]
fn eyeblossoms_open_at_night() {
    let mut s = sim(2);
    s.set_clock(12_700);
    for x in 0..3 {
        put(&mut s, (x, 0, 0), "grass_block[snowy=false]");
        put(&mut s, (x, 1, 0), "closed_eyeblossom");
    }
    put(&mut s, (0, 0, 3), "grass_block[snowy=false]");
    put(&mut s, (0, 1, 3), "potted_closed_eyeblossom");
    s.run(9_000);
    for x in 0..3 {
        assert_eq!(name(&s, (x, 1, 0)), "open_eyeblossom");
    }
    assert_eq!(name(&s, (0, 1, 3)), "potted_open_eyeblossom");
}

/// `TurtleEggBlock.randomTick`: the last crack leaves a baby turtle for each egg, 0.2 apart, whose
/// home is the nest.
#[test]
fn turtle_eggs_on_sand_hatch_around_dawn() {
    let mut s = sim(1);
    put(&mut s, (0, 0, 0), "sand");
    put(&mut s, (0, -1, 0), "stone");
    put(&mut s, (0, 1, 0), "turtle_egg[eggs=3,hatch=0]");
    let mut left = 240_000;
    while name(&s, (0, 1, 0)) != "air" {
        s.run(1);
        left -= 1;
        assert!(left > 0, "never hatched");
    }
    let mut turtles: Vec<_> = s
        .entities()
        .iter()
        .filter(|e| s.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:turtle"))
        .map(|e| (e.pos[0], e.uid))
        .collect();
    turtles.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(turtles.len(), 3);
    for (i, (x, uid)) in turtles.into_iter().enumerate() {
        // The first tick has already moved them a little.
        assert!((x - (0.3 + i as f64 * 0.2)).abs() < 0.11, "{x}");
        assert_eq!(s.turtle_state(uid).unwrap().0, Pos::new(0, 1, 0));
        assert!((-24000..-23990).contains(&s.mob_by_id(uid).unwrap().age));
    }
}

/// `NetherPortalBlock.randomTick`: one draw in 2000 for each level of difficulty brings a
/// zombified piglin to the foot of the portal, with a portal cooldown, when a player is within
/// 128 blocks of the chunk's middle.
#[test]
fn a_zombified_piglin_comes_through_a_portal() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json"));
    let mut d = GameData::from_json(&text.expect("game data")).expect("game data");
    // `isSpawningMonsters`: both rules, which the instance has off.
    for rule in ["spawn_mobs", "spawn_monsters"] {
        d.settings.game_rules.insert(rule.into(), "true".into());
    }
    let d = Arc::new(d);
    let run = |player: f64| {
        let mut rules = Rules::detect(&d);
        // The three portal blocks tick at random about twice a tick.
        rules.random_tick_speed = 3000;
        let mut s = Sim::new(d.clone(), rules);
        s.seed(3);
        for x in -4..=4 {
            for z in -4..=4 {
                put(&mut s, (x, 0, z), "obsidian");
            }
        }
        for y in 1..=3 {
            put(&mut s, (0, y, 0), "nether_portal[axis=x]");
        }
        s.add_player([player, 1.0, 0.5], &rdk_sim::PlayerOptions { creative: true, ..Default::default() });
        let piglin = |s: &Sim| {
            let is = |e: &&rdk_sim::Entity| s.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:zombified_piglin");
            s.entities().iter().find(is).map(|e| e.pos)
        };
        // Up to the draw that brings one.
        for _ in 0..12_000 {
            s.run(1);
            if s.notes().iter().any(|n| n.what.contains("zombified piglin comes")) {
                return piglin(&s);
            }
        }
        panic!("no draw came up")
    };
    let at = run(30.5).expect("no piglin");
    assert!((at[0] - 0.5).abs() < 0.3 && (at[2] - 0.5).abs() < 0.3 && at[1] == 1.0, "{at:?}");
    // The chunk's middle is at 8: 136.5 is over 128 from it.
    assert!(run(136.5).is_none());
}

/// `DriedGhastBlock.spawnGhastling`: soaked through, it is gone, and a baby happy ghast is there,
/// facing as it did (west is a yaw of 90).
#[test]
fn a_soaked_dried_ghast_hatches() {
    let mut s = sim(4);
    put(&mut s, (0, 0, 0), "stone");
    put(&mut s, (0, 1, 0), "dried_ghast[facing=west,hydration=3,waterlogged=true]");
    let mut left = 100_000;
    while name(&s, (0, 1, 0)).starts_with("dried_ghast") {
        s.run(1);
        left -= 1;
        assert!(left > 0, "never hatched");
    }
    let e = s.entities().iter().find(|e| s.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:happy_ghast"));
    let e = e.expect("a ghastling");
    let l = s.living_by_id(e.uid).unwrap();
    assert!(l.is_baby());
    // Its first tick may have turned its head by its 10 degrees.
    assert!(l.y_rot == 90.0 && (l.y_head_rot - 90.0).abs() <= 10.0, "{} {}", l.y_rot, l.y_head_rot);
    assert!((e.pos[0] - 0.5).abs() < 0.2 && (e.pos[2] - 0.5).abs() < 0.2);
}

#[test]
fn a_wet_dried_ghast_soaks_up_water() {
    let mut s = sim(4);
    put(&mut s, (0, 0, 0), "stone");
    put(&mut s, (0, 1, 0), "dried_ghast[facing=north,hydration=0,waterlogged=true]");
    s.run(12_000);
    let now = name(&s, (0, 1, 0));
    assert!(!now.contains("hydration=0"), "{now}");
}

#[test]
fn fire_on_netherrack_burns_for_ever() {
    let mut s = sim(3);
    put(&mut s, (0, 0, 0), "netherrack");
    set(&mut s, (0, 1, 0), "fire[age=0,east=false,north=false,south=false,up=false,west=false]");
    s.run(10_000);
    assert!(name(&s, (0, 1, 0)).starts_with("fire["), "{}", name(&s, (0, 1, 0)));
}

#[test]
fn fire_spreads_over_planks_and_burns_them_away() {
    let mut s = sim(7);
    for x in -2..=2 {
        for z in -2..=2 {
            put(&mut s, (x, -1, z), "stone");
            put(&mut s, (x, 0, z), "oak_planks");
        }
    }
    set(&mut s, (0, 1, 0), "fire[age=0,east=false,north=false,south=false,up=false,west=false]");
    let mut most = 0;
    for _ in 0..200 {
        s.run(100);
        most = most.max(count(&s, "fire"));
    }
    assert!(most > 1, "it spread");
    assert!(count(&s, "oak_planks") < 20, "planks burnt away: {}", count(&s, "oak_planks"));
}

#[test]
fn fire_lights_tnt_it_burns() {
    let mut s = sim(9);
    put(&mut s, (0, -1, 0), "stone");
    put(&mut s, (0, 0, 0), "tnt[unstable=false]");
    set(&mut s, (0, 1, 0), "fire[age=0,east=false,north=false,south=false,up=false,west=false]");
    s.run(3_000);
    assert!(s.notes().iter().any(|n| n.what.contains("an explosion")), "the TNT caught and blew up");
}

#[test]
fn a_dropper_picks_any_full_slot_by_chance() {
    let mut firsts = std::collections::BTreeSet::new();
    for seed in 0..16 {
        let mut s = sim(seed);
        put(&mut s, (0, 0, 0), "dropper[facing=east,triggered=false]");
        put(&mut s, (1, 0, 0), "chest[facing=north,type=single,waterlogged=false]");
        let tag = rdk_core::nbt::from_snbt(
            r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1},{Slot:4b,id:"minecraft:dirt",count:1}]}"#,
        )
        .unwrap();
        s.load_block_entity(Pos::new(0, 0, 0), tag);
        s.schedule_tick(Pos::new(0, 0, 0), 1);
        s.run(2);
        let Some(rdk_sim::world::Data::Container(inv)) = s.block_entity(Pos::new(1, 0, 0)).map(|b| &b.data) else {
            panic!("a chest")
        };
        let got: Vec<_> = inv.items.iter().flatten().map(|st| st.item.clone()).collect();
        assert_eq!(got.len(), 1);
        firsts.insert(got[0].clone());
        assert!(s.notes().iter().any(|n| n.what.contains("the slot it fires from is drawn")));
    }
    assert_eq!(firsts.len(), 2, "both slots come up: {firsts:?}");
}

#[test]
fn a_creaking_heart_without_its_logs_is_uprooted_within_its_drawn_check() {
    let mut s = sim(5);
    put(&mut s, (0, 0, 0), "pale_oak_log[axis=y]");
    put(&mut s, (0, 2, 0), "pale_oak_log[axis=y]");
    set(&mut s, (0, 1, 0), "creaking_heart[axis=y,creaking_heart_state=dormant,natural=false]");
    s.run(30);
    assert!(!name(&s, (0, 1, 0)).contains("uprooted"));
    set(&mut s, (0, 2, 0), "air");
    s.run(1);
    assert!(!name(&s, (0, 1, 0)).contains("uprooted"), "it waits for its next check");
    s.run(25);
    assert!(name(&s, (0, 1, 0)).contains("creaking_heart_state=uprooted"), "{}", name(&s, (0, 1, 0)));
    assert!(s.notes().iter().any(|n| n.what.contains("how often the heart checks")));
}

/// Runs until the block at (0, 1, 0) is no longer `block`, then whether a sculk sensor two blocks
/// away hears it within the next few ticks.
fn sensor_hears_change(s: &mut Sim, block: &str) -> bool {
    put(s, (2, 1, 0), "sculk_sensor");
    let mut left = 240_000;
    while name(s, (0, 1, 0)) == block {
        s.run(1);
        left -= 1;
        assert!(left > 0, "{block} never changed");
    }
    (0..6).any(|_| {
        s.run(1);
        name(s, (2, 1, 0)).contains("sculk_sensor_phase=active")
    })
}

/// `TurtleEggBlock.randomTick`, `EyeblossomBlock.tryChangingState` and `DriedGhastBlock.tick` give
/// off `BLOCK_CHANGE` for a crack, a turn and a soaking or drying, and hatching turtle eggs
/// `BLOCK_DESTROY`.
#[test]
fn blocks_changing_by_themselves_are_heard() {
    for (ground, block) in [
        ("sand", "turtle_egg[eggs=1,hatch=0]"),
        ("sand", "turtle_egg[eggs=1,hatch=2]"),
        ("grass_block[snowy=false]", "closed_eyeblossom"),
        ("grass_block[snowy=false]", "open_eyeblossom"),
        ("stone", "dried_ghast[facing=north,hydration=0,waterlogged=true]"),
        ("stone", "dried_ghast[facing=north,hydration=2,waterlogged=false]"),
    ] {
        let mut s = sim(4);
        put(&mut s, (0, 0, 0), ground);
        put(&mut s, (0, -1, 0), "stone");
        put(&mut s, (0, 1, 0), block);
        assert_eq!(name(&s, (0, 1, 0)), block);
        assert!(sensor_hears_change(&mut s, block), "{block}");
    }
}

/// `PointedDripstoneBlock.maybeTransferFluid` and `receiveStalactiteDrip` give off `BLOCK_CHANGE`
/// for mud that dries and for a drop that lands in a cauldron, empty or not.
#[test]
fn dripstone_at_work_is_heard() {
    for (above, cauldron, changes) in [
        ("mud", "stone", (0, 5, 0)),
        ("water[level=0]", "cauldron", (0, 0, 0)),
        ("water[level=0]", "water_cauldron[level=1]", (0, 0, 0)),
        ("lava[level=0]", "cauldron", (0, 0, 0)),
    ] {
        let mut s = dripping(3, above);
        put(&mut s, (0, 0, 0), cauldron);
        let sensor = (3, changes.1, 0);
        put(&mut s, sensor, "sculk_sensor");
        let was = name(&s, changes);
        let mut left = 240_000;
        while name(&s, changes) == was {
            s.run(1);
            left -= 1;
            assert!(left > 0, "{was} never changed");
        }
        let heard = (0..6).any(|_| {
            s.run(1);
            name(&s, sensor).contains("sculk_sensor_phase=active")
        });
        assert!(heard, "{above} over {cauldron}");
    }
}

/// `getFluidAboveStalactite`: mud holds no water where water evaporates.
#[test]
fn mud_over_dripstone_stays_mud_in_the_nether() {
    let mut rules = Rules::detect(&data());
    rules.set_dimension(&data(), rdk_sim::Dimension::TheNether);
    let mut s = Sim::new(data(), rules);
    s.seed(3);
    put(&mut s, (0, 5, 0), "mud");
    put(&mut s, (0, 4, 0), "dripstone_block");
    put(&mut s, (0, 3, 0), "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
    s.run(100_000);
    assert_eq!(name(&s, (0, 5, 0)), "mud");
}

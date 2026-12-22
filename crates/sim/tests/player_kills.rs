//! Mobs a player kills: the experience they drop (`dropExperience`, `getExperienceReward`), the
//! loot only a player's kill gives (`killed_by_player`), and sculk catalysts taking the
//! experience of whatever dies near them. Expected values are worked out from the game's Java,
//! not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
use rdk_sim::world::Stack;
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

/// A sim with a stone floor from -40 to 40 at y 0, and a player at (35, 1, 35), out of reach of
/// the orbs at the origin.
fn sim() -> (Sim, u64) {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -40..=40 {
        for z in -40..=40 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    let p = sim.add_player([35.5, 1.0, 35.5], &PlayerOptions::default());
    (sim, p)
}

fn mob(sim: &mut Sim, id: &str, at: [f64; 3], age: Option<i32>) -> u64 {
    let opts = MobOptions { reason: None, no_ai: true, age, ..Default::default() };
    sim.summon_mob(id, at, &opts).expect("a mob")
}

/// The experience in the orbs lying about.
fn orbs(sim: &Sim) -> i32 {
    sim.entities()
        .iter()
        .filter(|e| e.alive)
        .map(|e| match &e.kind {
            EntityKind::ExperienceOrb { value, count, .. } => value * count,
            _ => 0,
        })
        .sum()
}

fn items(sim: &Sim, id: &str) -> u32 {
    sim.entities()
        .iter()
        .filter(|e| e.alive)
        .map(|e| match &e.kind {
            EntityKind::Item { stack, .. } if stack.item == id => stack.count,
            _ => 0,
        })
        .sum()
}

/// A zombie with nothing on is worth `Monster`'s 5, dropped only when a player killed it.
#[test]
fn a_zombie_drops_experience_only_for_a_player() {
    let (mut sim, p) = sim();
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], None);
    sim.damage_entity_by(z, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert_eq!(orbs(&sim), 5);
    let (mut sim, _) = self::sim();
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], None);
    sim.damage_entity(z, "minecraft:generic", 100.0);
    sim.run(1);
    assert_eq!(orbs(&sim), 0);
}

/// A baby zombie is worth `(int) (5 * 2.5)`; a baby cow nothing, an adult 1 to 3.
#[test]
fn babies_are_worth_more_or_nothing() {
    let (mut sim, p) = sim();
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], Some(-24000));
    sim.damage_entity_by(z, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert_eq!(orbs(&sim), 12);
    let (mut sim, p) = self::sim();
    let c = mob(&mut sim, "cow", [0.5, 1.0, 0.5], Some(-24000));
    sim.damage_entity_by(c, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert_eq!(orbs(&sim), 0);
    let (mut sim, p) = self::sim();
    let c = mob(&mut sim, "cow", [0.5, 1.0, 0.5], None);
    sim.damage_entity_by(c, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert!((1..=3).contains(&orbs(&sim)), "{}", orbs(&sim));
}

/// Blaze rods are in a pool under `killed_by_player`: twenty blazes killed by a player drop at
/// least one, twenty dying otherwise none.
#[test]
fn blaze_rods_drop_only_for_a_player() {
    let (mut sim, p) = sim();
    for n in 0..20 {
        let b = mob(&mut sim, "blaze", [n as f64 - 9.5, 1.0, 0.5], None);
        sim.damage_entity_by(b, "minecraft:player_attack", 100.0, p);
    }
    sim.run(1);
    assert!(items(&sim, "minecraft:blaze_rod") > 0);
    let (mut sim, _) = self::sim();
    for n in 0..20 {
        let b = mob(&mut sim, "blaze", [n as f64 - 9.5, 1.0, 0.5], None);
        sim.damage_entity(b, "minecraft:generic", 100.0);
    }
    sim.run(1);
    assert_eq!(items(&sim, "minecraft:blaze_rod"), 0);
}

fn catalyst(sim: &mut Sim, at: (i32, i32, i32)) {
    let s = sim.data().id_of(&BlockState::parse("sculk_catalyst[bloom=false]").unwrap()).unwrap();
    let pos = Pos::new(at.0, at.1, at.2);
    sim.put(pos, s);
    sim.load_block_entity(pos, from_snbt("{}").unwrap());
}

fn cursors(sim: &Sim, at: (i32, i32, i32)) -> Vec<i32> {
    match sim.block_entity(Pos::new(at.0, at.1, at.2)).and_then(|b| b.nbt.clone()) {
        Some(Nbt::Compound(m)) => match m.get("cursors") {
            Some(Nbt::List(l)) => l
                .iter()
                .filter_map(|c| match c {
                    Nbt::Compound(c) => match c.get("charge") {
                        Some(Nbt::Int(n)) => Some(*n),
                        _ => None,
                    },
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn bloom(sim: &Sim, at: (i32, i32, i32)) -> bool {
    sim.data().name(sim.get(Pos::new(at.0, at.1, at.2))).contains("bloom=true")
}

/// The nearest catalyst within 8 blocks takes a dying zombie's 5 as a charge, whoever killed it,
/// and blooms for 8 ticks; no orbs drop, and a farther catalyst finds nothing left to bloom for.
/// The same tick spends one of the charge on the stone under it.
#[test]
fn a_catalyst_takes_the_experience_of_what_dies_near() {
    let (mut sim, p) = sim();
    catalyst(&mut sim, (3, 0, 0));
    catalyst(&mut sim, (-6, 0, 0));
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], None);
    sim.damage_entity_by(z, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert_eq!(orbs(&sim), 0);
    assert_eq!(cursors(&sim, (3, 0, 0)), vec![4]);
    assert!(bloom(&sim, (3, 0, 0)));
    assert!(cursors(&sim, (-6, 0, 0)).is_empty());
    assert!(!bloom(&sim, (-6, 0, 0)));
    sim.run(8);
    assert!(!bloom(&sim, (3, 0, 0)));

    let (mut sim, _) = self::sim();
    catalyst(&mut sim, (3, 0, 0));
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], None);
    sim.damage_entity(z, "minecraft:generic", 100.0);
    sim.run(1);
    assert_eq!(cursors(&sim, (3, 0, 0)), vec![4]);
    assert!(bloom(&sim, (3, 0, 0)));
}

/// A catalyst 9 blocks off hears nothing, and the player's kill drops its orbs.
#[test]
fn a_far_catalyst_leaves_the_orbs() {
    let (mut sim, p) = sim();
    catalyst(&mut sim, (9, 0, 0));
    let z = mob(&mut sim, "zombie", [0.5, 1.0, 0.5], None);
    sim.damage_entity_by(z, "minecraft:player_attack", 100.0, p);
    sim.run(1);
    assert_eq!(orbs(&sim), 5);
    assert!(cursors(&sim, (9, 0, 0)).is_empty());
}

/// `entities/pig`: `furnace_smelt` when `this` is on fire, or when the direct attacker's weapon
/// has an enchantment in `#minecraft:smelts_loot`.
#[test]
fn burning_pigs_and_fire_aspect_drop_cooked_porkchops() {
    for (burning, weapon, cooked) in [
        (false, None, false),
        (true, None, true),
        (false, Some("{\"minecraft:enchantments\":{\"minecraft:fire_aspect\":1}}"), true),
        (false, Some("{\"minecraft:enchantments\":{\"minecraft:sharpness\":1}}"), false),
    ] {
        let (mut sim, _) = sim();
        let sword = weapon.map(|c| Stack { item: "minecraft:iron_sword".into(), count: 1, max: 1, components: Some(c.into()) });
        let p = sim.add_player([3.5, 1.0, 0.5], &PlayerOptions { main_hand: sword, ..Default::default() });
        let pig = mob(&mut sim, "pig", [0.5, 1.0, 0.5], None);
        if burning {
            sim.set_entity_fire(pig, 100);
        }
        sim.damage_entity_by(pig, "minecraft:player_attack", 100.0, p);
        let (raw, done) = (items(&sim, "minecraft:porkchop"), items(&sim, "minecraft:cooked_porkchop"));
        assert_eq!((raw == 0, done > 0), (cooked, cooked), "{burning} {weapon:?}: {raw} raw, {done} cooked");
        assert!(raw + done > 0);
        assert!(!sim.notes().iter().any(|n| n.what.contains("does not copy")), "{:?}", sim.notes());
    }
}

/// `entities/magma_cube`: a small one killed by a frog gives the froglight of its variant.
#[test]
fn a_frog_s_kill_gives_its_froglight() {
    let (mut sim, _) = sim();
    let frog = mob(&mut sim, "frog", [3.5, 1.0, 0.5], None);
    let cube = mob(&mut sim, "magma_cube", [0.5, 1.0, 0.5], None);
    sim.cube_set_size_by_id(cube, 1);
    sim.damage_entity_by(cube, "minecraft:mob_attack", 100.0, frog);
    assert_eq!(items(&sim, "minecraft:ochre_froglight"), 1);
}

/// `Monster.shouldDropLoot` asks only the game rule, so a baby zombie drops its loot (up to two
/// rotten flesh); any other baby drops nothing (`LivingEntity.shouldDropLoot`).
#[test]
fn baby_monsters_drop_loot_and_other_babies_do_not() {
    for (id, item, drops) in [("zombie", "minecraft:rotten_flesh", true), ("pig", "minecraft:porkchop", false)] {
        let (mut sim, _) = sim();
        for n in 0..20 {
            let m = mob(&mut sim, id, [n as f64 * 1.5 - 15.0, 1.0, 0.5], Some(-24000));
            assert!(sim.living_by_id(m).unwrap().is_baby());
            sim.damage_entity(m, "minecraft:generic", 100.0);
        }
        assert_eq!(items(&sim, item) > 0, drops, "{id}");
    }
}

/// `LivingEntity.createWitherRose`: what a wither killed leaves a rose, planted when mobs may
/// grief and it can stand there, else as an item. Another killer leaves none.
#[test]
fn a_wither_s_kill_leaves_a_wither_rose() {
    for (killer, ground, griefing, planted, dropped) in [
        ("wither", "dirt", true, true, 0),
        ("wither", "dirt", false, false, 1),
        ("wither", "stone", true, false, 1),
        ("zombie", "dirt", true, false, 0),
    ] {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut d = GameData::from_json(&std::fs::read_to_string(path).expect("game data")).expect("game data");
        d.settings.game_rules.insert("mob_griefing".into(), griefing.to_string());
        let d = Arc::new(d);
        let mut rules = Rules::detect(&d);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(d.clone(), rules);
        sim.seed(1);
        sim.put(Pos::new(0, 0, 0), d.id_of(&BlockState::parse(ground).unwrap()).unwrap());
        let k = mob(&mut sim, killer, [8.5, 1.0, 0.5], None);
        let pig = mob(&mut sim, "pig", [0.5, 1.0, 0.5], None);
        assert!(sim.damage_entity_by(pig, "minecraft:mob_attack", 100.0, k));
        let case = format!("{killer} {ground} {griefing}");
        assert_eq!(d.name(sim.get(Pos::new(0, 1, 0))) == "wither_rose", planted, "{case}");
        assert_eq!(items(&sim, "minecraft:wither_rose"), dropped, "{case}");
    }
}

/// `LivingEntity.die` stops the use of an item: a skeleton killed with its bow drawn lets go.
#[test]
fn a_dying_mob_stops_using_its_item() {
    let (mut sim, _) = sim();
    let s = mob(&mut sim, "skeleton", [0.5, 1.0, 0.5], None);
    let bow = Stack { item: "minecraft:bow".into(), count: 1, max: 1, components: None };
    let i = sim.entity_index(s).unwrap();
    sim.living_by_id_mut(s).unwrap().equipment[Slot::MainHand as usize] = Some(bow);
    sim.mob_start_using_item(i, Slot::MainHand);
    assert!(sim.mob_is_using_item(i));
    sim.damage_entity(s, "minecraft:generic", 100.0);
    assert!(!sim.mob_is_using_item(i));
}

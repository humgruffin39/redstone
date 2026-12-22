//! `SpawnGroupData`: what one mob of a natural group hands to the next. Expected draws and
//! outcomes are worked out from the game's Java (named in each test).

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::group::{GroupData, GroupKind};
use rdk_sim::{LegacyRandom, MobOptions, Rules, Sim, SpawnReason};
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

fn sim(seed: i64) -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -4..=4 {
        for z in -4..=4 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim.seed_level_random(seed);
    sim
}

/// Makes `n` mobs of type `id` one after the other as `NaturalSpawner` does: created without
/// draws from the level's generator, then finalized with the data of the one before.
fn group(sim: &mut Sim, id: &str, n: usize) -> (Vec<u64>, Option<GroupData>) {
    let mut data = None;
    let mut out = Vec::new();
    for _ in 0..n {
        let uid = sim.summon_mob(id, [0.5, 1.0, 0.5], &MobOptions { reason: None, ..Default::default() }).expect("a mob");
        let i = sim.entity_index(uid).unwrap();
        data = sim.finalize_in_group(i, SpawnReason::Natural, data);
        out.push(uid);
    }
    (out, data)
}

fn mob_finalize(r: &mut LegacyRandom) {
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
}

fn babies(sim: &Sim, uids: &[u64]) -> Vec<bool> {
    uids.iter().map(|&u| sim.living_by_id(u).unwrap().is_baby()).collect()
}

/// `AgeableMob.finalizeSpawn`: the first draws nothing for a baby; each later one is a baby when
/// `nextFloat() <= 0.05`, before `Mob`'s draws. A squid makes `AgeableMobGroupData(0.05F)`.
#[test]
fn later_mobs_of_a_group_may_be_babies() {
    let mut seen = [false; 2];
    for seed in 0..40 {
        let mut s = sim(seed);
        let mut r = s.level_random();
        let (uids, data) = group(&mut s, "squid", 3);
        let mut want = vec![false];
        mob_finalize(&mut r);
        for _ in 0..2 {
            want.push(r.next_float() <= 0.05);
            mob_finalize(&mut r);
        }
        assert_eq!(babies(&s, &uids), want, "seed {seed}");
        assert_eq!(s.level_random().next_long(), r.next_long());
        assert_eq!(data.unwrap().size, 3);
        seen[want.contains(&true) as usize] = true;
    }
    assert_eq!(seen, [true, true]);
}

/// `PolarBear` and `Ocelot` make `AgeableMobGroupData(1.0F)`: all but the first are babies.
#[test]
fn a_polar_bear_comes_with_cubs() {
    for id in ["polar_bear", "ocelot"] {
        let mut s = sim(5);
        let mut r = s.level_random();
        let (uids, _) = group(&mut s, id, 3);
        assert_eq!(babies(&s, &uids), [false, true, true], "{id}");
        mob_finalize(&mut r);
        for _ in 0..2 {
            r.next_float();
            mob_finalize(&mut r);
        }
        assert_eq!(s.level_random().next_long(), r.next_long(), "{id}");
    }
}

/// `Rabbit.finalizeSpawn`: every rabbit draws a variant, but the group's first decides, and
/// `RabbitGroupData(1.0F)` makes the rest babies.
#[test]
fn rabbits_of_a_group_share_a_variant() {
    for seed in 0..12 {
        let mut s = sim(seed);
        let mut r = s.level_random();
        let (uids, _) = group(&mut s, "rabbit", 3);
        let v = s.rabbit_variant(uids[0]);
        assert!(uids.iter().all(|&u| s.rabbit_variant(u) == v));
        assert_eq!(babies(&s, &uids), [false, true, true]);
        for k in 0..3 {
            r.next_int(100);
            if k > 0 {
                r.next_float();
            }
            mob_finalize(&mut r);
        }
        assert_eq!(s.level_random().next_long(), r.next_long());
    }
}

/// `Horse.finalizeSpawn`: the first draws the colour, each draws its markings.
#[test]
fn horses_of_a_herd_share_a_colour() {
    let mut s = sim(3);
    let mut r = s.level_random();
    let colour = r.next_int(7);
    let (_, data) = group(&mut s, "horse", 4);
    assert_eq!(data.unwrap().kind, GroupKind::Horse(colour));
    assert_eq!(data.unwrap().size, 4);
    assert_eq!(data.unwrap().baby_chance, Some(0.05));
}

/// `Axolotl.finalizeSpawn`: two variants for the group, one drawn between them for each axolotl;
/// from the third on they are babies (`getGroupSize() >= 2`), with no draw for it.
#[test]
fn axolotls_past_the_second_are_babies() {
    let mut s = sim(9);
    let mut r = s.level_random();
    let (uids, _) = group(&mut s, "axolotl", 4);
    assert_eq!(babies(&s, &uids), [false, false, true, true]);
    // `getCommonSpawnVariant`: four common variants.
    r.next_int(4);
    r.next_int(4);
    for _ in 0..4 {
        r.next_int(2);
        mob_finalize(&mut r);
    }
    assert_eq!(s.level_random().next_long(), r.next_long());
}

/// `Fox.finalizeSpawn`: `FoxGroupData(false)`: from the third on they are kits.
#[test]
fn foxes_past_the_second_are_kits() {
    let mut s = sim(2);
    let (uids, _) = group(&mut s, "fox", 3);
    assert_eq!(babies(&s, &uids), [false, false, true]);
}

/// `Wolf.finalizeSpawn`: only the first of a pack selects a variant.
#[test]
fn a_wolf_pack_selects_its_variant_once() {
    let mut s = sim(4);
    let (_, data) = group(&mut s, "wolf", 2);
    let data = data.unwrap();
    assert_eq!((data.kind, data.size, data.baby_chance), (GroupKind::Wolf("minecraft:pale"), 2, None));
}

/// `AbstractSchoolingFish.finalizeSpawn`: the first leads and the rest follow it.
#[test]
fn a_school_follows_its_first_fish() {
    let mut s = sim(1);
    let (uids, data) = group(&mut s, "cod", 4);
    assert_eq!(data.unwrap().kind, GroupKind::School(uids[0]));
    assert_eq!(s.mob_by_id(uids[0]).unwrap().school_leader, None);
    assert_eq!(s.mob_by_id(uids[0]).unwrap().school_size, 4);
    for &u in &uids[1..] {
        assert_eq!(s.mob_by_id(u).unwrap().school_leader, Some(uids[0]));
    }
}

/// `TropicalFish.finalizeSpawn`: nine in ten first fish give the school their common variant,
/// which the rest take without a draw.
#[test]
fn tropical_fish_of_a_school_look_alike() {
    let mut seen = [false; 2];
    for seed in 0..40 {
        let mut s = sim(seed);
        let mut r = s.level_random();
        mob_finalize(&mut r);
        let common = (r.next_float() as f64) < 0.9;
        let (uids, data) = group(&mut s, "tropical_fish", 3);
        let first = s.fish_ext(uids[0]).unwrap().tropical_variant;
        assert_eq!(s.fish_ext(uids[0]).unwrap().is_school, common);
        seen[common as usize] = true;
        if common {
            assert_eq!(data.unwrap().kind, GroupKind::TropicalFish(uids[0], first));
            assert!(uids.iter().all(|&u| s.fish_ext(u).unwrap().tropical_variant == first));
            r.next_int(22);
            mob_finalize(&mut r);
            mob_finalize(&mut r);
            assert_eq!(s.level_random().next_long(), r.next_long());
        }
    }
    assert_eq!(seen, [true, true]);
}

/// `Zombie.finalizeSpawn`: `ZombieGroupData` is drawn once, so a group is all babies or none.
#[test]
fn zombies_of_a_group_are_all_babies_or_none() {
    let mut seen = [false; 2];
    for seed in 0..80 {
        let mut s = sim(seed);
        let (uids, _) = group(&mut s, "zombie", 3);
        let b = babies(&s, &uids);
        assert!(b.iter().all(|&x| x == b[0]), "seed {seed}: {b:?}");
        seen[b[0] as usize] = true;
    }
    assert_eq!(seen, [true, true]);
}

/// Outside a group nothing is shared: each mob starts anew, as with a null `SpawnGroupData`.
#[test]
fn single_spawns_share_nothing() {
    let mut s = sim(5);
    for _ in 0..3 {
        let uid = s.summon_mob("polar_bear", [0.5, 1.0, 0.5], &MobOptions::default()).unwrap();
        assert!(!s.living_by_id(uid).unwrap().is_baby());
    }
}

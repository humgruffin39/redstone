//! The End's dragon fight. Expected values are worked out from `EnderDragonFight`,
//! `DragonRespawnStage` and the features they place.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::dragon_fight::RespawnStage;
use rdk_sim::mob::kinds::DragonPhase;
use rdk_sim::world::Stack;
use rdk_sim::{Dimension, EntityKind, LegacyRandom, PlayerOptions, Rules, Sim};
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

const SEED: u64 = 7;

/// End stone from -10 to 10 at y 60, and a creative player on it.
fn end() -> (Sim, u64) {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    rules.set_dimension(&data, Dimension::TheEnd);
    let mut sim = Sim::new(data, rules);
    sim.seed(SEED);
    let stone = sim.data().id_of(&BlockState::parse("end_stone").unwrap()).unwrap();
    for x in -10..=10 {
        for z in -10..=10 {
            sim.put(Pos::new(x, 60, z), stone);
        }
    }
    let player = sim.add_player([8.5, 61.0, 8.5], &PlayerOptions { creative: true, ..Default::default() });
    (sim, player)
}

fn name(sim: &Sim, x: i32, y: i32, z: i32) -> String {
    let name = sim.data().name(sim.get(Pos::new(x, y, z))).to_string();
    name.split('[').next().unwrap().trim_start_matches("minecraft:").to_string()
}

fn dragons(sim: &Sim) -> Vec<u64> {
    let is = |e: &&rdk_sim::Entity| e.alive && sim.living_by_id(e.uid).is_some_and(|l| l.id == "minecraft:ender_dragon");
    sim.entities().iter().filter(is).map(|e| e.uid).collect()
}

/// The crystals: their ids, places, beams, and whether they are invulnerable.
fn crystals(sim: &Sim) -> Vec<(u64, [f64; 3], Option<Pos>, bool)> {
    let of = |e: &rdk_sim::Entity| match e.kind {
        EntityKind::EndCrystal { beam_target, invulnerable, .. } if e.alive => Some((e.uid, e.pos, beam_target, invulnerable)),
        _ => None,
    };
    sim.entities().iter().filter_map(of).collect()
}

/// `EndPodiumFeature` at `y`: a pillar of bedrock with torches, a rim, and the portal in it.
fn podium(sim: &Sim, y: i32, open: bool) {
    let inside = if open { "end_portal" } else { "air" };
    for h in 0..4 {
        assert_eq!(name(sim, 0, y + h, 0), "bedrock");
    }
    assert_eq!(name(sim, 1, y + 2, 0), "wall_torch");
    for (x, z) in [(1, 0), (2, 1), (-1, -2), (0, 2)] {
        assert_eq!(name(sim, x, y, z), inside, "{x} {z}");
        assert_eq!(name(sim, x, y - 1, z), "bedrock");
    }
    for (x, z) in [(3, 0), (2, 2), (-3, 1), (0, -3)] {
        assert_eq!(name(sim, x, y, z), "bedrock", "{x} {z}");
        assert_eq!(name(sim, x, y - 1, z), "end_stone");
    }
    assert_ne!(name(sim, 3, y, 3), "bedrock");
}

/// `Util.shuffle` of 0 to `n` with a generator of `seed`.
fn shuffled(n: i32, seed: i64) -> Vec<i32> {
    let mut r = LegacyRandom::new(seed);
    let mut v: Vec<i32> = (0..n).collect();
    for i in (2..=n).rev() {
        v.swap(i as usize - 1, r.next_int(i) as usize);
    }
    v
}

/// `scanState` and `findOrCreateDragon`: a new End gets a shut portal on the ground of the
/// middle and a dragon 128 up, once a player is within 192 blocks of there; `setDragonKilled`
/// opens the portal, puts the egg on it, and makes the last of the shuffled gateways; and the
/// first dragon gives 12000 experience.
#[test]
fn the_first_dragon_comes_and_dies() {
    let (mut s, _) = end();
    assert!(s.dragon_fight().unwrap().previously_killed, "an End starts as one long won");
    s.begin_dragon_fight();
    s.run(1);
    podium(&s, 60, false);
    let [dragon] = dragons(&s)[..] else { panic!("no dragon") };
    assert_eq!(s.dragon_phase(dragon), Some(DragonPhase::HoldingPattern));
    let y = s.entities().iter().find(|e| e.uid == dragon).unwrap().pos[1];
    assert!((y - 128.0).abs() < 3.0, "{y}");
    let f = s.dragon_fight().unwrap();
    assert_eq!((f.exit_portal, f.dragon, f.dragon_killed), (Some(Pos::new(0, 60, 0)), Some(dragon), false));
    assert_eq!(f.gateways, shuffled(20, SEED as i64));

    s.living_by_id_mut(dragon).unwrap().health = 0.0;
    s.run(199);
    podium(&s, 60, false);
    s.run(1);
    assert!(dragons(&s).is_empty());
    podium(&s, 60, true);
    assert_eq!(name(&s, 0, 64, 0), "dragon_egg");
    let xp = |e: &rdk_sim::Entity| match e.kind {
        EntityKind::ExperienceOrb { value, count, .. } => value * count,
        _ => 0,
    };
    // Far over the player, who takes none of it yet.
    assert_eq!(s.entities().iter().filter(|e| e.alive).map(xp).sum::<i32>(), 12000);
    let angle = 2.0 * (-std::f64::consts::PI + std::f64::consts::PI / 20.0 * *shuffled(20, SEED as i64).last().unwrap() as f64);
    let (x, z) = ((96.0 * angle.cos()).floor() as i32, (96.0 * angle.sin()).floor() as i32);
    assert_eq!(name(&s, x, 75, z), "end_gateway");
    for (dx, dy, dz) in [(0, 2, 0), (0, -2, 0), (1, 1, 0), (0, -1, 1), (0, 1, 0)] {
        assert_eq!(name(&s, x + dx, 75 + dy, z + dz), "bedrock");
    }
    assert_eq!(name(&s, x + 1, 75, z), "air");
    let f = s.dragon_fight().unwrap();
    assert!(f.dragon_killed && f.previously_killed && f.gateways.len() == 19);
}

/// `updatePlayers`: nothing happens with every player over 192 blocks from 0 128 0.
#[test]
fn no_dragon_comes_without_a_player_near() {
    let (mut s, _) = end();
    let data = data();
    let mut far = Sim::new(data.clone(), {
        let mut r = Rules::detect(&data);
        r.set_dimension(&data, Dimension::TheEnd);
        r
    });
    far.begin_dragon_fight();
    far.add_player([200.5, 61.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    far.run(30);
    assert!(dragons(&far).is_empty() && far.dragon_fight().unwrap().needs_state_scanning);
    // And none at all in an End already won.
    s.run(30);
    assert!(dragons(&s).is_empty());
    assert_eq!(name(&s, 0, 61, 0), "air");
    let data = self::data();
    assert!(Sim::new(data.clone(), Rules::detect(&data)).dragon_fight().is_none());
}

/// `EndSpikeFeature`: ten pillars 42 from the middle, each of its own size from 0 to 9, which
/// makes it `2 + size / 3` wide and `76 + size * 3` high, sizes 1 and 2 being caged.
#[test]
fn pillars_stand_in_a_ring() {
    let (mut s, _) = end();
    let spikes = s.end_spikes();
    let at: Vec<(i32, i32)> = spikes.iter().map(|p| (p.x, p.z)).collect();
    let ring = [(42, 0), (33, 24), (12, 39), (-13, 39), (-34, 24), (-42, -1), (-34, -25), (-13, -40), (12, -40), (33, -25)];
    assert_eq!(at, ring);
    let key = LegacyRandom::new(SEED as i64).next_long() & 65535;
    let sizes = shuffled(10, key);
    for (p, size) in spikes.iter().zip(&sizes) {
        assert_eq!((p.radius, p.height, p.guarded), (2 + size / 3, 76 + size * 3, [1, 2].contains(size)));
    }
    s.place_end_spikes();
    assert_eq!(crystals(&s).len(), 10);
    for p in &spikes {
        assert_eq!(name(&s, p.x + p.radius, p.height - 1, p.z), "obsidian");
        assert_eq!(name(&s, p.x + p.radius, p.height - 1, p.z + p.radius), "air");
        assert_eq!(name(&s, p.x, p.height, p.z), "bedrock");
        assert_eq!(name(&s, p.x, p.height + 1, p.z), "fire");
        assert_eq!(name(&s, p.x + 2, p.height + 1, p.z) == "iron_bars", p.guarded);
        assert_eq!(name(&s, p.x, p.height + 3, p.z) == "iron_bars", p.guarded);
    }
}

fn place_crystal(s: &mut Sim, x: i32, z: i32) {
    let stack = Stack { item: "minecraft:end_crystal".into(), count: 1, max: 64, components: None };
    assert!(s.use_item_on(Pos::new(x, 60, z), &stack, Dir::Up, [x as f64 + 0.5, 61.0, z as f64 + 0.5], Dir::North));
}

/// The End of a dead dragon with its portal at y 60 and crystals on all sides of it.
fn respawning() -> Sim {
    let (mut s, _) = end();
    // `tryRespawn` makes the portal at the first crystal if there is none.
    for (n, (x, z)) in [(0, -3), (3, 0), (0, 3), (-3, 0)].into_iter().enumerate() {
        if n == 0 {
            s.put(Pos::new(0, 60, -3), s.data().id_of(&BlockState::parse("bedrock").unwrap()).unwrap());
        }
        assert_eq!(s.dragon_fight().unwrap().respawn_stage, None);
        place_crystal(&mut s, x, z);
        assert_eq!(crystals(&s).len(), n + 1);
        podium(&s, 60, n < 3);
    }
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, Some(RespawnStage::Start));
    s
}

/// `DragonRespawnStage`: one tick, 101, 401 (40 a pillar) and 101 of them, then the dragon.
#[test]
fn four_crystals_bring_the_dragon_back() {
    let mut s = respawning();
    s.run(1);
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, Some(RespawnStage::PreparingToSummonPillars));
    assert!(crystals(&s).iter().all(|c| c.2 == Some(Pos::new(0, 128, 0))));
    s.run(100);
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, Some(RespawnStage::PreparingToSummonPillars));
    s.run(1);
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, Some(RespawnStage::SummoningPillars));
    let spikes = s.end_spikes();
    s.run(1);
    let first = spikes[0];
    assert!(crystals(&s).iter().all(|c| c.2 == Some(Pos::new(first.x, first.height + 1, first.z))));
    s.run(38);
    assert_eq!((crystals(&s).len(), name(&s, first.x, 70, first.z)), (4, "air".into()));
    s.run(1);
    assert_eq!((crystals(&s).len(), name(&s, first.x, 70, first.z)), (5, "obsidian".into()));
    // Nothing breaks the crystal of a pillar yet.
    let new = crystals(&s).iter().find(|c| c.3).copied().expect("an invulnerable crystal");
    assert_eq!(new.2, Some(Pos::new(0, 128, 0)));
    assert!(!s.damage_entity(new.0, "minecraft:magic", 1.0));
    s.run(361);
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, Some(RespawnStage::SummoningDragon));
    assert_eq!(crystals(&s).len(), 14);
    s.run(100);
    assert!(dragons(&s).is_empty());
    s.run(1);
    assert_eq!(dragons(&s).len(), 1);
    let left = crystals(&s);
    assert_eq!(left.len(), 10, "the four explode");
    assert!(left.iter().all(|c| c.2.is_none() && !c.3));
    let f = s.dragon_fight().unwrap();
    assert!(!f.dragon_killed && f.previously_killed && f.respawn_stage.is_none());
    podium(&s, 60, false);
}

/// `onCrystalDestroyed` with one of the four: `abortRespawnSequence`.
#[test]
fn breaking_one_of_the_four_stops_the_respawn() {
    let mut s = respawning();
    s.run(20);
    let one = crystals(&s)[0].0;
    // Fireworks do not make it explode, which would take the rest along.
    assert!(s.damage_entity(one, "minecraft:fireworks", 1.0));
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, None);
    podium(&s, 60, true);
    s.run(700);
    assert!(dragons(&s).is_empty());
}

/// `aliveCrystals`: counted every 100 ticks, and with any left the dragon flies round the outer
/// ring (60 blocks out) as well; a crystal it is healed by hurts it for 10 when it goes
/// (`EnderDragon.onCrystalDestroyed`), which the fight tells it.
#[test]
fn crystals_keep_the_dragon_far_out_and_hurt_it_when_they_go() {
    let (mut s, _) = end();
    s.place_end_spikes();
    s.begin_dragon_fight();
    s.run(1);
    let dragon = dragons(&s)[0];
    s.run(100);
    assert_eq!(s.dragon_fight().unwrap().alive_crystals, 10);
    let mut far = false;
    let mut healing = None;
    for _ in 0..2400 {
        s.run(1);
        if s.dragon_phase(dragon) == Some(DragonPhase::HoldingPattern)
            && let Some(t) = s.dragon_fly_target(dragon)
        {
            far |= ((t[0] * t[0] + t[2] * t[2]).sqrt() - 60.0).abs() < 1.5;
        }
        healing = s.dragon_nearest_crystal(dragon);
        if far && healing.is_some() {
            break;
        }
    }
    assert!(far, "it never flew the outer ring");
    let crystal = healing.expect("a crystal in reach");
    let before = s.living_by_id(dragon).unwrap().health;
    assert!(s.damage_entity(crystal, "minecraft:fireworks", 1.0));
    assert_eq!(s.living_by_id(dragon).unwrap().health, before - 10.0);
    assert_eq!(s.dragon_fight().unwrap().alive_crystals, 9);
}

/// `EndCrystal.tick`: where there is a dragon fight a crystal keeps a fire in its block.
#[test]
fn a_crystal_burns_in_the_end_alone() {
    let (mut s, _) = end();
    s.summon_end_crystal([0.5, 61.0, 0.5]);
    s.run(1);
    assert_eq!(name(&s, 0, 61, 0), "fire");
    let data = data();
    let mut s = Sim::new(data.clone(), Rules::detect(&data));
    s.put(Pos::new(0, 60, 0), data.id_of(&BlockState::parse("stone").unwrap()).unwrap());
    s.summon_end_crystal([0.5, 61.0, 0.5]);
    s.run(1);
    assert_eq!(name(&s, 0, 61, 0), "air");
}

/// `EndCrystal.kill` tells the fight: killing one of the four stops the respawn.
#[test]
fn a_killed_crystal_stops_the_respawn() {
    let mut s = respawning();
    s.run(20);
    assert!(s.run_command(Pos::new(0, 61, 0), "kill @e[type=end_crystal,limit=1]").is_empty());
    assert_eq!(crystals(&s).len(), 3);
    assert_eq!(s.dragon_fight().unwrap().respawn_stage, None);
    podium(&s, 60, true);
}

/// `EnderDragon.kill` ends the fight at once (`setDragonKilled`).
#[test]
fn a_killed_dragon_opens_the_portal() {
    let (mut s, _) = end();
    s.begin_dragon_fight();
    s.run(1);
    assert_eq!(dragons(&s).len(), 1);
    assert!(s.run_command(Pos::new(0, 61, 0), "kill @e[type=ender_dragon]").is_empty());
    assert!(dragons(&s).is_empty());
    podium(&s, 60, true);
    assert_eq!(name(&s, 0, 64, 0), "dragon_egg");
    let f = s.dragon_fight().unwrap();
    assert!(f.dragon_killed && f.previously_killed);
    s.run(1300);
    assert!(dragons(&s).is_empty());
}

//! The conduit: when its frame makes it work, whom it gives its power and what it attacks.
//! Expected values are read from `ConduitBlockEntity`.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim};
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

/// The conduit, in the middle of a tank.
const AT: Pos = Pos::new(0, 10, 0);

fn put(sim: &mut Sim, at: Pos, text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at, s);
}

/// The places of the three rings of the frame.
fn frame() -> Vec<Pos> {
    let mut out = Vec::new();
    for a in -2..=2i32 {
        for b in -2..=2i32 {
            if a.abs().max(b.abs()) == 2 {
                for (x, y, z) in [(0, a, b), (a, 0, b), (a, b, 0)] {
                    let p = Pos::new(AT.x + x, AT.y + y, AT.z + z);
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

/// A tank of water 11 blocks wide with a conduit in it and `n` blocks of its frame.
fn sim(n: usize) -> Sim {
    let mut sim = Sim::new(data(), Rules::detect(&data()));
    sim.seed(3);
    for x in -6..=6i32 {
        for y in -6..=6i32 {
            for z in -6..=6i32 {
                let wall = x.abs().max(y.abs()).max(z.abs()) == 6;
                put(&mut sim, Pos::new(x, 10 + y, z), if wall { "glass" } else { "water" });
            }
        }
    }
    put(&mut sim, AT, "conduit[waterlogged=true]");
    for p in frame().into_iter().take(n) {
        put(&mut sim, p, "prismarine");
    }
    sim
}

fn zombie(sim: &mut Sim, id: &str, at: [f64; 3]) -> u64 {
    sim.summon_mob(id, at, &MobOptions { no_ai: true, ..Default::default() }).expect("a mob")
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).map_or(0.0, |l| l.health)
}

/// `updateShape`: 16 of the 42 blocks of the frame make it work, and all the water about it.
#[test]
fn a_conduit_works_with_sixteen_blocks_of_its_frame() {
    assert_eq!(frame().len(), 42);
    for (n, dry, works) in [(15, false, false), (16, false, true), (42, false, true), (42, true, false)] {
        let mut s = sim(n);
        if dry {
            put(&mut s, Pos::new(1, 11, 1), "glass");
        }
        s.run(41);
        assert_eq!(s.conduit_active(AT), works, "{n} {dry}");
    }
}

/// `applyEffects`: 13 seconds of conduit power, for players in water within 16 blocks for each
/// seven of the frame. A player who stands dry has none.
#[test]
fn a_conduit_gives_its_power_to_players_in_water_within_its_range() {
    let still = PlayerOptions { creative: true, flying: true, ..Default::default() };
    // Sixteen blocks reach 32 blocks; the pools are 31 and 32 blocks off.
    let mut s = sim(16);
    for x in [31, 32] {
        put(&mut s, Pos::new(x, 10, 0), "water");
        put(&mut s, Pos::new(x, 11, 0), "water");
    }
    let [near, far, dry] = [[31.5, 10.0, 0.5], [32.5, 10.0, 0.5], [12.5, 10.0, 0.5]].map(|at| s.add_player(at, &still));
    s.run(41);
    let power = |uid: u64| s.living_by_id(uid).unwrap().has_effect("minecraft:conduit_power");
    assert_eq!([near, far, dry].map(power), [true, false, false]);
}

/// `updateAndAttackTarget`: with its whole frame it takes 4 health every two seconds from one
/// hostile mob in water within 8 blocks, and saves which.
#[test]
fn a_whole_conduit_attacks_a_hostile_mob_in_water() {
    for (n, id, falls) in [(42, "minecraft:drowned", true), (41, "minecraft:drowned", false), (42, "minecraft:cod", false)] {
        let mut s = sim(n);
        let mob = zombie(&mut s, id, [4.5, 12.0, 4.5]);
        let full = health(&s, mob);
        s.run(41);
        let after = health(&s, mob);
        assert_eq!(full - after, if falls { 4.0 } else { 0.0 }, "{n} {id}");
        let saved = match s.block_entity(AT).and_then(|b| b.nbt.clone()) {
            Some(Nbt::Compound(m)) => m.contains_key("Target"),
            _ => false,
        };
        assert_eq!(saved, falls, "{n} {id}");
        s.run(40);
        assert_eq!(full - health(&s, mob), if falls { 8.0 } else { 0.0 }, "{n} {id}");
    }
}

/// `updateDestroyTarget`: a target that is not there leaves none, and only the next time is
/// another looked for.
#[test]
fn a_conduit_that_loses_its_target_waits_a_turn() {
    let mut s = sim(42);
    s.load_block_entity(AT, from_snbt("{Target:[I;1,2,3,4]}").unwrap());
    let mob = zombie(&mut s, "minecraft:drowned", [4.5, 12.0, 4.5]);
    let full = health(&s, mob);
    s.run(41);
    assert_eq!(health(&s, mob), full);
    s.run(40);
    assert_eq!(health(&s, mob), full - 4.0);
}

/// `selectNewTarget` looks through a box reaching 8 blocks each way, `updateDestroyTarget` keeps
/// what is within 8 blocks of the conduit: a mob in the corner is hurt every other time.
#[test]
fn a_conduit_loses_a_target_in_the_corner_of_its_box() {
    let mut s = sim(42);
    put(&mut s, Pos::new(7, 17, 7), "water");
    let mob = zombie(&mut s, "minecraft:drowned", [7.5, 17.0, 7.5]);
    let full = health(&s, mob);
    s.run(1);
    for lost in [4.0, 4.0, 8.0, 8.0] {
        s.run(40);
        assert_eq!(full - health(&s, mob), lost);
    }
}

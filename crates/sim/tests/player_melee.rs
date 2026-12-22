//! A player's mace smash, spear thrust and spear charge, and the fireballs it turns back
//! (`MaceItem`, `PiercingWeapon`, `KineticWeapon`, `Player.deflectProjectile`). Expected values
//! are worked out from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim, Slot, UseResult};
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

/// A sim with a stone floor from -16 to 16 at y 0.
fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -16..=16 {
        for z in -16..=16 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim
}

fn still(sim: &mut Sim, id: &str, at: [f64; 3]) -> u64 {
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    sim.summon_mob(id, at, &opts).expect("a mob")
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the entity").health
}

fn holding(sim: &mut Sim, at: [f64; 3], item: &str) -> u64 {
    let st = Stack { item: format!("minecraft:{item}"), count: 1, max: 1, components: None };
    sim.add_player(at, &PlayerOptions { main_hand: Some(st), ..Default::default() })
}

fn entity(sim: &Sim, uid: u64) -> &rdk_sim::Entity {
    sim.entities().iter().find(|e| e.uid == uid).expect("the entity")
}

/// The client of `p` falls until `done`, each tick faster (`travel`: 0.08 down, then 0.98), and
/// lands on y `floor`. Returns the last step.
fn fall(sim: &mut Sim, p: u64, floor: f64, done: impl Fn(&Sim) -> bool) -> f64 {
    let mut v = 0.0f64;
    let mut last = 0.0;
    while !done(sim) {
        let at = entity(sim, p).pos;
        v = (v - 0.08) * 0.98f32 as f64;
        let y = (at[1] + v).max(floor);
        assert!(sim.walk_player(p, [at[0], y, at[2]], y == floor));
        last = at[1] - y;
        sim.run(1);
        assert!(y > floor || done(sim), "it lands first");
    }
    last
}

fn wear(sim: &Sim, p: u64) -> i32 {
    damage_value(sim.living_by_id(p).unwrap().item(Slot::MainHand).unwrap())
}

fn block(sim: &mut Sim, at: Pos, name: &str) {
    let s = sim.data().id_of(&BlockState::parse(name).unwrap()).unwrap();
    sim.put(at, s);
}

/// A smash adds 4 a block for 3 blocks and 2 for 5 more, all half as much again for the critical
/// hit; it ends the fall, and throws what is within 3.5 blocks of the target, twice as hard
/// after a fall of more than 5.
#[test]
fn a_mace_smashes_by_the_fall() {
    let mut sim = sim();
    block(&mut sim, Pos::new(0, 9, 0), "stone");
    let p = holding(&mut sim, [0.5, 10.0, 0.5], "mace");
    let golem = still(&mut sim, "iron_golem", [2.5, 1.0, 0.5]);
    let near = still(&mut sim, "cow", [4.5, 1.0, 0.5]);
    let far = still(&mut sim, "cow", [6.5, 1.0, 0.5]);
    sim.run(40);
    block(&mut sim, Pos::new(0, 9, 0), "air");
    fall(&mut sim, p, 1.0, |sim| entity(sim, p).fall_distance >= 6.0);
    let fallen = entity(&sim, p).fall_distance;
    assert!(fallen < 8.0);
    assert!(sim.player_attack(p, golem));
    // The hand's 1 and the mace's 5.
    let expected = (6.0f32 + (12.0 + 2.0 * (fallen - 3.0)) as f32) * 1.5;
    assert_eq!(health(&sim, golem), 100.0 - expected);
    let e = entity(&sim, p);
    assert_eq!((e.fall_distance, e.vel[1]), (0.0, 0.01f32 as f64));
    // 2 blocks away: (3.5 - 2) * 0.7 * 2.
    let v = entity(&sim, near).vel;
    assert!((v[0] - 1.5 * 0.7f32 as f64 * 2.0).abs() < 1.0e-9, "{v:?}");
    assert_eq!(v[1], 0.7f32 as f64);
    assert_eq!(entity(&sim, far).vel, [0.0; 3]);
    assert_eq!(wear(&sim, p), 1);
    // The rest of the fall is less than 3 blocks from where it hit.
    fall(&mut sim, p, 1.0, |sim| entity(sim, p).pos[1] == 1.0);
    assert_eq!(health(&sim, p), 20.0);
}

/// `MaceItem.canSmashAttack` asks for more than 1.5 blocks.
#[test]
fn a_mace_on_the_ground_does_not_smash() {
    let mut sim = sim();
    let p = holding(&mut sim, [0.5, 1.0, 0.5], "mace");
    let golem = still(&mut sim, "iron_golem", [2.5, 1.0, 0.5]);
    let near = still(&mut sim, "cow", [4.5, 1.0, 0.5]);
    sim.run(40);
    assert!(sim.player_attack(p, golem));
    assert_eq!(health(&sim, golem), 94.0);
    assert_eq!(entity(&sim, near).vel, [0.0; 3]);
}

/// `MaceItem.canSmashAttack` leaves out a glider, whose fall still makes the hit a critical one.
#[test]
fn a_gliding_player_does_not_smash() {
    let mut sim = sim();
    block(&mut sim, Pos::new(0, 9, 0), "stone");
    let p = holding(&mut sim, [0.5, 10.0, 0.5], "mace");
    let golem = still(&mut sim, "iron_golem", [2.5, 1.0, 0.5]);
    sim.run(40);
    block(&mut sim, Pos::new(0, 9, 0), "air");
    let elytra = sim.held("elytra");
    sim.living_by_id_mut(p).unwrap().equipment[Slot::Chest as usize] = Some(elytra);
    assert!(sim.walk_player(p, [0.5, 9.0, 0.5], false));
    assert!(sim.player_start_gliding(p));
    sim.run(1);
    assert!(sim.walk_player(p, [0.5, 3.0, 0.5], false));
    assert!(entity(&sim, p).fall_distance > 1.5);
    assert!(sim.player_attack(p, golem));
    assert_eq!(health(&sim, golem), 100.0 - 6.0 * 1.5);
}

/// A thrust hits everything from 2 to 4.5 blocks along the look, wears the spear for each, and
/// waits for a full charge (less 5 ticks of patience).
#[test]
fn a_spear_thrusts_through_a_row() {
    let mut sim = sim();
    let p = holding(&mut sim, [0.5, 1.0, 0.5], "iron_spear");
    sim.set_player_rotation(p, -90.0, 10.0);
    let close = still(&mut sim, "cow", [1.5, 1.0, 0.5]);
    let a = still(&mut sim, "cow", [3.5, 1.0, 0.5]);
    let b = still(&mut sim, "cow", [4.7, 1.0, 0.5]);
    let beyond = still(&mut sim, "cow", [6.5, 1.0, 0.5]);
    sim.run(5);
    assert!(!sim.player_stab(p));
    sim.run(20);
    // A plain click on an entity does nothing with a spear.
    assert!(!sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 10.0);
    sim.run(20);
    assert!(sim.player_stab(p));
    // The hand's 1 and iron's 2.
    let hp = [close, a, b, beyond].map(|c| health(&sim, c));
    assert_eq!(hp, [10.0, 7.0, 7.0, 10.0]);
    assert!(entity(&sim, a).vel[0] > 0.0);
    assert_eq!(wear(&sim, p), 2);
    assert!(!sim.player_stab(p));
}

/// `PiercingWeapon.canHitEntity`: a thrust passes by what is invulnerable, for good or for a time
/// (`Entity.isInvulnerable`), without moving it or wearing the spear, and an interaction entity
/// takes it as an attack.
#[test]
fn a_spear_passes_by_the_invulnerable() {
    let mut sim = sim();
    let p = holding(&mut sim, [0.5, 1.0, 0.5], "iron_spear");
    sim.set_player_rotation(p, -90.0, 10.0);
    let mut cow = |x: f64, tag: &str| {
        let tag = rdk_core::nbt::from_snbt(&format!("{{id:cow,NoAI:1b,{tag}}}")).unwrap();
        sim.load_entity(&tag, Some([x, 1.0, 0.5])).unwrap()
    };
    let cows = [cow(3.4, "Invulnerable:1b"), cow(3.5, "invulnerable_time:900"), cow(4.7, "Health:10f")];
    let mark = sim.summon_interaction([3.0, 1.0, 0.5], 0.5, 1.0, false);
    sim.run(40);
    let before = cows.map(|c| entity(&sim, c).vel);
    assert!(sim.player_stab(p));
    assert_eq!(cows.map(|c| health(&sim, c)), [10.0, 10.0, 7.0]);
    assert_eq!([0, 1, 2].map(|k| entity(&sim, cows[k]).vel == before[k]), [true, true, false]);
    assert_eq!(wear(&sim, p), 1);
    let Some(rdk_core::nbt::Nbt::Compound(tag)) = sim.entity_data(mark) else { panic!("no data") };
    assert!(tag.contains_key("attack"));
}

/// A spear held out hits by the speed the two close in at: the hand's 1 and 0.95 for each block
/// a second, rounded down, and the same target not again within 10 ticks.
#[test]
fn a_held_spear_hits_by_its_speed() {
    let mut sim = sim();
    block(&mut sim, Pos::new(0, 11, 0), "stone");
    let p = holding(&mut sim, [0.5, 12.0, 0.5], "iron_spear");
    sim.set_player_rotation(p, 0.0, 90.0);
    let golem = still(&mut sim, "iron_golem", [0.5, 1.0, 0.5]);
    assert_eq!(sim.player_use_item(p, Slot::MainHand), UseResult::Consume);
    sim.run(15);
    block(&mut sim, Pos::new(0, 11, 0), "air");
    let speed = 20.0 * fall(&mut sim, p, 1.0, |sim| health(sim, golem) < 100.0);
    assert!(speed > 4.6, "{speed}");
    let expected = 1.0 + (speed * 0.95f32 as f64).floor() as f32;
    assert_eq!(health(&sim, golem), 100.0 - expected);
    sim.run(5);
    assert_eq!(health(&sim, golem), 100.0 - expected);
}

/// `ProjectileDeflection.AIM_DEFLECT`: along the look at speed 1, with a new owner.
#[test]
fn a_fist_turns_a_fireball_back() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { y_rot: -90.0, ..Default::default() });
    let f = sim.summon_fireball([3.5, 2.0, 0.5], [-0.1, 0.0, 0.0], 1);
    assert!(sim.player_attack(p, f));
    let v = entity(&sim, f).vel;
    assert!((v[0] - 1.0).abs() < 1.0e-6 && v[1].abs() < 1.0e-6 && v[2].abs() < 1.0e-6, "{v:?}");
    assert_eq!(sim.owner_of(f), Some(p));
}

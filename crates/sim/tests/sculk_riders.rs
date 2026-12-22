//! Which riders control pigs and happy ghasts and when a shrieker answers their steps.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::kinds::{HappyGhastExt, PigExt};
use rdk_sim::world::Stack;
use rdk_sim::{LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

const AT: [f64; 3] = [0.5, 8.0, 0.5];

fn world() -> Sim {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    });
    let mut rules = Rules::detect(data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    sim
}

fn one(item: &str) -> Stack {
    Stack { item: format!("minecraft:{item}"), count: 1, max: 1, components: None }
}

fn mount(sim: &mut Sim, kind: &str, at: [f64; 3], vel: [f64; 3]) -> u64 {
    let gear = match kind {
        "pig" => (Slot::Saddle, one("saddle")),
        "happy_ghast" => (Slot::Body, one("white_harness")),
        _ => unreachable!(),
    };
    let living = LivingOptions { y_rot: Some(0.0), vel, equipment: vec![gear], ..Default::default() };
    sim.summon_mob(kind, at, &MobOptions { reason: None, living, ..Default::default() }).unwrap()
}

fn controller(sim: &Sim, mount: u64) -> Option<u64> {
    let i = sim.entity_index(mount).unwrap();
    sim.mob_kind(i).controlling_player(sim, i).map(|p| sim.entities()[p].uid)
}

fn player(sim: &mut Sim) -> u64 {
    sim.add_player([12.5, 8.0, 0.5], &PlayerOptions::default())
}

/// `SculkShriekerBlockEntity.tryGetPlayer` asks the grounded mount for its controlling passenger.
/// Merely riding the pig or ghast does not count.
#[test]
fn only_the_rider_steering_the_mount_sets_off_a_shrieker() {
    for kind in ["pig", "happy_ghast"] {
        let mut sim = world();
        let pos = Pos::new(0, 0, 0);
        let block = BlockState::parse("sculk_shrieker[can_summon=false]").unwrap();
        sim.put(pos, sim.data().id_of(&block).unwrap());
        let m = mount(&mut sim, kind, [0.5, 0.5, 0.5], [0.0, -0.25, 0.0]);
        sim.tick();
        assert!(sim.entities()[sim.entity_index(m).unwrap()].on_ground, "{kind}");
        sim.mob_by_id_mut(m).unwrap().no_ai = true;
        let p = player(&mut sim);
        if kind == "happy_ghast" {
            sim.living_by_id_mut(m).unwrap().equipment[Slot::Body as usize] = Some(one("iron_horse_armor"));
        }
        assert!(sim.start_riding(p, m));
        assert_eq!(controller(&sim, m), None, "{kind}");
        sim.tick();
        assert_eq!(sim.data().get(sim.get(pos), "shrieking"), Some("false"), "{kind}");
        if kind == "pig" {
            sim.living_by_id_mut(p).unwrap().equipment[Slot::OffHand as usize] = Some(one("carrot_on_a_stick"));
        } else {
            sim.living_by_id_mut(m).unwrap().equipment[Slot::Body as usize] = Some(one("red_harness"));
        }
        assert_eq!(controller(&sim, m), Some(p), "{kind}");
        sim.tick();
        assert_eq!(sim.data().get(sim.get(pos), "shrieking"), Some("true"), "{kind}");
    }
}

/// `Pig.tickRidden` copies yaw and half the pitch. `ItemBasedSteering.tickBoost` compares the
/// previous time to the duration, so the boost lasts through the tick at equality.
#[test]
fn a_pig_turns_and_ticks_its_boost_only_while_steered() {
    let mut sim = world();
    let pig = mount(&mut sim, "pig", AT, [0.25, -0.1, 0.125]);
    let p = player(&mut sim);
    sim.living_by_id_mut(p).unwrap().equipment[Slot::MainHand as usize] = Some(one("carrot_on_a_stick"));
    assert!(sim.start_riding(p, pig));
    assert!(sim.set_player_rotation(p, 120.0, -42.0));
    let i = sim.entity_index(pig).unwrap();
    assert!(sim.pig_boost(pig));
    let total = sim.pig_boost_state(pig).unwrap().1;
    sim.mob_ext_mut::<PigExt>(i).unwrap().boost_time = total;
    sim.tick();
    let l = sim.living_by_id(pig).unwrap();
    assert_eq!((l.y_rot, l.y_head_rot, l.y_body_rot, l.x_rot), (120.0, 120.0, 120.0, -21.0));
    assert_eq!(sim.entities()[i].pos, AT);
    assert_eq!(sim.entities()[i].vel, [0.0; 3]);
    assert_eq!(sim.pig_boost_state(pig), Some((true, total)));
    assert_eq!(sim.mob_ext::<PigExt>(i).unwrap().boost_time, total + 1);
    sim.living_by_id_mut(pig).unwrap().equipment[Slot::Saddle as usize] = None;
    assert_eq!(controller(&sim, pig), None);
    sim.tick();
    assert_eq!(sim.mob_ext::<PigExt>(i).unwrap().boost_time, total + 1);
    assert!(sim.saddle_pig(pig));
    sim.tick();
    assert_eq!(sim.pig_boost_state(pig), Some((false, total)));
}

/// `HappyGhast.tickRidden` takes the shorter arc across 180 degrees. Its rider's client owns
/// movement, so even a drifting ghast stays put on the server.
#[test]
fn a_happy_ghast_turns_partway_to_its_rider() {
    let mut sim = world();
    let g = mount(&mut sim, "happy_ghast", AT, [0.25, 0.1, 0.125]);
    sim.living_by_id_mut(g).unwrap().y_rot = 170.0;
    let p = player(&mut sim);
    assert!(sim.start_riding(p, g));
    assert!(sim.set_player_rotation(p, -170.0, 48.0));
    sim.tick();
    let l = sim.living_by_id(g).unwrap();
    let yaw = 170.0 + 20.0 * 0.08;
    assert_eq!((l.y_rot, l.y_head_rot, l.y_body_rot, l.x_rot), (yaw, yaw, yaw, 24.0));
    let e = &sim.entities()[sim.entity_index(g).unwrap()];
    assert_eq!(e.pos, AT);
    assert_eq!(e.vel, [0.0; 3]);
}

/// `Entity.addPassenger` puts a player before a non-player but never before another player.
/// `ServerPlayer.startRiding` moves the player to that seat without waiting for a tick.
#[test]
fn a_player_takes_the_front_seat_immediately() {
    for ghast in [false, true] {
        let mut sim = world();
        let (m, height, front) = if ghast {
            (mount(&mut sim, "happy_ghast", AT, [0.0; 3]), 4.0, 1.7)
        } else {
            (sim.summon_boat("oak_boat", AT, 0.0).unwrap(), 0.1875, 0.2f32 as f64)
        };
        let cow = sim.summon_mob("cow", AT, &MobOptions::default()).unwrap();
        assert!(sim.start_riding(cow, m));
        let p = player(&mut sim);
        assert!(sim.start_riding(p, m));
        assert_eq!(sim.passengers_of(m), [p, cow]);
        let rider = &sim.entities()[sim.entity_index(p).unwrap()];
        assert_eq!(rider.pos, [AT[0], AT[1] + height - 0.6, AT[2] + front]);
        if ghast {
            let q = player(&mut sim);
            let r = player(&mut sim);
            assert!(sim.start_riding(q, m));
            assert!(sim.start_riding(r, m));
            assert_eq!(sim.passengers_of(m), [p, cow, q, r]);
            assert_eq!(controller(&sim, m), Some(p));
        }
        let extra = player(&mut sim);
        assert!(!sim.start_riding(extra, m));
    }
}

/// `HappyGhast.addPassenger` caps the pause while a player remains above the ghast, then
/// clears it. `removePassenger` pauses it again and the final dismount clears its home.
#[test]
fn boarding_and_leaving_change_who_can_steer_a_happy_ghast() {
    let mut sim = world();
    let g = mount(&mut sim, "happy_ghast", AT, [0.0; 3]);
    let i = sim.entity_index(g).unwrap();
    sim.mob_mut(i).restrict_to(Pos::new(0, 8, 0), 32);
    sim.mob_ext_mut::<HappyGhastExt>(i).unwrap().still_timeout = 30;
    let p = player(&mut sim);
    let q = sim.add_player([0.5, 12.0, 0.5], &PlayerOptions::default());
    assert!(sim.start_riding(p, g));
    assert_eq!(sim.mob_ext::<HappyGhastExt>(i).unwrap().still_timeout, 10);
    assert_eq!(controller(&sim, g), None);
    assert!(sim.start_riding(q, g));
    assert_eq!(sim.happy_ghast_still(g), Some(false));
    assert_eq!(controller(&sim, g), Some(p));
    let boat = sim.summon_boat("oak_boat", [10.5, 8.0, 0.5], 0.0).unwrap();
    assert!(sim.start_riding(q, boat));
    assert_eq!(sim.happy_ghast_still(g), Some(true));
    assert_eq!(controller(&sim, g), None);
    assert!(sim.mob(i).has_home());
    assert!(sim.start_riding(p, boat));
    assert!(!sim.mob(i).has_home());
}

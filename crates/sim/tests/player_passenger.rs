//! Expected values follow `ServerLevel.tick`, `tickPassenger` and `Entity.teleportSameDimension`.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::{Entity, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn world() -> Sim {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    });
    let mut sim = Sim::new(data.clone(), Rules::detect(data));
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -2..=10 {
        for z in -2..=2 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim
}

fn entity(sim: &Sim, uid: u64) -> &Entity {
    sim.entities().iter().find(|e| e.uid == uid && e.alive).unwrap()
}

#[test]
fn a_player_rider_ticks_once_in_either_entity_order() {
    for player_first in [false, true] {
        let mut sim = world();
        let player = |sim: &mut Sim| sim.add_player([0.5, 1.0, 0.5], &Default::default());
        let cart = |sim: &mut Sim| sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
        let (player, cart) = if player_first {
            (player(&mut sim), cart(&mut sim))
        } else {
            let vehicle = cart(&mut sim);
            (player(&mut sim), vehicle)
        };
        assert!(sim.start_riding(player, cart));
        let warnings = &mut sim.player_by_id_mut(player).unwrap().warden_tracker;
        warnings.warning_level = 1;
        warnings.cooldown_ticks = 200;
        sim.run(3);
        assert_eq!(sim.vehicle_of(player), Some(cart));
        assert_eq!(entity(&sim, player).ticks, 3);
        assert_eq!(sim.warden_warnings(Some(player)), Some((3, 1, 197)));
    }
}

#[test]
fn an_end_gateway_keeps_the_boats_new_seat_order() {
    let mut sim = world();
    let pos = Pos::new(0, 1, 0);
    let gateway = sim.data().id_of(&BlockState::parse("end_gateway").unwrap()).unwrap();
    sim.put(pos, gateway);
    sim.load_block_entity(pos, from_snbt("{exit_portal:[I;8,1,0],ExactTeleport:1b}").unwrap());
    let boat = sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
    let mannequin = sim.summon_living("mannequin", [2.5, 1.0, 0.5], &Default::default()).unwrap();
    assert!(sim.start_riding(mannequin, boat));
    sim.run(1);
    assert_eq!(entity(&sim, mannequin).pos[2], 0.5);
    // `Entity.addPassenger` seats the player in front. The mannequin moves to the back only at the
    // next passenger tick, after the boat and its passengers go through the gateway.
    let player = sim.add_player([2.5, 1.0, 0.5], &Default::default());
    assert!(sim.start_riding(player, boat));
    assert_eq!(sim.passengers_of(boat), vec![player, mannequin]);
    sim.run(1);
    assert_eq!(sim.passengers_of(boat), vec![player, mannequin]);
    let at = entity(&sim, boat).pos;
    assert_eq!(at[0], 8.5);
    assert_eq!(entity(&sim, player).pos[2], at[2] + 0.2f32 as f64);
    assert_eq!(entity(&sim, mannequin).pos[2], at[2] - 0.6f32 as f64);
}

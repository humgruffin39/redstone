//! Direct steps on sculk blocks and the player a shrieker attributes them to.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

const AT: Pos = Pos::new(0, 0, 0);
const TOP: [f64; 3] = [0.5, 0.5, 0.5];
const ITEM: u64 = 1000;

fn put(sim: &mut Sim, pos: Pos, block: &str) {
    let state = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(pos, state);
}

fn world(block: &str) -> Sim {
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
    put(&mut sim, AT, block);
    sim
}

/// The thrower stands outside the 16 blocks in which players share a warning.
fn thrower(sim: &mut Sim) -> u64 {
    put(sim, Pos::new(24, 0, 0), "stone");
    sim.add_player([24.5, 1.0, 0.5], &PlayerOptions::default())
}

/// `SculkShriekerBlock.stepOn` calls `tryGetPlayer` on each contact, even for a stationary item.
/// Only a player thrower gets a warning, on the tick of contact.
#[test]
fn a_shrieker_warns_the_player_who_threw_the_item() {
    let mut sim = world("sculk_shrieker[can_summon=true]");
    let player = thrower(&mut sim);
    put(&mut sim, Pos::new(4, 0, 0), "stone");
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    let cow = sim.summon_mob("cow", [4.5, 1.0, 0.5], &opts).unwrap();
    sim.summon_item(TOP, [0.0; 3], "minecraft:stone", 1, ITEM);
    for (owner, expected) in [(None, "false"), (Some(cow), "false"), (Some(player), "true")] {
        assert!(sim.set_owner(ITEM, owner));
        sim.tick();
        assert_eq!(sim.data().get(sim.get(AT), "shrieking"), Some(expected), "owner {owner:?}");
    }
    assert_eq!(sim.warden_warnings(Some(player)).unwrap().1, 1);
    assert_eq!(sim.warden_warnings(None).unwrap().1, 0);
}

/// `BehaviorUtils.throwItem` sets the thrower on the new item, not just its velocity.
#[test]
fn a_thrown_item_keeps_its_thrower() {
    let mut sim = world("sculk_shrieker");
    let player = thrower(&mut sim);
    let i = sim.entities().iter().position(|e| e.uid == player).unwrap();
    let stack = Stack { item: "minecraft:stone".into(), count: 1, max: 64, components: None };
    sim.behavior_throw_item(i, stack, TOP);
    let item = sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap();
    assert_eq!(sim.owner_of(item.uid), Some(player));
}

/// `SculkSensorBlock.stepOn` forces a step even for wool. The sensor's click still goes through
/// `VibrationSystem.User.isValidVibration` and the shrieker's `tryGetPlayer`.
#[test]
fn a_sensor_passes_on_the_item_as_the_source_of_its_click() {
    for (item, owned, expected) in [
        ("minecraft:stone", true, "true"),
        ("minecraft:stone", false, "false"),
        ("minecraft:white_wool", true, "false"),
    ] {
        let mut sim = world("sculk_sensor");
        let shrieker = Pos::new(2, 0, 0);
        put(&mut sim, shrieker, "sculk_shrieker[can_summon=false]");
        let player = thrower(&mut sim);
        sim.summon_item(TOP, [0.0; 3], item, 1, ITEM);
        assert!(sim.set_owner(ITEM, owned.then_some(player)));
        sim.tick();
        assert_eq!(sim.data().get(sim.get(AT), "power"), Some("0"));
        sim.tick();
        assert_eq!(sim.data().get(sim.get(AT), "power"), Some("15"), "{item}");
        sim.run(2);
        assert_eq!(sim.data().get(sim.get(shrieker), "shrieking"), Some(expected), "{item}, owned {owned}");
    }
}

/// `SculkShriekerBlockEntity.preRemoveSideEffects` responds before the block entity is removed.
#[test]
fn breaking_an_active_shrieker_applies_darkness_without_waiting() {
    let mut sim = world("sculk_shrieker[can_summon=true]");
    put(&mut sim, Pos::new(4, 0, 0), "stone");
    let player = sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    sim.summon_item(TOP, [0.0; 3], "minecraft:stone", 1, ITEM);
    assert!(sim.set_owner(ITEM, Some(player)));
    sim.tick();
    assert_eq!(sim.data().get(sim.get(AT), "shrieking"), Some("true"));
    assert_eq!(sim.warden_warnings(Some(player)).unwrap().1, 1);
    assert!(!sim.living_by_id(player).unwrap().has_effect("minecraft:darkness"));
    assert!(sim.mine(AT));
    assert!(sim.living_by_id(player).unwrap().has_effect("minecraft:darkness"));
}

/// `CalibratedSculkSensorBlockEntity.VibrationUser.canReceiveVibration` checks the rear signal
/// even on contact. Sneaking does not suppress a direct step, whose frequency is one.
#[test]
fn a_crouching_player_still_has_to_match_the_calibration() {
    for (signal, expected) in [(0, "15"), (1, "15"), (10, "0")] {
        let mut sim = world("calibrated_sculk_sensor[facing=north]");
        put(&mut sim, Pos::new(0, 0, 1), &format!("target[power={signal}]"));
        sim.add_player(TOP, &PlayerOptions { crouching: true, ..Default::default() });
        sim.run(3);
        assert_eq!(sim.data().get(sim.get(AT), "power"), Some(expected), "signal {signal}");
    }
}

#[test]
fn a_removed_item_still_passes_its_thrower_to_the_shrieker() {
    for remove_at in [1, 2] {
        let mut sim = world("sculk_sensor");
        let shrieker = Pos::new(4, 0, 0);
        put(&mut sim, shrieker, "sculk_shrieker[can_summon=false]");
        let player = thrower(&mut sim);
        sim.summon_item(TOP, [0.0; 3], "minecraft:stone", 1, ITEM);
        assert!(sim.set_owner(ITEM, Some(player)));

        for tick in [1, 2] {
            sim.tick();
            assert_eq!(sim.data().get(sim.get(AT), "power"), Some(if tick == 1 { "0" } else { "15" }));
            if tick == remove_at {
                sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == ITEM).unwrap().alive = false;
            }
        }
        assert_eq!(sim.data().get(sim.get(shrieker), "shrieking"), Some("false"));
        sim.run(4);
        assert_eq!(sim.data().get(sim.get(shrieker), "shrieking"), Some("true"), "removed on tick {remove_at}");
    }
}

/// `SculkShriekerBlockEntity.tryGetPlayer` finds the player who broke an item frame, creative or
/// not, through `getLastDamagingEntity`, when a sensor passes the frame on with its click.
#[test]
fn a_shrieker_blames_the_player_who_broke_a_frame() {
    for (creative, by_player, expected) in [(false, true, "true"), (true, true, "true"), (false, false, "false")] {
        let mut sim = world("sculk_shrieker[can_summon=true]");
        put(&mut sim, Pos::new(3, 0, 0), "sculk_sensor");
        for x in 5..8 {
            put(&mut sim, Pos::new(x, 0, 0), "stone");
        }
        let player = sim.add_player([7.5, 1.0, 0.5], &PlayerOptions { creative, ..Default::default() });
        let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
        let cow = sim.summon_mob("cow", [6.5, 1.0, 0.5], &opts).unwrap();
        let frame = sim.summon_item_frame(false, Pos::new(5, 1, 0), rdk_core::Dir::Up, None, 0);
        sim.run(5);
        assert_eq!(sim.data().get(sim.get(AT), "shrieking"), Some("false"));
        if by_player {
            sim.player_attack(player, frame);
        } else {
            sim.damage_entity_by(frame, "minecraft:mob_attack", 1.0, cow);
        }
        sim.run(10);
        assert_eq!(sim.data().get(sim.get(AT), "shrieking"), Some(expected), "{creative} {by_player}");
    }
}

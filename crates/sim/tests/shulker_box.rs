//! Shulker boxes: the lid (`ShulkerBoxBlockEntity.updateAnimation`), what it does to redstone,
//! fences and entities, and what may go in. Expected values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

const BOX: Pos = Pos::new(0, 1, 0);

fn sim() -> Sim {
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
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -4..=4 {
        for z in -4..=4 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim
}

fn put(sim: &mut Sim, pos: Pos, block: &str) {
    sim.put(pos, sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap());
}

fn prop<'a>(sim: &'a Sim, pos: Pos, key: &str) -> &'a str {
    sim.data().get(sim.get(pos), key).unwrap()
}

fn player(sim: &mut Sim) -> u64 {
    sim.add_player([0.5, 1.0, 3.5], &PlayerOptions::default())
}

/// The torch below the box powers it, and the box powers the lamp beside it. The first tick of
/// opening updates the lamp, which goes out four ticks later. Closing, the box is a full block
/// again on its tenth tick, and the lamp lights at once.
#[test]
fn an_open_box_conducts_no_redstone() {
    let mut sim = sim();
    let lamp = BOX.above().offset(Dir::East);
    put(&mut sim, BOX.above(), "shulker_box[facing=up]");
    put(&mut sim, lamp, "redstone_lamp[lit=true]");
    put(&mut sim, BOX, "redstone_torch[lit=true]");
    let p = player(&mut sim);
    sim.run(10);
    assert_eq!(prop(&sim, lamp, "lit"), "true");
    assert!(sim.player_open_container(p, BOX.above()));
    sim.run(4);
    assert_eq!(prop(&sim, lamp, "lit"), "true");
    sim.run(1);
    assert_eq!(prop(&sim, lamp, "lit"), "false");
    sim.run(10);
    assert!(sim.player_close_container(p));
    sim.run(9);
    assert_eq!(prop(&sim, lamp, "lit"), "false");
    sim.run(1);
    assert_eq!(prop(&sim, lamp, "lit"), "true");
}

/// `getBlockSupportShape`: an open box holds things up only by its back, so the torch on its side
/// falls off on the first tick, and the one on its back stays.
#[test]
fn an_open_box_holds_a_torch_only_on_its_back() {
    let mut sim = sim();
    let air = sim.get(BOX);
    let (side, back) = (BOX.offset(Dir::East), BOX.offset(Dir::South));
    put(&mut sim, BOX, "shulker_box[facing=north]");
    put(&mut sim, side, "wall_torch[facing=east]");
    put(&mut sim, back, "wall_torch[facing=south]");
    let p = player(&mut sim);
    assert!(sim.player_open_container(p, BOX));
    sim.run(1);
    assert_eq!(sim.get(side), air);
    sim.run(12);
    assert_ne!(sim.get(back), air);
}

/// `moveCollidedEntities` moves an entity by a tenth and a hundredth of a block a tick. Between
/// the first two pushes the item falls back on the lid, which has risen a twentieth.
#[test]
fn the_lid_pushes_an_item_up() {
    let mut sim = sim();
    put(&mut sim, BOX, "shulker_box[facing=up]");
    sim.summon_item([0.5, 2.0, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
    let p = player(&mut sim);
    sim.run(5);
    assert_eq!(sim.entities()[0].pos[1], 2.0);
    assert!(sim.player_open_container(p, BOX));
    for want in [2.11, 2.16] {
        sim.run(1);
        let y = sim.entities()[0].pos[1];
        assert!((y - want).abs() < 1.0e-6, "at {y}, not {want}");
    }
}

/// `getShape`: the lid stands half a block out when open.
#[test]
fn an_item_rests_on_the_open_lid() {
    let mut sim = sim();
    put(&mut sim, BOX, "shulker_box[facing=up]");
    let p = player(&mut sim);
    assert!(sim.player_open_container(p, BOX));
    sim.run(12);
    sim.summon_item([0.5, 2.7, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
    sim.run(20);
    assert_eq!(sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap().pos[1], 2.5);
    assert!(sim.player_close_container(p));
    sim.run(40);
    assert_eq!(sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap().pos[1], 2.0);
}

/// `ShulkerBoxBlock.canOpen` looks for room only while the lid is closed.
#[test]
fn a_blocked_lid_opens_only_if_it_is_already_open() {
    let mut sim = sim();
    put(&mut sim, BOX, "shulker_box[facing=up]");
    put(&mut sim, BOX.above(), "stone");
    let (a, b) = (player(&mut sim), sim.add_player([2.5, 1.0, 2.5], &PlayerOptions::default()));
    assert!(!sim.player_open_container(a, BOX));
    put(&mut sim, BOX.above(), "air");
    assert!(sim.player_open_container(a, BOX));
    sim.run(3);
    put(&mut sim, BOX.above(), "stone");
    assert!(sim.player_open_container(b, BOX));
}

/// `ShulkerBoxSlot.mayPlace`.
#[test]
fn a_box_takes_no_box() {
    let mut sim = sim();
    put(&mut sim, BOX, "shulker_box[facing=up]");
    let p = player(&mut sim);
    for (slot, item) in [(0, "white_shulker_box"), (1, "stone")] {
        let held = sim.held(item);
        sim.set_player_inventory_slot(p, slot, Some(held));
    }
    assert!(sim.player_open_container(p, BOX));
    assert_eq!(sim.player_quick_move(p, 54), 0);
    assert_eq!(sim.player_quick_move(p, 55), 64);
}

/// `ShulkerBoxBlock.playerWillDestroy`: in creative, a filled box drops with its components.
#[test]
fn a_creative_player_s_box_keeps_its_items() {
    let mut sim = sim();
    sim.player_mut().creative = true;
    put(&mut sim, BOX, "shulker_box[facing=up]");
    sim.load_block_entity(BOX, from_snbt(r#"{Items:[{Slot:4b,id:"stone",count:12}]}"#).unwrap());
    assert!(sim.mine(BOX));
    let drop = sim.entities().iter().find_map(|e| match &e.kind {
        EntityKind::Item { stack, .. } => Some(stack.clone()),
        _ => None,
    }).expect("a dropped box");
    assert_eq!(drop.item, "minecraft:shulker_box");
    let components = drop.components.expect("components");
    assert!(components.contains("minecraft:container") && components.contains("minecraft:stone"), "{components}");
}

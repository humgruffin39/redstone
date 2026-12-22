//! Player menus, lid events and redstone. The bench player's `openMenu` does nothing;
//! players added to the world run the server's menu and opener checks.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::{Data, Stack};
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

const CHEST: Pos = Pos::new(0, 1, 0);
const EAST: Pos = Pos::new(1, 1, 0);
const WIRE: &str = "redstone_wire[east=side,west=side]";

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
    for x in -4..=10 {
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

#[test]
fn trapped_chest_counts_players_across_rechecks_and_powers_the_block_below() {
    let mut sim = sim();
    let lamp = CHEST.below().below();
    put(&mut sim, CHEST, "trapped_chest");
    put(&mut sim, EAST, WIRE);
    put(&mut sim, lamp, "redstone_lamp");
    assert!(sim.use_block(CHEST, Dir::South));
    assert_eq!(prop(&sim, EAST, "power"), "0");
    assert!(sim.scheduled().is_empty());

    let a = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let b = sim.add_player([-1.5, 1.0, 1.5], &PlayerOptions::default());
    assert!(sim.player_open_container(a, CHEST));
    assert_eq!(prop(&sim, EAST, "power"), "1");
    assert_eq!(prop(&sim, lamp, "lit"), "true");
    assert!(sim.player_open_container(b, CHEST));
    assert_eq!(prop(&sim, EAST, "power"), "2");
    sim.run(10);
    assert_eq!(prop(&sim, EAST, "power"), "2");
    let recheck = sim.scheduled().into_iter().find(|t| t.pos == CHEST).unwrap();
    assert_eq!(sim.delay(&recheck), 5);
    let mut copy = sim.clone();
    assert!(copy.player_close_container(a));
    assert_eq!(prop(&copy, EAST, "power"), "1");
    assert_eq!(prop(&sim, EAST, "power"), "2");

    assert!(sim.player_close_container(b));
    assert!(!sim.player_close_container(b));
    assert_eq!(prop(&sim, EAST, "power"), "1");
    assert!(sim.player_close_container(a));
    assert_eq!(prop(&sim, EAST, "power"), "0");
    sim.run(5);
    assert_eq!(prop(&sim, lamp, "lit"), "false");
    assert!(!sim.scheduled().iter().any(|t| t.pos == CHEST));
}

#[test]
fn double_chest_checks_and_opens_both_halves_but_never_closes_a_replacement() {
    let mut sim = sim();
    put(&mut sim, CHEST, "trapped_chest[facing=north,type=left]");
    put(&mut sim, EAST, "trapped_chest[facing=north,type=right]");
    let (west, east) = (CHEST.offset(Dir::West), EAST.offset(Dir::East));
    put(&mut sim, west, WIRE);
    put(&mut sim, east, WIRE);
    let a = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let b = sim.add_player([2.5, 1.0, 1.5], &PlayerOptions::default());
    put(&mut sim, EAST.above(), "stone");
    assert!(!sim.player_open_container(a, CHEST));
    put(&mut sim, EAST.above(), "glass");
    assert!(sim.player_open_container(a, CHEST));
    assert!(sim.player_has_container_open(a, EAST));
    sim.run(5);
    assert_eq!(prop(&sim, west, "power"), "1");
    assert_eq!(prop(&sim, east, "power"), "1");
    put(&mut sim, EAST, "air");
    put(&mut sim, EAST, "trapped_chest");
    assert!(sim.player_open_container(b, EAST));
    sim.tick();
    assert!(!sim.player_has_container_open(a, CHEST));
    assert_eq!(prop(&sim, west, "power"), "0");
    assert_eq!(prop(&sim, east, "power"), "1");
    assert!(sim.player_close_container(b));
    assert_eq!(prop(&sim, east, "power"), "0");
}

#[test]
fn only_the_first_and_last_user_change_the_barrel_and_its_observer() {
    let mut sim = sim();
    put(&mut sim, CHEST, "barrel[facing=up]");
    put(&mut sim, CHEST.above(), "stone");
    put(&mut sim, EAST, "observer[facing=west]");
    let a = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let b = sim.add_player([-1.5, 1.0, 1.5], &PlayerOptions::default());
    assert!(sim.player_open_container(a, CHEST));
    assert_eq!(prop(&sim, CHEST, "open"), "true");
    sim.run(2);
    assert_eq!(prop(&sim, EAST, "powered"), "true");
    sim.run(2);
    assert!(sim.player_open_container(b, CHEST));
    assert!(sim.player_close_container(a));
    sim.run(2);
    assert_eq!(prop(&sim, CHEST, "open"), "true");
    assert_eq!(prop(&sim, EAST, "powered"), "false");
    assert!(sim.player_close_container(b));
    assert_eq!(prop(&sim, CHEST, "open"), "false");
    sim.run(2);
    assert_eq!(prop(&sim, EAST, "powered"), "true");
}

#[test]
fn a_sitting_cat_blocks_a_chest_but_not_an_ender_chest() {
    let mut sim = sim();
    let player = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    put(&mut sim, CHEST, "chest");
    let opts = MobOptions { no_ai: true, ..Default::default() };
    let cat = sim.summon_mob("cat", [0.5, 2.0, 0.5], &opts).unwrap();
    sim.mob_by_id_mut(cat).unwrap().sitting = true;
    assert!(!sim.player_open_container(player, CHEST));
    put(&mut sim, CHEST, "ender_chest");
    assert!(sim.player_open_container(player, CHEST));
    assert!(sim.player_close_container(player));
    put(&mut sim, CHEST.above(), "stone");
    assert!(!sim.player_open_container(player, CHEST));
}

#[test]
fn a_blocked_chest_keeps_the_old_menu_but_a_locked_one_closes_it() {
    let mut sim = sim();
    let old = Pos::new(-2, 1, 0);
    put(&mut sim, old, "barrel");
    put(&mut sim, CHEST, "chest[facing=north,type=left]");
    put(&mut sim, EAST, "chest[facing=north,type=right]");
    let player = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    assert!(sim.player_open_container(player, old));
    put(&mut sim, EAST.above(), "stone");
    assert!(!sim.player_open_container(player, CHEST));
    assert!(sim.player_has_container_open(player, old));
    put(&mut sim, EAST.above(), "air");
    sim.load_block_entity(EAST, from_snbt(r#"{lock:{items:"minecraft:gold_ingot",count:{min:2}}}"#).unwrap());
    assert!(!sim.player_open_container(player, CHEST));
    assert_eq!(prop(&sim, old, "open"), "false");
    let mut key = sim.held("gold_ingot");
    key.count = 1;
    sim.set_player_inventory_slot(player, 0, Some(key.clone()));
    assert!(!sim.player_open_container(player, CHEST));
    key.count = 2;
    sim.set_player_inventory_slot(player, 0, Some(key));
    sim.player_by_id_mut(player).unwrap().crouching = true;
    assert!(!sim.player_open_container(player, CHEST));
    sim.player_by_id_mut(player).unwrap().crouching = false;
    assert!(sim.player_open_container(player, CHEST));
    assert!(sim.player_has_container_open(player, EAST));
}

#[test]
fn spectators_can_view_a_locked_chest_but_do_not_hold_it_open_or_roll_loot() {
    let mut sim = sim();
    put(&mut sim, CHEST, "trapped_chest");
    put(&mut sim, EAST, WIRE);
    let opts = PlayerOptions { spectator: true, ..Default::default() };
    let player = sim.add_player([0.5, 1.0, 2.5], &opts);
    sim.load_block_entity(CHEST, from_snbt(r#"{lock:{items:"minecraft:diamond"}}"#).unwrap());
    assert!(sim.player_open_container(player, CHEST));
    assert!(sim.player_has_container_open(player, CHEST));
    assert_eq!(prop(&sim, EAST, "power"), "0");
    assert!(sim.scheduled().is_empty());
    sim.load_block_entity(CHEST, from_snbt(r#"{LootTable:"minecraft:chests/simple_dungeon"}"#).unwrap());
    assert!(!sim.player_open_container(player, CHEST));
    assert!(!sim.player_has_container_open(player, CHEST));
    put(&mut sim, CHEST, "ender_chest");
    assert!(!sim.player_open_container(player, CHEST));
}

#[test]
fn reaching_a_menu_is_stricter_than_keeping_it_open() {
    let mut sim = sim();
    let chest = CHEST.above();
    put(&mut sim, chest, "chest");
    let player = sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    // The eyes are level with the block. The opening limit is strictly less than 4.5 + 1.
    assert!(!sim.player_open_container(player, chest));
    sim.move_player(player, [6.49, 1.0, 0.5]);
    assert!(sim.player_open_container(player, chest));
    sim.move_player(player, [9.49, 1.0, 0.5]);
    put(&mut sim, chest.above(), "stone");
    sim.run(5);
    assert!(sim.player_has_container_open(player, chest));
    sim.move_player(player, [9.5, 1.0, 0.5]);
    sim.tick();
    assert!(!sim.player_has_container_open(player, chest));
    put(&mut sim, chest.above(), "air");
    let creative = sim.add_player([6.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    assert!(sim.player_open_container(creative, chest));
}

#[test]
fn a_sensor_hears_the_first_open_and_last_close_but_not_rechecks() {
    let mut sim = sim();
    let chest = Pos::new(4, 1, 0);
    let output = Pos::new(0, 1, 2);
    put(&mut sim, CHEST, "sculk_sensor");
    put(&mut sim, Pos::new(0, 1, 1), "comparator[facing=north]");
    put(&mut sim, output, "redstone_wire[north=side,south=side]");
    put(&mut sim, chest, "ender_chest");
    let a = sim.add_player([4.5, 1.0, 2.5], &PlayerOptions::default());
    let b = sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    assert!(sim.player_open_container(a, chest));
    sim.run(10);
    assert_eq!(prop(&sim, output, "power"), "10");
    sim.run(40);
    assert!(sim.player_open_container(b, chest));
    assert!(sim.player_close_container(a));
    sim.run(10);
    assert_eq!(prop(&sim, output, "power"), "0");
    assert!(sim.player_close_container(b));
    sim.run(10);
    assert_eq!(prop(&sim, output, "power"), "9");
}

/// `LootTable.fill` with seed 42: two rolls give five and two arrows. The same
/// `LegacyRandomSource` shuffles the slots, splits the arrows and shuffles the stacks.
#[test]
fn loot_fills_once_in_the_slots_chosen_by_the_table_seed() {
    let mut sim = sim();
    put(&mut sim, CHEST, "barrel");
    let table = r#"{LootTable:"minecraft:chests/jungle_temple_dispenser",LootTableSeed:42L,lock:{items:"gold_ingot"}}"#;
    let tag = from_snbt(table).unwrap();
    sim.load_block_entity(CHEST, tag);
    let player = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let arrows = |sim: &Sim| {
        let Data::Container(inv) = &sim.block_entity(CHEST).unwrap().data else { panic!("a barrel") };
        inv.items
            .iter()
            .enumerate()
            .filter_map(|(slot, item)| {
                let item = item.as_ref()?;
                assert_eq!(item.item, "minecraft:arrow");
                Some((slot, item.count))
            })
            .collect::<Vec<_>>()
    };
    let spectator = sim.add_player([0.5, 1.0, 3.5], &PlayerOptions { spectator: true, ..Default::default() });
    assert!(!sim.player_open_container(spectator, CHEST));
    assert!(!sim.player_open_container(player, CHEST));
    assert!(arrows(&sim).is_empty());
    sim.set_player_inventory_slot(player, 0, Some(sim.held("gold_ingot")));
    assert!(sim.player_open_container(player, CHEST));
    assert_eq!(arrows(&sim), [(0, 3), (17, 1), (25, 1), (26, 2)]);
    assert!(sim.player_open_container(spectator, CHEST));
    assert!(sim.player_close_container(player));
    assert!(sim.player_open_container(player, CHEST));
    assert_eq!(arrows(&sim), [(0, 3), (17, 1), (25, 1), (26, 2)]);
}

fn count(slots: &[Option<Stack>], index: usize) -> u32 {
    slots[index].as_ref().map_or(0, |s| s.count)
}

fn total(slots: &[Option<Stack>]) -> u32 {
    slots.iter().flatten().map(|s| s.count).sum()
}

#[test]
fn shift_click_goes_to_the_right_half_and_notifies_the_left_comparator() {
    let mut sim = sim();
    let output = Pos::new(0, 1, 2);
    put(&mut sim, CHEST, "chest[facing=north,type=left]");
    put(&mut sim, EAST, "chest[facing=north,type=right]");
    put(&mut sim, Pos::new(0, 1, 1), "comparator[facing=north]");
    put(&mut sim, output, "redstone_wire[north=side,south=side]");
    let a = sim.add_player([0.5, 1.0, -1.5], &PlayerOptions::default());
    let b = sim.add_player([1.5, 1.0, -1.5], &PlayerOptions::default());
    sim.set_player_inventory_slot(a, 0, Some(sim.held("stone")));
    assert!(sim.player_open_container(a, CHEST));
    assert!(sim.player_open_container(b, EAST));
    assert_eq!(sim.player_menu_slots(a).len(), 90);
    assert_eq!(sim.player_quick_move(a, 54 + 27), 64);
    assert_eq!(total(&sim.player_inventory(a)), 0);
    let Data::Container(inv) = &sim.block_entity(EAST).unwrap().data else { panic!("right chest") };
    assert_eq!(count(&inv.items, 0), 64);
    assert_eq!(count(&sim.player_menu_slots(b), 0), 64);
    sim.run(3);
    assert_eq!(prop(&sim, output, "power"), "1");
    assert_eq!(sim.player_quick_move(b, 0), 64);
    assert_eq!(count(&sim.player_inventory(b), 8), 64);
    assert_eq!(total(&sim.player_menu_slots(a)), 0);
    sim.run(3);
    assert_eq!(prop(&sim, output, "power"), "0");
}

#[test]
fn shift_click_merges_matching_components_before_empty_slots_and_keeps_the_remainder() {
    let mut sim = sim();
    put(&mut sim, CHEST, "barrel");
    let items = r#"{Items:[{Slot:0b,id:"stone",count:1,components:{"minecraft:custom_name":"special"}},
                          {Slot:2b,id:"stone",count:60}]}"#;
    sim.load_block_entity(CHEST, from_snbt(items).unwrap());
    let p = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let stone = |sim: &Sim, count| Stack { count, ..sim.held("stone") };
    sim.set_player_inventory_slot(p, 0, Some(stone(&sim, 20)));
    assert!(sim.player_open_container(p, CHEST));
    let before = total(&sim.player_menu_slots(p));
    assert_eq!(sim.player_quick_move(p, 27 + 27), 20);
    let slots = sim.player_menu_slots(p);
    assert_eq!(total(&slots), before);
    assert_eq!((count(&slots, 0), count(&slots, 1), count(&slots, 2)), (1, 16, 64));

    // The hotbar is scanned backwards before the main inventory, then empty slots.
    sim.set_player_inventory_slot(p, 8, Some(stone(&sim, 60)));
    sim.set_player_inventory_slot(p, 20, Some(stone(&sim, 63)));
    let before = total(&sim.player_menu_slots(p));
    assert_eq!(sim.player_quick_move(p, 2), 64);
    let bag = sim.player_inventory(p);
    assert_eq!((count(&bag, 8), count(&bag, 20), count(&bag, 7)), (64, 64, 59));
    assert_eq!(total(&sim.player_menu_slots(p)), before);
    for slot in 0..36 {
        sim.set_player_inventory_slot(p, slot, Some(sim.held("dirt")));
    }
    sim.set_player_inventory_slot(p, 17, Some(stone(&sim, 60)));
    let before = total(&sim.player_menu_slots(p));
    assert_eq!(sim.player_quick_move(p, 1), 4);
    assert_eq!(sim.player_quick_move(p, 1), 0);
    assert_eq!(count(&sim.player_menu_slots(p), 1), 12);
    assert_eq!(total(&sim.player_menu_slots(p)), before);
}

#[test]
fn ender_chest_inventory_follows_its_owner_not_the_block() {
    let mut sim = sim();
    put(&mut sim, CHEST, "ender_chest");
    put(&mut sim, EAST, "ender_chest");
    let a = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let b = sim.add_player([1.5, 1.0, 2.5], &PlayerOptions::default());
    sim.set_player_inventory_slot(a, 9, Some(sim.held("diamond")));
    assert!(sim.player_open_container(a, CHEST));
    assert_eq!(sim.player_quick_move(a, 27), 64);
    assert!(sim.player_close_container(a));
    assert!(sim.player_open_container(b, CHEST));
    assert_eq!(total(&sim.player_menu_slots(b)), 0);
    assert!(sim.player_open_container(a, EAST));
    assert_eq!(count(&sim.player_menu_slots(a), 0), 64);
    assert_eq!(sim.player_quick_move(a, 0), 64);
    assert_eq!(sim.player_inventory(a)[8], Some(sim.held("diamond")));
    assert_eq!(total(&sim.player_menu_slots(a)), 64);
}

#[test]
fn a_spectator_or_an_invalid_menu_cannot_move_items() {
    let mut sim = sim();
    put(&mut sim, CHEST, "chest");
    let tag = from_snbt(r#"{Items:[{Slot:0b,id:"stone",count:12}],lock:{items:"gold_ingot"}}"#).unwrap();
    sim.load_block_entity(CHEST, tag);
    let p = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let spectator = sim.add_player([0.5, 1.0, 3.5], &PlayerOptions { spectator: true, ..Default::default() });
    assert!(!sim.player_open_container(p, CHEST));
    assert_eq!(sim.player_quick_move(p, 0), 0);
    assert!(sim.player_open_container(spectator, CHEST));
    assert_eq!(count(&sim.player_menu_slots(spectator), 0), 12);
    assert_eq!(sim.player_quick_move(spectator, 0), 0);
    sim.set_player_inventory_slot(p, 0, Some(sim.held("gold_ingot")));
    assert!(sim.player_open_container(p, CHEST));
    assert_eq!(sim.player_quick_move(p, 63), 0);
    sim.move_player(p, [20.0, 1.0, 0.5]);
    assert_eq!(sim.player_quick_move(p, 0), 0);
    assert_eq!(count(&sim.player_menu_slots(spectator), 0), 12);
}

#[test]
fn a_hopper_fills_an_unopened_loot_barrel_before_pulling() {
    let mut sim = sim();
    let hopper = CHEST.below();
    put(&mut sim, CHEST, "barrel");
    put(&mut sim, hopper, "hopper[facing=down,enabled=true]");
    let tag = from_snbt(r#"{LootTable:"minecraft:chests/jungle_temple_dispenser",LootTableSeed:42L}"#).unwrap();
    sim.load_block_entity(CHEST, tag);
    sim.run(1);
    let Data::Container(inv) = &sim.block_entity(hopper).unwrap().data else { panic!("a hopper") };
    let arrow = inv.items[0].as_ref().unwrap();
    assert_eq!((&*arrow.item, arrow.count), ("minecraft:arrow", 1));
    assert_eq!(total(&inv.items), 1);
    let p = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    assert!(sim.player_open_container(p, CHEST));
    let slots = sim.player_menu_slots(p);
    assert_eq!((count(&slots, 0), count(&slots, 17), count(&slots, 25), count(&slots, 26)), (2, 1, 1, 2));
    assert_eq!(total(&slots), 6);
}

const LOOT: &str = r#"{LootTable:"minecraft:chests/jungle_temple_dispenser",LootTableSeed:42L}"#;

/// The items lying about, by id, with their counts added up.
fn lying(sim: &Sim) -> Vec<(String, u32)> {
    let mut out = std::collections::BTreeMap::new();
    for e in sim.entities().iter().filter(|e| e.alive) {
        if let rdk_sim::EntityKind::Item { stack, .. } = &e.kind {
            *out.entry(stack.item.clone()).or_default() += stack.count;
        }
    }
    out.into_iter().collect()
}

/// `Containers.dropContents` reads each slot of a barrel, which draws its loot table as it goes.
#[test]
fn a_broken_loot_barrel_spills_what_its_table_gives() {
    let mut sim = sim();
    put(&mut sim, CHEST, "barrel");
    sim.load_block_entity(CHEST, from_snbt(LOOT).unwrap());
    let air = sim.data().id_of(&BlockState::parse("air").unwrap()).unwrap();
    sim.set(CHEST, air);
    assert_eq!(lying(&sim), [("minecraft:arrow".to_string(), 7)]);
}

/// `getRedstoneSignalFromContainer` reads a loot barrel's slots: 7 arrows in 27 slots give 1.
#[test]
fn a_comparator_draws_the_loot_table_of_an_unopened_barrel() {
    let mut sim = sim();
    put(&mut sim, CHEST, "barrel");
    sim.load_block_entity(CHEST, from_snbt(LOOT).unwrap());
    let comparator = sim.data().id_of(&BlockState::parse("comparator[facing=west]").unwrap()).unwrap();
    sim.place(EAST, comparator);
    sim.run(4);
    assert_eq!(prop(&sim, EAST, "powered"), "true");
    let Data::Container(inv) = &sim.block_entity(CHEST).unwrap().data else { panic!("a barrel") };
    assert_eq!(total(&inv.items), 7);
}

/// `Item.onDestroyed`: a shulker box burnt in lava lets out what it held, a bundle too, and a
/// chest item with nothing in it nothing.
#[test]
fn burnt_containers_let_out_what_they_held() {
    let egg = |key: &str| match key {
        "bundle" => r#"{"minecraft:bundle_contents":[{id:"minecraft:netherite_ingot",count:3}]}"#,
        _ => r#"{"minecraft:container":[{slot:4,item:{id:"minecraft:netherite_ingot",count:3}}]}"#,
    };
    for (item, holds) in [("shulker_box", true), ("bundle", true), ("chest", false)] {
        let mut sim = sim();
        let st = Stack {
            item: format!("minecraft:{item}"),
            count: 1,
            max: 1,
            components: holds.then(|| egg(item).to_string()),
        };
        put(&mut sim, CHEST, "lava");
        let at = sim.summon_stack([0.5, 1.2, 0.5], [0.0; 3], st);
        sim.run(20);
        assert!(!sim.entities().iter().any(|e| e.uid == at && e.alive), "{item} burns");
        let want: Vec<(String, u32)> =
            if holds { vec![("minecraft:netherite_ingot".into(), 3)] } else { Vec::new() };
        assert_eq!(lying(&sim), want, "{item}");
    }
}

/// `ShulkerBoxBlock.playerWillDestroy`: a creative player's break drops the box with its items.
#[test]
fn a_shulker_box_broken_in_creative_drops_with_its_items() {
    let mut sim = sim();
    sim.player_mut().creative = true;
    put(&mut sim, CHEST, "shulker_box");
    let items = r#"{Items:[{Slot:5b,id:"minecraft:egg",count:3}],CustomName:"Eggs"}"#;
    sim.load_block_entity(CHEST, from_snbt(items).unwrap());
    sim.mine(CHEST);
    let boxes: Vec<&Stack> = sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            rdk_sim::EntityKind::Item { stack, .. } => Some(stack),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 1);
    let have = from_snbt(boxes[0].components.as_deref().unwrap()).unwrap();
    let want = r#"{"minecraft:container":[{slot:5,item:{id:"minecraft:egg",count:3}}],"minecraft:custom_name":"Eggs"}"#;
    assert_eq!(have, from_snbt(want).unwrap());
}

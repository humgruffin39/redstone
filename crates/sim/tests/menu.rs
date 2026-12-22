//! Clicking in menus: `AbstractContainerMenu.doClick`, and the slots of the containers redstone
//! reads and feeds. Expected values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::menu::{ContainerInput as Input, SLOT_CLICKED_OUTSIDE as OUTSIDE};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

const AT: Pos = Pos::new(0, 1, 0);
const OUTPUT: Pos = Pos::new(0, 1, 2);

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

fn stack(sim: &Sim, item: &str, count: u32) -> Stack {
    Stack { count, ..sim.held(item) }
}

/// A player with `block`'s menu open and `hotbar` in its first slots.
fn open(sim: &mut Sim, block: &str, creative: bool, hotbar: &[(&str, u32)]) -> u64 {
    put(sim, AT, block);
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions { creative, ..Default::default() });
    for (slot, &(item, count)) in hotbar.iter().enumerate() {
        let st = stack(sim, item, count);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    assert!(sim.player_open_container(p, AT));
    p
}

/// The item and count in slot `n` of the menu.
fn at(sim: &Sim, p: u64, n: usize) -> (String, u32) {
    let st = sim.player_menu_slots(p)[n].clone();
    st.map_or((String::new(), 0), |s| (s.item.trim_start_matches("minecraft:").to_string(), s.count))
}

fn held(sim: &Sim, p: u64) -> u32 {
    sim.player_carried(p).map_or(0, |s| s.count)
}

fn thrown(sim: &Sim) -> Vec<u32> {
    let count = |k: &EntityKind| if let EntityKind::Item { stack, .. } = k { Some(stack.count) } else { None };
    sim.entities().iter().filter_map(|e| count(&e.kind)).collect()
}

/// A barrel's hotbar starts at slot 54. The second button takes half rounded up and puts one.
#[test]
fn plain_clicks_take_put_swap_and_throw() {
    let mut sim = sim();
    let p = open(&mut sim, "barrel", false, &[("stone", 5), ("dirt", 7)]);
    assert!(sim.player_click(p, 54, 1, Input::Pickup));
    assert_eq!((held(&sim, p), at(&sim, p, 54).1), (3, 2));
    sim.player_click(p, 0, 1, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1), (2, 1));
    // A different item trades places with the cursor.
    sim.player_click(p, 55, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 55)), (7, ("stone".into(), 2)));
    sim.player_click(p, OUTSIDE, 1, Input::Pickup);
    assert_eq!((held(&sim, p), thrown(&sim)), (6, vec![1]));
    sim.player_click(p, OUTSIDE, 0, Input::Pickup);
    assert_eq!((held(&sim, p), thrown(&sim)), (0, vec![1, 6]));
    assert!(!sim.player_click(p, 63, 0, Input::Pickup));
}

/// `getQuickCraftPlaceCount`: ten over three slots is three each with one left; a drag over a
/// single slot is a plain click.
#[test]
fn a_drag_shares_puts_one_or_fills() {
    let mut sim = sim();
    let p = open(&mut sim, "barrel", true, &[("stone", 10)]);
    sim.player_click(p, 54, 0, Input::Pickup);
    assert!(sim.player_drag(p, 0, &[0, 1, 2, 1]));
    assert_eq!((held(&sim, p), at(&sim, p, 0).1, at(&sim, p, 2).1), (1, 3, 3));
    sim.player_drag(p, 1, &[0]);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1), (0, 4));
    sim.player_click(p, 1, 0, Input::Pickup);
    sim.player_drag(p, 1, &[0, 2]);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1, at(&sim, p, 2).1), (1, 5, 4));
    sim.player_drag(p, 2, &[5, 6]);
    assert_eq!((held(&sim, p), at(&sim, p, 5).1, at(&sim, p, 6).1), (0, 64, 64));
    // The middle button copies a full stack.
    sim.player_click(p, 0, 2, Input::Clone);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1), (64, 5));
}

/// A double click gathers from partly filled slots before full ones, up to a full stack.
#[test]
fn a_double_click_gathers_partial_stacks_first() {
    let mut sim = sim();
    let p = open(&mut sim, "barrel", false, &[("stone", 64), ("stone", 10), ("stone", 20), ("dirt", 3)]);
    sim.player_click(p, 55, 0, Input::Pickup);
    sim.player_click(p, 55, 0, Input::PickupAll);
    assert_eq!((held(&sim, p), at(&sim, p, 54).1, at(&sim, p, 56).1), (64, 30, 0));
    assert_eq!(at(&sim, p, 57).1, 3);
    // Closing gives the cursor's stack back: what fits joins the 30 in the hand.
    assert!(sim.player_close_container(p));
    let bag = sim.player_inventory(p);
    assert_eq!((bag[0].as_ref().unwrap().count, bag[1].as_ref().unwrap().count), (64, 30));
}

#[test]
fn number_keys_trade_and_the_drop_key_throws() {
    let mut sim = sim();
    let p = open(&mut sim, "hopper[enabled=false]", false, &[("stone", 9), ("dirt", 4)]);
    sim.player_click(p, 0, 0, Input::Swap);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 32).1), (9, 0));
    sim.player_click(p, 0, 1, Input::Swap);
    assert_eq!((at(&sim, p, 0), at(&sim, p, 33)), (("dirt".into(), 4), ("stone".into(), 9)));
    sim.player_click(p, 0, 40, Input::Swap);
    assert_eq!((at(&sim, p, 0).1, sim.player_inventory(p)[40].as_ref().unwrap().count), (0, 4));
    sim.player_click(p, 33, 0, Input::Throw);
    sim.player_click(p, 33, 1, Input::Throw);
    assert_eq!(thrown(&sim), [1, 8]);
}

/// `CrafterBlockEntity.getRedstoneSignal` counts the full and the turned off slots; only an empty
/// slot can be turned off, and then takes nothing by hand.
#[test]
fn a_crafter_s_slots_turn_off_and_show_what_it_makes() {
    let mut sim = sim();
    put(&mut sim, Pos::new(0, 1, 1), "comparator[facing=north]");
    put(&mut sim, OUTPUT, "redstone_wire[north=side,south=side]");
    let p = open(&mut sim, "crafter", false, &[("oak_log", 3)]);
    assert!(sim.player_set_crafter_slot(p, 0, false));
    assert!(sim.player_set_crafter_slot(p, 1, false));
    // A shift-click passes the slots turned off.
    assert_eq!(sim.player_quick_move(p, 36), 3);
    assert_eq!((at(&sim, p, 2).1, at(&sim, p, 45)), (3, ("oak_planks".into(), 4)));
    assert!(!sim.player_set_crafter_slot(p, 2, false));
    sim.run(4);
    let power = |sim: &Sim| sim.data().get(sim.get(OUTPUT), "power").unwrap().to_string();
    assert_eq!(power(&sim), "3");
    // The result is only shown.
    sim.player_click(p, 45, 0, Input::Pickup);
    assert_eq!(held(&sim, p), 0);
    sim.player_click(p, 2, 0, Input::Pickup);
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1), (3, 0));
    assert!(sim.player_set_crafter_slot(p, 0, true));
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1), (0, 3));
    sim.run(4);
    assert_eq!(power(&sim), "2");
}

#[test]
fn a_dispenser_tells_its_comparator_of_a_click() {
    let mut sim = sim();
    put(&mut sim, Pos::new(0, 1, 1), "comparator[facing=north]");
    put(&mut sim, OUTPUT, "redstone_wire[north=side,south=side]");
    let p = open(&mut sim, "dropper", false, &[("stone", 64)]);
    assert_eq!(sim.player_quick_move(p, 36), 64);
    sim.run(4);
    // One full slot of nine: 1 + 14 / 9, rounded down.
    assert_eq!(sim.data().get(sim.get(OUTPUT), "power"), Some("2"));
}

/// `AbstractFurnaceMenu.quickMoveStack` and `FurnaceFuelSlot`: what smelts goes on top, fuel
/// below, one bucket at most; `FurnaceResultSlot` takes nothing and gives the experience.
#[test]
fn a_furnace_sorts_shift_clicks_and_gives_its_experience() {
    let mut sim = sim();
    put(&mut sim, AT, "furnace");
    let hotbar = [("raw_iron", 5), ("coal", 6), ("bucket", 16), ("stick", 2), ("stone", 1), ("dirt", 8)];
    let p = open(&mut sim, "furnace", false, &hotbar);
    let tag = r#"{Items:[{Slot:2b,id:"iron_ingot",count:10}],RecipesUsed:{"minecraft:iron_ingot_from_smelting_raw_iron":10}}"#;
    sim.load_block_entity(AT, from_snbt(tag).unwrap());
    assert!(sim.player_open_container(p, AT));
    assert_eq!(sim.player_quick_move(p, 30), 5);
    assert_eq!(sim.player_quick_move(p, 31), 6);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 1).1), (5, 6));
    // Dirt neither smelts nor burns: it goes up to the rows.
    assert_eq!(sim.player_quick_move(p, 35), 8);
    assert_eq!(at(&sim, p, 3), ("dirt".into(), 8));
    sim.player_click(p, 1, 0, Input::Throw);
    sim.player_click(p, 1, 1, Input::Throw);
    sim.player_click(p, 1, 2, Input::Swap);
    assert_eq!((at(&sim, p, 1).1, at(&sim, p, 32).1), (1, 15));
    sim.player_click(p, 33, 0, Input::Pickup);
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 2).1), (2, 10));
    sim.player_click(p, 33, 0, Input::Pickup);
    // Ten at 0.7 each is exactly seven, where the player stands.
    assert_eq!(sim.player_quick_move(p, 2), 10);
    let orbs: Vec<_> = sim
        .entities()
        .iter()
        .filter_map(|e| if let EntityKind::ExperienceOrb { value, .. } = e.kind { Some((value, e.pos)) } else { None })
        .collect();
    assert_eq!(orbs, [(7, [1.5, 1.0, 1.5])]);
}

/// `BrewingStandMenu`: a bottle slot holds one, and blaze powder is fuel before it is a reagent.
#[test]
fn a_brewing_stand_sorts_shift_clicks() {
    let mut sim = sim();
    let p = open(&mut sim, "brewing_stand", false, &[("blaze_powder", 3), ("nether_wart", 4), ("potion", 1), ("dirt", 2)]);
    for slot in [32, 33, 34, 35] {
        sim.player_quick_move(p, slot);
    }
    let want = [("potion", 1), ("", 0), ("", 0), ("nether_wart", 4), ("blaze_powder", 3), ("dirt", 2)];
    let have: Vec<_> = (0..6).map(|n| at(&sim, p, n)).collect();
    assert_eq!(have, want.map(|(i, c)| (i.to_string(), c)));
}

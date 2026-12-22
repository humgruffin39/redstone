//! Clicking in menus: `AbstractContainerMenu.doClick`, and the slots of the containers redstone
//! reads and feeds. Expected values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::menu::{ContainerInput as Input, SLOT_CLICKED_OUTSIDE as OUTSIDE};
use rdk_sim::world::Stack;
use rdk_sim::mob::kinds::HorseExt;
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// Whether the player knows the recipe: only one it does not can be given.
fn knows(sim: &mut Sim, recipe: &str) -> bool {
    !sim.run_command(Pos::new(0, 1, 0), &format!("recipe give @p minecraft:{recipe}")).is_empty()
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
    // `awardUsedRecipesAndPopExperience` teaches what it cooked by.
    assert!(knows(&mut sim, "iron_ingot_from_smelting_raw_iron"));
    assert!(!knows(&mut sim, "gold_ingot_from_smelting_raw_gold"));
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

/// A lectern's page of three gives 1, 8 and 15, each turn a pulse of two ticks out of the block
/// below, and its book comes out into the inventory.
#[test]
fn a_lectern_turns_pages_and_gives_its_book() {
    let mut sim = sim();
    let lamp = AT.below().below();
    put(&mut sim, Pos::new(0, 1, 1), "comparator[facing=north]");
    put(&mut sim, OUTPUT, "redstone_wire[north=side,south=side]");
    put(&mut sim, lamp, "redstone_lamp");
    put(&mut sim, AT, "lectern");
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    assert!(!sim.player_open_container(p, AT));
    put(&mut sim, AT, "lectern[has_book=true]");
    let book = r#"{Book:{id:"minecraft:writable_book",count:1,components:{"minecraft:writable_book_content":{pages:["a","b","c"]}}},Page:0}"#;
    sim.load_block_entity(AT, from_snbt(book).unwrap());
    assert!(sim.player_open_container(p, AT));
    assert_eq!(at(&sim, p, 0).0, "writable_book");
    let state = |sim: &Sim| {
        let read = |pos, key| sim.data().get(sim.get(pos), key).unwrap().to_string();
        (read(OUTPUT, "power"), read(lamp, "lit"), read(AT, "powered"))
    };
    let want = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert!(sim.player_menu_button(p, 2));
    assert_eq!(state(&sim).1, "true");
    sim.run(1);
    assert_eq!(state(&sim).2, "true");
    sim.run(6);
    assert_eq!(state(&sim), want("8", "false", "false"));
    // Past the last page is the last page, and staying there gives no pulse.
    sim.player_menu_button(p, 105);
    sim.run(7);
    sim.player_menu_button(p, 2);
    assert_eq!(state(&sim), want("15", "false", "false"));
    assert!(sim.player_menu_button(p, 3));
    assert_eq!(sim.data().get(sim.get(AT), "has_book"), Some("false"));
    assert_eq!(sim.player_inventory(p)[0].as_ref().unwrap().item, "minecraft:writable_book");
    sim.run(4);
    assert_eq!(state(&sim).0, "0");
    assert!(!sim.player_has_container_open(p, AT));
}

/// A chest minecart opens as a chest and a hopper minecart as a hopper; both close out of reach.
#[test]
fn a_minecart_s_slots_open_until_it_is_out_of_reach() {
    let mut sim = sim();
    let chest = sim.summon_minecart("minecraft:chest_minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let hopper = sim.summon_minecart("minecraft:hopper_minecart", [-1.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    let st = stack(&sim, "stone", 7);
    sim.set_player_inventory_slot(p, 0, Some(st));
    assert!(sim.player_open_vehicle(p, chest));
    assert_eq!(sim.player_menu_slots(p).len(), 63);
    assert_eq!(sim.player_quick_move(p, 54), 7);
    assert_eq!(at(&sim, p, 0).1, 7);
    sim.player_click(p, 0, 0, Input::Pickup);
    assert!(sim.player_open_vehicle(p, hopper));
    assert_eq!(sim.player_menu_slots(p).len(), 41);
    assert_eq!(at(&sim, p, 32).1, 7);
    sim.move_player(p, [20.5, 1.0, 0.5]);
    assert!(sim.player_menu_slots(p).is_empty());
    sim.run(1);
    assert_eq!(sim.player_menu_slots(p).len(), 46);
}

/// `ResultSlot.onTake`: a shift-click crafts until the grid runs out, milk leaves its buckets in
/// the grid, and closing gives the grid back.
#[test]
fn a_crafting_table_crafts_and_keeps_buckets() {
    let mut sim = sim();
    let hotbar = [("milk_bucket", 1), ("sugar", 2), ("egg", 1), ("wheat", 3), ("oak_log", 5)];
    let p = open(&mut sim, "crafting_table", false, &hotbar);
    sim.player_click(p, 41, 0, Input::Pickup);
    sim.player_click(p, 5, 0, Input::Pickup);
    assert_eq!(at(&sim, p, 0), ("oak_planks".into(), 4));
    // A right click still takes the whole result, and it cannot be put back.
    sim.player_click(p, 0, 1, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 5).1), (4, 4));
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 5).1), (8, 3));
    sim.player_click(p, 41, 0, Input::Pickup);
    sim.player_click(p, 0, 0, Input::QuickMove);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 5).1, at(&sim, p, 41).1), (0, 0, 20));
    // Cake: three milk buckets, sugar around an egg, three wheat.
    for (n, item) in [(1, "milk_bucket"), (2, "milk_bucket"), (3, "milk_bucket")] {
        let st = stack(&sim, item, 1);
        sim.set_player_inventory_slot(p, 8, Some(st));
        sim.player_click(p, 45, 0, Input::Pickup);
        sim.player_click(p, n, 0, Input::Pickup);
    }
    for (from, to) in [(38, vec![4, 6]), (39, vec![5]), (40, vec![7, 8, 9])] {
        sim.player_click(p, from, 0, Input::Pickup);
        sim.player_drag(p, 1, &to);
    }
    assert_eq!(at(&sim, p, 0), ("cake".into(), 1));
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!((at(&sim, p, 1).0, at(&sim, p, 4).1, at(&sim, p, 0).1), ("bucket".into(), 0, 0));
    assert!(sim.player_close_container(p));
    let bag = sim.player_inventory(p);
    let count = |id: &str| bag.iter().flatten().filter(|s| s.item == id).map(|s| s.count).sum::<u32>();
    assert_eq!((count("minecraft:cake"), count("minecraft:bucket")), (1, 3));
}

/// `InventoryMenu`: armor and a shield go on by shift-click, one a slot; a binding curse holds
/// them, and the grid of four crafts.
#[test]
fn the_inventory_screen_wears_and_crafts() {
    let mut sim = sim();
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    for (slot, item) in [(0, "iron_helmet"), (1, "shield"), (2, "carved_pumpkin"), (3, "oak_planks"), (4, "iron_boots")] {
        let mut st = stack(&sim, item, if slot == 3 { 5 } else { 1 });
        if slot == 4 {
            st.components = Some(r#"{"minecraft:enchantments":{"minecraft:binding_curse":1}}"#.into());
        }
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    assert_eq!([36, 37, 40].map(|n| sim.player_quick_move(p, n)), [1, 1, 1]);
    let worn = |sim: &Sim, s| sim.living_by_id(p).unwrap().item(s).map(|s| s.item.clone());
    assert_eq!(worn(&sim, Slot::Head).as_deref(), Some("minecraft:iron_helmet"));
    assert_eq!(worn(&sim, Slot::OffHand).as_deref(), Some("minecraft:shield"));
    assert_eq!(sim.player_quick_move(p, 8), 0);
    sim.player_click(p, 8, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 8).1), (0, 1));
    // The pumpkin goes on the head by hand, and only there.
    sim.player_click(p, 38, 0, Input::Pickup);
    sim.player_click(p, 6, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 6).1), (1, 0));
    sim.player_click(p, 5, 0, Input::Pickup);
    assert_eq!(at(&sim, p, 5).0, "carved_pumpkin");
    sim.player_click(p, 36, 0, Input::Pickup);
    sim.player_click(p, 39, 0, Input::Pickup);
    sim.player_drag(p, 1, &[1, 2, 3, 4]);
    assert_eq!(at(&sim, p, 0), ("crafting_table".into(), 1));
    assert_eq!(sim.player_quick_move(p, 0), 1);
    assert_eq!((held(&sim, p), at(&sim, p, 1).1, at(&sim, p, 44).0), (1, 0, "crafting_table".into()));
}

/// `openCustomInventoryScreen`: the inventory key opens what the player rides once it is tame.
#[test]
fn a_rider_opens_the_inventory_of_a_tame_mount() {
    let mut sim = sim();
    let opts = MobOptions { no_ai: true, reason: None, age: Some(0), ..Default::default() };
    let donkey = sim.summon_mob("donkey", [0.5, 1.0, 0.5], &opts).unwrap();
    let i = sim.entities().iter().position(|e| e.uid == donkey).unwrap();
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    assert!(!sim.player_open_ridden_inventory(p));
    sim.interact_mob(donkey, p, Slot::MainHand);
    assert!(!sim.player_open_ridden_inventory(p));
    sim.mob_ext_mut::<HorseExt>(i).unwrap().tamed = true;
    assert!(sim.player_open_ridden_inventory(p));
    assert_eq!(sim.player_menu_slots(p).len(), 38);
}

/// `HorseInventoryMenu`: a donkey's saddle and chests; with chests put on it is another container.
#[test]
fn a_donkey_carries_a_saddle_and_chests() {
    let mut sim = sim();
    let opts = MobOptions { no_ai: true, reason: None, age: Some(0), ..Default::default() };
    let donkey = sim.summon_mob("donkey", [0.5, 1.0, 0.5], &opts).unwrap();
    let i = sim.entities().iter().position(|e| e.uid == donkey).unwrap();
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions { crouching: true, ..Default::default() });
    sim.mob_ext_mut::<HorseExt>(i).unwrap().tamed = true;
    for (slot, item) in ["saddle", "diamond_horse_armor", "stone"].into_iter().enumerate() {
        let st = stack(&sim, item, 1);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    assert!(sim.interact_mob(donkey, p, Slot::MainHand));
    assert_eq!(sim.player_menu_slots(p).len(), 38);
    assert_eq!(sim.player_quick_move(p, 29), 1);
    assert_eq!(at(&sim, p, 0).0, "saddle");
    let donkey_item = |sim: &Sim, s| sim.living_by_id(donkey).unwrap().item(s).map(|s| s.item.clone());
    assert_eq!(donkey_item(&sim, Slot::Saddle).as_deref(), Some("minecraft:saddle"));
    // Only a horse wears the armor; with no chests the click moves it between rows.
    sim.player_quick_move(p, 30);
    assert_eq!((at(&sim, p, 1).1, at(&sim, p, 2).0), (0, "diamond_horse_armor".into()));
    sim.mob_ext_mut::<HorseExt>(i).unwrap().inventory = vec![None; 15];
    assert!(sim.player_menu_slots(p).is_empty());
    sim.run(1);
    assert_eq!(sim.player_menu_slots(p).len(), 46);
    assert!(sim.interact_mob(donkey, p, Slot::MainHand));
    assert_eq!(sim.player_menu_slots(p).len(), 53);
    assert_eq!(sim.player_quick_move(p, 46), 1);
    assert_eq!(at(&sim, p, 2).0, "stone");
    assert!(sim.mob_ext::<HorseExt>(i).unwrap().inventory[0].is_some());
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!((held(&sim, p), donkey_item(&sim, Slot::Saddle)), (1, None));
}

/// `BundleItem.overrideStackedOnOther` and `overrideOtherStackedOnMe`: a bundle holds one stack's
/// weight, newest first; a right click takes out the first or the picked one.
#[test]
fn a_bundle_takes_and_gives_items_by_clicks() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    for (slot, item, n) in [(9, "bundle", 1), (10, "stone", 40), (11, "egg", 16), (12, "shulker_box", 1)] {
        let st = stack(&sim, item, n);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    // The bundle on the cursor takes the 40 stone, 6 of the 16 eggs (24/64 left) and no box.
    sim.player_click(p, 9, 0, Input::Pickup);
    for slot in [10, 11, 12] {
        sim.player_click(p, slot, 0, Input::Pickup);
    }
    assert_eq!([10, 11, 12].map(|n| at(&sim, p, n).1), [0, 10, 1]);
    assert_eq!(held(&sim, p), 1);
    // A right click puts the last taken down.
    sim.player_click(p, 13, 1, Input::Pickup);
    assert_eq!(at(&sim, p, 13), ("egg".into(), 6));
    sim.player_click(p, 9, 0, Input::Pickup);
    // Then what is on the cursor goes in the bundle lying there.
    sim.player_click(p, 13, 0, Input::Pickup);
    sim.player_click(p, 9, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 9).0), (0, "bundle".into()));
    sim.player_select_bundle_item(p, 9, 1);
    sim.player_click(p, 9, 1, Input::Pickup);
    assert_eq!(held(&sim, p), 40);
    sim.player_click(p, 10, 0, Input::Pickup);
    assert_eq!(at(&sim, p, 10).0, "stone");
    sim.player_click(p, 9, 1, Input::Pickup);
    assert_eq!(held(&sim, p), 6);
    sim.player_click(p, 14, 0, Input::Pickup);
    // Emptied, it is as a new one.
    assert_eq!(sim.player_menu_slots(p)[9].as_ref().unwrap().components, None);
}

/// `BundleItem`: the pitch of each sound but the failed insert's is a draw of the level's
/// generator.
#[test]
fn a_bundle_s_sounds_draw_their_pitch() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    for (slot, item, n) in [(9, "bundle", 1), (10, "stone", 4), (11, "shulker_box", 1), (12, "dirt", 2)] {
        let st = stack(&sim, item, n);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    sim.player_click(p, 9, 0, Input::Pickup);
    // In, refused, out; then the bundle down, dirt in from the cursor, and out onto it.
    let clicks = [(10, 0, 1), (11, 0, 0), (10, 1, 1), (9, 0, 0), (12, 0, 0), (9, 0, 1), (9, 1, 1)];
    for (n, (slot, button, draws)) in clicks.into_iter().enumerate() {
        let mut random = sim.level_random().clone();
        sim.player_click(p, slot, button, Input::Pickup);
        for _ in 0..draws {
            random.next_float();
        }
        assert_eq!(random.next_long(), sim.level_random().clone().next_long(), "click {n}");
    }
    assert_eq!((at(&sim, p, 10).1, held(&sim, p)), (4, 2));
}

/// `LecternBlockEntity.setPage` clamps to -1 in a book without pages, so only the first turn
/// gives a pulse.
#[test]
fn an_empty_book_on_a_lectern_gives_one_pulse() {
    for button in [1, 2] {
        let mut sim = sim();
        put(&mut sim, AT, "lectern[has_book=false]");
        // `setBook` leaves the page at 0, where loading would clamp it.
        let book = sim.held("writable_book");
        assert!(sim.use_item_on(AT, &book, rdk_core::Dir::Up, [0.5, 2.0, 0.5], rdk_core::Dir::North));
        let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
        assert!(sim.player_open_container(p, AT));
        for want in ["true", "false"] {
            sim.player_menu_button(p, button);
            assert_eq!(sim.data().get(sim.get(AT), "powered"), Some(want), "button {button}");
            sim.run(4);
        }
    }
}

/// `Player.remove` closes the menus of a dead player 20 ticks on, and drops what they held.
#[test]
fn a_dead_player_s_cursor_drops() {
    let mut sim = sim();
    let p = open(&mut sim, "crafting_table", false, &[("stone", 5)]);
    sim.player_click(p, 37, 0, Input::Pickup);
    assert_eq!(held(&sim, p), 5);
    assert!(sim.damage_entity(p, "minecraft:generic_kill", f32::MAX));
    sim.run(5);
    assert!(thrown(&sim).is_empty());
    sim.run(20);
    assert_eq!(thrown(&sim), [5]);
}

/// `LecternBlockEntity.loadAdditional` clamps the page of a book without pages to -1, where
/// `setPage` leaves it, so turning gives no pulse; a book just put down starts at 0.
#[test]
fn a_loaded_book_without_pages_gives_no_pulse() {
    let mut sim = sim();
    put(&mut sim, AT, "lectern[has_book=true]");
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    for page in ["", ",Page:0", ",Page:3"] {
        let tag = format!(r#"{{Book:{{id:"minecraft:writable_book",count:1}}{page}}}"#);
        sim.load_block_entity(AT, from_snbt(&tag).unwrap());
        assert!(sim.player_open_container(p, AT));
        for button in [2, 1, 100] {
            sim.player_menu_button(p, button);
            assert_eq!(sim.data().get(sim.get(AT), "powered"), Some("false"), "{page} {button}");
        }
        sim.player_close_container(p);
    }
}

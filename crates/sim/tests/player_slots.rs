//! The recipe book, and what a client does to its inventory outside a menu's clicks. Expected
//! values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

const AT: Pos = Pos::new(0, 1, 0);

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

/// How many of `item` the 36 slots and the off hand hold.
fn count(sim: &Sim, p: u64, item: &str) -> u32 {
    let id = format!("minecraft:{item}");
    sim.player_inventory(p).iter().flatten().filter(|s| s.item == id).map(|s| s.count).sum()
}

/// `ServerPlaceRecipe`: one more with each click, or as many as there are, in the middle of the
/// grid; a recipe with something missing empties the grid.
#[test]
fn the_recipe_book_fills_a_crafting_table() {
    let mut sim = sim();
    let p = open(&mut sim, "crafting_table", false, &[("oak_planks", 10), ("birch_planks", 3)]);
    let grid = |sim: &Sim| (1..10).map(|n| at(sim, p, n).1).collect::<Vec<_>>();
    assert!(sim.player_place_recipe(p, "minecraft:stick", false));
    assert_eq!(grid(&sim), [0, 1, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(at(&sim, p, 0), ("stick".into(), 4));
    assert!(sim.player_place_recipe(p, "minecraft:stick", false));
    assert_eq!(grid(&sim), [0, 2, 0, 0, 2, 0, 0, 0, 0]);
    // Oak alone gives 5 and 5; one of each wood would give 3.
    assert!(sim.player_place_recipe(p, "minecraft:stick", true));
    assert_eq!(grid(&sim), [0, 5, 0, 0, 5, 0, 0, 0, 0]);
    assert_eq!(count(&sim, p, "oak_planks"), 0);
    assert!(!sim.player_place_recipe(p, "minecraft:stick", false));
    assert_eq!(grid(&sim), [0, 5, 0, 0, 5, 0, 0, 0, 0]);
    assert!(sim.player_place_recipe(p, "minecraft:chest", false));
    assert_eq!(grid(&sim), [1, 1, 1, 1, 0, 1, 1, 1, 1]);
    // Which wood goes in is up to the game's hash order: only the sum is certain.
    let planks = |sim: &Sim| count(sim, p, "oak_planks") + count(sim, p, "birch_planks");
    assert_eq!((at(&sim, p, 0).0, planks(&sim)), ("chest".into(), 5));
    assert!(!sim.player_place_recipe(p, "minecraft:torch", false));
    assert_eq!((grid(&sim), at(&sim, p, 0).1, planks(&sim)), (vec![0; 9], 0, 13));
}

/// `StackedContents.RecipePicker`: each ingredient gets an item of its own, one wood each when
/// neither is enough for both, and named items are not used.
#[test]
fn the_recipe_book_shares_items_between_ingredients() {
    let mut sim = sim();
    let p = open(&mut sim, "crafting_table", false, &[("oak_planks", 1), ("birch_planks", 1), ("stone", 1), ("stick", 1)]);
    let named = Stack { components: Some(r#"{"minecraft:custom_name":"a"}"#.into()), ..stack(&sim, "charcoal", 5) };
    sim.set_player_inventory_slot(p, 4, Some(named));
    assert!(sim.player_place_recipe(p, "minecraft:stick", true));
    let mut woods = [at(&sim, p, 2), at(&sim, p, 5)];
    woods.sort();
    assert_eq!(woods, [("birch_planks".into(), 1), ("oak_planks".into(), 1)]);
    assert!(!sim.player_place_recipe(p, "minecraft:torch", true));
    let coal = stack(&sim, "coal", 1);
    sim.set_player_inventory_slot(p, 2, Some(coal));
    assert!(sim.player_place_recipe(p, "minecraft:torch", true));
    assert_eq!((at(&sim, p, 2), at(&sim, p, 5)), (("coal".into(), 1), ("stick".into(), 1)));
    assert_eq!(count(&sim, p, "charcoal"), 5);
}

/// `AbstractFurnaceMenu.handlePlacement`: the ingredient, and the result comes out too.
#[test]
fn the_recipe_book_fills_a_furnace() {
    let mut sim = sim();
    let p = open(&mut sim, "furnace", false, &[("raw_iron", 20)]);
    assert!(sim.player_place_recipe(p, "minecraft:iron_ingot_from_smelting_raw_iron", true));
    assert_eq!((at(&sim, p, 0), count(&sim, p, "raw_iron")), (("raw_iron".into(), 20), 0));
    assert!(!sim.player_place_recipe(p, "minecraft:iron_ingot_from_smelting_iron_ore", false));
    assert_eq!((at(&sim, p, 0).1, count(&sim, p, "raw_iron")), (0, 20));
}

/// `handleSetCreativeModeSlot` sets the inventory screen's slots whatever is open.
#[test]
fn a_creative_player_sets_its_slots() {
    let mut sim = sim();
    let p = open(&mut sim, "chest", true, &[]);
    let st = stack(&sim, "diamond_helmet", 1);
    assert!(sim.player_set_creative_slot(p, 5, Some(st.clone())));
    assert_eq!(sim.living_by_id(p).unwrap().item(Slot::Head).unwrap().item, "minecraft:diamond_helmet");
    assert!(!sim.player_set_creative_slot(p, 46, Some(st.clone())));
    assert!(!sim.player_set_creative_slot(p, 9, Some(Stack { count: 2, ..st })));
    assert_eq!(sim.player_menu_slots(p).len(), 63);
    let q = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    assert!(!sim.player_set_creative_slot(q, 9, None));
}

/// `tryPickItem`: the hotbar slot is selected, an item further in trades places with the first
/// empty one, and only a creative player gets one it has not got.
#[test]
fn the_middle_button_picks_items() {
    let mut sim = sim();
    let p = open(&mut sim, "chest", false, &[("stone", 1), ("dirt", 1)]);
    let gravel = stack(&sim, "gravel", 7);
    sim.set_player_inventory_slot(p, 20, Some(gravel.clone()));
    let hand = |sim: &Sim, p: u64| sim.living_by_id(p).unwrap().item(Slot::MainHand).cloned();
    let dirt = stack(&sim, "dirt", 1);
    assert!(sim.player_pick_item(p, dirt.clone()));
    assert_eq!(hand(&sim, p), Some(dirt.clone()));
    assert!(sim.player_pick_item(p, gravel.clone()));
    assert_eq!(hand(&sim, p), Some(gravel));
    let inventory = sim.player_inventory(p);
    assert_eq!((inventory[1].clone(), inventory[2].as_ref().unwrap().count, inventory[20].clone()), (Some(dirt), 7, None));
    let sand = stack(&sim, "sand", 1);
    assert!(!sim.player_pick_item(p, sand.clone()));
    let q = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions { creative: true, ..Default::default() });
    assert!(sim.player_pick_item(q, sand.clone()));
    assert_eq!(hand(&sim, q), Some(sand));
}

/// `handleEditBook`: pages are written, then the book is signed and is no longer writable.
#[test]
fn a_player_writes_and_signs_a_book() {
    let mut sim = sim();
    let p = open(&mut sim, "chest", false, &[("writable_book", 1), ("stone", 1)]);
    let parsed = |sim: &Sim| {
        let st = sim.player_inventory(p)[0].clone().unwrap();
        (st.item.clone(), rdk_core::nbt::from_snbt(st.components.as_deref().unwrap()).unwrap())
    };
    let want = |s: &str| rdk_core::nbt::from_snbt(s).unwrap();
    assert!(!sim.player_edit_book(p, 1, &["a"], None));
    assert!(sim.player_edit_book(p, 0, &["one", "two"], None));
    let pages = r#"{"minecraft:writable_book_content":{pages:[{raw:"one"},{raw:"two"}]}}"#;
    assert_eq!(parsed(&sim), ("minecraft:writable_book".into(), want(pages)));
    assert!(sim.player_edit_book(p, 0, &["end"], Some("Title")));
    let (item, components) = parsed(&sim);
    assert_eq!(item, "minecraft:written_book");
    let path = |k: &str| rdk_core::nbt::path(&components, &["minecraft:written_book_content", k]).cloned();
    assert_eq!((path("title"), path("pages")), (Some(want(r#"{raw:"Title"}"#)), Some(want(r#"[{raw:"end"}]"#))));
    assert_eq!(rdk_core::nbt::path(&components, &["minecraft:writable_book_content"]), None);
    assert!(!sim.player_edit_book(p, 0, &["more"], None));
}

/// `Bucketable.bucketMobPickup` does not limit a creative player to one bucket of each.
#[test]
fn a_creative_player_gets_a_bucket_for_every_fish() {
    let mut sim = sim();
    let p = open(&mut sim, "chest", true, &[("water_bucket", 1)]);
    for _ in 0..2 {
        let cod = sim.summon_mob("cod", [0.5, 1.0, 2.5], &MobOptions::default()).unwrap();
        assert!(sim.interact_mob(cod, p, Slot::MainHand));
    }
    assert_eq!((count(&sim, p, "water_bucket"), count(&sim, p, "cod_bucket")), (1, 2));
}

/// `BundleItem.dropContent`: a bundle emptied by use is as a new one.
#[test]
fn a_bundle_emptied_by_use_is_as_new() {
    let mut sim = sim();
    let p = open(&mut sim, "chest", false, &[]);
    let full = r#"{"minecraft:bundle_contents":[{id:"minecraft:stone",count:3}]}"#;
    let bundle = Stack { components: Some(full.into()), ..stack(&sim, "bundle", 1) };
    sim.set_player_inventory_slot(p, 0, Some(bundle));
    sim.player_use_item(p, Slot::MainHand);
    sim.run(2);
    assert_eq!(sim.player_inventory(p)[0].as_ref().unwrap().components, None);
}

/// `limited_crafting`: a recipe makes nothing for a player who does not know it, and one that is
/// crafted without the rule is learnt (`awardUsedRecipes`).
#[test]
fn limited_crafting_makes_only_what_a_player_knows() {
    let mut sim = sim();
    let p = open(&mut sim, "crafting_table", false, &[("oak_planks", 10)]);
    let rule = |sim: &mut Sim, on: bool| {
        assert!(sim.run_command(Pos::new(0, 1, 0), &format!("gamerule limited_crafting {on}")).is_empty());
    };
    rule(&mut sim, true);
    let lay = |sim: &mut Sim| {
        // A plank in the middle of the grid and one above it.
        sim.player_click(p, 37, 0, rdk_sim::menu::ContainerInput::Pickup);
        sim.player_click(p, 2, 1, rdk_sim::menu::ContainerInput::Pickup);
        sim.player_click(p, 5, 1, rdk_sim::menu::ContainerInput::Pickup);
        sim.player_click(p, 37, 0, rdk_sim::menu::ContainerInput::Pickup);
    };
    lay(&mut sim);
    assert_eq!((at(&sim, p, 2).1, at(&sim, p, 5).1, at(&sim, p, 0).1), (1, 1, 0));
    assert!(!sim.player_place_recipe(p, "minecraft:stick", false));
    rule(&mut sim, false);
    assert!(sim.player_place_recipe(p, "minecraft:stick", false));
    assert_eq!(at(&sim, p, 0), ("stick".into(), 4));
    sim.player_click(p, 0, 0, rdk_sim::menu::ContainerInput::QuickMove);
    rule(&mut sim, true);
    assert!(sim.player_place_recipe(p, "minecraft:stick", false));
    assert_eq!(at(&sim, p, 0), ("stick".into(), 4));
    assert!(!sim.player_place_recipe(p, "minecraft:chest", false));
}

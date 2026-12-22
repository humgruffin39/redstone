//! The menus of blocks that work on items: anvil, grindstone, smithing table, stonecutter,
//! enchanting table, loom, cartography table and beacon. Expected values are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::recipes::{Recipe, RecipeKind};
use rdk_core::{BlockState, Pos};
use rdk_sim::menu::ContainerInput as Input;
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim};
use serde_json::json;
use std::sync::{Arc, OnceLock};

const AT: Pos = Pos::new(0, 1, 0);

fn sim() -> Sim {
    sim_with(data().clone())
}

fn data() -> &'static Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(read()))
}

/// The game data as it is dumped.
fn dump() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

/// The game data, with the few of the game's own recipes and patterns these tests need where it
/// was dumped before they were.
fn read() -> GameData {
    let mut d = dump();
    for r in [
        json!({ "id": "minecraft:stone_slab_from_stone_stonecutting", "type": "minecraft:stonecutting",
            "ingredient": "minecraft:stone", "result": { "id": "minecraft:stone_slab", "count": 2 } }),
        json!({ "id": "minecraft:stone_stairs_from_stone_stonecutting", "type": "minecraft:stonecutting",
            "ingredient": "minecraft:stone", "result": { "id": "minecraft:stone_stairs" } }),
        json!({ "id": "minecraft:netherite_sword_smithing", "type": "minecraft:smithing_transform",
            "template": "minecraft:netherite_upgrade_smithing_template", "base": "minecraft:diamond_sword",
            "addition": "#minecraft:netherite_tool_materials", "result": { "id": "minecraft:netherite_sword" } }),
    ] {
        let r = Recipe::from_json(&r).unwrap();
        if d.recipes.iter().all(|had| had.id != r.id) {
            d.recipes.push(r);
        }
    }
    let ids = |l: &[&str]| l.iter().map(|p| format!("minecraft:{p}")).collect::<Vec<_>>();
    d.registry_tags.entry("minecraft:banner_pattern".into()).or_insert_with(|| {
        let tags = [("no_item_required", ids(&["square_bottom_left", "stripe_bottom"])), ("pattern_item/creeper", ids(&["creeper"]))];
        tags.into_iter().map(|(t, l)| (format!("minecraft:{t}"), l)).collect()
    });
    d
}

/// The game data alone, or `None` where it was dumped before what the benches read was.
fn real() -> Option<Arc<GameData>> {
    static DATA: OnceLock<Option<Arc<GameData>>> = OnceLock::new();
    DATA.get_or_init(|| Some(dump()).filter(|d| d.has_component_defaults("minecraft:dye")).map(Arc::new)).clone()
}

/// The loom's button for `pattern` without a pattern item.
fn pattern_button(sim: &Sim, pattern: &str) -> i32 {
    let patterns = sim.data().registry_tag("minecraft:banner_pattern", "minecraft:no_item_required");
    patterns.iter().position(|p| p.trim_start_matches("minecraft:") == pattern).expect("the pattern") as i32
}

/// The stonecutter's button for cutting stone into `result`.
fn cut_button(sim: &Sim, result: &str) -> i32 {
    let of_stone = |r: &&Recipe| matches!(&r.kind, RecipeKind::Special(ty, v) if ty == "stonecutting" && v["ingredient"] == "minecraft:stone");
    let made = |r: &Recipe| r.result.as_deref().map(|m| m.trim_start_matches("minecraft:")) == Some(result);
    sim.data().recipes.iter().filter(of_stone).position(made).expect("the recipe") as i32
}

fn sim_with(data: Arc<GameData>) -> Sim {
    let mut rules = Rules::detect(&data);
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

fn give(sim: &mut Sim, p: u64, slot: usize, item: &str, count: u32, components: &str) {
    let st = Stack { components: Some(components.to_string()), ..stack(sim, item, count) };
    sim.set_player_inventory_slot(p, slot, Some(st));
}

fn components(sim: &Sim, p: u64, n: usize) -> String {
    sim.player_menu_slots(p)[n].as_ref().and_then(|s| s.components.clone()).unwrap_or_default()
}

fn levels(sim: &mut Sim, p: u64, level: i32) {
    sim.player_by_id_mut(p).unwrap().experience.level = level;
}

/// Whether the player knows the recipe: only one it does not can be given.
fn knows(sim: &mut Sim, recipe: &str) -> bool {
    !sim.run_command(Pos::new(0, 1, 0), &format!("recipe give @p minecraft:{recipe}")).is_empty()
}

fn damage(sim: &Sim, p: u64, n: usize) -> i32 {
    let components = rdk_core::nbt::from_snbt(&components(sim, p, n)).unwrap();
    match rdk_core::nbt::path(&components, &["minecraft:damage"]) {
        Some(rdk_core::nbt::Nbt::Int(n)) => *n,
        _ => 0,
    }
}

/// `AnvilMenu`: an ingot mends a quarter of the sword's 250 and costs a level, a name one more;
/// too few levels leave the result where it is.
#[test]
fn an_anvil_repairs_and_renames_for_levels() {
    let mut sim = sim();
    let p = open(&mut sim, "anvil", false, &[("stone", 1), ("iron_ingot", 6)]);
    give(&mut sim, p, 0, "iron_sword", 1, r#"{"minecraft:damage":200}"#);
    sim.player_click(p, 30, 0, Input::QuickMove);
    sim.player_click(p, 31, 0, Input::QuickMove);
    // 200, 138, 76, 14, 0.
    assert_eq!((sim.player_anvil_cost(p), damage(&sim, p, 2)), (4, 0));
    assert!(components(&sim, p, 2).contains("repair_cost"));
    assert!(sim.player_rename_item(p, "Edge"));
    assert!(!sim.player_rename_item(p, "Edge"));
    assert!(!sim.player_rename_item(p, &"x".repeat(51)));
    assert_eq!(sim.player_anvil_cost(p), 5);
    levels(&mut sim, p, 4);
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!(held(&sim, p), 0);
    levels(&mut sim, p, 7);
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!(held(&sim, p), 1);
    assert!(sim.player_carried(p).unwrap().components.as_ref().unwrap().contains("Edge"));
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 1).1, at(&sim, p, 2).1), (0, 2, 0));
    assert_eq!(sim.player_experience(p).unwrap().level, 2);
}

/// `createResult`: equal levels make the next one, at half a book's fee and at least one a level;
/// smite does not go with sharpness, and a stack of enchanted things is too expensive.
#[test]
fn an_anvil_joins_enchantments() {
    let mut sim = sim();
    let p = open(&mut sim, "anvil", false, &[]);
    give(&mut sim, p, 0, "iron_sword", 1, r#"{"minecraft:enchantments":{"minecraft:sharpness":3}}"#);
    give(&mut sim, p, 1, "enchanted_book", 1, r#"{"minecraft:stored_enchantments":{"minecraft:sharpness":3}}"#);
    give(&mut sim, p, 2, "enchanted_book", 1, r#"{"minecraft:stored_enchantments":{"minecraft:smite":1}}"#);
    sim.player_click(p, 30, 0, Input::QuickMove);
    sim.player_click(p, 31, 0, Input::QuickMove);
    assert_eq!(sim.player_anvil_cost(p), 4);
    let made = components(&sim, p, 2);
    assert!(made.contains("sharpness") && made.contains('4'), "{made}");
    sim.player_click(p, 1, 0, Input::QuickMove);
    sim.player_click(p, 32, 0, Input::QuickMove);
    assert_eq!((sim.player_anvil_cost(p), at(&sim, p, 2).1), (0, 0));
}

/// `GrindstoneMenu`: two swords join with a twentieth more, and sharpness III, worth 23, gives 12
/// experience and up to 11 more.
#[test]
fn a_grindstone_joins_and_pays_out_experience() {
    let mut sim = sim();
    let p = open(&mut sim, "grindstone", false, &[("stone", 1)]);
    sim.player_click(p, 30, 0, Input::QuickMove);
    assert_eq!(at(&sim, p, 0).1, 0);
    let worn = r#"{"minecraft:damage":200,"minecraft:enchantments":{"minecraft:sharpness":3,"minecraft:vanishing_curse":1}}"#;
    give(&mut sim, p, 0, "iron_sword", 1, worn);
    give(&mut sim, p, 1, "iron_sword", 1, r#"{"minecraft:damage":200}"#);
    sim.player_click(p, 30, 0, Input::QuickMove);
    sim.player_click(p, 31, 0, Input::QuickMove);
    // 250 less 50, 50 and 12.
    assert_eq!(damage(&sim, p, 2), 138);
    let made = components(&sim, p, 2);
    assert!(made.contains("vanishing_curse") && !made.contains("sharpness"), "{made}");
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1, at(&sim, p, 1).1), (1, 0, 0));
    let orbs = |e: &rdk_sim::Entity| if let EntityKind::ExperienceOrb { value, count, .. } = e.kind { value * count } else { 0 };
    let experience: i32 = sim.entities().iter().map(orbs).sum();
    assert!((12..=23).contains(&experience), "{experience}");
}

/// `EnchantmentMenu`: seed 0 offers 2, 2 and 6 levels alone and 8, 13 and 30 among 15 bookshelves,
/// worked out with Java's generator; the third offer takes three levels and three lapis.
#[test]
fn an_enchanting_table_offers_and_enchants() {
    let mut sim = sim();
    let p = open(&mut sim, "enchanting_table", false, &[("book", 3), ("lapis_lazuli", 5)]);
    sim.player_click(p, 29, 0, Input::QuickMove);
    sim.player_click(p, 30, 0, Input::QuickMove);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 29).1, at(&sim, p, 1).1), (1, 2, 5));
    let costs = |sim: &Sim| sim.player_enchanting_offers(p).map(|o| o.0);
    assert_eq!(costs(&sim), [2, 2, 6]);
    for n in 0..15 {
        let (x, z) = [(-2, -1), (-2, 0), (-2, 1), (2, -1), (2, 0), (2, 1), (-1, -2), (0, -2)][n % 8];
        put(&mut sim, Pos::new(x, 1 + n as i32 / 8, z), "bookshelf");
    }
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!(costs(&sim), [0, 0, 0]);
    sim.player_click(p, 0, 0, Input::Pickup);
    assert_eq!(costs(&sim), [8, 13, 30]);
    levels(&mut sim, p, 29);
    assert!(!sim.player_menu_button(p, 2));
    levels(&mut sim, p, 30);
    let shown = sim.player_enchanting_offers(p)[2].1.clone().unwrap();
    let mut random = sim.level_random().clone();
    assert!(sim.player_menu_button(p, 2));
    // The sound's pitch.
    random.next_float();
    assert_eq!(random.next_long(), sim.level_random().clone().next_long());
    assert_eq!((at(&sim, p, 0).0, at(&sim, p, 1).1), ("enchanted_book".into(), 2));
    assert!(components(&sim, p, 0).contains(&shown.0));
    let player = sim.player_by_id_mut(p).unwrap();
    assert_eq!(player.experience.level, 27);
    assert_ne!(player.enchantment_seed, 0);
}

/// `StonecutterMenu` cuts one stone at a time by the recipe chosen, and `SmithingMenu` keeps the
/// sword's enchantments.
#[test]
fn a_stonecutter_cuts_and_a_smithing_table_upgrades() {
    let mut sim = sim();
    let p = open(&mut sim, "stonecutter", false, &[("stone", 3)]);
    sim.player_click(p, 29, 0, Input::QuickMove);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 1).1), (3, 0));
    let (slab, stairs) = (cut_button(&sim, "stone_slab"), cut_button(&sim, "stone_stairs"));
    assert!(sim.player_menu_button(p, slab));
    assert!(!sim.player_menu_button(p, slab));
    assert_eq!(at(&sim, p, 1), ("stone_slab".into(), 2));
    sim.player_click(p, 1, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1, at(&sim, p, 1).1), (2, 2, 2));
    // `awardUsedRecipes`: what was cut is learnt, and what was not is not.
    assert!(knows(&mut sim, "stone_slab_from_stone_stonecutting"));
    assert!(!knows(&mut sim, "stone_stairs_from_stone_stonecutting"));
    assert!(sim.player_menu_button(p, stairs));
    assert_eq!(at(&sim, p, 1), ("stone_stairs".into(), 1));

    put(&mut sim, AT, "smithing_table");
    assert!(sim.player_open_container(p, AT));
    let kept = r#"{"minecraft:enchantments":{"minecraft:sharpness":3}}"#;
    give(&mut sim, p, 0, "diamond_sword", 1, kept);
    for (slot, item) in [(1, "netherite_ingot"), (2, "netherite_upgrade_smithing_template"), (3, "dirt")] {
        let st = stack(&sim, item, 1);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    for n in 31..=34 {
        sim.player_click(p, n, 0, Input::QuickMove);
    }
    assert_eq!([0, 1, 2].map(|n| at(&sim, p, n).1), [1, 1, 1]);
    assert_eq!((at(&sim, p, 3).0, components(&sim, p, 3)), ("netherite_sword".into(), kept.into()));
    sim.player_click(p, 3, 0, Input::Pickup);
    assert_eq!([0, 1, 2, 3].map(|n| at(&sim, p, n).1), [0; 4]);
    assert!(knows(&mut sim, "netherite_sword_smithing"));
}

/// `CartographyTableMenu` and `MapItem.onCraftedPostProcess`: paper gives a map a scale larger with
/// data of its own once it is taken, glass locks one, an empty map copies it, and a locked map or
/// one of scale 4 goes no further.
#[test]
fn a_cartography_table_scales_locks_and_copies_maps() {
    for (with, input) in [
        ("paper", Input::Pickup),
        ("paper", Input::QuickMove),
        ("paper", Input::Swap),
        ("glass_pane", Input::Pickup),
        ("map", Input::QuickMove),
    ] {
        let mut sim = sim();
        let map = sim.create_map(0, 0, 3, true, false);
        let p = open(&mut sim, "cartography_table", false, &[("stone", 1), (with, 2)]);
        sim.set_player_inventory_slot(p, 0, Some(map.clone()));
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_click(p, 31, 0, Input::QuickMove);
        // Key 6 swaps into an empty slot of the hotbar.
        sim.player_click(p, 2, if input == Input::Swap { 5 } else { 0 }, input);
        assert_eq!([0, 1, 2].map(|n| at(&sim, p, n).1), [0, 1, 0], "{with} {input:?}");
        let slots = sim.player_menu_slots(p);
        let got = sim.player_carried(p).or_else(|| slots.iter().rev().flatten().find(|s| s.item.ends_with("filled_map")).cloned());
        let got = got.expect("a map");
        let data = sim.map_data(&got).expect("its data");
        assert_eq!((data.scale, data.locked), (if with == "paper" { 4 } else { 3 }, with == "glass_pane"));
        assert_eq!((got.count, got.components == map.components), if with == "map" { (2, true) } else { (1, false) });
        assert!(!got.components.unwrap().contains("post_processing"));
        assert_eq!(sim.map_data(&map).map(|d| (d.scale, d.locked)), Some((3, false)), "the old map stays");
    }
    let mut sim = sim();
    let (mut locked, large) = (sim.create_map(0, 0, 0, true, false), sim.create_map(0, 0, 4, true, false));
    sim.lock_map(&mut locked);
    for (map, with) in [(&locked, "paper"), (&locked, "glass_pane"), (&large, "paper")] {
        let p = open(&mut sim, "cartography_table", false, &[("stone", 1), (with, 1)]);
        sim.set_player_inventory_slot(p, 0, Some(map.clone()));
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_click(p, 31, 0, Input::QuickMove);
        assert_eq!([0, 1, 2].map(|n| at(&sim, p, n).1), [1, 1, 0], "{with}");
    }
}

/// `MapExtendingRecipe`: a map in eight papers, in a crafting table and in a crafter, unless it is
/// of scale 4 already.
#[test]
fn paper_around_a_map_makes_it_larger() {
    for scale in [0, 4] {
        let mut sim = sim();
        let map = sim.create_map(0, 0, scale, true, false);
        let p = open(&mut sim, "crafting_table", false, &[("paper", 8)]);
        sim.player_close_container(p);
        let paper = Some(stack(&sim, "paper", 1));
        for n in 0..9 {
            sim.set_player_inventory_slot(p, n, if n == 4 { Some(map.clone()) } else { paper.clone() });
        }
        assert!(sim.player_open_container(p, AT));
        for n in 0..9 {
            sim.player_click(p, 37 + n, 0, Input::Pickup);
            sim.player_click(p, 1 + n, 0, Input::Pickup);
        }
        assert_eq!(at(&sim, p, 0).1, if scale == 0 { 1 } else { 0 });
        sim.player_click(p, 0, 0, Input::Pickup);
        let got = sim.player_carried(p);
        assert_eq!(got.and_then(|m| sim.map_data(&m).map(|d| d.scale)), (scale == 0).then_some(1));

        put(&mut sim, Pos::new(3, 1, 3), "crafter[orientation=up_north]");
        let items: Vec<String> = (0..9)
            .map(|n| {
                let (item, components) = if n == 4 { ("filled_map", map.components.as_ref()) } else { ("paper", None) };
                let c = components.map_or(String::new(), |c| format!(",components:{c}"));
                format!(r#"{{Slot:{n}b,id:"minecraft:{item}",count:1{c}}}"#)
            })
            .collect();
        let tag = rdk_core::nbt::from_snbt(&format!("{{Items:[{}]}}", items.join(","))).unwrap();
        sim.load_block_entity(Pos::new(3, 1, 3), tag);
        let power = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
        sim.set(Pos::new(4, 1, 3), power);
        sim.run(8);
        let thrown: Vec<Stack> = sim
            .entities()
            .iter()
            .filter_map(|e| if let EntityKind::Item { stack, .. } = &e.kind { Some(stack.clone()) } else { None })
            .collect();
        assert_eq!(thrown.len(), (scale == 0) as usize);
        assert!(thrown.iter().all(|m| sim.map_data(m).is_some_and(|d| d.scale == 1)));
    }
}

/// `LoomMenu`: several patterns wait for a choice, a pattern item's only one is chosen at once.
#[test]
fn a_loom_adds_a_pattern() {
    let mut sim = sim();
    let p = open(&mut sim, "loom", false, &[("white_banner", 2), ("red_dye", 2), ("creeper_banner_pattern", 1)]);
    sim.player_click(p, 31, 0, Input::QuickMove);
    sim.player_click(p, 32, 0, Input::QuickMove);
    assert_eq!(at(&sim, p, 3).1, 0);
    let stripe = pattern_button(&sim, "stripe_bottom");
    assert!(sim.player_menu_button(p, stripe));
    assert!(components(&sim, p, 3).contains("stripe_bottom"));
    sim.player_click(p, 33, 0, Input::QuickMove);
    let made = components(&sim, p, 3);
    assert!(made.contains("minecraft:creeper") && made.contains("red"), "{made}");
    sim.player_click(p, 3, 0, Input::Pickup);
    assert_eq!([0, 1, 2].map(|n| at(&sim, p, n).1), [1, 1, 1]);
}

/// `BeaconBlockEntity`: one layer of iron is a level, which gives speed for 220 ticks every 80;
/// its menu takes one ingot, and throws it if nothing is chosen.
#[test]
fn a_beacon_takes_an_ingot_and_gives_speed() {
    let mut sim = sim();
    for x in -1..=1 {
        for z in -1..=1 {
            put(&mut sim, Pos::new(x, 0, z), "iron_block");
        }
    }
    let p = open(&mut sim, "beacon", false, &[("iron_ingot", 1), ("iron_ingot", 1)]);
    sim.run(165);
    assert_eq!(sim.beacon_levels(AT), 1);
    assert!(!sim.player_set_beacon(p, Some("minecraft:speed"), None));
    sim.player_click(p, 28, 0, Input::QuickMove);
    assert_eq!(at(&sim, p, 0), ("iron_ingot".into(), 1));
    assert!(!sim.player_set_beacon(p, Some("minecraft:strength"), None));
    assert!(sim.player_set_beacon(p, Some("minecraft:speed"), None));
    assert_eq!(at(&sim, p, 0).1, 0);
    let speed = |sim: &Sim| sim.living_by_id(p).unwrap().effect("minecraft:speed").cloned();
    let most = (0..80).filter_map(|_| {
        sim.run(1);
        speed(&sim).map(|e| (e.duration, e.amplifier, e.ambient))
    });
    let first = most.into_iter().next().expect("speed");
    assert!((219..=220).contains(&first.0) && first.1 == 0 && first.2, "{first:?}");
    sim.player_click(p, 29, 0, Input::QuickMove);
    sim.player_close_container(p);
    let items = sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::Item { .. })).count();
    assert_eq!(items, 1);
    // A block that lets no light through over it ends the beam, and with it the effect.
    put(&mut sim, AT.above(), "stone");
    sim.run(305);
    assert!(speed(&sim).is_none());
}

/// `MapItem.onCraftedPostProcess`: a map zooms out with paper and locks with glass only once it
/// is taken, and a locked one does neither again.
#[test]
fn a_cartography_table_zooms_out_and_locks_maps() {
    let mut sim = sim();
    let p = open(&mut sim, "cartography_table", false, &[("stone", 1), ("paper", 2), ("glass_pane", 2), ("map", 1)]);
    let map = sim.create_map(0, 0, 0, true, false);
    sim.set_player_inventory_slot(p, 0, Some(map.clone()));
    // The hotbar is slots 30 to 38.
    for slot in [30, 31] {
        sim.player_quick_move(p, slot);
    }
    let shown = sim.player_menu_slots(p)[2].clone().unwrap();
    assert_eq!(sim.map_data(&shown).unwrap().scale, 0);
    sim.player_click(p, 2, 0, Input::Pickup);
    let zoomed = sim.player_carried(p).unwrap().clone();
    let scale = |sim: &Sim, st: &Stack| sim.map_data(st).map(|d| (d.scale, d.locked));
    assert_eq!((scale(&sim, &map), scale(&sim, &zoomed)), (Some((0, false)), Some((1, false))));
    assert!(!zoomed.components.as_ref().unwrap().contains("post_processing"));
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 1).1, at(&sim, p, 2).1), (0, 1, 0));
    // Lock it, shift-clicking the result out into the last slot of the hotbar.
    sim.player_click(p, 0, 0, Input::Pickup);
    sim.player_quick_move(p, 1);
    sim.player_quick_move(p, 32);
    sim.player_quick_move(p, 2);
    let locked = sim.player_menu_slots(p)[38].clone().unwrap();
    assert_eq!(scale(&sim, &locked), Some((1, true)));
    assert_eq!(scale(&sim, &zoomed), Some((1, false)));
    // Only a copy can be made of it.
    sim.player_quick_move(p, 38);
    assert_eq!((at(&sim, p, 1).0, at(&sim, p, 2).1), ("glass_pane".into(), 0));
    sim.player_quick_move(p, 1);
    sim.player_quick_move(p, 33);
    assert_eq!(at(&sim, p, 2), ("filled_map".into(), 2));
}

/// `ItemStack.getCustomName`: a written book goes by its title, so that name costs nothing.
#[test]
fn an_anvil_takes_a_books_title_for_its_name() {
    let mut sim = sim();
    let p = open(&mut sim, "anvil", false, &[]);
    let book = r#"{"minecraft:written_book_content":{title:{raw:"Tides"},author:"A",pages:[]}}"#;
    give(&mut sim, p, 0, "written_book", 1, book);
    sim.player_click(p, 30, 0, Input::QuickMove);
    sim.player_rename_item(p, "Tides");
    assert_eq!((sim.player_anvil_cost(p), at(&sim, p, 2).1), (0, 0));
    sim.player_rename_item(p, "Waves");
    assert_eq!((sim.player_anvil_cost(p), at(&sim, p, 2).1), (1, 1));
}

/// `CartographyTableMenu`'s result slot crafts the stack a creative player copies.
#[test]
fn a_copied_map_result_is_a_new_map() {
    let mut sim = sim();
    let p = open(&mut sim, "cartography_table", true, &[("stone", 1), ("paper", 2)]);
    let map = sim.create_map(0, 0, 0, true, false);
    sim.set_player_inventory_slot(p, 0, Some(map.clone()));
    for slot in [30, 31] {
        sim.player_quick_move(p, slot);
    }
    sim.player_click(p, 2, 2, Input::Clone);
    let copy = sim.player_carried(p).unwrap().clone();
    assert_eq!((copy.count, sim.map_data(&copy).unwrap().scale), (64, 1));
    assert_eq!(sim.map_data(&map).unwrap().scale, 0);
    assert!(!copy.components.unwrap().contains("post_processing"));
}

/// Game data with these components and names of its items, as the bench mod dumps them, and with
/// no others of what the benches read.
fn dumped(own: &[(&str, &str, serde_json::Value)], names: &[(&str, &str)]) -> Arc<GameData> {
    let mut d = read();
    for it in &mut d.items {
        for k in ["repairable", "dye", "provides_banner_patterns"] {
            it.components.remove(&format!("minecraft:{k}"));
        }
        let id = it.id.trim_start_matches("minecraft:");
        for (_, key, v) in own.iter().filter(|(item, ..)| *item == id) {
            it.components.insert(format!("minecraft:{key}"), v.clone());
        }
        it.name = names.iter().find(|(item, _)| *item == id).map(|(_, n)| n.to_string());
    }
    Arc::new(d)
}

/// `AnvilMenu.createResult`: a name equal to `getHoverName` changes nothing and costs nothing;
/// without the names in the game data that is only noted.
#[test]
fn an_items_own_name_is_no_new_name() {
    let noted = |sim: &Sim| sim.notes().iter().any(|n| n.what.contains("item's own"));
    for (d, want) in [(dumped(&[], &[("diamond_sword", "Diamond Sword")]), 0), (dumped(&[], &[]), 1)] {
        let mut sim = sim_with(d);
        let p = open(&mut sim, "anvil", true, &[("diamond_sword", 1)]);
        sim.player_click(p, 30, 0, Input::QuickMove);
        assert!(sim.player_rename_item(p, "Diamond Sword"));
        assert_eq!((at(&sim, p, 2).1, noted(&sim)), (want, want == 1));
        assert!(sim.player_rename_item(p, "diamond sword"));
        assert_eq!(at(&sim, p, 2).1, 1);
    }
}

/// `Item.getName` of potions, tipped arrows, shields, heads and compasses goes by a component,
/// ahead of the item's `ITEM_NAME`.
#[test]
fn an_item_named_after_its_component_keeps_that_name() {
    let mut d = read();
    d.potion_names = [("minecraft:long_swiftness".to_string(), "swiftness".to_string())].into();
    d.component_names = [
        ("item.minecraft.splash_potion.effect.swiftness", "Splash Potion of Swiftness"),
        ("item.minecraft.tipped_arrow.effect.empty", "Uncraftable Tipped Arrow"),
        ("item.minecraft.shield.lime", "Lime Shield"),
        ("block.minecraft.player_head.named", "%s's Head"),
        ("item.minecraft.lodestone_compass", "Lodestone Compass"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let d = Arc::new(d);
    for (item, components, name) in [
        ("splash_potion", r#"{"minecraft:potion_contents":{potion:"minecraft:long_swiftness"}}"#, "Splash Potion of Swiftness"),
        ("splash_potion", r#"{"minecraft:potion_contents":{custom_name:"odd"}}"#, "item.minecraft.splash_potion.effect.odd"),
        ("tipped_arrow", r#"{"minecraft:potion_contents":{},"minecraft:item_name":"Dart"}"#, "Uncraftable Tipped Arrow"),
        ("shield", r#"{"minecraft:base_color":"lime"}"#, "Lime Shield"),
        ("player_head", r#"{"minecraft:profile":{name:"Alex"}}"#, "Alex's Head"),
        ("compass", r#"{"minecraft:lodestone_tracker":{}}"#, "Lodestone Compass"),
        ("stone", r#"{"minecraft:profile":{name:"Alex"},"minecraft:item_name":"Rock"}"#, "Rock"),
    ] {
        let mut sim = sim_with(d.clone());
        let p = open(&mut sim, "anvil", true, &[]);
        give(&mut sim, p, 0, item, 1, components);
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_rename_item(p, name);
        assert_eq!(at(&sim, p, 2).1, 0, "{name}");
        sim.player_rename_item(p, "Other");
        assert_eq!(at(&sim, p, 2).1, 1, "{name}");
        nothing_missing(&sim);
    }
}

/// `REPAIRABLE`, `DYE` and `PROVIDES_BANNER_PATTERNS` of the items as dumped are taken as they
/// are, and an item without one has none.
#[test]
fn dumped_components_say_what_repairs_dyes_and_patterns() {
    let own = [
        ("diamond_sword", "repairable", serde_json::json!({ "items": "minecraft:stick" })),
        ("red_dye", "dye", serde_json::json!("lime")),
        ("creeper_banner_pattern", "provides_banner_patterns", serde_json::json!("#minecraft:no_item_required")),
    ];
    let d = dumped(&own, &[]);
    for (with, item, repairs) in [("stick", "diamond_sword", true), ("diamond", "diamond_sword", false), ("iron_ingot", "iron_sword", false)] {
        let mut sim = sim_with(d.clone());
        let p = open(&mut sim, "anvil", true, &[("stone", 1), (with, 1)]);
        give(&mut sim, p, 0, item, 1, r#"{"minecraft:damage":200}"#);
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_click(p, 31, 0, Input::QuickMove);
        assert_eq!(at(&sim, p, 2).1 == 1, repairs, "{with} on {item}");
    }
    let mut sim = sim_with(d);
    let p = open(&mut sim, "loom", false, &[("white_banner", 1), ("red_dye", 1), ("creeper_banner_pattern", 1), ("blue_dye", 1)]);
    for n in [31, 32, 33] {
        sim.player_click(p, n, 0, Input::QuickMove);
    }
    let stripe = pattern_button(&sim, "stripe_bottom");
    assert!(sim.player_menu_button(p, stripe));
    let made = components(&sim, p, 3);
    assert!(made.contains("stripe_bottom") && made.contains("lime"), "{made}");
    sim.player_click(p, 1, 0, Input::QuickMove);
    sim.player_click(p, 34, 0, Input::QuickMove);
    assert_eq!(at(&sim, p, 1).1, 0, "a dye without the component does not go in");
}

#[test]
fn missing_recipes_are_noted() {
    let mut old = read();
    old.recipes.retain(|r| !r.id.contains("stonecutting") && !r.id.contains("smithing"));
    let old = Arc::new(old);
    for block in ["stonecutter", "smithing_table"] {
        for (d, missing) in [(data().clone(), false), (old.clone(), true)] {
            let mut sim = sim_with(d);
            open(&mut sim, block, false, &[]);
            assert_eq!(sim.notes().iter().any(|n| n.what.contains("recipes, so nothing is made")), missing, "{block}");
        }
    }
}

/// Without the items' own components the simulator's stand-ins are used, which is noted when the
/// menu opens.
#[test]
fn missing_components_are_noted() {
    let own = [
        ("diamond_sword", "repairable", serde_json::json!({ "items": "minecraft:stick" })),
        ("red_dye", "dye", serde_json::json!("red")),
        ("creeper_banner_pattern", "provides_banner_patterns", serde_json::json!("#minecraft:pattern_item/creeper")),
    ];
    let bare = dumped(&[], &[]);
    for (block, keys) in [("anvil", vec!["repairable"]), ("loom", vec!["dye", "provides_banner_patterns"])] {
        for (d, missing) in [(dumped(&own, &[]), false), (bare.clone(), true)] {
            let mut sim = sim_with(d);
            open(&mut sim, block, false, &[]);
            for k in &keys {
                let what = format!("`minecraft:{k}` components");
                assert_eq!(sim.notes().iter().any(|n| n.what.contains(&what)), missing, "{block} {k}");
            }
        }
    }
}

/// What no bench may say on the game data as it is dumped now.
fn nothing_missing(sim: &Sim) {
    let missing = |n: &&rdk_sim::Note| n.what.contains("the game data") || n.what.contains("cannot tell");
    assert_eq!(sim.notes().iter().find(missing).map(|n| &n.what), None);
}

/// `BannerPatternTagsProvider`: the 32 patterns that need no item in the tag's order, and the one
/// of each pattern item; `Items`: each dye is its color.
#[test]
fn the_games_patterns_and_dyes_are_the_looms() {
    let Some(d) = real() else { return };
    let free = [
        "square_bottom_left", "square_bottom_right", "square_top_left", "square_top_right", "stripe_bottom", "stripe_top",
        "stripe_left", "stripe_right", "stripe_center", "stripe_middle", "stripe_downright", "stripe_downleft",
        "small_stripes", "cross", "straight_cross", "triangle_bottom", "triangle_top", "triangles_bottom", "triangles_top",
        "diagonal_left", "diagonal_up_right", "diagonal_up_left", "diagonal_right", "circle", "rhombus", "half_vertical",
        "half_horizontal", "half_vertical_right", "half_horizontal_bottom", "border", "gradient", "gradient_up",
    ];
    let layer = |sim: &Sim, p: u64| {
        let c = rdk_core::nbt::from_snbt(&components(sim, p, 3)).unwrap();
        let Some(rdk_core::nbt::Nbt::List(l)) = rdk_core::nbt::path(&c, &["minecraft:banner_patterns"]) else { panic!("{c:?}") };
        assert_eq!(l.len(), 1);
        ["pattern", "color"].map(|k| match rdk_core::nbt::path(&l[0], &[k]) {
            Some(rdk_core::nbt::Nbt::String(s)) => s.trim_start_matches("minecraft:").to_string(),
            v => panic!("{v:?}"),
        })
    };
    let mut sim = sim_with(d.clone());
    let p = open(&mut sim, "loom", false, &[("white_banner", 1), ("red_dye", 1)]);
    sim.player_click(p, 31, 0, Input::QuickMove);
    sim.player_click(p, 32, 0, Input::QuickMove);
    for (n, pattern) in free.iter().enumerate() {
        assert!(sim.player_menu_button(p, n as i32), "{pattern}");
        assert_eq!(layer(&sim, p), [*pattern, "red"]);
    }
    assert!(!sim.player_menu_button(p, free.len() as i32));
    nothing_missing(&sim);

    let items = [
        ("flower", "flower"), ("creeper", "creeper"), ("skull", "skull"), ("mojang", "mojang"), ("globe", "globe"),
        ("piglin", "piglin"), ("flow", "flow"), ("guster", "guster"), ("field_masoned", "bricks"),
        ("bordure_indented", "curly_border"),
    ];
    let colors = [
        "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue",
        "brown", "green", "red", "black",
    ];
    for (n, color) in colors.iter().enumerate() {
        let (item, pattern) = items[n % items.len()];
        let mut sim = sim_with(d.clone());
        let (dye, item) = (format!("{color}_dye"), format!("{item}_banner_pattern"));
        let p = open(&mut sim, "loom", false, &[("white_banner", 1), (&dye, 1), (&item, 1)]);
        for slot in 31..=33 {
            sim.player_click(p, slot, 0, Input::QuickMove);
        }
        assert_eq!(layer(&sim, p), [pattern, color]);
        nothing_missing(&sim);
    }
}

/// `VanillaRecipeProvider`'s stonecutting recipes for stone, which `RecipeManager.prepare` sorts
/// by id.
#[test]
fn a_stonecutter_offers_the_games_recipes_in_order() {
    let Some(d) = real() else { return };
    let mut sim = sim_with(d);
    let p = open(&mut sim, "stonecutter", false, &[("stone", 1), ("dirt", 1)]);
    sim.player_click(p, 29, 0, Input::QuickMove);
    let want = [
        ("chiseled_stone_bricks", 1), ("cobblestone", 1), ("cobblestone_slab", 2), ("cobblestone_stairs", 1),
        ("cobblestone_wall", 1), ("stone_brick_slab", 2), ("stone_brick_stairs", 1), ("stone_brick_wall", 1),
        ("stone_bricks", 1), ("stone_slab", 2), ("stone_stairs", 1),
    ];
    for (n, (item, count)) in want.iter().enumerate() {
        assert!(sim.player_menu_button(p, n as i32));
        assert_eq!(at(&sim, p, 1), (item.to_string(), *count));
    }
    // `clickMenuButton` answers yes to a button past the last, which changes nothing.
    assert!(sim.player_menu_button(p, want.len() as i32));
    assert_eq!(at(&sim, p, 1), ("stone_stairs".into(), 1));
    nothing_missing(&sim);
}

/// `VanillaRecipeProvider.netheriteSmithing` for every piece of diamond, and `SmithingTrimRecipe`:
/// the material of the addition (`PROVIDES_TRIM_MATERIAL`) and the template's pattern, unless the
/// armor has that trim already.
#[test]
fn a_smithing_table_makes_the_games_upgrades_and_trims() {
    let Some(d) = real() else { return };
    let mut smith = |template: &str, base: &str, own: Option<&str>, addition: &str| {
        let mut sim = sim_with(d.clone());
        let p = open(&mut sim, "smithing_table", false, &[(template, 1), (base, 1), (addition, 1)]);
        if let Some(own) = own {
            give(&mut sim, p, 1, base, 1, own);
        }
        for n in 31..=33 {
            sim.player_click(p, n, 0, Input::QuickMove);
        }
        nothing_missing(&sim);
        (at(&sim, p, 3).0, components(&sim, p, 3))
    };
    let pieces = [
        "axe", "boots", "chestplate", "helmet", "hoe", "horse_armor", "leggings", "nautilus_armor", "pickaxe", "shovel",
        "spear", "sword",
    ];
    for piece in pieces {
        let made = smith("netherite_upgrade_smithing_template", &format!("diamond_{piece}"), None, "netherite_ingot");
        assert_eq!(made.0, format!("netherite_{piece}"));
    }
    assert_eq!(smith("netherite_upgrade_smithing_template", "iron_sword", None, "netherite_ingot").0, "");
    for (addition, material) in [("lapis_lazuli", "lapis"), ("amethyst_shard", "amethyst"), ("resin_brick", "resin")] {
        let (item, trimmed) = smith("coast_armor_trim_smithing_template", "iron_chestplate", None, addition);
        assert_eq!(item, "iron_chestplate");
        let c = rdk_core::nbt::from_snbt(&trimmed).unwrap();
        for (k, want) in [("material", material), ("pattern", "coast")] {
            let got = rdk_core::nbt::path(&c, &["minecraft:trim", k]);
            assert!(matches!(got, Some(rdk_core::nbt::Nbt::String(s)) if *s == format!("minecraft:{want}")), "{got:?}");
        }
        assert_eq!(smith("coast_armor_trim_smithing_template", "iron_chestplate", Some(&trimmed), addition).0, "");
    }
}

/// `Items`' `REPAIRABLE` and names: what mends each thing, and that its own name is no new one.
#[test]
fn the_games_items_say_what_mends_them_and_their_names() {
    let Some(d) = real() else { return };
    for (item, with, mends) in [
        ("iron_sword", "iron_ingot", true),
        ("iron_sword", "gold_ingot", false),
        ("iron_chestplate", "iron_ingot", true),
        ("diamond_pickaxe", "diamond", true),
        ("elytra", "phantom_membrane", true),
        ("shield", "oak_planks", true),
        ("mace", "breeze_rod", true),
        ("wolf_armor", "armadillo_scute", true),
        ("turtle_helmet", "turtle_scute", true),
        ("bow", "stick", false),
    ] {
        let mut sim = sim_with(d.clone());
        let p = open(&mut sim, "anvil", true, &[("stone", 1), (with, 1)]);
        give(&mut sim, p, 0, item, 1, r#"{"minecraft:damage":40}"#);
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_click(p, 31, 0, Input::QuickMove);
        assert_eq!(at(&sim, p, 2).1 == 1, mends, "{with} on {item}");
        nothing_missing(&sim);
    }
    for (item, name) in [("diamond_sword", "Diamond Sword"), ("creeper_banner_pattern", "Creeper Charge Banner Pattern")] {
        let mut sim = sim_with(d.clone());
        let p = open(&mut sim, "anvil", true, &[(item, 1)]);
        sim.player_click(p, 30, 0, Input::QuickMove);
        sim.player_rename_item(p, name);
        assert_eq!(at(&sim, p, 2).1, 0, "{item}");
        sim.player_rename_item(p, &name.to_lowercase());
        assert_eq!(at(&sim, p, 2).1, 1, "{item}");
        nothing_missing(&sim);
    }
}

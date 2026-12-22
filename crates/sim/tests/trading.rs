//! Trading with villagers: `MerchantMenu`, prices, stock and what a trade gives. Expected values are
//! worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::menu::ContainerInput as Input;
use rdk_sim::mob::kinds::villager::{ItemCost, MerchantOffer, Profession};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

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

fn stack(sim: &Sim, item: &str, count: u32) -> Stack {
    Stack { count, ..sim.held(item) }
}

/// The item and count in slot `n` of the menu.
fn at(sim: &Sim, p: u64, n: usize) -> (String, u32) {
    let st = sim.player_menu_slots(p)[n].clone();
    st.map_or((String::new(), 0), |s| (s.item.trim_start_matches("minecraft:").to_string(), s.count))
}

fn held(sim: &Sim, p: u64) -> u32 {
    sim.player_carried(p).map_or(0, |s| s.count)
}

fn cost(item: &str, count: i32) -> ItemCost {
    ItemCost { item: format!("minecraft:{item}"), count, components: None }
}

/// A farmer that buys 20 wheat, twice, and sells bread for an emerald and a book, with a player
/// beside it.
fn farmer(sim: &mut Sim) -> (u64, usize, u64) {
    let opts = MobOptions { no_ai: true, ..Default::default() };
    let v = sim.summon_mob("villager", [0.5, 1.0, 0.5], &opts).unwrap();
    let i = sim.entities().iter().position(|e| e.uid == v).unwrap();
    sim.villager_set_profession(i, Profession::Farmer);
    let offer = |a, b, result, max_uses| MerchantOffer {
        cost_a: a,
        cost_b: b,
        result,
        uses: 0,
        max_uses,
        reward_exp: true,
        special_price_diff: 0,
        demand: 0,
        price_multiplier: 0.05,
        xp: 10,
        trade: "",
    };
    let (emerald, bread) = (stack(sim, "emerald", 1), stack(sim, "bread", 6));
    let offers =
        vec![offer(cost("wheat", 20), None, emerald, 2), offer(cost("emerald", 1), Some(cost("book", 1)), bread, 12)];
    sim.villager_ext_mut(i).offers = Some(offers);
    let p = sim.add_player([1.5, 1.0, 1.5], &PlayerOptions::default());
    (v, i, p)
}

/// `MerchantResultSlot.onTake`: shift-clicking trades until the offer is sold out; the villager
/// goes up a level at 10 experience and remembers the player.
#[test]
fn a_shift_click_trades_until_the_offer_runs_out() {
    let mut sim = sim();
    let (v, i, p) = farmer(&mut sim);
    let wheat = stack(&sim, "wheat", 45);
    sim.set_player_inventory_slot(p, 0, Some(wheat));
    assert!(sim.interact_mob(v, p, Slot::MainHand));
    assert_eq!(sim.villager_ext(i).unwrap().trading_player, Some(p));
    assert!(sim.player_select_trade(p, 0));
    assert_eq!((at(&sim, p, 0), at(&sim, p, 2)), (("wheat".into(), 45), ("emerald".into(), 1)));
    // `canTakeItemForPickAll` is false, and the result takes nothing in.
    sim.player_click(p, 0, 0, Input::Pickup);
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!(held(&sim, p), 45);
    sim.player_click(p, 0, 0, Input::Pickup);
    sim.player_click(p, 2, 0, Input::QuickMove);
    assert_eq!((at(&sim, p, 0).1, at(&sim, p, 2).1), (5, 0));
    let e = sim.villager_ext(i).unwrap();
    assert_eq!((e.offers.as_ref().unwrap()[0].uses, e.xp, e.data.level), (2, 20, 2));
    let orb = |k: &EntityKind| if let EntityKind::ExperienceOrb { value, count, .. } = k { value * count } else { 0 };
    let experience: i32 = sim.entities().iter().map(|e| orb(&e.kind)).sum();
    // 3 to 6 for each, and 5 more for the level.
    assert!((11..=17).contains(&experience), "{experience}");
    assert!(sim.player_close_container(p));
    let bag = sim.player_inventory(p);
    let count = |id: &str| bag.iter().flatten().filter(|s| s.item == id).map(|s| s.count).sum::<u32>();
    assert_eq!((count("minecraft:wheat"), count("minecraft:emerald")), (5, 2));
    assert_eq!(sim.villager_ext(i).unwrap().trading_player, None);
}

/// Two costs may lie in either order, and both are paid.
#[test]
fn a_trade_of_two_items_takes_them_either_way_round() {
    let mut sim = sim();
    let (v, _, p) = farmer(&mut sim);
    for (slot, item) in [(0, "book"), (1, "emerald")] {
        let st = stack(&sim, item, 3);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    assert!(sim.interact_mob(v, p, Slot::MainHand));
    for (from, to) in [(30, 0), (31, 1)] {
        sim.player_click(p, from, 0, Input::Pickup);
        assert_eq!(at(&sim, p, 2).1, 0);
        sim.player_click(p, to, 0, Input::Pickup);
    }
    sim.player_click(p, 2, 0, Input::Pickup);
    assert_eq!((held(&sim, p), at(&sim, p, 0).1, at(&sim, p, 1).1), (6, 2, 2));
    // Another trade puts back what was paid and takes its own price.
    sim.player_select_trade(p, 1);
    assert_eq!((at(&sim, p, 0), at(&sim, p, 1)), (("emerald".into(), 2), ("book".into(), 2)));
}

/// `updateSpecialPrices`: a hero pays 0.3 of the price less (6 of 20), a gossip of 25 at 0.05 one
/// less; the prices end with the trade, which ends out of reach.
#[test]
fn a_hero_and_a_friend_pay_less_while_they_trade() {
    let mut sim = sim();
    let (v, i, p) = farmer(&mut sim);
    sim.add_effect(p, "minecraft:hero_of_the_village", 1000, 0);
    sim.villager_ext_mut(i).gossips.add(p, rdk_sim::mob::kinds::villager::GossipType::Trading, 25);
    assert!(sim.interact_mob(v, p, Slot::MainHand));
    let price = |sim: &Sim| sim.villager_ext(i).unwrap().offers.as_ref().unwrap()[0].modified_cost_count(64);
    assert_eq!(price(&sim), 13);
    let other = sim.add_player([1.5, 1.0, 0.5], &PlayerOptions::default());
    sim.interact_mob(v, other, Slot::MainHand);
    assert_eq!(sim.villager_ext(i).unwrap().trading_player, Some(p));
    sim.move_player(p, [30.5, 1.0, 0.5]);
    sim.run(1);
    assert_eq!((sim.villager_ext(i).unwrap().trading_player, price(&sim)), (None, 20));
    // One with nothing to sell shakes its head.
    sim.villager_ext_mut(i).offers = Some(Vec::new());
    assert!(sim.interact_mob(v, other, Slot::MainHand));
    assert_eq!(sim.villager_ext(i).unwrap().unhappy_counter, 40);
}

/// `BundleItem.broadcastChangesOnContainerMenu`: a bundle clicked in the inventory has
/// `MerchantMenu.slotsChanged` look at the offer again, and the villager speaks.
#[test]
fn a_bundle_click_updates_the_trade() {
    let mut sim = sim();
    let (v, i, p) = farmer(&mut sim);
    for (slot, item, n) in [(0, "wheat", 20), (9, "bundle", 1), (10, "stone", 1)] {
        let st = stack(&sim, item, n);
        sim.set_player_inventory_slot(p, slot, Some(st));
    }
    assert!(sim.interact_mob(v, p, Slot::MainHand));
    assert!(sim.player_select_trade(p, 0));
    sim.player_click(p, 3, 0, Input::Pickup);
    sim.mob_mut(i).ambient_sound_time = 0;
    sim.player_click(p, 4, 0, Input::Pickup);
    assert_eq!(at(&sim, p, 4).1, 0);
    assert_eq!(sim.mob(i).ambient_sound_time, -80);
}

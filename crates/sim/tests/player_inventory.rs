//! What a player keeps and takes in: items it picks up (`Inventory.add`), experience orbs
//! (`ExperienceOrb.playerTouch`, mending first), and its food (`FoodData.tick` and
//! `causeFoodExhaustion`). Expected values are worked out from the game's Java, not recorded
//! from a running game.

use rdk_core::BlockState;
use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::mob::inventory::FoodData;
use rdk_sim::{LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

/// A sim on the instance's difficulty (easy) with a stone floor from -16 to 16 at y 0.
fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -16..=16 {
        for z in -16..=16 {
            sim.put(Pos::new(x, 0, z), stone);
        }
    }
    sim
}

/// A survival player at the origin.
fn player(sim: &mut Sim) -> u64 {
    sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default())
}

fn slot(sim: &Sim, p: u64, n: usize) -> Option<(String, u32)> {
    sim.player_inventory(p)[n].as_ref().map(|s| (s.item.clone(), s.count))
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the entity").health
}

fn run_until(sim: &mut Sim, max: u32, f: impl Fn(&Sim) -> bool) -> Option<u32> {
    for n in 1..=max {
        sim.run(1);
        if f(sim) {
            return Some(n);
        }
    }
    None
}

/// `getFreeSlot` gives slot 0, the selected one, so the first 64 go to the main hand; the 6
/// left over go round again into slot 1.
#[test]
fn picked_up_items_fill_the_main_hand_then_the_next_slot() {
    let mut sim = sim();
    let p = player(&mut sim);
    sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:bread", 70, 1000);
    sim.run(1);
    assert_eq!(slot(&sim, p, 0), Some(("minecraft:bread".into(), 64)));
    assert_eq!(slot(&sim, p, 1), Some(("minecraft:bread".into(), 6)));
    let main = sim.living_by_id(p).unwrap().item(Slot::MainHand).map(|s| s.count);
    assert_eq!(main, Some(64));
    assert!(sim.entities().iter().all(|e| !e.alive || !matches!(e.kind, rdk_sim::EntityKind::Item { .. })));
}

/// An item goes on top of a stack of the same item before any free slot.
#[test]
fn picked_up_items_top_up_a_stack_first() {
    let mut sim = sim();
    let p = player(&mut sim);
    let mut bread = sim.held("bread");
    bread.count = 60;
    sim.set_player_inventory_slot(p, 5, Some(bread));
    sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:bread", 10, 1000);
    sim.run(1);
    assert_eq!(slot(&sim, p, 5), Some(("minecraft:bread".into(), 64)));
    assert_eq!(slot(&sim, p, 0), Some(("minecraft:bread".into(), 6)));
}

/// Level 0 needs 7 points (`7 + 0 * 2`): an orb of 7 makes level 1 with no progress.
#[test]
fn an_orb_of_seven_makes_level_one() {
    let mut sim = sim();
    let p = player(&mut sim);
    sim.summon_experience_orb([0.5, 1.0, 0.5], 7);
    let took = run_until(&mut sim, 20, |s| s.player_experience(p).unwrap().total > 0);
    assert!(took.is_some(), "never took the orb");
    let x = sim.player_experience(p).unwrap();
    assert_eq!((x.level, x.progress, x.total), (1, 0.0, 7));
}

/// Mending's `repair_with_xp` doubles: an orb of 3 repairs 6 of the boots' 10 damage and
/// leaves no experience (`3 - 6 * 3 / 6`).
#[test]
fn mending_takes_an_orb_before_the_player() {
    let mut sim = sim();
    let p = player(&mut sim);
    let mut boots = sim.held("diamond_boots");
    boots.components = Some(r#"{"minecraft:enchantments":{"minecraft:mending":1},"minecraft:damage":10}"#.to_string());
    sim.set_player_inventory_slot(p, 36, Some(boots));
    sim.summon_experience_orb([0.5, 1.0, 0.5], 3);
    let took = run_until(&mut sim, 20, |s| damage_value(s.living_by_id(p).unwrap().item(Slot::Feet).unwrap()) < 10);
    assert!(took.is_some(), "never took the orb");
    assert_eq!(damage_value(sim.living_by_id(p).unwrap().item(Slot::Feet).unwrap()), 4);
    assert_eq!(sim.player_experience(p).unwrap().total, 0);
}

/// Full and hurt, a player heals every 10 ticks by its saturation (5) over 6, which costs as
/// much exhaustion; the next tick that exhaustion takes a point of saturation.
#[test]
fn a_full_hurt_player_heals_from_saturation() {
    let mut sim = sim();
    let p = player(&mut sim);
    sim.living_by_id_mut(p).unwrap().health = 15.0;
    sim.run(9);
    assert_eq!(health(&sim, p), 15.0);
    sim.run(1);
    assert_eq!(health(&sim, p), 15.0 + 5.0 / 6.0);
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 5.0);
    sim.run(1);
    let f = sim.player_food(p).unwrap();
    assert_eq!((f.saturation, f.exhaustion), (4.0, 1.0));
}

/// `mob_attack` has an exhaustion of 0.1, taken when the hit gets through.
#[test]
fn a_hit_tires_the_player() {
    let mut sim = sim();
    let p = player(&mut sim);
    let opts = MobOptions { living: LivingOptions::default(), ..Default::default() };
    sim.summon_mob("minecraft:zombie", [0.5, 1.0, 3.5], &opts).expect("a zombie");
    let hit = run_until(&mut sim, 200, |s| health(s, p) < 20.0);
    assert!(hit.is_some(), "never hit");
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.1);
}

/// On easy a starving player loses a heart every 80 ticks only above 10 health.
#[test]
fn a_starving_player_on_easy_stops_at_ten_health() {
    let mut sim = sim();
    let p = player(&mut sim);
    let empty = FoodData { food_level: 0, saturation: 0.0, exhaustion: 0.0, tick_timer: 0 };
    assert!(sim.set_player_food(p, empty));
    sim.run(79);
    assert_eq!(health(&sim, p), 20.0);
    sim.run(1);
    assert_eq!(health(&sim, p), 19.0);
    sim.living_by_id_mut(p).unwrap().health = 10.0;
    sim.run(160);
    assert_eq!(health(&sim, p), 10.0);
}

/// A creative player is not tired by anything.
#[test]
fn a_creative_player_is_not_tired() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:bread", 1, 1000);
    sim.run(1);
    assert_eq!(slot(&sim, p, 0), Some(("minecraft:bread".into(), 1)));
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.0);
}

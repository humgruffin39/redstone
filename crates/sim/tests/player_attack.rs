//! A player hitting mobs (`Player.attack`): the attack strength and its ticker, a sword's
//! damage, sweep and wear, the reach, and the food it costs. Expected values are worked out
//! from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, PlayerOptions, Rules, Sim, Slot};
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

/// A sim with a stone floor from -16 to 16 at y 0.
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

fn cow(sim: &mut Sim, at: [f64; 3]) -> u64 {
    let opts = MobOptions { reason: None, no_ai: true, ..Default::default() };
    sim.summon_mob("cow", at, &opts).expect("a cow")
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the entity").health
}

fn sword() -> Stack {
    Stack { item: "minecraft:diamond_sword".to_string(), count: 1, max: 1, components: None }
}

/// A bare hand deals the player's attack damage of 1 at full strength, which an attack speed
/// of 4 reaches in 5 ticks; the swing starts it again, so a second hit at once deals
/// `1 * (0.2 + 0.1 * 0.1 * 0.8)`, its strength being `0.5 / 5`.
#[test]
fn a_fist_hits_by_its_attack_strength() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let a = cow(&mut sim, [2.0, 1.0, 0.5]);
    let b = cow(&mut sim, [0.5, 1.0, 2.0]);
    sim.run(10);
    assert!(sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 9.0);
    assert!(sim.player_attack(p, b));
    assert_eq!(health(&sim, b), 10.0 - (0.2f32 + 0.1 * 0.1 * 0.8));
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.2);
}

/// A diamond sword adds 6 and takes the attack speed to 1.6, 12.5 ticks to full strength; a
/// full hit on the ground sweeps the cow beside the target for `1 + 0 * 7`, and the sword wears
/// by one (`weapon`'s `item_damage_per_attack`).
#[test]
fn a_sword_hits_hard_and_sweeps() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(sword()), ..Default::default() });
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    let b = cow(&mut sim, [2.5, 1.0, 1.7]);
    let far = cow(&mut sim, [6.5, 1.0, 0.5]);
    sim.run(20);
    assert!(sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 3.0);
    assert_eq!(health(&sim, b), 9.0);
    assert_eq!(health(&sim, far), 10.0);
    assert_eq!(damage_value(sim.living_by_id(p).unwrap().item(Slot::MainHand).unwrap()), 1);
}

/// `ItemStack.getMaxDamage` is the stack's own `MAX_DAMAGE` before its item's, and one with the
/// component taken off does not wear at all.
#[test]
fn a_sword_wears_out_at_its_own_most_damage() {
    for (components, after) in [
        (r#"{"minecraft:max_damage":2}"#, [Some(1), None]),
        (r#"{"minecraft:max_damage":2,"minecraft:damage":1}"#, [None, None]),
        (r#"{"!minecraft:max_damage":{}}"#, [Some(0), Some(0)]),
    ] {
        let mut sim = sim();
        let st = Stack { components: Some(components.into()), ..sword() };
        let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(st), ..Default::default() });
        let a = cow(&mut sim, [2.5, 1.0, 0.5]);
        for want in after {
            sim.run(20);
            sim.player_attack(p, a);
            let held = sim.living_by_id(p).unwrap().item(Slot::MainHand).filter(|s| s.count > 0).map(damage_value);
            assert_eq!(held, want, "{components}");
        }
    }
}

/// A hit at half strength is no sweep, and the sword's strength counts from when it came into
/// the hand.
#[test]
fn a_weak_sword_hit_does_not_sweep() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(sword()), ..Default::default() });
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    let b = cow(&mut sim, [2.5, 1.0, 1.7]);
    sim.run(6);
    assert!(sim.player_attack(p, a));
    // Six ticks after the first one reset it: `(5 + 0.5) / 12.5`.
    let s = 5.5f32 / 12.5;
    assert_eq!(health(&sim, a), 10.0 - 7.0 * (0.2 + s * s * 0.8));
    assert_eq!(health(&sim, b), 10.0);
}

/// Out of reach (the entity interaction range of 3, plus 3, from the eyes) nothing is hit, but
/// the swing still starts the strength again.
#[test]
fn a_cow_out_of_reach_is_not_hit() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let a = cow(&mut sim, [8.5, 1.0, 0.5]);
    sim.run(10);
    assert!(!sim.player_attack(p, a));
    assert_eq!(health(&sim, a), 10.0);
}

/// A creative player's sword does not wear, and its hit costs no food.
#[test]
fn a_creative_player_spares_its_sword() {
    let mut sim = sim();
    let opts = PlayerOptions { creative: true, main_hand: Some(sword()), ..Default::default() };
    let p = sim.add_player([0.5, 1.0, 0.5], &opts);
    let a = cow(&mut sim, [2.5, 1.0, 0.5]);
    sim.run(20);
    assert!(sim.player_attack(p, a));
    assert_eq!(damage_value(sim.living_by_id(p).unwrap().item(Slot::MainHand).unwrap()), 0);
    assert_eq!(sim.player_food(p).unwrap().exhaustion, 0.0);
}

fn alive(sim: &Sim, uid: u64) -> bool {
    sim.entities().iter().any(|e| e.uid == uid && e.alive)
}

fn items(sim: &Sim, id: &str) -> u32 {
    sim.entities()
        .iter()
        .filter_map(|e| match &e.kind {
            rdk_sim::EntityKind::Item { stack, .. } if e.alive && stack.item == id => Some(stack.count),
            _ => None,
        })
        .sum()
}

/// `VehicleEntity.hurtServer`: each hit adds ten times its damage, which wears off a point a
/// tick, and past 40 the minecart breaks into its item. A fist's 1 every 5 ticks, as soon as
/// it is at full strength, gains 5 a hit: the eighth reaches 45.
#[test]
fn fists_break_a_minecart() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let c = sim.summon_minecart("minecraft:minecart", [2.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
    for n in 1..8 {
        sim.run(5);
        assert!(sim.player_attack(p, c), "hit {n}");
        assert!(alive(&sim, c), "broken by hit {n}");
    }
    sim.run(5);
    assert!(sim.player_attack(p, c));
    assert!(!alive(&sim, c));
    assert_eq!(items(&sim, "minecraft:minecart"), 1);
}

/// A creative player's hit discards a minecart at once, dropping nothing of its own; a chest
/// minecart still spills what it holds.
#[test]
fn a_creative_hit_takes_a_chest_minecart_away() {
    let mut sim = sim();
    let opts = PlayerOptions { creative: true, ..Default::default() };
    let p = sim.add_player([0.5, 1.0, 0.5], &opts);
    let c = sim.summon_minecart("minecraft:chest_minecart", [2.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
    sim.minecart_mut(c).unwrap().items.items[3] =
        Some(Stack { item: "minecraft:diamond".to_string(), count: 5, max: 64, components: None });
    sim.run(10);
    assert!(sim.player_attack(p, c));
    assert!(!alive(&sim, c));
    assert_eq!(items(&sim, "minecraft:chest_minecart"), 0);
    assert_eq!(items(&sim, "minecraft:diamond"), 5);
}

/// A sword's 7 breaks a chest minecart at once: the minecart item, then what it held.
#[test]
fn a_sword_breaks_a_chest_minecart_and_spills_it() {
    let mut sim = sim();
    let opts = PlayerOptions { main_hand: Some(sword()), ..Default::default() };
    let p = sim.add_player([0.5, 1.0, 0.5], &opts);
    let c = sim.summon_minecart("minecraft:chest_minecart", [2.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
    sim.minecart_mut(c).unwrap().items.items[0] =
        Some(Stack { item: "minecraft:diamond".to_string(), count: 5, max: 64, components: None });
    sim.run(10);
    assert!(sim.player_attack(p, c));
    assert!(!alive(&sim, c));
    assert_eq!(items(&sim, "minecraft:chest_minecart"), 1);
    assert_eq!(items(&sim, "minecraft:diamond"), 5);
    // A minecart is not living: the sword is not worn.
    assert_eq!(sim.living_by_id(p).unwrap().item(Slot::MainHand).map(damage_value), Some(0));
}

/// `BlockAttachedEntity.skipAttackInteraction`: a hit breaks an item frame by `hurtOrSimulate`
/// of nothing, and the rest of the attack never happens.
#[test]
fn a_hit_breaks_an_empty_item_frame() {
    let mut sim = sim();
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    sim.put(Pos::new(2, 1, 0), stone);
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let f = sim.summon_item_frame(false, Pos::new(1, 1, 0), rdk_core::Dir::West, None, 0);
    sim.run(10);
    sim.player_attack(p, f);
    assert!(!alive(&sim, f));
    assert_eq!(items(&sim, "minecraft:item_frame"), 1);
}

/// `ArmorStand.hurtServer`: a player's first hit only shakes it; a second within 5 ticks
/// breaks it into its item. A creative player's hit takes it away at once with nothing.
#[test]
fn two_quick_hits_break_an_armor_stand() {
    let mut sim = sim();
    let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let opts = rdk_sim::LivingOptions::default();
    let a = sim.summon_living("armor_stand", [2.5, 1.0, 0.5], &opts).expect("an armor stand");
    sim.run(10);
    assert!(sim.player_attack(p, a));
    assert!(alive(&sim, a));
    sim.run(3);
    assert!(sim.player_attack(p, a));
    assert!(!alive(&sim, a));
    assert_eq!(items(&sim, "minecraft:armor_stand"), 1);

    let creative = PlayerOptions { creative: true, ..Default::default() };
    let c = sim.add_player([0.5, 1.0, 4.5], &creative);
    let b = sim.summon_living("armor_stand", [2.5, 1.0, 4.5], &opts).expect("an armor stand");
    sim.run(10);
    let before = items(&sim, "minecraft:armor_stand");
    assert!(sim.player_attack(c, b));
    assert!(!alive(&sim, b));
    assert_eq!(items(&sim, "minecraft:armor_stand"), before);
}

/// `ContainerEntity.chestVehicleRemoved`: without `entity_drops` a chest minecart spills nothing.
#[test]
fn a_chest_minecart_spills_nothing_without_entity_drops() {
    for (creative, sword) in [(false, Some(sword())), (true, None)] {
        let mut sim = sim();
        assert!(sim.run_command(Pos::new(0, 1, 0), "gamerule entity_drops false").is_empty());
        let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative, main_hand: sword, ..Default::default() });
        let c = sim.summon_minecart("minecraft:chest_minecart", [2.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
        sim.minecart_mut(c).unwrap().items.items[0] =
            Some(Stack { item: "minecraft:diamond".to_string(), count: 5, max: 64, components: None });
        sim.run(10);
        assert!(sim.player_attack(p, c));
        assert!(!alive(&sim, c));
        assert_eq!(items(&sim, "minecraft:chest_minecart") + items(&sim, "minecraft:diamond"), 0);
    }
}

/// `ContainerEntity.chestVehicleDestroyed`: a player that breaks a chest minecart angers the
/// piglins that see it, even without `entity_drops`; another minecart is nothing to them.
#[test]
fn breaking_a_chest_minecart_angers_piglins() {
    for (cart, drops, angry) in [("chest_minecart", true, true), ("chest_minecart", false, true), ("minecart", true, false)] {
        let mut sim = sim();
        if !drops {
            assert!(sim.run_command(Pos::new(0, 1, 0), "gamerule entity_drops false").is_empty());
        }
        // In gold, so that only the minecart angers them.
        let boots = Stack { item: "minecraft:golden_boots".to_string(), count: 1, max: 1, components: None };
        let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(sword()), ..Default::default() });
        sim.living_by_id_mut(p).unwrap().equipment[Slot::Feet as usize] = Some(boots);
        let c = sim.summon_minecart(&format!("minecraft:{cart}"), [2.5, 1.0, 0.5], [0.0; 3]).expect("a minecart");
        let piglin = sim.summon_mob("piglin", [0.5, 1.0, 5.5], &MobOptions::default()).expect("a piglin");
        sim.run(41);
        let i = sim.entities().iter().position(|e| e.uid == piglin).unwrap();
        let target = |sim: &Sim| sim.brain(i).get_entity(rdk_sim::mob::brain::Memory::AngryAt);
        assert_eq!(target(&sim), None);
        assert!(sim.player_attack(p, c));
        assert!(!alive(&sim, c));
        assert_eq!(target(&sim) == Some(p), angry, "{cart} {drops}");
    }
}

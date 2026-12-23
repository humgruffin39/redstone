//! Shields: `startUsingItem` for an item with `BLOCKS_ATTACKS`, its block delay,
//! `applyItemBlocking` (what comes from in front is taken, what comes from behind is not), the
//! wear of `hurtBlockingItem`, and an axe's `WEAPON` putting a player's shield on cooldown
//! (`BlocksAttacks.disable`). Expected values are worked out from the game's Java, not recorded
//! from a running game.

use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::BlockState;
use rdk_sim::mob::equipment::damage_value;
use rdk_sim::world::Stack;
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

fn stack(id: &str) -> Stack {
    Stack { item: id.to_string(), count: 1, max: 1, components: None }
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

/// A survival player at the origin facing south (+z), a shield in its off hand.
fn shielded(sim: &mut Sim) -> u64 {
    sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { off_hand: Some(stack("minecraft:shield")), ..Default::default() })
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("the entity").health
}

fn shield(sim: &Sim, uid: u64) -> Stack {
    sim.living_by_id(uid).expect("the player").item(Slot::OffHand).cloned().expect("a shield")
}

fn zombie(sim: &mut Sim, at: [f64; 3], main_hand: Option<&str>) -> u64 {
    let equipment = main_hand.map(|m| vec![(Slot::MainHand, stack(m))]).unwrap_or_default();
    let opts = MobOptions { living: LivingOptions { equipment, ..Default::default() }, ..Default::default() };
    sim.summon_mob("minecraft:zombie", at, &opts).expect("a zombie")
}

/// Runs until `f` holds or `max` ticks pass; the tick it held on.
fn run_until(sim: &mut Sim, max: u32, f: impl Fn(&Sim) -> bool) -> Option<u32> {
    for n in 1..=max {
        sim.run(1);
        if f(sim) {
            return Some(n);
        }
    }
    None
}

/// `block_delay_seconds` 0.25: `Math.round(0.25F * 20)` = 5 ticks of use before it blocks.
#[test]
fn a_shield_blocks_after_five_ticks_up() {
    let mut sim = sim();
    let p = shielded(&mut sim);
    assert!(sim.player_raise_item(p, Slot::OffHand));
    for _ in 0..4 {
        sim.run(1);
        assert!(!sim.is_blocking_uid(p));
    }
    sim.run(1);
    assert!(sim.is_blocking_uid(p));
    sim.player_release_item(p);
    assert!(!sim.is_blocking_uid(p));
}

/// A zombie's hit from in front (3 attack damage, 2.5 on easy) is all taken: no health lost and,
/// below the shield's `item_damage` threshold of 3, no wear.
#[test]
fn a_raised_shield_takes_a_hit_from_in_front() {
    let mut sim = sim();
    let p = shielded(&mut sim);
    assert!(sim.player_raise_item(p, Slot::OffHand));
    sim.run(5);
    let z = zombie(&mut sim, [0.5, 1.0, 3.5], None);
    let hit = run_until(&mut sim, 200, |s| s.living_by_id(z).is_some_and(|l| l.mob.as_ref().is_some_and(|m| m.last_hurt_mob == Some(p))));
    // A blocked hit is no success, so the zombie keeps no `lastHurtMob`; it goes on swinging.
    assert!(hit.is_none());
    assert_eq!(health(&sim, p), 20.0);
    assert_eq!(damage_value(&shield(&sim, p)), 0);
}

/// From behind, more than 90 degrees from where the head faces, the hit gets through.
#[test]
fn a_shield_does_not_take_a_hit_from_behind() {
    let mut sim = sim();
    let p = shielded(&mut sim);
    assert!(sim.player_raise_item(p, Slot::OffHand));
    sim.run(5);
    zombie(&mut sim, [0.5, 1.0, -2.5], None);
    let hit = run_until(&mut sim, 200, |s| health(s, p) < 20.0);
    assert!(hit.is_some(), "never hit");
    assert_eq!(health(&sim, p), 17.5);
}

/// A sword's hit (3 + 5 attack damage, 5 on easy) is over the threshold: the shield wears
/// `floor(1 + 1 * 5)` = 6.
#[test]
fn a_blocked_heavy_hit_wears_the_shield() {
    let mut sim = sim();
    let p = shielded(&mut sim);
    assert!(sim.player_raise_item(p, Slot::OffHand));
    sim.run(5);
    zombie(&mut sim, [0.5, 1.0, 3.5], Some("minecraft:iron_sword"));
    let worn = run_until(&mut sim, 200, |s| damage_value(&shield(s, p)) > 0);
    assert!(worn.is_some(), "never worn");
    assert_eq!(damage_value(&shield(&sim, p)), 6);
    assert_eq!(health(&sim, p), 20.0);
}

/// An iron axe's `disable_blocking_for_seconds` 5 puts the shield down for 100 ticks of the
/// player's cooldowns: the use stops and it cannot be raised again until they end.
#[test]
fn an_axe_puts_a_shield_down() {
    let mut sim = sim();
    let p = shielded(&mut sim);
    assert!(sim.player_raise_item(p, Slot::OffHand));
    sim.run(5);
    let z = zombie(&mut sim, [0.5, 1.0, 3.5], Some("minecraft:iron_axe"));
    let down = run_until(&mut sim, 200, |s| !s.is_blocking_uid(p));
    assert!(down.is_some(), "never put down");
    assert!(!sim.player_raise_item(p, Slot::OffHand));
    // Left alone, the zombie would kill the player, who drops the shield.
    sim.damage_entity(z, "minecraft:generic_kill", f32::MAX);
    // The zombie hit in the level's pass, and the player's own tick after it counted the
    // cooldown's first tick: 99 more.
    let mut up = None;
    for n in 1..=100 {
        sim.run(1);
        if sim.player_raise_item(p, Slot::OffHand) {
            up = Some(n);
            break;
        }
    }
    assert_eq!(up, Some(99));
}

/// `#knocks_back_players_even_with_zero_damage`: a snowball pushes a player and hurts it not; a
/// shield in its way takes the push too.
#[test]
fn a_snowball_pushes_a_player_unless_it_blocks() {
    for blocks in [false, true] {
        let mut sim = sim();
        let p = shielded(&mut sim);
        if blocks {
            assert!(sim.player_raise_item(p, Slot::OffHand));
        }
        sim.run(5);
        for (at, block) in [(6, "dispenser[facing=north]"), (7, "redstone_block")] {
            let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
            if at == 7 {
                let snowballs = from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:snowball",count:1}]}"#).unwrap();
                sim.load_block_entity(Pos::new(0, 2, 6), snowballs);
            }
            sim.place(Pos::new(0, 2, at), s).expect("placeable");
        }
        let mut pushed = 0.0f64;
        for _ in 0..30 {
            sim.run(1);
            pushed = pushed.min(sim.entities().iter().find(|e| e.uid == p).unwrap().vel[2]);
        }
        assert_eq!(pushed < -0.1, !blocks, "{pushed}");
        assert_eq!(health(&sim, p), 20.0);
    }
}

//! Trial spawners and vaults with players about (`TrialSpawner.tickServer`,
//! `TrialSpawnerState.tickAndGetNext`, `PlayerDetector`, `VaultBlockEntity.Server`). Expected
//! values are worked out from the game's Java, not recorded from a running game: the spawner at
//! (0, 1, 0) looks for players on the ticks where `pos.asLong() + gameTime` is a multiple of 20,
//! that is game times 19, 39, 59 and so on; draws are only checked within their ranges.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::{EntityKind, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

/// The instance's data with the game rule `spawn_mobs` on, as a world's defaults have it: a
/// trial spawner spawns nothing without it (`TrialSpawner.canSpawnInLevel`).
fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut d = GameData::from_json(json()).expect("game data");
        d.settings.game_rules.insert("spawn_mobs".into(), "true".into());
        Arc::new(d)
    })
    .clone()
}

/// The instance's data as it is, with `spawn_mobs` off.
fn instance_data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

const AT: Pos = Pos { x: 0, y: 1, z: 0 };

/// A dark room of stone from -8 to 8 with a floor at y 0 and a roof at y 6, and `block` with
/// tag `tag` at (0, 1, 0).
fn room(block: &str, tag: &str) -> Sim {
    room_in(data(), block, tag)
}

fn room_in(data: Arc<GameData>, block: &str, tag: &str) -> Sim {
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    let stone = data.id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for x in -9..=9 {
        for z in -9..=9 {
            sim.put(Pos::new(x, 0, z), stone);
            sim.put(Pos::new(x, 6, z), stone);
            if x.abs() == 9 || z.abs() == 9 {
                for y in 1..6 {
                    sim.put(Pos::new(x, y, z), stone);
                }
            }
        }
    }
    let s = data.id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(AT, s);
    if !tag.is_empty() {
        sim.load_block_entity(AT, from_snbt(tag).unwrap());
    }
    sim
}

const ZOMBIES: &str = r#"{normal_config:"minecraft:trial_chamber/melee/zombie/normal"}"#;

fn trial(tag: &str) -> Sim {
    room("trial_spawner[ominous=false,trial_spawner_state=inactive]", tag)
}

fn prop(sim: &Sim, key: &str) -> String {
    sim.data().get(sim.get(AT), key).unwrap_or("-").to_string()
}

fn state(sim: &Sim) -> String {
    prop(sim, "trial_spawner_state")
}

fn field(sim: &Sim, key: &str) -> Option<Nbt> {
    match sim.block_entity(AT).and_then(|b| b.nbt.clone()) {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

fn list_len(n: Option<Nbt>) -> usize {
    match n {
        Some(Nbt::List(l)) => l.len(),
        _ => 0,
    }
}

fn zombies(sim: &Sim) -> Vec<u64> {
    sim.entities()
        .iter()
        .filter(|e| e.alive && matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:zombie" && l.health > 0.0))
        .map(|e| e.uid)
        .collect()
}

fn kill_zombies(sim: &mut Sim) {
    for z in zombies(sim) {
        sim.damage_entity(z, "minecraft:generic_kill", 1000.0);
    }
}

/// The items on the ground whose ids are among `ids`.
fn items(sim: &Sim, ids: &[&str]) -> Vec<(String, u32)> {
    sim.entities()
        .iter()
        .filter(|e| e.alive)
        .filter_map(|e| match &e.kind {
            EntityKind::Item { stack, .. } if ids.contains(&stack.item.as_str()) => {
                Some((stack.item.clone(), stack.count))
            }
            _ => None,
        })
        .collect()
}

/// What the default `loot_tables_to_eject` (trial chamber consumables and key) can give.
const REWARDS: &[&str] = &[
    "minecraft:cooked_chicken",
    "minecraft:bread",
    "minecraft:baked_potato",
    "minecraft:potion",
    "minecraft:trial_key",
];

/// It picks its mob at once, and wakes on the first look after a survival player within 14
/// blocks that it can see comes; its first mob is due 40 ticks after the player is seen.
#[test]
fn a_trial_spawner_wakes_for_a_survival_player_and_spawns_its_mobs() {
    let mut sim = trial(ZOMBIES);
    let player = sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(18);
    assert_eq!(state(&sim), "waiting_for_players");
    sim.run(1);
    assert_eq!(state(&sim), "active");
    assert_eq!(list_len(field(&sim, "registered_players")), 1);
    assert_eq!(field(&sim, "next_mob_spawns_at"), Some(Nbt::Long(59)));
    // A creative player is never a zombie's target; the spawner keeps the player it saw.
    sim.player_by_id_mut(player).unwrap().creative = true;
    sim.run(39);
    assert!(zombies(&sim).is_empty());
    // `simultaneous_mobs` 3 for one player, at least `ticks_between_spawn` 20 apart, each
    // within `spawn_range` 4 (and half a block) of the spawner, on its level or one up.
    let mut seen: Vec<(u64, u64)> = Vec::new();
    for _ in 0..200 {
        sim.run(1);
        for z in zombies(&sim) {
            if seen.iter().all(|&(u, _)| u != z) {
                let e = sim.entities().iter().find(|e| e.uid == z).unwrap();
                assert!(e.pos[0].abs() <= 4.5 && e.pos[2].abs() <= 4.5, "{:?}", e.pos);
                assert!(e.pos[1] == 1.0 || e.pos[1] == 2.0, "{:?}", e.pos);
                seen.push((z, sim.game_time()));
            }
        }
    }
    assert_eq!(seen.len(), 3);
    assert!(seen[0].1 >= 59 && seen[1].1 >= seen[0].1 + 20 && seen[2].1 >= seen[1].1 + 20, "{seen:?}");
    assert_eq!(zombies(&sim).len(), 3);
    assert_eq!(list_len(field(&sim, "current_mobs")), 3);
    assert_eq!(field(&sim, "total_mobs_spawned"), Some(Nbt::Int(3)));
    sim.run(100);
    assert_eq!(zombies(&sim).len(), 3);
    assert_eq!(state(&sim), "active");
}

/// `PlayerDetector.NO_CREATIVE_PLAYERS` leaves out creative players and spectators.
#[test]
fn a_trial_spawner_ignores_creative_players_and_spectators() {
    for opts in [
        PlayerOptions { creative: true, ..Default::default() },
        PlayerOptions { spectator: true, ..Default::default() },
    ] {
        let mut sim = trial(ZOMBIES);
        sim.add_player([4.5, 1.0, 0.5], &opts);
        sim.run(100);
        assert_eq!(state(&sim), "waiting_for_players");
        assert_eq!(field(&sim, "registered_players"), None);
    }
}

/// With `spawn_mobs` off it keeps waiting, its statistics reset, whoever comes.
#[test]
fn a_trial_spawner_waits_while_mobs_may_not_spawn() {
    let mut sim = room_in(instance_data(), "trial_spawner[ominous=false,trial_spawner_state=inactive]", ZOMBIES);
    sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(100);
    assert_eq!(state(&sim), "waiting_for_players");
    assert_eq!(field(&sim, "registered_players"), None);
    assert_eq!(field(&sim, "next_mob_spawns_at"), None);
}

/// A player it cannot see, or one out of its range, does not wake it.
#[test]
fn a_trial_spawner_needs_to_see_a_player_in_range() {
    let mut sim = trial(ZOMBIES);
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    for y in 1..6 {
        for z in -8..=8 {
            sim.put(Pos::new(2, y, z), stone);
        }
    }
    sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(60);
    assert_eq!(state(&sim), "waiting_for_players");

    // `blockPosition().closerThan(pos, 14)`: block distance squared under 196.
    let mut sim = trial(r#"{normal_config:"minecraft:trial_chamber/melee/zombie/normal",required_player_range:3}"#);
    sim.add_player([3.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(60);
    assert_eq!(state(&sim), "waiting_for_players");
}

/// Its six mobs dead, it waits 40 ticks, opens, and ejects one reward for the one player it saw
/// when 60 ticks have passed (the next multiple of 30), then cools down 30 ticks later. While it
/// cools down a plain spawner takes no players; when the cooldown is over it waits for them again.
#[test]
fn a_trial_spawner_rewards_its_player_once_its_mobs_are_dead_then_cools_down() {
    let mut sim = trial(r#"{normal_config:"minecraft:trial_chamber/melee/zombie/normal",target_cooldown_length:300}"#);
    let player = sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(19);
    assert_eq!(state(&sim), "active");
    sim.player_by_id_mut(player).unwrap().creative = true;
    let mut done = None;
    for _ in 0..2000 {
        sim.run(1);
        kill_zombies(&mut sim);
        if state(&sim) == "waiting_for_reward_ejection" {
            done = Some(sim.game_time() as i64);
            break;
        }
    }
    let t = done.expect("all six spawned and killed");
    assert_eq!(field(&sim, "cooldown_ends_at"), Some(Nbt::Long(t + 300)));
    assert_eq!(field(&sim, "total_mobs_spawned"), None);
    assert!(field(&sim, "current_mobs").is_none());
    sim.run(39);
    assert_eq!(state(&sim), "waiting_for_reward_ejection");
    sim.run(1);
    assert_eq!(state(&sim), "ejecting_reward");
    sim.run(19);
    assert!(items(&sim, REWARDS).is_empty());
    sim.run(1);
    let got = items(&sim, REWARDS);
    assert!(!got.is_empty(), "a reward is thrown out");
    assert!(field(&sim, "ejecting_loot_table").is_some());
    assert_eq!(field(&sim, "registered_players"), None);
    sim.run(29);
    assert_eq!(state(&sim), "ejecting_reward");
    sim.run(1);
    assert_eq!(state(&sim), "cooldown");
    assert_eq!(field(&sim, "ejecting_loot_table"), None);
    assert_eq!(items(&sim, REWARDS).len(), got.len(), "one reward for one player");

    sim.player_by_id_mut(player).unwrap().creative = false;
    sim.run((300 - 90 - 1) as u64);
    assert_eq!(state(&sim), "cooldown");
    sim.run(1);
    assert_eq!(state(&sim), "waiting_for_players");
    sim.run(20);
    assert_eq!(state(&sim), "active");
}

/// A player with Bad Omen II makes it ominous on the first look: the Bad Omen becomes 2 x
/// 18000 ticks of Trial Omen, and the ominous configuration starts over. 160 ticks on, once the
/// draw falls to the player, an ominous item spawner appears above it.
#[test]
fn bad_omen_makes_a_trial_spawner_ominous() {
    let mut sim = trial(
        r#"{normal_config:"minecraft:trial_chamber/melee/zombie/normal",ominous_config:{spawn_potentials:[{data:{entity:{id:"minecraft:zombie"}},weight:1}],total_mobs:30.0f,ticks_between_spawn:20}}"#,
    );
    let player = sim.add_player([4.5, 1.0, 0.5], &PlayerOptions::default());
    assert!(sim.add_effect(player, "minecraft:bad_omen", 1000, 1));
    sim.run(19);
    assert_eq!(prop(&sim, "ominous"), "true");
    assert_eq!(state(&sim), "active");
    let l = sim.living_by_id(player).unwrap();
    assert!(!l.has_effect("minecraft:bad_omen"));
    let omen = l.effect("minecraft:trial_omen").expect("trial omen");
    assert!((35990..=36000).contains(&omen.duration), "{}", omen.duration);
    assert_eq!(omen.amplifier, 0);
    assert_eq!(field(&sim, "cooldown_ends_at"), Some(Nbt::Long(19 + 160)));
    assert_eq!(field(&sim, "next_mob_spawns_at"), Some(Nbt::Long(19 + 40)));
    let spawners =
        |sim: &Sim| sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::OminousItemSpawner { .. })).count();
    sim.run(159);
    kill_zombies(&mut sim);
    assert_eq!(spawners(&sim), 0);
    let mut when = None;
    for _ in 0..200 {
        sim.run(1);
        kill_zombies(&mut sim);
        if spawners(&sim) > 0 {
            when = Some(sim.game_time() as i64);
            break;
        }
    }
    let when = when.expect("an ominous item spawner");
    assert_eq!(field(&sim, "cooldown_ends_at"), Some(Nbt::Long(when + 160)));
    let e = sim.entities().iter().find(|e| matches!(e.kind, EntityKind::OminousItemSpawner { .. })).unwrap();
    // Above the player, at most 1.8 + 2 + 3 up, or under the roof.
    assert_eq!((e.pos[0], e.pos[2]), (4.5, 0.5));
    assert!(e.pos[1] > 3.0 && e.pos[1] <= 5.5, "{:?}", e.pos);
}

fn vault() -> Sim {
    room("vault[facing=north,ominous=false,vault_state=inactive]", "")
}

fn vault_state(sim: &Sim) -> String {
    prop(sim, "vault_state")
}

fn sub(sim: &Sim, part: &str, key: &str) -> Option<Nbt> {
    match field(sim, part) {
        Some(Nbt::Compound(m)) => m.get(key).cloned(),
        _ => None,
    }
}

fn key() -> Option<rdk_sim::world::Stack> {
    Some(rdk_sim::world::Stack { item: "minecraft:trial_key".into(), count: 1, max: 64, components: None })
}

/// A vault wakes for a player whose block is within 4 blocks, showing an item of its loot;
/// it stays asleep for one farther off.
#[test]
fn a_vault_wakes_for_a_player_near() {
    let mut sim = vault();
    sim.add_player([5.5, 1.0, 0.5], &PlayerOptions::default());
    sim.run(30);
    assert_eq!(vault_state(&sim), "inactive");
    let mut sim = vault();
    sim.add_player([3.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    sim.run(1);
    assert_eq!(vault_state(&sim), "active");
    assert_eq!(list_len(sub(&sim, "shared_data", "connected_players")), 1);
    assert!(sub(&sim, "shared_data", "display_item").is_some());
    assert_eq!(sub(&sim, "server_data", "state_updating_resumes_at"), Some(Nbt::Long(21)));
}

/// A trial key from a player it has not rewarded is used up and unlocks it: 14 ticks later it
/// starts ejecting, then throws out one item every 20 ticks, last first, and goes to sleep with
/// only the rewarded player about. That player's next key is refused, while another player's is
/// taken.
#[test]
fn a_vault_takes_one_key_from_each_player() {
    let mut sim = vault();
    let first = sim.add_player([3.5, 1.0, 0.5], &PlayerOptions { main_hand: key(), ..Default::default() });
    sim.run(1);
    assert_eq!(vault_state(&sim), "active");
    // Only a key: anything else is refused, though the click is used.
    let dirt = rdk_sim::world::Stack { item: "minecraft:dirt".into(), count: 1, max: 64, components: None };
    let other = sim.add_player([-2.5, 1.0, 0.5], &PlayerOptions { off_hand: Some(dirt), ..Default::default() });
    assert!(sim.use_vault(AT, other, Slot::OffHand));
    assert_eq!(vault_state(&sim), "active");
    assert_eq!(sim.player_stat(other, "minecraft.used:minecraft.dirt"), 0);

    assert!(sim.use_vault(AT, first, Slot::MainHand));
    assert_eq!(vault_state(&sim), "unlocking");
    assert!(sim.living_by_id(first).unwrap().item(Slot::MainHand).is_none(), "the key is used up");
    assert_eq!(sim.player_stat(first, "minecraft.used:minecraft.trial_key"), 1);
    assert_eq!(list_len(sub(&sim, "server_data", "rewarded_players")), 1);
    let n = list_len(sub(&sim, "server_data", "items_to_eject"));
    assert!(n >= 1);
    // The rewarded player is no longer one it waits for; the other still is.
    assert_eq!(list_len(sub(&sim, "shared_data", "connected_players")), 1);
    let start = sim.game_time();
    sim.run(13);
    assert_eq!(vault_state(&sim), "unlocking");
    sim.run(1);
    assert_eq!(vault_state(&sim), "ejecting");
    let thrown =
        |sim: &Sim| sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::Item { .. })).count();
    assert_eq!(thrown(&sim), 0);
    sim.run(20);
    assert_eq!(thrown(&sim), 1);
    sim.run(20 * (n as u64 - 1));
    assert_eq!(thrown(&sim), n);
    assert_eq!(sim.game_time(), start + 14 + 20 * n as u64);
    // The other player keeps it awake.
    sim.run(20);
    assert_eq!(vault_state(&sim), "active");

    // The rewarded player's second key is refused and kept; the slot it is selected on, 0,
    // is its main hand.
    let two = rdk_sim::world::Stack { item: "minecraft:trial_key".into(), count: 2, max: 64, components: None };
    assert!(sim.set_player_inventory_slot(first, 0, Some(two)));
    assert!(sim.use_vault(AT, first, Slot::MainHand));
    assert_eq!(vault_state(&sim), "active");
    assert_eq!(sim.living_by_id(first).unwrap().item(Slot::MainHand).map(|s| s.count), Some(2));
    assert_eq!(list_len(sub(&sim, "server_data", "rewarded_players")), 1);

    // The other player's key is taken.
    let k = key();
    assert!(sim.set_player_inventory_slot(other, 0, k));
    assert!(sim.use_vault(AT, other, Slot::MainHand));
    assert_eq!(vault_state(&sim), "unlocking");
    assert_eq!(list_len(sub(&sim, "server_data", "rewarded_players")), 2);
    assert_eq!(sub(&sim, "shared_data", "connected_players"), None);
}

//! The block entities that tick with mobs about them, with no player near: bees leaving their
//! hive, spawners waiting for a player, and trial spawners moving between the states that need
//! none. Trial spawners with players are in `trial_spawner.rs`.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Rules, Sim};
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

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        T { sim }
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str, tag: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(p(at), s);
        if !tag.is_empty() {
            self.sim.load_block_entity(p(at), from_snbt(tag).unwrap());
        }
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(p(at))).to_string()
    }

    fn field(&self, at: (i32, i32, i32), key: &str) -> Option<Nbt> {
        match self.sim.block_entity(p(at)).and_then(|b| b.nbt.clone()) {
            Some(Nbt::Compound(m)) => m.get(key).cloned(),
            _ => None,
        }
    }

    /// The positions of the bees out in the world.
    fn bees_out(&self) -> Vec<[f64; 3]> {
        let bee = |e: &&rdk_sim::Entity| matches!(&e.kind, rdk_sim::EntityKind::Living(l) if l.id == "minecraft:bee");
        self.sim.entities().iter().filter(bee).map(|e| e.pos).collect()
    }
}

const BEE: &str = r#"{bees:[{entity_data:{id:"minecraft:bee",HasNectar:1b},ticks_in_hive:0,min_ticks_in_hive:5}]}"#;

fn bees(t: &T, at: (i32, i32, i32)) -> usize {
    match t.field(at, "bees") {
        Some(Nbt::List(l)) => l.len(),
        _ => 0,
    }
}

#[test]
fn a_bee_with_nectar_leaves_by_day_and_fills_the_hive() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    t.put((0, 0, 0), "beehive[facing=south,honey_level=0]", BEE);
    t.sim.run(5);
    assert_eq!(bees(&t, (0, 0, 0)), 1, "not yet: its time must pass its minimum");
    t.sim.run(3);
    assert_eq!(bees(&t, (0, 0, 0)), 0);
    let honey = t.name((0, 0, 0));
    assert!(honey.contains("honey_level=1") || honey.contains("honey_level=2"), "{honey}");
    // It comes out in front of the hive's south face: 0.55 and half its width beyond the centre,
    // its feet half its height under the centre.
    let out = t.bees_out();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0][0], 0.5);
    assert!((out[0][2] - (0.5 + 0.55 + 0.35)).abs() < 1e-6, "{:?}", out[0]);
}

/// `BeeEnterHiveGoal`: a bee beside its hive goes back in once night falls (`addOccupant`).
#[test]
fn a_bee_out_of_its_hive_goes_back_in_at_night() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    t.put((0, 0, 0), "beehive[facing=south,honey_level=0]", BEE);
    t.sim.run(8);
    assert_eq!(t.bees_out().len(), 1);
    t.sim.set_clock(13000);
    t.sim.run(40);
    assert!(t.bees_out().is_empty(), "{:?}", t.bees_out());
    assert_eq!(bees(&t, (0, 0, 0)), 1);
}

#[test]
fn a_bee_stays_in_at_night_and_before_a_blocked_entrance() {
    let mut t = T::new();
    t.sim.set_clock(13000);
    t.put((0, 0, 0), "beehive[facing=south,honey_level=0]", BEE);
    t.sim.run(20);
    assert_eq!(bees(&t, (0, 0, 0)), 1, "night");

    let mut t = T::new();
    t.sim.set_clock(1000);
    t.put((0, 0, 0), "beehive[facing=south,honey_level=0]", BEE);
    t.put((0, 0, 1), "stone", "");
    t.sim.run(20);
    assert_eq!(bees(&t, (0, 0, 0)), 1, "blocked");
    assert!(t.name((0, 0, 0)).contains("honey_level=0"));
}

/// `BaseSpawner.serverTick` does nothing, its delay included, with no player near.
#[test]
fn a_spawner_waits_for_a_player() {
    let mut t = T::new();
    t.put((0, 0, 0), "spawner", r#"{SpawnData:{entity:{id:"minecraft:zombie"}}}"#);
    t.sim.run(40);
    assert_eq!(t.field((0, 0, 0), "Delay"), None);
    assert!(t.sim.entities().iter().all(|e| !matches!(&e.kind, rdk_sim::EntityKind::Living(_))));
}

#[test]
fn a_trial_spawner_picks_its_mob_and_waits_for_players() {
    let mut t = T::new();
    t.put(
        (0, 0, 0),
        "trial_spawner[ominous=false,trial_spawner_state=inactive]",
        r#"{normal_config:"minecraft:trial_chamber/breeze/normal"}"#,
    );
    t.sim.run(2);
    assert_eq!(t.name((0, 0, 0)), "trial_spawner[ominous=false,trial_spawner_state=waiting_for_players]");
    let Some(Nbt::Compound(d)) = t.field((0, 0, 0), "spawn_data") else { panic!("its next mob") };
    let Some(Nbt::Compound(e)) = d.get("entity") else { panic!("{d:?}") };
    assert_eq!(e.get("id"), Some(&Nbt::String("minecraft:breeze".to_string())));

    // With nothing to spawn it stays inactive.
    t.put((2, 0, 0), "trial_spawner[ominous=false,trial_spawner_state=inactive]", "{}");
    t.sim.run(2);
    assert_eq!(t.name((2, 0, 0)), "trial_spawner[ominous=false,trial_spawner_state=inactive]");
}

#[test]
fn an_ominous_trial_spawner_cools_down_to_a_plain_one() {
    let mut t = T::new();
    t.put(
        (0, 0, 0),
        "trial_spawner[ominous=true,trial_spawner_state=cooldown]",
        r#"{normal_config:"minecraft:trial_chamber/breeze/normal",cooldown_ends_at:10L}"#,
    );
    t.sim.run(3);
    assert!(t.name((0, 0, 0)).contains("trial_spawner_state=cooldown"));
    t.sim.run(10);
    assert_eq!(t.name((0, 0, 0)), "trial_spawner[ominous=false,trial_spawner_state=waiting_for_players]");
}

/// `OminousItemSpawner.spawnProjectile`: every `ProjectileItem` is shot straight down, a trident
/// among them, with one item of the stack; it has no owner left once it flies.
#[test]
fn an_ominous_item_spawner_shoots_its_projectile_down() {
    for item in ["trident", "arrow", "wind_charge", "firework_rocket"] {
        let mut t = T::new();
        t.put((0, 0, 0), "stone", "");
        let stack = Stack { count: 2, ..t.sim.held(item) };
        let spawner = t.sim.summon_ominous_item_spawner([0.5, 40.0, 0.5], stack);
        let shot = (0..121).find_map(|_| {
            t.sim.run(1);
            t.sim.entities().iter().find(|e| e.alive && e.uid != spawner).cloned()
        });
        let shot = shot.unwrap_or_else(|| panic!("no {item}"));
        assert!(shot.vel[1] < -0.3, "{item} goes {:?}", shot.vel);
        assert!(!t.sim.entities().iter().any(|e| e.alive && e.uid == spawner));
        if let rdk_sim::EntityKind::Arrow { trident, stack, .. } = &shot.kind {
            assert_eq!((trident.is_some(), stack.count), (item == "trident", 1));
        }
        assert!(t.sim.notes().iter().all(|n| !n.what.contains("does not copy")), "{:?}", t.sim.notes());
    }
}

/// `BeehiveBlockEntity.serverTick` marks itself changed past its own `setChanged`: with fire near
/// but not beside it, one bee's leaving does not send the other out.
#[test]
fn a_bee_leaving_near_fire_leaves_the_others() {
    let mut t = T::new();
    t.sim.set_clock(1000);
    let two = r#"{bees:[{entity_data:{id:"minecraft:bee"},ticks_in_hive:0,min_ticks_in_hive:5},{entity_data:{id:"minecraft:bee"},ticks_in_hive:0,min_ticks_in_hive:600}]}"#;
    t.put((0, 0, 0), "beehive[facing=south,honey_level=0]", two);
    t.put((-1, -1, -1), "fire", "");
    t.sim.run(8);
    assert_eq!((t.bees_out().len(), bees(&t, (0, 0, 0))), (1, 1));
}

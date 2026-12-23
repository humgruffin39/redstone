//! What the `infested` effect, the `scale` attribute, growing up and a fox's food do to mobs,
//! with expected values worked out from the game's code.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{MobOptions, Rules, Sim, Slot};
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

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor from -16 to 16 at y 0.
    fn new() -> T {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// A mob without AI, past its first tick.
    fn mob(&mut self, id: &str, at: [f64; 3], age: Option<i32>) -> u64 {
        let opts = MobOptions { no_ai: true, reason: None, age, ..Default::default() };
        let uid = self.sim.summon_mob(id, at, &opts).unwrap();
        self.sim.tick();
        uid
    }

    fn scale(&mut self, uid: u64, scale: f64) {
        self.sim.living_by_id_mut(uid).unwrap().attributes.set_base("minecraft:scale", scale);
        self.sim.tick();
    }

    fn at(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).unwrap()
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities()[self.at(uid)].pos
    }

    /// Width and height of its box.
    fn size(&self, uid: u64) -> (f64, f64) {
        let b = self.sim.entities()[self.at(uid)].aabb();
        (b[3] - b[0], b[4] - b[1])
    }

    fn count(&self, id: &str) -> usize {
        self.sim.entities().iter().filter(|e| self.sim.living_by_id(e.uid).is_some_and(|l| l.id == id)).count()
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0e-5
}

/// `InfestedMobEffect`: `nextFloat() <= 0.1`, then `1 + nextInt(2)` silverfish from half its
/// height, each `nextFloat()` turned. The hit draws before the effect does, so what comes out
/// is compared over many hits.
#[test]
fn a_hurt_infested_mob_lets_out_silverfish() {
    let mut bursts = Vec::new();
    for seed in 0..300 {
        let mut t = T::new();
        t.sim.seed(seed);
        let cow = t.mob("minecraft:cow", [0.5, 1.0, 0.5], None);
        assert!(t.sim.add_effect(cow, "minecraft:infested", 600, 0));
        let yaw = t.sim.living_by_id(cow).unwrap().y_rot.to_radians() as f64;
        t.sim.damage_entity(cow, "minecraft:magic", 1.0);
        let n = t.count("minecraft:silverfish");
        if n > 0 {
            bursts.push(n);
            let e = t.sim.entities().last().unwrap();
            // Half of a cow's 1.4, and 0.3 of a level look: any way, but no faster.
            assert!(near(e.pos[1], 1.0 + 1.4f32 as f64 / 2.0), "{:?}", e.pos);
            assert!(near((e.vel[0].powi(2) + e.vel[2].powi(2)).sqrt(), 0.3), "{:?}", e.vel);
            assert!(near(e.vel[1], 0.0));
            // Turned by at most a quarter from where the cow looks.
            assert!(e.vel[2] * yaw.cos() - e.vel[0] * yaw.sin() >= -1.0e-4);
        }
    }
    assert!((12..=50).contains(&bursts.len()), "{}", bursts.len());
    assert!(bursts.iter().all(|n| *n == 1 || *n == 2));
    assert!(bursts.contains(&1) && bursts.contains(&2));
}

/// `getDimensions(pose).scale(getScale())`: the box and the eyes.
#[test]
fn scale_changes_a_mobs_size() {
    let mut t = T::new();
    let cow = t.mob("minecraft:cow", [0.5, 1.0, 0.5], None);
    assert!(near(t.size(cow).0, 0.9) && near(t.size(cow).1, 1.4));
    t.scale(cow, 2.0);
    assert!(near(t.size(cow).0, 1.8) && near(t.size(cow).1, 2.8), "{:?}", t.size(cow));
    // Grown on a floor it goes to the free place nearest its old center: standing on the floor.
    assert!(near(t.pos(cow)[1], 1.0), "{:?}", t.pos(cow));
    t.scale(cow, 0.5);
    assert!(near(t.size(cow).0, 0.45) && near(t.size(cow).1, 0.7));
}

/// `Shulker.sanitizeScale` stops at 3 and `HappyGhast.sanitizeScale` at 1.
#[test]
fn some_types_bound_their_scale() {
    let mut t = T::new();
    let s = t.mob("minecraft:shulker", [0.5, 1.0, 0.5], None);
    t.scale(s, 10.0);
    assert!(near(t.size(s).0, 3.0), "{:?}", t.size(s));
    let g = t.mob("minecraft:happy_ghast", [8.5, 8.0, 8.5], None);
    let before = t.size(g);
    t.scale(g, 4.0);
    assert_eq!(t.size(g), before);
}

/// `AgeableMob.onSyncedDataUpdated(DATA_BABY_ID)`: a calf grown up beside a wall is moved out
/// of it, 0.45 (half a cow) from the wall's face.
#[test]
fn a_mob_growing_up_is_moved_out_of_a_wall() {
    let mut t = T::new();
    for y in 1..=3 {
        for z in -2..=2 {
            t.put((1, y, z), "stone");
        }
    }
    let calf = t.mob("minecraft:cow", [0.7, 1.0, 0.5], Some(-2));
    for _ in 0..3 {
        t.sim.tick();
    }
    assert!(!t.sim.living_by_id(calf).unwrap().is_baby());
    let p = t.pos(calf);
    assert!((p[0] - (1.0 - 0.45)).abs() < 1.0e-4, "{p:?}");
}

/// `canBeABaby` is false for parrots, slimes and magma cubes, whatever age they are given.
#[test]
fn a_type_that_is_never_a_baby_stays_grown() {
    let mut t = T::new();
    for id in ["minecraft:parrot", "minecraft:slime", "minecraft:magma_cube"] {
        let m = t.mob(id, [0.5, 1.0, 0.5], Some(-300));
        assert!(!t.sim.living_by_id(m).unwrap().is_baby(), "{id}");
    }
}

/// `AgeableMob.ageBoundaryReached` and `AbstractBoat.hasEnoughSpaceFor`: a cow (0.9) stays in a
/// boat (1.375), a hoglin does whatever its size, and a horse (1.3964844) gets off.
#[test]
fn a_mob_grown_too_wide_leaves_its_boat() {
    let rides = |id: &str| {
        let mut t = T::new();
        let boat = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
        let m = t.mob(id, [0.5, 1.0, 0.5], Some(-3));
        // The boat may have picked it up already.
        t.sim.start_riding(m, boat);
        assert_eq!(t.sim.vehicle_of(m), Some(boat));
        for _ in 0..5 {
            t.sim.tick();
        }
        assert!(!t.sim.living_by_id(m).unwrap().is_baby());
        t.sim.vehicle_of(m).is_some()
    };
    assert!(rides("minecraft:cow"));
    assert!(rides("minecraft:hoglin"));
    assert!(!rides("minecraft:horse"));
}

fn fox_that_ate(item: &str, components: Option<String>) -> (T, u64) {
    let mut t = T::new();
    let fox = t.mob("minecraft:fox", [0.5, 1.0, 0.5], None);
    t.sim.add_effect(fox, "minecraft:poison", 2000, 0);
    let i = t.at(fox);
    t.sim.mob_mut(i).no_ai = false;
    t.sim.mob_set_item_slot(i, Slot::MainHand, Some(Stack { item: item.into(), count: 1, max: 64, components }));
    for _ in 0..700 {
        t.sim.tick();
        if t.sim.living_by_id(fox).unwrap().item(Slot::MainHand).is_none_or(|s| s.item != item) {
            return (t, fox);
        }
    }
    panic!("the fox did not eat {item}");
}

/// `TeleportRandomlyConsumeEffect`: within 8 blocks each way, onto the floor, a teleport.
#[test]
fn a_fox_teleports_after_eating_chorus_fruit() {
    let mut t = T::new();
    let fox = t.mob("minecraft:fox", [0.5, 1.0, 0.5], None);
    let i = t.at(fox);
    assert!(t.sim.eat_chorus_fruit(i));
    let p = t.pos(fox);
    assert!((p[0] - 0.5).abs() <= 8.0 && (p[2] - 0.5).abs() <= 8.0);
    assert!((p[0] - 0.5).abs() > 1.0e-3 || (p[2] - 0.5).abs() > 1.0e-3, "{p:?}");
    // `randomTeleport` keeps the fraction of the drawn height above the floor's block.
    assert!((1.0..2.0).contains(&p[1]), "{p:?}");
}

/// A fox eating honey loses its poison (`RemoveStatusEffectsConsumeEffect`), and one eating a
/// suspicious stew gets the stew's effects.
#[test]
fn a_fox_feels_what_it_eats() {
    let (t, fox) = fox_that_ate("minecraft:honey_bottle", None);
    assert!(!t.sim.living_by_id(fox).unwrap().has_effect("minecraft:poison"));
    let comps = "{\"minecraft:suspicious_stew_effects\":[{id:\"minecraft:blindness\"}]}".to_string();
    let (t, fox) = fox_that_ate("minecraft:suspicious_stew", Some(comps));
    let l = t.sim.living_by_id(fox).unwrap();
    let left = l.effect("minecraft:blindness").unwrap().duration;
    assert!((158..=160).contains(&left), "{left}");
}

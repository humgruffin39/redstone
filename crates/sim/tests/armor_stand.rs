//! Armor stands: falling with no AI, standing still as markers or without gravity, breaking by
//! explosions, fire and repeated hits, and what they leave alone (boats, pressure plates).

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LivingOptions, Rules, Sim, Slot};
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
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn floor(&mut self, y: i32, text: &str) {
        for x in -4..8 {
            for z in -4..5 {
                self.put((x, y, z), text);
            }
        }
    }

    fn stand(&mut self, at: [f64; 3], opts: LivingOptions) -> u64 {
        self.sim.summon_living("armor_stand", at, &LivingOptions { y_rot: Some(0.0), ..opts }).expect("an armor stand")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn items(&self, id: &str) -> u32 {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive && stack.item == id => Some(stack.count),
                _ => None,
            })
            .sum()
    }

    fn stack(&self, id: &str) -> Stack {
        Stack { item: id.to_string(), count: 1, max: 1, components: None }
    }
}

#[test]
fn an_armor_stand_falls_ten_blocks_tick_by_tick() {
    let mut t = T::new();
    t.floor(0, "stone");
    let a = t.stand([0.5, 11.0, 0.5], LivingOptions::default());
    // `LivingEntity.aiStep`: speeds under 0.003 are dropped, then `travelInAir` moves by the speed
    // and takes away the `gravity` attribute (0.08), keeping 0.98 of it (`computeModifiedFriction`
    // of `0.98F` with an air drag modifier of 1).
    let (mut y, mut vy) = (11.0f64, 0.0f64);
    let mut landed = None;
    for tick in 1..=40 {
        t.sim.run(1);
        if vy.abs() < 0.003 {
            vy = 0.0;
        }
        if y + vy <= 1.0 {
            y = 1.0;
            vy = 0.0;
            landed.get_or_insert(tick);
        } else {
            y += vy;
        }
        vy = (vy - 0.08) * 0.98f32 as f64;
        assert_eq!(t.pos(a)[1], y, "tick {tick}");
    }
    // It takes 18 ticks to fall the ten blocks.
    assert_eq!(landed, Some(18));
    let e = t.sim.entities().iter().find(|e| e.uid == a).unwrap();
    assert!(e.on_ground);
    assert_eq!(e.pos[0], 0.5);
    // An armor stand takes no fall damage: `fall` is not a damage type that breaks it.
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 20.0);
}

#[test]
fn a_marker_or_an_armor_stand_without_gravity_stays_in_the_air() {
    let mut t = T::new();
    t.floor(0, "stone");
    let m = t.stand([0.5, 5.0, 0.5], LivingOptions { marker: true, ..Default::default() });
    let n = t.stand([2.5, 5.0, 0.5], LivingOptions { no_gravity: true, ..Default::default() });
    t.sim.run(40);
    assert_eq!(t.pos(m)[1], 5.0);
    assert_eq!(t.pos(n)[1], 5.0);
}

#[test]
fn an_explosion_breaks_an_armor_stand_and_drops_its_armor_a_block_up() {
    let mut t = T::new();
    t.floor(0, "stone");
    let helmet = t.stack("minecraft:diamond_helmet");
    let a = t.stand([0.5, 1.0, 0.5], LivingOptions { equipment: vec![(Slot::Head, helmet)], ..Default::default() });
    t.sim.run(2);
    assert!(!t.sim.damage_entity(a, "explosion", 5.0), "an armor stand reports no hurt for an explosion");
    assert!(!t.alive(a));
    assert_eq!(t.items("minecraft:diamond_helmet"), 1);
    // `brokenByAnything` pops it at `blockPosition().above()`; only a player's hits drop the
    // stand itself.
    let item = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap();
    assert!(item.pos[1] >= 2.0 && item.pos[1] < 3.0, "at {:?}", item.pos);
    assert_eq!(t.items("minecraft:armor_stand"), 0);
}

#[test]
fn two_quick_player_hits_break_an_armor_stand_into_its_item() {
    let mut t = T::new();
    t.floor(0, "stone");
    let a = t.stand([0.5, 1.0, 0.5], LivingOptions::default());
    // `lastHit` starts at game time 0, so it has to be more than five ticks later.
    t.sim.run(10);
    // The first hit only wobbles it.
    assert!(t.sim.damage_entity(a, "player_attack", 1.0));
    assert!(t.alive(a));
    t.sim.run(3);
    // Within five ticks a second hit breaks it.
    assert!(t.sim.damage_entity(a, "player_attack", 1.0));
    assert!(!t.alive(a));
    assert_eq!(t.items("minecraft:armor_stand"), 1);
}

#[test]
fn hits_far_apart_only_wobble_an_armor_stand() {
    let mut t = T::new();
    t.floor(0, "stone");
    let a = t.stand([0.5, 1.0, 0.5], LivingOptions::default());
    t.sim.run(10);
    for _ in 0..3 {
        assert!(t.sim.damage_entity(a, "player_attack", 1.0));
        t.sim.run(6);
    }
    assert!(t.alive(a));
}

#[test]
fn an_armor_stand_in_fire_catches_fire_and_burns_down() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, 0), "fire");
    let a = t.stand([0.5, 1.0, 0.5], LivingOptions::default());
    // Fire sets it alight (`ignites_armor_stands`); burning then takes 4 health every 20 ticks
    // while above 0.5, and in the fire each touch takes another 0.15.
    t.sim.run(1);
    assert!(t.sim.entities().iter().find(|e| e.uid == a).unwrap().alive);
    t.sim.run(400);
    assert!(!t.alive(a), "it burned down");
    // Burning drops nothing: its loot table is empty and it wore nothing.
    assert_eq!(t.items("minecraft:armor_stand"), 0);
}

#[test]
fn cactus_does_not_hurt_an_armor_stand() {
    let mut t = T::new();
    t.floor(0, "sand");
    t.put((0, 1, 0), "cactus");
    let a = t.stand([-0.2, 1.0, 0.5], LivingOptions::default());
    t.sim.run(30);
    assert!(t.alive(a));
    assert_eq!(t.sim.living_by_id(a).unwrap().health, 20.0);
}

#[test]
fn an_armor_stand_presses_a_plate_but_a_marker_does_not() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, 0), "stone_pressure_plate");
    t.put((3, 1, 0), "stone_pressure_plate");
    t.stand([0.5, 1.0, 0.5], LivingOptions::default());
    t.stand([3.5, 1.0, 0.5], LivingOptions { marker: true, ..Default::default() });
    t.sim.run(5);
    let name = |t: &T, x: i32| t.sim.data().name(t.sim.get(Pos::new(x, 1, 0))).to_string();
    // A stone plate feels only living entities (`mobs`), an armor stand among them.
    assert!(name(&t, 0).contains("powered=true"), "{}", name(&t, 0));
    assert!(name(&t, 3).contains("powered=false"), "{}", name(&t, 3));
}

#[test]
fn a_boat_does_not_pick_up_an_armor_stand() {
    let mut t = T::new();
    t.floor(0, "stone");
    let b = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
    let a = t.stand([1.2, 1.0, 0.5], LivingOptions::default());
    t.sim.run(10);
    // `ArmorStand.isPushable` is false, so the boat never finds it.
    assert_eq!(t.sim.vehicle_of(a), None);
    assert!(t.sim.passengers_of(b).is_empty());
}

#[test]
fn a_moving_minecart_pushes_an_armor_stand_but_never_carries_it() {
    let mut t = T::new();
    t.floor(0, "stone");
    for x in -4..8 {
        t.put((x, 1, 0), "rail[shape=east_west]");
    }
    let a = t.stand([3.5, 1.0, 0.5], LivingOptions::default());
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0625, 0.5], [0.3, 0.0, 0.0]).unwrap();
    t.sim.run(20);
    assert_eq!(t.sim.vehicle_of(a), None);
    assert!(t.sim.passengers_of(c).is_empty());
}

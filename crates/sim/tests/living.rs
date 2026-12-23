//! Living entities without AI: falling and fall damage, drowning, cactus and berry bushes,
//! freezing in powder snow, burning, effects, attributes from armor, and dying.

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

    fn summon(&mut self, id: &str, at: [f64; 3], opts: LivingOptions) -> u64 {
        self.sim.summon_living(id, at, &LivingOptions { y_rot: Some(0.0), ..opts }).expect("a living entity")
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("alive").health
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn stack(&self, id: &str) -> Stack {
        Stack { item: id.to_string(), count: 1, max: 1, components: None }
    }
}

#[test]
fn only_living_types_can_be_summoned_as_living() {
    let mut t = T::new();
    assert!(t.sim.summon_living("minecraft:item", [0.5, 1.0, 0.5], &LivingOptions::default()).is_none());
    assert!(t.sim.summon_living("minecraft:player", [0.5, 1.0, 0.5], &LivingOptions::default()).is_none());
    let z = t.summon("zombie", [0.5, 1.0, 0.5], LivingOptions::default());
    let l = t.sim.living_by_id(z).unwrap();
    assert_eq!(l.health, 20.0);
    // `Zombie.createAttributes`: two points of armor.
    assert_eq!(l.attributes.value("minecraft:armor"), 2.0);
    assert!(l.mob.is_some());
}

#[test]
fn a_mannequin_falling_ten_blocks_takes_the_fall_past_three_as_damage() {
    let mut t = T::new();
    t.floor(0, "stone");
    let m = t.summon("mannequin", [0.5, 11.0, 0.5], LivingOptions::default());
    // The same fall as any living entity with the default `gravity`, adding up the distance in
    // floats (`Entity.checkFallDamage`).
    let (mut y, mut vy, mut fall) = (11.0f64, 0.0f64, 0.0f64);
    loop {
        if vy.abs() < 0.003 {
            vy = 0.0;
        }
        let dy = if y + vy <= 1.0 { 1.0 - y } else { vy };
        y += dy;
        fall -= dy as f32 as f64;
        vy = (vy - 0.08) * 0.98f32 as f64;
        if y == 1.0 {
            break;
        }
    }
    t.sim.run(30);
    assert_eq!(t.pos(m)[1], 1.0);
    // `calculateFallDamage`: `floor(fall + 1e-6 - safe_fall_distance)`.
    let damage = (fall + 1.0e-6 - 3.0).floor() as f32;
    assert_eq!(damage, 7.0);
    assert_eq!(t.health(m), 20.0 - damage);
}

#[test]
fn a_mannequin_landing_on_hay_takes_a_fifth_of_the_damage() {
    let mut t = T::new();
    t.floor(0, "hay_block");
    let m = t.summon("mannequin", [0.5, 11.0, 0.5], LivingOptions::default());
    t.sim.run(30);
    // `HayBlock.fallOn`: a damage modifier of 0.2, so floor(7.0 * 0.2) = 1.
    assert_eq!(t.health(m), 19.0);
}

#[test]
fn feather_falling_boots_soften_a_fall() {
    let mut t = T::new();
    t.floor(0, "stone");
    let mut boots = t.stack("minecraft:diamond_boots");
    boots.components = Some(r#"{"minecraft:enchantments":{"minecraft:feather_falling":4}}"#.to_string());
    let m = t.summon(
        "mannequin",
        [0.5, 11.0, 0.5],
        LivingOptions { equipment: vec![(Slot::Feet, boots)], ..Default::default() },
    );
    t.sim.run(30);
    // Seven damage; falling `bypasses_armor`, but not enchantments: feather falling IV gives 12
    // points of protection, `7 * (1 - 12/25)`.
    let expected = 7.0f32 * (1.0 - 12.0 / 25.0);
    assert_eq!(t.health(m), 20.0 - expected);
}

#[test]
fn cactus_pricks_every_ten_ticks() {
    let mut t = T::new();
    t.floor(0, "sand");
    t.put((0, 1, 0), "cactus");
    // Standing against the cactus's side, inside its cell but clear of its narrower collision box.
    let m = t.summon("mannequin", [-0.25, 1.0, 0.5], LivingOptions::default());
    t.sim.run(1);
    assert_eq!(t.health(m), 19.0);
    // `damageCooldownTime` keeps out a hit no bigger than the last for ten ticks.
    t.sim.run(9);
    assert_eq!(t.health(m), 19.0);
    t.sim.run(1);
    assert_eq!(t.health(m), 18.0);
    t.sim.run(10);
    assert_eq!(t.health(m), 17.0);
}

#[test]
fn a_mannequin_under_water_runs_out_of_air_then_drowns_every_second() {
    let mut t = T::new();
    t.floor(0, "stone");
    for y in 1..4 {
        t.floor(y, "water");
    }
    let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    t.sim.run(10);
    assert_eq!(t.sim.living_by_id(m).unwrap().air, 290);
    // 300 ticks of air, then 20 more at less than none, then 2 damage; again 20 ticks later.
    t.sim.run(309);
    assert_eq!(t.health(m), 20.0);
    t.sim.run(1);
    assert_eq!(t.health(m), 18.0);
    t.sim.run(19);
    assert_eq!(t.health(m), 18.0);
    t.sim.run(1);
    assert_eq!(t.health(m), 16.0);
}

#[test]
fn water_breathing_keeps_the_air_full() {
    let mut t = T::new();
    t.floor(0, "stone");
    for y in 1..4 {
        t.floor(y, "water");
    }
    let m = t.summon(
        "mannequin",
        [0.5, 1.0, 0.5],
        LivingOptions { effects: vec![("water_breathing".into(), 1000, 0)], ..Default::default() },
    );
    t.sim.run(400);
    assert_eq!(t.health(m), 20.0);
    assert_eq!(t.sim.living_by_id(m).unwrap().air, 300);
}

#[test]
fn powder_snow_freezes_a_mannequin_until_it_hurts() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, 0), "powder_snow");
    t.put((0, 2, 0), "powder_snow");
    let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    t.sim.run(140);
    assert_eq!(t.sim.living_by_id(m).unwrap().ticks_frozen, 140);
    // Fully frozen, it is hurt on every tick that is a multiple of 40.
    t.sim.run(19);
    assert_eq!(t.health(m), 20.0);
    t.sim.run(1);
    assert_eq!(t.health(m), 19.0);
    t.sim.run(40);
    assert_eq!(t.health(m), 18.0);
}

#[test]
fn leather_boots_carry_a_mannequin_over_powder_snow() {
    let mut t = T::new();
    t.floor(0, "powder_snow");
    t.floor(-1, "stone");
    let boots = t.stack("minecraft:leather_boots");
    let a = t.summon(
        "mannequin",
        [0.5, 1.5, 0.5],
        LivingOptions { equipment: vec![(Slot::Feet, boots)], ..Default::default() },
    );
    let b = t.summon("mannequin", [3.5, 1.5, 0.5], LivingOptions::default());
    t.sim.run(40);
    assert_eq!(t.pos(a)[1], 1.0);
    assert_eq!(t.pos(b)[1], 0.0);
}

#[test]
fn a_ripe_berry_bush_pricks_only_what_moves_through_it() {
    let mut t = T::new();
    t.floor(0, "grass_block");
    t.put((0, 1, 0), "sweet_berry_bush[age=2]");
    t.put((3, 1, 0), "sweet_berry_bush[age=2]");
    let still = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    let moving = t.summon("mannequin", [3.5, 1.0, 0.5], LivingOptions { vel: [0.1, 0.0, 0.0], ..Default::default() });
    t.sim.run(3);
    assert_eq!(t.health(still), 20.0);
    assert_eq!(t.health(moving), 19.0);
}

#[test]
fn magma_burns_what_stands_on_it_and_fire_resistance_keeps_it_off() {
    let mut t = T::new();
    t.floor(0, "magma_block");
    let a = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    let b = t.summon(
        "mannequin",
        [3.5, 1.0, 0.5],
        LivingOptions { effects: vec![("fire_resistance".into(), 1000, 0)], ..Default::default() },
    );
    t.sim.run(5);
    assert_eq!(t.health(a), 19.0);
    assert_eq!(t.health(b), 20.0);
}

#[test]
fn regeneration_heals_every_fifty_ticks_at_its_first_level() {
    let mut t = T::new();
    t.floor(0, "stone");
    let m = t.summon(
        "mannequin",
        [0.5, 1.0, 0.5],
        LivingOptions { health: Some(10.0), effects: vec![("regeneration".into(), 400, 0)], ..Default::default() },
    );
    // `RegenerationMobEffect`: when the remaining duration is a multiple of 50 >> amplifier.
    t.sim.run(100);
    assert_eq!(t.health(m), 12.0);
}

#[test]
fn diamond_armor_takes_its_share_of_damage() {
    let mut t = T::new();
    t.floor(0, "stone");
    let chest = t.stack("minecraft:diamond_chestplate");
    let m = t.summon(
        "mannequin",
        [0.5, 1.0, 0.5],
        LivingOptions { equipment: vec![(Slot::Chest, chest)], ..Default::default() },
    );
    t.sim.run(2);
    let l = t.sim.living_by_id(m).unwrap();
    assert_eq!(l.attributes.value("minecraft:armor"), 8.0);
    assert_eq!(l.attributes.value("minecraft:armor_toughness"), 2.0);
    // `generic` damage bypasses armor, so a mob's hit.
    assert!(t.sim.damage_entity(m, "mob_attack", 10.0));
    // `CombatRules.getDamageAfterAbsorb`: toughness 2 + 2/4, armor max(8 - 10/2.5, 1.6) = 4.
    let expected = 10.0f32 * (1.0 - (8.0f32 - 10.0 / 2.5).clamp(8.0 * 0.2, 20.0) / 25.0);
    assert_eq!(t.health(m), 20.0 - expected);
}

#[test]
fn a_dead_mannequin_lies_twenty_ticks_then_goes() {
    let mut t = T::new();
    t.floor(0, "stone");
    let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    t.sim.run(2);
    assert!(t.sim.damage_entity(m, "generic_kill", 100.0));
    assert!(t.sim.living_by_id(m).unwrap().dead);
    t.sim.run(19);
    assert!(t.sim.entities().iter().any(|e| e.uid == m));
    t.sim.run(1);
    assert!(!t.sim.entities().iter().any(|e| e.uid == m));
}

#[test]
fn a_totem_of_undying_saves_its_holder() {
    let mut t = T::new();
    t.floor(0, "stone");
    let totem = t.stack("minecraft:totem_of_undying");
    let m = t.summon(
        "mannequin",
        [0.5, 1.0, 0.5],
        LivingOptions { equipment: vec![(Slot::OffHand, totem)], ..Default::default() },
    );
    t.sim.run(2);
    assert!(t.sim.damage_entity(m, "generic", 100.0));
    let l = t.sim.living_by_id(m).unwrap();
    assert_eq!(l.health, 1.0);
    assert!(l.has_effect("minecraft:regeneration"));
    assert!(l.has_effect("minecraft:absorption"));
    assert!(l.has_effect("minecraft:fire_resistance"));
    assert_eq!(l.absorption, 4.0 * 2.0);
    assert!(l.item(Slot::OffHand).is_none());
}

#[test]
fn living_entities_push_each_other_apart() {
    let mut t = T::new();
    t.floor(0, "stone");
    let a = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
    let b = t.summon("mannequin", [0.7, 1.0, 0.5], LivingOptions::default());
    t.sim.run(10);
    assert!(t.pos(b)[0] - t.pos(a)[0] > 0.2, "{:?} {:?}", t.pos(a), t.pos(b));
}

#[test]
fn a_crowd_past_the_cramming_limit_hurts() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, -1), "stone");
    let ids: Vec<u64> = (0..30).map(|_| t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default())).collect();
    t.sim.run(40);
    assert!(ids.iter().any(|&id| t.sim.living_by_id(id).is_none_or(|l| l.health < 20.0)), "nobody was crammed");
    let _ = EntityKind::Item { stack: t.stack("minecraft:stone"), age: 0, pickup_delay: 0 };
}

/// `LivingEntity.canFreeze`: what burns does not freeze.
#[test]
fn a_burning_mannequin_does_not_freeze() {
    for burning in [false, true] {
        let mut t = T::new();
        t.floor(0, "stone");
        let effects = vec![("freezing".into(), 1000, 0), ("fire_resistance".into(), 1000, 0)];
        let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions { effects, ..Default::default() });
        if burning {
            t.sim.set_entity_fire(m, 1000);
        }
        t.sim.run(50);
        assert_eq!(t.sim.living_by_id(m).unwrap().ticks_frozen > 40, !burning);
    }
}

/// `FreezingMobEffect`: a tick more frozen each tick without powder snow, and 1.5 damage.
#[test]
fn the_freezing_effect_freezes_without_snow() {
    let mut t = T::new();
    t.floor(0, "stone");
    let effects = vec![("freezing".into(), 1000, 0)];
    let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions { effects, ..Default::default() });
    t.sim.run(100);
    assert_eq!(t.sim.living_by_id(m).unwrap().ticks_frozen, 100);
    t.sim.run(59);
    assert_eq!(t.health(m), 20.0);
    t.sim.run(1);
    assert_eq!(t.health(m), 18.5);
}

/// `minecraft:generic_kill` is in `#bypasses_cooldown`, so a second hit counts whole at once.
#[test]
fn generic_kill_hurts_again_at_once() {
    for (kind, left) in [("minecraft:generic", 15.0), ("minecraft:generic_kill", 10.0)] {
        let mut t = T::new();
        t.floor(0, "stone");
        let m = t.summon("mannequin", [0.5, 1.0, 0.5], LivingOptions::default());
        t.sim.run(1);
        t.sim.damage_entity(m, kind, 5.0);
        t.sim.damage_entity(m, kind, 5.0);
        assert_eq!(t.health(m), left, "{kind}");
    }
}

/// `LivingEntity`'s constructor turns it any way: `random.nextFloat() * 360.0F`.
#[test]
fn a_new_mannequin_faces_any_way() {
    let mut t = T::new();
    t.floor(0, "stone");
    let yaws: Vec<f32> = (0..20)
        .map(|_| {
            let m = t.sim.summon_living("mannequin", [0.5, 1.0, 0.5], &LivingOptions::default()).unwrap();
            t.sim.living_by_id(m).unwrap().y_rot
        })
        .collect();
    assert!(yaws.iter().any(|&y| y > 180.0) && yaws.iter().all(|&y| (0.0..360.0).contains(&y)), "{yaws:?}");
}

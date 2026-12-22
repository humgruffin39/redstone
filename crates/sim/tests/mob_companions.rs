//! Clouds that give their effects, jockeys and traps, baby happy ghasts, parrots on shoulders
//! and neutral mobs that forgive, with expected values worked out from the game's code.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::mob::kinds::{ChickenExt, ParrotExt, parrot_ext};
use rdk_sim::{Cloud, EntityKind, MobOptions, PlayerOptions, Rules, Sim, SpawnReason};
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

    fn summon(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn still(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.summon(id, at, MobOptions { no_ai: true, reason: None, ..Default::default() })
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).unwrap().health
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities()[self.sim.entity_index(uid).unwrap()].pos
    }

    fn radius(&self, uid: u64) -> f32 {
        match &self.sim.entities()[self.sim.entity_index(uid).unwrap()].kind {
            EntityKind::AreaEffectCloud(c) => c.radius,
            _ => panic!("not a cloud"),
        }
    }

    fn of_type(&self, id: &str) -> Vec<u64> {
        let is = |k: &EntityKind| matches!(k, EntityKind::Living(l) if l.id == id);
        self.sim.entities().iter().filter(|e| e.alive && is(&e.kind)).map(|e| e.uid).collect()
    }
}

/// `AreaEffectCloud.serverTick`: every fifth tick after its wait it gives its effects, their time
/// scaled (`floor(900 * 0.25F)`), to who is within its radius, loses `radiusOnUse` for each, and
/// leaves them alone for 20 ticks.
#[test]
fn a_lingering_cloud_poisons_who_stands_in_it() {
    let mut t = T::new();
    let near = t.still("pig", [0.5, 1.0, 0.5]);
    // Its box touches the cloud's, but it stands 3.3 off.
    let far = t.still("pig", [3.8, 1.0, 0.5]);
    let per_tick = -3.0f32 / 600.0;
    let cloud = t.sim.summon_area_effect_cloud(
        [0.5, 1.0, 0.5],
        Cloud {
            radius_on_use: -0.5,
            duration: 600,
            wait_time: 10,
            radius_per_tick: per_tick,
            potion: Some("{potion:\"minecraft:poison\"}".into()),
            potion_duration_scale: 0.25,
            ..Cloud::default()
        },
    );
    t.sim.run(9);
    assert!(!t.sim.living_by_id(near).unwrap().has_effect("minecraft:poison"));
    let mut radius = 3.0f32;
    for tick in 10..=30 {
        t.sim.run(1);
        radius += per_tick;
        if tick == 10 || tick == 30 {
            radius -= 0.5;
            assert_eq!(t.sim.living_by_id(near).unwrap().effect("minecraft:poison").unwrap().duration, 225);
        }
        assert_eq!(t.radius(cloud), radius, "tick {tick}");
    }
    assert!(!t.sim.living_by_id(far).unwrap().has_effect("minecraft:poison"));
}

/// `applyInstantaneousEffect` with a scale of a half: harming hurts by `(int)(0.5 * 6 + 0.5)` and
/// heals the undead by `(int)(0.5 * 4 + 0.5)`.
#[test]
fn a_cloud_of_harming_acts_at_half_strength() {
    let mut t = T::new();
    let pig = t.still("pig", [0.5, 1.0, 0.5]);
    let zombie = t.still("zombie", [1.5, 1.0, 0.5]);
    t.sim.living_by_id_mut(zombie).unwrap().health = 5.0;
    let potion = Some("{custom_effects:[{id:\"minecraft:instant_damage\"}]}".to_string());
    t.sim.summon_area_effect_cloud([0.5, 1.0, 0.5], Cloud { potion, wait_time: 0, ..Cloud::default() });
    t.sim.run(5);
    assert_eq!(t.health(pig), 7.0);
    assert_eq!(t.health(zombie), 7.0);
}

/// `Zombie.finalizeSpawn`: a baby that rides a chicken makes it a chicken jockey's.
#[test]
fn a_chicken_under_a_baby_zombie_is_a_jockey_s() {
    let mut t = T::new();
    for _ in 0..6000 {
        let z = t.summon("zombie", [0.5, 1.0, 0.5], MobOptions { reason: Some(SpawnReason::Natural), ..Default::default() });
        if let Some(v) = t.sim.vehicle_of(z) {
            let i = t.sim.entity_index(v).unwrap();
            assert!(t.sim.mob_ext::<ChickenExt>(i).unwrap().chicken_jockey);
            return;
        }
    }
    panic!("no jockey");
}

/// `SkeletonTrapGoal`: with a player near, the trap's horse and three more carry skeletons, and
/// `setInvulnerableTime(60)` keeps each from harm for a while.
#[test]
fn a_skeleton_trap_springs_unhurt_riders() {
    let mut t = T::new();
    let h = t.summon("skeleton_horse", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.horse_set_skeleton_trap(h, true);
    t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    for _ in 0..20 {
        t.sim.tick();
        if !t.of_type("minecraft:skeleton").is_empty() {
            break;
        }
    }
    let skeletons = t.of_type("minecraft:skeleton");
    assert_eq!(skeletons.len(), 4);
    assert_eq!(t.of_type("minecraft:skeleton_horse").len(), 4);
    for s in skeletons {
        assert!(t.sim.vehicle_of(s).is_some());
        assert!(!t.sim.damage_entity(s, "minecraft:generic", 5.0));
        assert_eq!(t.health(s), 20.0);
    }
}

fn baby() -> MobOptions {
    MobOptions { age: Some(-24000), reason: None, ..Default::default() }
}

/// `HappyGhastAi`: a baby follows a player holding its food (`FollowTemptation`), stopping 3 off.
#[test]
fn a_baby_happy_ghast_follows_a_snowball() {
    let mut t = T::new();
    let g = t.summon("happy_ghast", [0.5, 3.0, 0.5], baby());
    let snowball = Stack { item: "minecraft:snowball".into(), count: 1, max: 16, components: None };
    let opts = PlayerOptions { main_hand: Some(snowball), ..Default::default() };
    let p = t.sim.add_player([9.5, 1.0, 0.5], &opts);
    let flat = |t: &T| {
        let (a, b) = (t.pos(g), t.pos(p));
        ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    assert!(flat(&t) > 8.0);
    t.sim.run(300);
    assert!(flat(&t) < 5.0, "{}", flat(&t));
}

/// `HappyGhastAi.initIdleActivity`: left alone a baby strolls (`RandomStroll.fly`), and a grown one
/// has no brain running.
#[test]
fn a_baby_happy_ghast_flies_about() {
    let mut t = T::new();
    let g = t.summon("happy_ghast", [0.5, 3.0, 0.5], baby());
    let mut far = 0.0f64;
    for _ in 0..600 {
        t.sim.tick();
        let p = t.pos(g);
        far = far.max((p[0] - 0.5).hypot(p[2] - 0.5));
    }
    assert!(far > 1.5, "{far}");
}

/// A tame parrot of `owner`'s where the player stands, on its shoulder.
fn shoulder(t: &mut T, owner: u64) {
    let at = t.pos(owner);
    let p = t.summon("parrot", at, MobOptions { reason: None, ..Default::default() });
    t.sim.mob_by_id_mut(p).unwrap().owner = Some(owner);
    let i = t.sim.entity_index(p).unwrap();
    let x = t.sim.mob_ext_mut::<ParrotExt>(i).unwrap();
    x.variant = 3;
    x.ride_cooldown_counter = 200;
    t.sim.living_by_id_mut(p).unwrap().health = 4.0;
    for _ in 0..10 {
        t.sim.tick();
        if t.sim.parrots_on_shoulders(owner) == 1 {
            assert!(t.sim.entity_index(p).is_none(), "it left the level");
            return;
        }
    }
    panic!("it never landed");
}

/// `ServerPlayer.setGameMode`: a player that becomes a spectator lets its parrots off.
#[test]
fn a_parrot_leaves_the_shoulder_of_a_new_spectator() {
    let mut t = T::new();
    let owner = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    shoulder(&mut t, owner);
    t.sim.run(25);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 1);
    t.sim.run_command(rdk_core::Pos::new(0, 1, 0), "gamemode spectator @a");
    assert_eq!(t.sim.parrots_on_shoulders(owner), 0);
}

/// `ServerPlayer.removeEntitiesOnShoulder`: hurt within 20 ticks of its landing the player keeps
/// the parrot; later it is off, at `y + 0.7F`, as it was.
#[test]
fn a_parrot_leaves_the_shoulder_of_a_hurt_player() {
    let mut t = T::new();
    let owner = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    shoulder(&mut t, owner);
    t.sim.damage_entity(owner, "minecraft:generic", 1.0);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 1);
    t.sim.run(25);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 1);
    t.sim.damage_entity(owner, "minecraft:generic", 1.0);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 0);
    let p = t.of_type("minecraft:parrot")[0];
    let o = t.pos(owner);
    assert_eq!(t.pos(p), [o[0], o[1] + 0.7f32 as f64, o[2]]);
    assert_eq!(parrot_ext(&t.sim, p).unwrap().variant, 3);
    assert_eq!(t.sim.mob_by_id(p).unwrap().owner, Some(owner));
    assert_eq!(t.health(p), 4.0);
}

/// `ServerPlayer.handleShoulderEntities`: standing in water sends the parrot off.
#[test]
fn a_parrot_leaves_the_shoulder_in_water() {
    let mut t = T::new();
    let owner = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    shoulder(&mut t, owner);
    t.sim.run(25);
    t.put((0, 1, 0), "water");
    t.sim.run(2);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 0);
    assert_eq!(t.of_type("minecraft:parrot").len(), 1);
}

/// `NeutralMob.playerDied`: a zombified piglin angry with a player forgives them as they die; one
/// angry with someone else does not.
#[test]
fn neutral_mobs_forgive_a_dead_player() {
    let mut t = T::new();
    let p = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let near = t.still("zombified_piglin", [5.5, 1.0, 0.5]);
    let other = t.still("zombified_piglin", [7.5, 1.0, 0.5]);
    let end = 100_000;
    for (z, target) in [(near, p), (other, near)] {
        let m = t.sim.mob_by_id_mut(z).unwrap();
        m.anger_target = Some(target);
        m.anger_end_time = end;
    }
    t.sim.damage_entity(p, "minecraft:generic_kill", 1000.0);
    assert_eq!(t.sim.mob_by_id(near).unwrap().anger_target, None);
    assert_eq!(t.sim.mob_by_id(near).unwrap().anger_end_time, -1);
    assert_eq!(t.sim.mob_by_id(other).unwrap().anger_target, Some(near));
}

/// `LandOnOwnersShoulderGoal.canUse`: not on an owner that flies, even one at the ground.
#[test]
fn a_parrot_does_not_land_on_a_flying_owner() {
    let mut t = T::new();
    let owner = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, flying: true, ..Default::default() });
    t.sim.run(1);
    let p = t.summon("parrot", t.pos(owner), MobOptions { reason: None, ..Default::default() });
    t.sim.mob_by_id_mut(p).unwrap().owner = Some(owner);
    let i = t.sim.entity_index(p).unwrap();
    t.sim.mob_ext_mut::<ParrotExt>(i).unwrap().ride_cooldown_counter = 200;
    for _ in 0..10 {
        t.sim.run(1);
        assert!(t.sim.entity_index(p).is_some(), "it landed");
    }
    t.sim.set_player_flying(owner, false);
    t.sim.run(10);
    assert_eq!(t.sim.parrots_on_shoulders(owner), 1);
}

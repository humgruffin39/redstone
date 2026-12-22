//! The projectiles mobs and players shoot, and the eye of ender, made with their `summon_...`
//! calls and checked against numbers worked out from the game's code.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::{Entity, EntityKind, Pickup, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor at y 0, from x -3 to 23 and z -3 to 3; seed 1.
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        let mut t = T { sim };
        for x in -3..24 {
            for z in -3..4 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    fn get(&self, uid: u64) -> Option<&Entity> {
        self.sim.entities().iter().find(|e| e.uid == uid && e.alive)
    }

    fn items(&self, id: &str) -> usize {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive && matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == id))
            .count()
    }

    /// Runs until the entity is gone and gives the number of ticks it took, at most `n`.
    fn until_gone(&mut self, uid: u64, n: u64) -> Option<u64> {
        for k in 1..=n {
            self.sim.run(1);
            if self.get(uid).is_none() {
                return Some(k);
            }
        }
        None
    }

    fn noted(&self, what: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(what))
    }
}

/// `AbstractHurtingProjectile.applyInertia`: each tick the speed gains a tenth along its way and
/// keeps 0.95 (a float) of the sum, and the fireball moves by the new speed.
#[test]
fn a_ghast_fireball_speeds_up_by_its_acceleration_and_keeps_095_of_it() {
    let mut t = T::new();
    let f = t.sim.summon_fireball([0.5, 5.5, 0.5], [0.1, 0.0, 0.0], 1);
    let expected = [
        ([0.6899999976158142, 5.5, 0.5], [0.1899999976158142, 0.0, 0.0]),
        ([0.9654999918937683, 5.5, 0.5], [0.27549999427795413, 0.0, 0.0]),
        ([1.322224981981516, 5.5, 0.5], [0.35672499008774766, 0.0, 0.0]),
    ];
    for (pos, vel) in expected {
        t.sim.run(1);
        let e = t.get(f).expect("the fireball");
        assert_eq!((e.pos, e.vel), (pos, vel));
    }
}

/// `LargeFireball.onHitEntity` deals 6 to a boat, which takes ten times that; past 40 it breaks.
/// Then the fireball bursts where it hit.
#[test]
fn a_ghast_fireball_breaks_a_boat_it_hits_and_bursts() {
    let mut t = T::new();
    let boat = t.sim.summon_boat("oak_boat", [6.5, 1.0, 0.5], 0.0).expect("a boat");
    let f = t.sim.summon_fireball([1.5, 1.2, 0.5], [0.3, 0.0, 0.0], 1);
    t.until_gone(f, 40).expect("the fireball bursts");
    assert!(t.get(boat).is_none(), "the boat breaks");
    assert!(t.noted("an explosion"));
}

/// `WitherSkull.getBlockExplosionResistance`: a dangerous skull meets at most 0.8 in any block
/// but those in `minecraft:wither_immune`, so its burst of 1 breaks the obsidian it hits; a plain
/// skull's cannot, and neither breaks bedrock.
#[test]
fn a_dangerous_wither_skull_blows_up_obsidian_and_a_plain_one_does_not() {
    for dangerous in [false, true] {
        let mut t = T::new();
        t.put((4, 1, 0), "obsidian");
        t.put((4, 2, 0), "bedrock");
        let s = t.sim.summon_wither_skull([1.5, 1.5, 0.5], [0.5, 0.0, 0.0], dangerous);
        t.until_gone(s, 40).expect("the skull bursts");
        let want = if dangerous { "air" } else { "obsidian" };
        assert_eq!(t.name((4, 1, 0)), want, "dangerous: {dangerous}");
        assert_eq!(t.name((4, 2, 0)), "bedrock", "dangerous: {dangerous}");
    }
}

/// `WitherSkull.onHitEntity` with no owner: 5 magic damage, 50 to a boat, which breaks.
#[test]
fn a_wither_skull_breaks_a_boat() {
    let mut t = T::new();
    let boat = t.sim.summon_boat("oak_boat", [6.5, 1.0, 0.5], 0.0).expect("a boat");
    let s = t.sim.summon_wither_skull([1.5, 1.2, 0.5], [0.5, 0.0, 0.0], false);
    t.until_gone(s, 40).expect("the skull bursts");
    assert!(t.get(boat).is_none());
}

/// `DragonFireball.onHit` leaves a cloud on a mob near and no burst: after its 20 ticks' wait
/// the breath (instant damage II at half strength) hurts by `(int)(0.5 * 12 + 0.5)`.
#[test]
fn a_dragon_fireball_leaves_a_cloud_where_it_lands() {
    let mut t = T::new();
    t.put((4, 1, 0), "obsidian");
    let still = rdk_sim::MobOptions { no_ai: true, reason: None, ..Default::default() };
    let cow = t.sim.summon_mob("cow", [2.5, 1.0, 3.5], &still).expect("a cow");
    let d = t.sim.summon_dragon_fireball([1.5, 1.5, 0.5], [0.5, 0.0, 0.0]);
    t.until_gone(d, 40).expect("it lands");
    let clouds = t.sim.entities().iter().filter(|e| matches!(e.kind, EntityKind::AreaEffectCloud(_))).count();
    assert_eq!(clouds, 1);
    t.sim.run(15);
    assert_eq!(t.sim.living_by_id(cow).unwrap().health, 10.0);
    t.sim.run(6);
    assert_eq!(t.sim.living_by_id(cow).unwrap().health, 4.0);
    assert!(!t.noted("an explosion"));
    assert_eq!(t.name((4, 1, 0)), "obsidian");
}

/// A wind charge bursts a quarter block off the face it hits, at radius 1.2 or, from a breeze, 3:
/// a boat 2.8 blocks away (off to the side, out of the charge's path) is beyond twice the small radius and within twice the large one, and
/// is pushed away by `(1 - distance / 6) * 1.22` of what it sees. (Items ignore a wind charge's
/// burst: `shouldAffectBlocklikeEntities` is false for it.)
#[test]
fn a_breeze_wind_charge_bursts_wider_than_a_players() {
    for breeze in [false, true] {
        let mut t = T::new();
        t.put((6, 1, 0), "stone");
        t.put((6, 2, 0), "stone");
        let boat = t.sim.summon_boat("oak_boat", [3.4, 1.0, 2.0], 0.0).expect("a boat");
        let c = t.sim.summon_breeze_wind_charge([1.5, 1.5, 0.5], [0.5, 0.0, 0.0]);
        for e in t.sim.entities_mut_for_tests() {
            if let EntityKind::WindCharge { breeze: b, .. } = &mut e.kind {
                *b = breeze;
            }
        }
        t.until_gone(c, 20).expect("the charge bursts");
        let item = t.get(boat).expect("the boat");
        if breeze {
            assert!(item.vel[0] < -0.1, "{:?}", item.vel);
        } else {
            assert!(item.vel[0].abs() < 1.0e-3, "{:?}", item.vel);
        }
    }
}

/// A shulker bullet with no target falls by its gravity of 0.04 a tick with no drag, passing
/// through nothing, and is destroyed by the floor it hits on the fifteenth tick
/// (`5.5 - 0.02 * n * (n + 1)` first falls below 1 at n = 15).
#[test]
fn a_shulker_bullet_without_a_target_falls_until_it_hits_the_floor() {
    let mut t = T::new();
    let b = t.sim.summon_shulker_bullet([0.5, 5.5, 0.5], [0.0; 3], None);
    t.sim.run(10);
    let e = t.get(b).expect("the bullet");
    assert_eq!((e.pos, e.vel), ([0.5, 3.299999999999999, 0.5], [0.0, -0.39999999999999997, 0.0]));
    assert_eq!(t.until_gone(b, 20), Some(5));
}

/// `ShulkerBullet.onHitEntity`: 4 damage, 40 to a boat, which is not past 40 and holds.
#[test]
fn a_shulker_bullet_damages_a_boat_without_breaking_it() {
    let mut t = T::new();
    let boat = t.sim.summon_boat("oak_boat", [6.5, 1.0, 0.5], 0.0).expect("a boat");
    let b = t.sim.summon_shulker_bullet([6.5, 5.0, 0.5], [0.0; 3], None);
    t.until_gone(b, 20).expect("the bullet hits");
    assert_eq!(t.sim.boat_by_id(boat).expect("the boat").damage, 40.0);
    t.sim.run(1);
    assert_eq!(t.sim.boat_by_id(boat).expect("the boat").damage, 39.0);
}

/// A shulker bullet that hits a ghast's fireball turns it the way the bullet moved last tick
/// (`MOMENTUM_DEFLECT`), at a speed of one, and makes it speed up by 0.1 again.
#[test]
fn a_shulker_bullet_turns_a_fireball_it_hits() {
    let mut t = T::new();
    let f = t.sim.summon_fireball([5.5, 3.0, 0.5], [0.0; 3], 1);
    if let Some(e) = t.sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == f)
        && let EntityKind::LargeFireball { acceleration, .. } = &mut e.kind
    {
        *acceleration = 0.0;
    }
    let b = t.sim.summon_shulker_bullet([5.5, 5.5, 0.5], [0.0; 3], None);
    t.until_gone(b, 20).expect("the bullet hits");
    let e = t.get(f).expect("the fireball");
    assert_eq!(e.vel, [0.0, -1.0, 0.0]);
    assert!(matches!(e.kind, EntityKind::LargeFireball { acceleration, .. } if acceleration == 0.1));
    t.until_gone(f, 5).expect("it falls and bursts on the floor");
}

/// `ThrownTrident.onHitEntity`: 8 damage, 80 to a boat, which breaks and drops itself; the
/// trident bounces back (`REVERSE` with 0.02, 0.2, 0.02) and stays.
#[test]
fn a_trident_breaks_a_boat_and_bounces_off() {
    let mut t = T::new();
    let boat = t.sim.summon_boat("oak_boat", [6.5, 1.0, 0.5], 0.0).expect("a boat");
    let tr = t.sim.summon_trident([1.5, 1.3, 0.5], [2.0, 0.1, 0.0], 0, Pickup::Allowed);
    t.sim.run(3);
    assert!(t.get(boat).is_none());
    assert_eq!(t.items("minecraft:oak_boat"), 1);
    let e = t.get(tr).expect("the trident");
    assert!(e.vel[0] < 0.0 && e.vel[0] > -0.1, "{:?}", e.vel);
}

/// `SpeleothemBlock.onProjectileHit`: only a trident faster than 0.6 breaks pointed dripstone.
#[test]
fn a_fast_trident_breaks_pointed_dripstone_and_a_slow_one_sticks() {
    for (from, speed, broken) in [(1.5, 1.5, true), (2.5, 0.5, false)] {
        let mut t = T::new();
        t.put((4, 1, 0), "pointed_dripstone[thickness=tip,vertical_direction=up,waterlogged=false]");
        t.sim.summon_trident([from, 1.4, 0.5], [speed, 0.0, 0.0], 0, Pickup::Disallowed);
        t.sim.run(8);
        let want = if broken { "air" } else { "pointed_dripstone" };
        assert!(t.name((4, 1, 0)).starts_with(want), "speed {speed}: {}", t.name((4, 1, 0)));
    }
}

/// `ThrownTrident.tickDespawn`: a loyal trident anyone may pick up never despawns; one without
/// loyalty goes after 1200 ticks in the ground, as an arrow does.
#[test]
fn a_loyal_trident_stays_in_the_ground() {
    let mut t = T::new();
    let plain = t.sim.summon_trident([0.5, 2.0, 0.5], [0.0, -0.5, 0.0], 0, Pickup::Allowed);
    let loyal = t.sim.summon_trident([2.5, 2.0, 0.5], [0.0, -0.5, 0.0], 3, Pickup::Allowed);
    t.sim.run(1100);
    assert!(t.get(plain).is_some() && t.get(loyal).is_some());
    t.sim.run(200);
    assert!(t.get(plain).is_none());
    assert!(t.get(loyal).is_some());
}

/// `LlamaSpit.tick` moves by the speed it had before this tick's drag of 0.99 (a float) and fall
/// of 0.06, and goes when it hits a block.
#[test]
fn llama_spit_falls_and_goes_on_the_floor() {
    let mut t = T::new();
    let s = t.sim.summon_llama_spit([0.5, 5.5, 0.5], [0.1, 0.0, 0.0]);
    let expected = [
        ([0.6, 5.5, 0.5], [0.09900000095367432, -0.06, 0.0]),
        ([0.6990000009536743, 5.44, 0.5], [0.09801000188827516, -0.1194000005722046, 0.0]),
        ([0.7970100028419494, 5.320599999427796, 0.5], [0.09702990280408863, -0.1782060017051697, 0.0]),
    ];
    for (pos, vel) in expected {
        t.sim.run(1);
        let e = t.get(s).expect("the spit");
        assert_eq!((e.pos, e.vel), (pos, vel));
    }
    t.until_gone(s, 30).expect("it hits the floor");
}

/// An ender pearl is thrown as a snowball is and powers a target for 8 ticks; with no owner it
/// teleports nobody and goes.
#[test]
fn an_ender_pearl_powers_a_target_and_goes() {
    let mut t = T::new();
    t.put((4, 1, 0), "target");
    let p = t.sim.summon_ender_pearl([0.5, 1.5, 0.5], [1.0, 0.0, 0.0]);
    t.until_gone(p, 20).expect("it lands");
    assert_ne!(t.sim.data().get(t.sim.get(Pos::new(4, 1, 0)), "power"), Some("0"));
}

/// `EyeOfEnder.signalTo` brings a target 20 blocks off to 12 blocks that way and 8 up, at
/// (12.5, 13.5, 0.5); `updateDeltaMovement` then sets the speed after each move, and after 80
/// ticks the eye is gone.
#[test]
fn an_eye_of_ender_flies_toward_its_target_and_ends_after_eighty_ticks() {
    let mut t = T::new();
    let eye = t.sim.summon_eye_of_ender([0.5, 5.5, 0.5], [0.0; 3], Some([20.5, 5.5, 0.5]));
    let expected = [
        ([0.5, 5.5, 0.5], [0.03, 0.015, 0.0]),
        ([0.53, 5.515, 0.5], [0.05985000000000001, 0.029775, 0.0]),
        ([0.58985, 5.544775, 0.5], [0.08947575, 0.044328375, 0.0]),
    ];
    for (pos, vel) in expected {
        t.sim.run(1);
        let e = t.get(eye).expect("the eye");
        assert_eq!((e.pos, e.vel), (pos, vel));
    }
    assert!(t.noted("eye of ender"));
    t.sim.run(77);
    assert!(t.get(eye).is_some());
    t.sim.run(1);
    assert!(t.get(eye).is_none());
}

/// `FishingHook.tick`: a bobber with no player is gone in its first tick.
#[test]
fn a_fishing_bobber_without_a_player_is_gone_at_once() {
    let mut t = T::new();
    let b = t.sim.summon_fishing_bobber([0.5, 3.0, 0.5], [0.2, 0.0, 0.0]);
    assert_eq!(t.until_gone(b, 5), Some(1));
}

/// A shulker bullet aimed at a boat steps toward it a block at a time, each way and its length
/// drawn by chance, until it hits it for 40 damage.
#[test]
fn a_shulker_bullet_fired_at_a_boat_homes_in_and_hits_it() {
    let mut t = T::new();
    let boat = t.sim.summon_boat("oak_boat", [8.5, 1.0, 0.5], 0.0).expect("a boat");
    let b = t.sim.fire_shulker_bullet([1.5, 3.5, 0.5], boat, Some(rdk_core::Axis::Y)).expect("a bullet");
    assert!(t.noted("shulker bullet"));
    t.until_gone(b, 400).expect("the bullet hits");
    assert!(t.sim.boat_by_id(boat).expect("the boat").damage >= 39.0);
}

/// `ShulkerBullet.tick`: a target that is not alive is no longer flown toward, though the bullet
/// keeps it, and gravity takes over.
#[test]
fn a_shulker_bullet_falls_once_its_target_is_dying() {
    let mut t = T::new();
    let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
    let pig = t.sim.summon_mob("minecraft:pig", [8.5, 1.0, 0.5], &opts).unwrap();
    t.sim.living_by_id_mut(pig).unwrap().health = 0.0;
    let b = t.sim.summon_shulker_bullet([0.5, 5.5, 0.5], [0.0; 3], Some(pig));
    t.sim.run(1);
    assert_eq!(t.get(b).expect("the bullet").vel, [0.0, -0.04, 0.0]);
}

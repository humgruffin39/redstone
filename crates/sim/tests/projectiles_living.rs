//! Projectiles with owners and what they do to living entities. The expected numbers are worked
//! out from the game's Java (named in each test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{from_snbt, path};
use rdk_core::{BlockState, Pos};
use rdk_sim::{EntityKind, LivingOptions, MobOptions, Pickup, PlayerOptions, Rules, Sim, Slot, world::Stack};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

struct T {
    sim: Sim,
}

impl T {
    /// A sim on easy (the instance's difficulty), no random ticks, a stone floor at y 0 from -16
    /// to 16.
    fn new() -> T {
        T::on(None)
    }

    fn on(difficulty: Option<&str>) -> T {
        let mut d = GameData::from_json(json()).unwrap();
        if let Some(diff) = difficulty {
            d.settings.difficulty = diff.into();
        }
        let data = Arc::new(d);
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

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    /// A mob with no AI and no `finalizeSpawn`, so nothing of its own moves it.
    fn still(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.still_with(id, at, LivingOptions::default())
    }

    fn still_with(&mut self, id: &str, at: [f64; 3], living: LivingOptions) -> u64 {
        let opts = MobOptions { reason: None, no_ai: true, living, ..Default::default() };
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("living").health
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn entity(&self, uid: u64) -> &rdk_sim::Entity {
        self.sim.entities().iter().find(|e| e.uid == uid && e.alive).expect("the entity")
    }

    fn stack(item: &str, components: Option<&str>) -> Stack {
        Stack { item: item.into(), count: 1, max: 64, components: components.map(String::from) }
    }
}

/// `AbstractArrow.setOwner`: a player owner lets anyone pick up an arrow that could not be.
#[test]
fn a_player_owned_arrow_may_be_picked_up() {
    let mut t = T::new();
    let player = t.sim.add_player([5.0, 1.0, 5.0], &PlayerOptions::default());
    let trident = t.sim.summon_trident([0.0, 5.0, 0.0], [0.0; 3], 0, Pickup::Disallowed);
    assert!(t.sim.set_owner(trident, Some(player)));
    assert_eq!(t.sim.owner_of(trident), Some(player));
    assert!(matches!(t.entity(trident).kind, EntityKind::Arrow { pickup: Pickup::Allowed, .. }));
}

/// `Projectile.canHitEntity`: a projectile does not hit its owner (`isPassengerOfSameVehicle`
/// holds for an entity and itself) until `checkLeftOwner` finds it clear, and one with no owner
/// hits at once. A snowball goes when it hits anything (`Snowball.onHit`).
#[test]
fn a_projectile_passes_its_owner_until_it_has_left() {
    let mut t = T::new();
    let owner = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let other = t.still("minecraft:cow", [8.0, 1.0, 0.0]);
    let ball = t.stack_of("minecraft:snowball");
    // Beside each cow, flying into it.
    let owned = t.sim.summon_projectile(ball.clone(), [-1.0, 1.5, 0.0], [1.0, 0.0, 0.0], Some(owner)).unwrap();
    let free = t.sim.summon_projectile(ball, [7.0, 1.5, 0.0], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert!(t.alive(owned), "a snowball does not hit its owner");
    assert_eq!(t.sim.left_owner(owned), Some(false));
    assert!(!t.alive(free), "a snowball with no owner hits the cow");
    let _ = other;
}

impl T {
    fn stack_of(&self, item: &str) -> Stack {
        T::stack(item, None)
    }
}

/// `IceBall.getDamage` is `ceil(1.3 * speed)`, the speed being 0.99 of what it was. It breaks on a
/// block with a sound whose pitch is drawn, and a snowball without one.
#[test]
fn an_ice_ball_hurts_by_its_speed() {
    for (speed, damage) in [(0.5, 1.0), (1.0, 2.0), (3.0, 4.0)] {
        let mut t = T::new();
        let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
        let ball = t.stack_of("minecraft:ice_ball");
        let ball = t.sim.summon_projectile(ball, [-0.8, 1.5, 0.0], [speed, 0.0, 0.0], None).unwrap();
        t.sim.run(1);
        assert!(!t.alive(ball), "at {speed}");
        assert_eq!(t.health(cow), 10.0 - damage, "at {speed}");
    }
    for (item, draws) in [("minecraft:ice_ball", 1), ("minecraft:snowball", 0)] {
        let mut t = T::new();
        let ball = t.stack_of(item);
        let ball = t.sim.summon_projectile(ball, [0.5, 1.5, 0.5], [0.0, -1.0, 0.0], None).unwrap();
        t.sim.seed_level_random(5);
        t.sim.run(1);
        assert!(!t.alive(ball));
        let mut want = rdk_sim::LegacyRandom::new(5);
        for _ in 0..draws {
            want.next_float();
        }
        assert_eq!(t.sim.level_random().next_long(), want.next_long(), "{item}");
    }
}

/// `AbstractArrow.onHitEntity`: `ceil(clamp(length(speed) * baseDamage, 0, MAX))`, here
/// `ceil(3 * 2) = 6`; a cow has no armor, so 10 health goes to 4. `setArrowCount` adds one, and
/// `dealDefaultKnockback` pushes along the arrow's speed: `knockback(0.4, -3, 0)` sets the speed
/// across to `0 / 2 + 0.4F`.
#[test]
fn an_arrow_hurts_and_pushes_a_cow() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let arrow = t.sim.summon_projectile(T::stack("minecraft:arrow", None), [-1.5, 1.5, 0.0], [3.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert!(!t.alive(arrow), "the arrow is gone after it hurts");
    assert_eq!(t.health(cow), 4.0);
    assert_eq!(t.sim.living_by_id(cow).unwrap().arrows, 1);
    assert_eq!(t.entity(cow).vel[0], 0.4f32 as f64);
}

/// `AbstractArrow.onHitEntity` with piercing 1: the first cow is added to
/// `piercingIgnoreEntityIds` and the arrow flies on to the second (the step loop looks again
/// from where it is); a piercing arrow adds no arrow to what it hits.
#[test]
fn a_piercing_arrow_goes_through_two_cows() {
    let mut t = T::new();
    let a = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let b = t.still("minecraft:cow", [1.5, 1.0, 0.0]);
    let arrow = t.sim.summon_projectile(T::stack("minecraft:arrow", None), [-1.5, 1.5, 0.0], [4.0, 0.0, 0.0], None).unwrap();
    assert!(t.sim.set_arrow_state(arrow, 2.0, false, 1));
    t.sim.run(1);
    // ceil(4 * 2) = 8 each.
    assert_eq!(t.health(a), 2.0);
    assert_eq!(t.health(b), 2.0);
    assert_eq!(t.sim.living_by_id(a).unwrap().arrows, 0);
}

/// A hurt that fails (the cow is still invulnerable from the first arrow, and 6 is not more than
/// the 6 it took) bounces the arrow back: `deflect(REVERSE)` at 0.2 turns the speed to
/// `-0.2 * 0.5` of itself, after a `nextFloat` for the turn.
#[test]
fn an_arrow_that_cannot_hurt_bounces_back() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let arrow = T::stack("minecraft:arrow", None);
    t.sim.summon_projectile(arrow.clone(), [-1.5, 1.5, 0.0], [3.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
    let second = t.sim.summon_projectile(arrow, [-1.5, 1.5, 0.0], [3.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
    assert!(t.alive(second));
    assert!(t.entity(second).vel[0] < 0.0, "it goes back the way it came");
}

/// `Snowball.onHitEntity`: 3 to a blaze, thrown by the owner (`thrown(this, owner)`), so the
/// blaze was last hurt by the cow that owns the snowball.
#[test]
fn a_snowball_hurts_a_blaze_for_its_owner() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [-6.0, 1.0, 0.0]);
    let blaze = t.still("minecraft:blaze", [0.0, 1.0, 0.0]);
    t.sim.summon_projectile(T::stack("minecraft:snowball", None), [-1.0, 1.8, 0.0], [1.0, 0.0, 0.0], Some(cow)).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(blaze), 17.0);
    assert_eq!(t.sim.living_by_id(blaze).unwrap().last_hurt_by_mob, Some(cow));
}

/// `ThrownSplashPotion.onHitAsPotion`: a potion that hits a cow is at distance 0 from it, so the
/// scale is 1 and harming deals `(int)(1 * (6 << 0) + 0.5) = 6` (`HealOrHarmMobEffect`).
#[test]
fn a_splash_potion_of_harming_hurts_a_cow() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let potion = T::stack("minecraft:splash_potion", Some("{\"minecraft:potion_contents\":{potion:\"minecraft:harming\"}}"));
    t.sim.summon_projectile(potion, [-1.0, 1.5, 0.0], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
}

/// `ThrownSplashPotion.onHitAsPotion` for a lasting effect: at scale 1 the duration is
/// `(int)(1 * 900 * 1.0 + 0.5) = 900` (poison), less the tick it then has.
#[test]
fn a_splash_potion_of_poison_poisons_a_cow() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let potion = T::stack("minecraft:splash_potion", Some("{\"minecraft:potion_contents\":{potion:\"minecraft:poison\"}}"));
    t.sim.summon_projectile(potion, [-1.0, 1.5, 0.0], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    let e = t.sim.living_by_id(cow).unwrap().effect("minecraft:poison").expect("poisoned").clone();
    assert_eq!((e.duration, e.amplifier), (900, 0));
}

/// `Potions.FREEZING` lasts 900 ticks and `LONG_FREEZING` 1800.
#[test]
fn a_splash_potion_of_freezing_freezes_a_cow() {
    for (potion, duration) in [("freezing", 900), ("long_freezing", 1800)] {
        let mut t = T::new();
        let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
        let contents = format!("{{\"minecraft:potion_contents\":{{potion:\"minecraft:{potion}\"}}}}");
        let stack = T::stack("minecraft:splash_potion", Some(&contents));
        t.sim.summon_projectile(stack, [-1.0, 1.5, 0.0], [1.0, 0.0, 0.0], None).unwrap();
        t.sim.run(1);
        let e = t.sim.living_by_id(cow).unwrap().effect("minecraft:freezing").expect(potion).clone();
        assert_eq!((e.duration, e.amplifier), (duration, 0));
    }
}

/// `AbstractThrownPotion.affectEntitiesAround`: water hurts a blaze (`isSensitiveToWater`) by
/// 1 of `indirectMagic`.
#[test]
fn a_splash_water_bottle_hurts_a_blaze() {
    let mut t = T::new();
    let blaze = t.still("minecraft:blaze", [0.0, 1.0, 0.0]);
    let potion = T::stack("minecraft:splash_potion", Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}"));
    t.sim.summon_projectile(potion, [-1.0, 1.8, 0.0], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(blaze), 19.0);
}

/// `AbstractArrow.doPostHurtEffects` of a tipped arrow: the potion's effect with its duration
/// scaled by the item's 0.125 (`max(floor(900 * 0.125), 1) = 112`).
#[test]
fn a_tipped_arrow_poisons() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [0.0, 1.0, 0.0]);
    let arrow = T::stack("minecraft:tipped_arrow", Some("{\"minecraft:potion_contents\":{potion:\"minecraft:poison\"}}"));
    t.sim.summon_projectile(arrow, [-1.5, 1.5, 0.0], [3.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(cow), 4.0);
    let e = t.sim.living_by_id(cow).unwrap().effect("minecraft:poison").expect("poisoned").clone();
    assert_eq!(e.duration, 112);
}

/// `ProjectileUtil.getMobArrow` and `AbstractSkeleton.performRangedAttack`: the arrow starts at
/// the mob's eyes less 0.1, is owned by it (so nobody may pick it up), and its base damage is
/// `power * 2 + triangle(difficulty * 0.11, 0.57425)`, on easy within `2.11 +- 0.57425`.
#[test]
fn a_mob_shoots_an_arrow() {
    let mut t = T::new();
    let bow = T::stack("minecraft:bow", None);
    let living = LivingOptions { equipment: vec![(Slot::MainHand, bow)], ..Default::default() };
    let zombie = t.still_with("minecraft:zombie", [0.0, 1.0, 0.0], living);
    let cow = t.still("minecraft:cow", [10.0, 1.0, 0.0]);
    let arrow = t.sim.shoot_arrow_from(zombie, cow, 1.0).expect("an arrow");
    assert_eq!(t.sim.owner_of(arrow), Some(zombie));
    let e = t.entity(arrow);
    assert!(matches!(e.kind, EntityKind::Arrow { pickup: Pickup::Disallowed, .. }));
    // A zombie's eyes are 1.74 up.
    let eye = 1.0 + 1.74f32 as f64 - 0.1f32 as f64;
    assert_eq!(e.pos[1], eye);
    assert!(e.vel[0] > 1.0, "shot toward the cow at 1.6");
    let d = t.sim.arrow_base_damage(arrow).unwrap();
    assert!((2.11 - 0.57425..=2.11 + 0.57425).contains(&d), "{d}");
}

/// `WitherSkull.onHitEntity` with no owner: `magic` 5, then on normal wither for 20 * 10 ticks
/// at amplifier 1. An iron golem has 100 health and shrugs off the skull's small burst's push.
#[test]
fn a_wither_skull_withers_on_normal() {
    let mut t = T::on(Some("normal"));
    let golem = t.still("minecraft:iron_golem", [0.0, 1.0, 0.0]);
    t.sim.summon_wither_skull([-1.5, 2.0, 0.0], [1.0, 0.0, 0.0], false);
    t.sim.run(1);
    assert!(t.health(golem) < 100.0);
    let e = t.sim.living_by_id(golem).unwrap().effect("minecraft:wither").expect("withered").clone();
    assert_eq!((e.duration, e.amplifier), (200, 1));
}

/// The ender dragon's body is not pickable (`EnderDragon.isPickable`): an arrow flies through.
#[test]
fn an_arrow_passes_through_the_dragon_body() {
    let mut t = T::new();
    let dragon = t.still("minecraft:ender_dragon", [0.0, 3.0, 0.0]);
    let arrow = t.sim.summon_projectile(T::stack("minecraft:arrow", None), [-6.0, 5.0, 0.0], [3.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert!(t.alive(arrow));
    assert_eq!(t.health(dragon), 200.0);
}

/// `ThrownEnderpearl.onHit`: a living owner that is not a player goes to where the pearl was
/// when its last tick began (`oldPosition`).
#[test]
fn an_ender_pearl_teleports_its_owner() {
    let mut t = T::new();
    let cow = t.still("minecraft:cow", [-10.0, 1.0, 0.0]);
    let pearl = t.sim.summon_ender_pearl([0.0, 3.0, 0.0], [0.0, -0.5, 0.0]);
    t.sim.set_owner(pearl, Some(cow));
    let mut before = t.entity(pearl).pos;
    for _ in 0..40 {
        t.sim.run(1);
        if !t.alive(pearl) {
            break;
        }
        before = t.entity(pearl).pos;
    }
    assert!(!t.alive(pearl));
    assert_eq!(t.entity(cow).pos, before);
}

/// `ThrownEnderpearl.onHit` puts an owner on its own cooldown if the pearl is on one.
#[test]
fn a_players_pearl_on_portal_cooldown_gives_them_ten_ticks_of_cooldown() {
    let start = [0.5, 1.5, 0.5];
    for (wait, expected) in [(7, start), (8, [8.5, 1.0, 0.5])] {
        let mut t = T::on(Some("peaceful"));
        t.put((0, 1, 0), "end_gateway");
        t.put((1, 1, 0), "stone");
        let player = t.sim.add_player([-5.5, 1.0, 0.5], &PlayerOptions::default());
        let pearl = t.sim.summon_ender_pearl(start, [1.0, 0.0, 0.0]);
        assert!(t.sim.set_owner(pearl, Some(player)));
        // The pearl touches the gateway and hits the wall in the same tick. It has no exit.
        t.sim.run(1);
        assert!(!t.alive(pearl));
        assert_eq!(t.entity(player).pos, start);
        t.put((0, 1, 0), "air");
        t.sim.run(wait);
        t.put((0, 1, 0), "end_gateway");
        let exit = from_snbt("{exit_portal:[I;8,1,0],ExactTeleport:1b}").unwrap();
        t.sim.load_block_entity(Pos::new(0, 1, 0), exit);
        // The player's tick counts down once on the hit tick. The fresh gateway takes the
        // player only if the cooldown reaches zero before the player touches it.
        t.sim.run(2);
        assert_eq!(t.entity(player).pos, expected, "after waiting {wait} ticks");
    }
}

/// Blast protection's attribute effect: `explosion_knockback_resistance` +0.15 per level
/// (`LevelBasedValue.perLevel(0.15F)`, worked in floats), id
/// `minecraft:enchantment.blast_protection/chest`.
#[test]
fn blast_protection_resists_explosion_knockback() {
    let mut t = T::new();
    let plate = T::stack("minecraft:iron_chestplate", Some("{\"minecraft:enchantments\":{\"minecraft:blast_protection\":4}}"));
    let living = LivingOptions { equipment: vec![(Slot::Chest, plate)], ..Default::default() };
    let zombie = t.still_with("minecraft:zombie", [0.0, 1.0, 0.0], living);
    t.sim.run(1);
    let v = t.sim.living_by_id(zombie).unwrap().attributes.value("minecraft:explosion_knockback_resistance");
    assert_eq!(v, (0.15f32 + 0.15f32 * 3.0) as f64);
}

/// `PotionContents.is` is false with custom effects, so such water does what its effects do and
/// does not hurt a blaze.
#[test]
fn water_with_effects_of_its_own_does_not_hurt_a_blaze() {
    let mut t = T::new();
    let blaze = t.still("minecraft:blaze", [0.0, 1.0, 0.0]);
    let contents = "{\"minecraft:potion_contents\":{potion:\"minecraft:water\",custom_effects:[{id:\"minecraft:speed\",duration:100}]}}";
    let potion = T::stack("minecraft:splash_potion", Some(contents));
    t.sim.summon_projectile(potion, [-1.0, 1.8, 0.0], [1.0, 0.0, 0.0], None).unwrap();
    t.sim.run(1);
    assert_eq!(t.health(blaze), 20.0);
    assert!(t.sim.living_by_id(blaze).unwrap().effect("minecraft:speed").is_some());
}

/// Throws a pearl of `owner`'s at a wall from (4.5, 2.5, 4.5).
fn pearl_at_wall(t: &mut T, owner: u64) -> u64 {
    t.put((6, 2, 4), "stone");
    let pearl = t.sim.summon_ender_pearl([4.5, 2.5, 4.5], [2.0, 0.0, 0.0]);
    assert!(t.sim.set_owner(pearl, Some(owner)));
    pearl
}

/// `ThrownEnderpearl.onHit` teleports its owner with `teleport(TeleportTransition)`, which takes
/// it off what it rides.
#[test]
fn a_pearl_takes_its_owner_off_a_minecart() {
    let mut t = T::new();
    let p = t.sim.add_player([-4.5, 1.0, -4.5], &PlayerOptions::default());
    let cart = t.sim.summon_minecart("minecart", [-4.5, 1.0, -4.5], [0.0; 3]).unwrap();
    assert!(t.sim.start_riding(p, cart));
    let pearl = pearl_at_wall(&mut t, p);
    t.sim.run(1);
    assert!(!t.alive(pearl));
    assert!(t.sim.passengers_of(cart).is_empty());
    let at = t.entity(p).pos;
    assert_eq!((at[0], at[2]), (4.5, 4.5));
}

/// `ThrownEnderpearl.isAllowedToTeleportOwner`: an owner that sleeps stays in its bed.
#[test]
fn a_pearl_leaves_a_sleeping_owner_alone() {
    let mut t = T::new();
    t.put((-4, 1, -4), "red_bed[facing=east,part=head,occupied=true]");
    let asleep = t.still("minecraft:villager", [-3.5, 1.5625, -3.5]);
    let awake = t.still("minecraft:villager", [-6.5, 1.0, -6.5]);
    t.sim.living_by_id_mut(asleep).unwrap().sleeping = Some(Pos::new(-4, 1, -4));
    let first = pearl_at_wall(&mut t, asleep);
    t.sim.run(1);
    assert!(!t.alive(first));
    assert_eq!(t.entity(asleep).pos[0], -3.5);
    pearl_at_wall(&mut t, awake);
    t.sim.run(1);
    assert_eq!(t.entity(awake).pos[0], 4.5);
}

/// `ThrownEnderpearl.tick`: a dead player's pearl goes, unless `ender_pearls_vanish_on_death` is
/// off.
#[test]
fn a_dead_player_s_pearls_vanish() {
    for (rule, stays) in [("true", false), ("false", true)] {
        let mut d = GameData::from_json(json()).unwrap();
        d.settings.game_rules.insert("ender_pearls_vanish_on_death".into(), rule.into());
        let data = Arc::new(d);
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut t = T { sim: Sim::new(data, rules) };
        let p = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
        let pearl = t.sim.summon_ender_pearl([4.5, 50.0, 4.5], [0.0; 3]);
        assert!(t.sim.set_owner(pearl, Some(p)));
        t.sim.run(1);
        assert!(t.alive(pearl), "its owner lives");
        t.sim.living_by_id_mut(p).unwrap().health = 0.0;
        t.sim.run(1);
        assert_eq!(t.alive(pearl), stays, "{rule}");
    }
}

/// `ThrownEgg.onHit`: a chick looks where its egg did. One put in the air looks south and
/// `updateRotation` turns it a fifth of the way to its course, 90 degrees round.
#[test]
fn a_chick_faces_the_way_its_egg_did() {
    let mut t = T::new();
    t.put((2, 2, 0), "stone");
    for _ in 0..200 {
        let egg = t.stack_of("minecraft:egg");
        t.sim.summon_projectile(egg, [0.5, 2.5, 0.5], [1.7, 0.0, 0.0], None).unwrap();
        t.sim.run(1);
        let chick = t.sim.entities().iter().find(|e| t.sim.living_by_id(e.uid).is_some());
        if let Some(uid) = chick.map(|e| e.uid) {
            assert_eq!(t.sim.living_by_id(uid).unwrap().y_rot, 18.0);
            return;
        }
    }
    panic!("no egg hatched");
}

/// `LlamaSpit(level, llama)`: half of `getBbWidth() + 1.0F`, added as floats, ahead of the llama,
/// here of one half as large, whose width tells floats from doubles.
#[test]
fn a_spit_leaves_from_the_llama_s_front() {
    let mut t = T::new();
    let facing = LivingOptions { y_rot: Some(0.0), ..Default::default() };
    let llama = t.still_with("minecraft:llama", [0.0, 1.0, 0.0], facing);
    let cow = t.still("minecraft:cow", [0.0, 1.0, 8.0]);
    t.sim.living_by_id_mut(llama).unwrap().attributes.set_base("minecraft:scale", 0.5);
    t.sim.run(1);
    let (i, j) = (t.sim.entity_index(llama).unwrap(), t.sim.entity_index(cow).unwrap());
    t.sim.mob_spit(i, j);
    let spit = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::LlamaSpit)).expect("a spit");
    assert_eq!(spit.pos[2], (0.9f32 * 0.5 + 1.0) as f64 * 0.5);
}

/// `ItemEntity.playerTouch` and `tryToMerge`: an item with a `target` is only that player's to
/// take and joins no other, and keeps its `Owner` when saved.
#[test]
fn an_item_kept_for_a_player_is_left_by_the_others() {
    let mut t = T::new();
    let stranger = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let owner = t.sim.add_player([8.5, 1.0, 0.5], &PlayerOptions::default());
    let item = |t: &mut T, more: &str, at: [f64; 3]| {
        let tag = format!("{{id:\"minecraft:item\",Item:{{id:\"minecraft:dirt\",count:1}}{more}}}");
        t.sim.load_entity(&from_snbt(&tag).unwrap(), Some(at)).unwrap()
    };
    let kept = format!(",Owner:[I;0,0,0,{owner}]");
    let near = item(&mut t, &kept, [0.5, 1.0, 0.5]);
    let saved = t.sim.entity_data(near).unwrap();
    assert_eq!(path(&saved, &["Owner"]), Some(&from_snbt(&format!("[I;0,0,0,{owner}]")).unwrap()));
    let theirs = item(&mut t, &kept, [8.5, 1.0, 0.5]);
    let (a, b) = (item(&mut t, &kept, [0.5, 1.0, 8.5]), item(&mut t, "", [0.5, 1.0, 8.5]));
    t.sim.run(45);
    assert!(t.alive(near), "it is kept for another");
    assert!(!t.alive(theirs));
    assert!(t.alive(a) && t.alive(b), "they do not merge");
    let has = |p: u64| t.sim.player_inventory(p).into_iter().flatten().map(|s| s.count).sum::<u32>();
    assert_eq!((has(stranger), has(owner)), (0, 1));
}

/// `ThrownEnderpearl.onHit`: one pearl in 20 of a player's brings an endermite, but only under
/// `spawn_mobs` and `spawn_monsters` (`isSpawningMonsters`) and off peaceful.
#[test]
fn a_pearl_brings_an_endermite_only_where_monsters_spawn() {
    let cases = [("true", "true", "easy"), ("false", "true", "easy"), ("true", "false", "easy"), ("true", "true", "peaceful")];
    let came = cases.map(|(mobs, monsters, difficulty)| {
        let mut d = GameData::from_json(json()).unwrap();
        d.settings.difficulty = difficulty.into();
        d.settings.game_rules.insert("spawn_mobs".into(), mobs.into());
        d.settings.game_rules.insert("spawn_monsters".into(), monsters.into());
        let data = Arc::new(d);
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut t = T { sim: Sim::new(data, rules) };
        t.sim.seed(1);
        let p = t.sim.add_player([-4.5, 2.5, 4.5], &PlayerOptions { creative: true, ..Default::default() });
        t.sim.set_player_rotation(p, 30.0, 20.0);
        let mut came = false;
        for _ in 0..200 {
            let pearl = pearl_at_wall(&mut t, p);
            t.sim.run(1);
            assert!(!t.alive(pearl));
            let mite = |e: &rdk_sim::Entity| t.sim.living_by_id(e.uid).is_some_and(|l| l.type_id() == "minecraft:endermite");
            // `endermite.snapTo(..., owner.getYRot(), owner.getXRot())`.
            let looks = t.sim.entities().iter().find(|e| mite(e)).map(|e| t.sim.living_by_id(e.uid).unwrap()).map(|l| (l.y_rot, l.x_rot));
            let l = t.sim.living_by_id(p).unwrap();
            assert!(came || looks.is_none_or(|r| r == (l.y_rot, l.x_rot)), "{looks:?}");
            came |= looks.is_some();
        }
        came
    });
    assert_eq!(came, [true, false, false, false]);
}

/// `AbstractThrownPotion.douseFire`: water puts out candles and campfires with `BLOCK_CHANGE`,
/// frequency 11, which the sensor takes over the landing's 2 from the same block.
#[test]
fn water_putting_out_a_flame_is_heard() {
    let heard = ["candle[lit=true]", "campfire[lit=true]"].map(|lit| {
        let mut t = T::new();
        t.put((3, 1, 0), lit);
        t.put((0, 1, 0), "sculk_sensor");
        t.put((0, 1, 1), "comparator[facing=north]");
        t.put((0, 1, 2), "redstone_wire[north=side,south=side]");
        let water = T::stack("minecraft:splash_potion", Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}"));
        t.sim.summon_projectile(water, [3.5, 2.0, 0.5], [0.0, -1.5, 0.0], None).unwrap();
        t.sim.run(10);
        let get = |at: (i32, i32, i32), key: &str| t.sim.data().get(t.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap();
        assert_eq!(get((3, 1, 0), "lit"), "false", "{lit}");
        get((0, 1, 2), "power").to_string()
    });
    assert_eq!(heard, ["11", "11"]);
}

//! What projectiles do for the entity they came from, and what becomes of them far above the world.
//! Expected results are worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, MobOptions, Rules, Sim};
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

fn sim() -> Sim {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data(), rules);
    sim.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, Pos::new(x, 0, z), "stone");
        }
    }
    sim
}

fn put(sim: &mut Sim, at: Pos, text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(at, s);
}

fn cow(sim: &mut Sim, at: [f64; 3]) -> u64 {
    let still = MobOptions { no_ai: true, ..Default::default() };
    sim.summon_mob("minecraft:cow", at, &still).expect("a cow")
}

fn arrow() -> Stack {
    Stack { item: "minecraft:arrow".to_string(), count: 1, max: 64, components: None }
}

/// `Projectile.ownerCanBreakBlock`: a mob's arrow breaks a decorated pot as a player's does, under
/// `mob_griefing`.
#[test]
fn a_mobs_arrow_breaks_a_decorated_pot_with_mob_griefing() {
    for griefing in [true, false] {
        let mut sim = sim();
        if !griefing {
            assert!(sim.run_command(Pos::new(0, 1, 0), "gamerule mob_griefing false").is_empty());
        }
        let pot = Pos::new(3, 1, 0);
        put(&mut sim, pot, "decorated_pot[cracked=false,facing=north,waterlogged=false]");
        let owner = cow(&mut sim, [-3.0, 1.0, 0.5]);
        sim.summon_projectile(arrow(), [1.0, 1.5, 0.5], [1.0, 0.0, 0.0], Some(owner)).expect("an arrow");
        sim.run(5);
        assert_eq!(sim.data().name(sim.get(pot)) == "air", griefing);
    }
}

/// `AbstractHurtingProjectile.killIfTooHigh`: over 30 blocks above the top of the world a fireball or a
/// wither skull goes off, and a dragon's fireball is just gone.
#[test]
fn a_fireball_ends_far_above_the_world() {
    // The highest block is at y 319.
    for (y, ends) in [(349.5, false), (350.5, true)] {
        for (kind, hurts) in [("fireball", true), ("skull", true), ("dragon", false)] {
            let mut sim = sim();
            let cow = cow(&mut sim, [2.5, y, 0.5]);
            let at = [0.5, y, 0.5];
            let shot = match kind {
                "fireball" => sim.summon_fireball(at, [0.0; 3], 1),
                "skull" => sim.summon_wither_skull(at, [0.0; 3], false),
                _ => sim.summon_dragon_fireball(at, [0.0; 3]),
            };
            sim.run(1);
            let there = sim.entities().iter().any(|e| e.uid == shot && e.alive);
            assert_eq!(there, !ends, "{kind} at {y}");
            let health = sim.living_by_id(cow).expect("the cow").health;
            assert_eq!(health < 10.0, ends && hurts, "{kind} at {y}: {health}");
        }
    }
}

/// `DragonFireball.onHit` leaves its cloud whoever it hits, its owner as well once it has left it.
#[test]
fn a_dragon_fireball_leaves_its_breath_on_its_owner() {
    let mut sim = sim();
    let owner = cow(&mut sim, [4.5, 1.0, 0.5]);
    let shot = sim.summon_dragon_fireball([-3.5, 1.2, 0.5], [1.0, 0.0, 0.0]);
    assert!(sim.set_owner(shot, Some(owner)));
    sim.run(10);
    assert!(!sim.entities().iter().any(|e| e.uid == shot && e.alive));
    assert_eq!(sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::AreaEffectCloud(_))).count(), 1);
}

/// `Projectile.isOutsideOwnerCollisionRange` minds an owner nothing can point at, such as an item.
#[test]
fn a_projectile_has_not_left_an_owner_that_cannot_be_picked() {
    let mut sim = sim();
    let owner = sim.summon_stack([0.5, 1.0, 0.5], [0.0; 3], arrow());
    let shot = sim.summon_projectile(arrow(), [0.5, 1.5, 0.5], [0.0, 0.5, 0.0], Some(owner)).expect("an arrow");
    sim.run(1);
    assert_eq!(sim.left_owner(shot), Some(false));
    sim.run(5);
    assert_eq!(sim.left_owner(shot), Some(true));
}

/// `EnderDragonPart.getGraphRoot` is the dragon's, so what the dragon shoots passes its parts until it
/// has left it.
#[test]
fn a_projectile_passes_the_parts_of_the_dragon_that_shot_it() {
    for owned in [false, true] {
        let mut sim = sim();
        let dragon = sim.summon_mob("minecraft:ender_dragon", [0.5, 80.0, 0.5], &MobOptions::default()).expect("a dragon");
        sim.run(2);
        let body = sim.dragon_parts(dragon).into_iter().find(|p| p.name == "body").expect("a body").aabb();
        let middle = |k: usize| (body[k] + body[k + 3]) / 2.0;
        let at = [middle(0), body[4] + 0.5, middle(2)];
        let shot = sim.summon_projectile(arrow(), at, [0.0, -1.0, 0.0], owned.then_some(dragon)).expect("an arrow");
        sim.run(1);
        let v = sim.entities().iter().find(|e| e.uid == shot && e.alive).map_or(0.0, |e| e.vel[1]);
        assert_eq!(v < -0.9, owned, "{v}");
    }
}

fn dropped(sim: &Sim, id: &str) -> usize {
    sim.entities().iter().filter(|e| e.alive && matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == id)).count()
}

fn arrows(sim: &Sim) -> usize {
    sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::Arrow { .. })).count()
}

/// `Entity.spawnAtLocation` drops no broken item: a returning trident whose owner is dead.
#[test]
fn a_worn_out_trident_does_not_drop() {
    for (damage, drops) in [(249, 1), (250, 0)] {
        let mut sim = sim();
        let owner = cow(&mut sim, [-3.0, 1.0, 0.5]);
        let Some(rdk_core::nbt::Nbt::Compound(m)) = sim.entity_data(owner) else { panic!("no data") };
        let said = sim.run_command(
            Pos::new(0, 1, 0),
            &format!(
                "summon trident 3.5 3 0.5 {{item:{{id:\"trident\",count:1,components:{{damage:{damage},\
                 enchantments:{{loyalty:3}}}}}},DealtDamage:1b,pickup:1b,Owner:{}}}",
                rdk_core::nbt::to_snbt(&m["UUID"])
            ),
        );
        assert!(said.is_empty(), "{said:?}");
        assert_eq!(arrows(&sim), 1);
        sim.run_command(Pos::new(0, 1, 0), "kill @e[type=cow]");
        sim.run(1);
        assert_eq!((arrows(&sim), dropped(&sim, "minecraft:trident")), (0, drops), "{damage}");
    }
}

/// The same of an arrow that all but stops as an invulnerable mob turns it back
/// (`AbstractArrow.onHitEntity`).
#[test]
fn a_worn_out_arrow_does_not_drop() {
    for (damage, drops) in [(9, 1), (10, 0)] {
        let mut sim = sim();
        let commands = [
            "summon cow 2.5 1 0.5 {NoAI:1b,Invulnerable:1b}".to_string(),
            format!(
                "summon arrow 2.0495 1.5 0.5 {{item:{{id:\"arrow\",count:1,components:{{max_stack_size:1,\
                 max_damage:10,damage:{damage}}}}},pickup:1b,NoGravity:1b,Motion:[0.001d,0.0d,0.0d]}}"
            ),
        ];
        for c in &commands {
            let said = sim.run_command(Pos::new(0, 1, 0), c);
            assert!(said.is_empty(), "{said:?}");
        }
        sim.run(1);
        assert_eq!((arrows(&sim), dropped(&sim, "minecraft:arrow")), (0, drops), "{damage}");
    }
}

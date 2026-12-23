//! Slimes, magma cubes, sulfur cubes, ghasts, happy ghasts, blazes, squids, guardians, spiders
//! wardens, breezes and creakings. Expected draws, sizes and timings are worked out from the game's Java (named in each
//! test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::mob::brain::Memory;
use rdk_sim::mob::kinds::{AngerLevel, BreezePose, WardenPose};
use rdk_sim::{EntityKind, LegacyRandom, LivingOptions, MobOptions, Pickup, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A sim on easy, the instance's difficulty, with no random ticks, and a stone floor with
    /// grass on top from -16 to 16 at y 0.
    fn new() -> T {
        T::with_data(data())
    }

    /// The same with mobs and monsters spawning, as a world's defaults have it.
    fn spawning() -> T {
        let mut d = GameData::from_json(json()).unwrap();
        d.settings.game_rules.insert("spawn_mobs".into(), "true".into());
        d.settings.game_rules.insert("spawn_monsters".into(), "true".into());
        T::with_data(Arc::new(d))
    }

    /// The same on a difficulty of its own.
    fn on(difficulty: &str) -> T {
        let mut d = GameData::from_json(json()).unwrap();
        d.settings.difficulty = difficulty.into();
        T::with_data(Arc::new(d))
    }

    fn with_data(data: Arc<GameData>) -> T {
        let mut rules = Rules::detect(&data);
        rules.random_tick_speed = 0;
        let mut sim = Sim::new(data, rules);
        sim.seed(1);
        let mut t = T { sim };
        for x in -16..=16 {
            for z in -16..=16 {
                t.put((x, -1, z), "stone");
                t.put((x, 0, z), "grass_block[snowy=false]");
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

    fn fill(&mut self, from: (i32, i32, i32), to: (i32, i32, i32), text: &str) {
        for x in from.0..=to.0 {
            for y in from.1..=to.1 {
                for z in from.2..=to.2 {
                    self.put((x, y, z), text);
                }
            }
        }
    }

    fn summon(&mut self, id: &str, at: [f64; 3], opts: MobOptions) -> u64 {
        self.sim.summon_mob(id, at, &opts).expect("a mob")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.living_by_id(uid).is_some()
    }

    fn health(&self, uid: u64) -> f32 {
        self.sim.living_by_id(uid).expect("living").health
    }

    /// The ids of the living entities of type `id`.
    fn all(&self, id: &str) -> Vec<u64> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive && self.sim.living_by_id(e.uid).is_some_and(|l| l.id == id))
            .map(|e| e.uid)
            .collect()
    }
}

fn no_spawn() -> MobOptions {
    MobOptions { reason: None, ..Default::default() }
}

// Cube mobs.

/// `AbstractCubeMob.setSpawnSize`: `level.getRandom().nextInt(3)`, then (below 2) `nextFloat() <
/// 0.5F * getSpecialMultiplier()`, after `Mob.finalizeSpawn`'s triangle and `nextFloat`. On easy
/// the effective difficulty is under 2, so the multiplier is 0 and the float never wins; the size
/// is `1 << nextInt(3)` and the health its square.
#[test]
fn a_spawned_slime_draws_its_size_from_the_level() {
    let mut t = T::new();
    t.sim.seed_level_random(7);
    let mut r = LegacyRandom::new(7);
    let slime = t.summon("slime", [0.5, 1.0, 0.5], MobOptions::default());
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    let scale = r.next_int(3);
    if scale < 2 {
        r.next_float();
    }
    let size = 1 << scale;
    assert_eq!(t.sim.cube_size_by_id(slime), Some(size));
    assert_eq!(t.health(slime), (size * size) as f32);
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    // `getDefaultDimensions`: the type's 0.52 scaled by the size.
    let e = t.sim.entities().iter().find(|e| e.uid == slime).unwrap();
    assert!((e.size().0 - 0.52 * size as f32).abs() < 1e-6);
}

/// A slime hops: `CubeMobKeepOnJumpingGoal` asks the move control to move every tick it runs,
/// and `CubeMobMoveControl` jumps when its `jumpDelay` runs out, then waits `nextInt(20) + 10`
/// ticks on the ground; `jumpFromGround` sets the vertical speed to the jump power, 0.42.
#[test]
fn a_slime_hops_about() {
    let mut t = T::new();
    let slime = t.summon("slime", [0.5, 1.0, 0.5], no_spawn());
    let start = t.pos(slime);
    let mut jumps = 0;
    let mut last_y = start[1];
    let mut rising = false;
    for _ in 0..400 {
        t.sim.run(1);
        let y = t.pos(slime)[1];
        if y > last_y + 0.1 && !rising {
            jumps += 1;
            rising = true;
        } else if y <= last_y {
            rising = false;
        }
        last_y = y;
    }
    let p = t.pos(slime);
    let moved = ((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt();
    assert!(jumps >= 8, "only {jumps} hops");
    assert!(moved > 1.0, "the slime stayed put: {moved}");
}

/// `AbstractCubeMob.remove`: a dying slime of size 4 leaves `2 + random.nextInt(3)` slimes of
/// size 2 when it is removed (20 ticks after death), each turned by the parent's
/// `random.nextFloat() * 360.0F`, with full health (4) and set out around where it was.
#[test]
fn a_big_slime_splits_when_it_dies() {
    let mut t = T::new();
    let slime = t.summon("slime", [0.5, 1.0, 0.5], no_spawn());
    t.sim.cube_set_size_by_id(slime, 4);
    t.sim.run(30);
    assert!(t.sim.damage_entity(slime, "minecraft:magic", 100.0));
    // `tickDeath` removes it once `deathTime` reaches 20; nothing draws from its generator
    // while it is dying (no ambient sound, no AI, and it lies on the ground).
    t.sim.run(19);
    assert!(t.sim.entities().iter().any(|e| e.uid == slime && e.alive));
    let mut r = t.sim.entity_random(slime).unwrap();
    let at = t.pos(slime);
    t.sim.run(1);
    assert!(!t.alive(slime));
    let count = 2 + r.next_int(3);
    let kids: Vec<u64> = t.all("minecraft:slime");
    assert_eq!(kids.len() as i32, count);
    for (k, kid) in kids.iter().enumerate() {
        assert_eq!(t.sim.cube_size_by_id(*kid), Some(2));
        assert_eq!(t.health(*kid), 4.0);
        let yaw = r.next_float() * 360.0;
        let l = t.sim.living_by_id(*kid).unwrap();
        // The child ticked once after being placed (it joined before the tick ended), so only
        // check where it started out: `(i % 2 - 0.5F) * width / 2` and `(i / 2 - 0.5F) * ...`.
        let off = 0.52f32 * 4.0 / 2.0;
        let xd = ((k % 2) as f32 - 0.5) * off;
        let zd = ((k / 2) as f32 - 0.5) * off;
        let p = t.pos(*kid);
        assert!((p[0] - (at[0] + xd as f64)).abs() < 0.5, "kid {k} at {p:?}");
        assert!((p[2] - (at[2] + zd as f64)).abs() < 0.5, "kid {k} at {p:?}");
        let _ = (l, yaw);
    }
}

/// The smallest slimes drop slime balls (`entity_properties` with `type_specific/cube_mob` size
/// 1), and not killed by a frog (`damage_source_properties`), 0 to 2 of them.
#[test]
fn a_tiny_slime_drops_slime_balls() {
    let mut t = T::new();
    let mut total = 0;
    for k in 0..12 {
        let slime = t.summon("slime", [0.5 + k as f64, 1.0, 0.5], no_spawn());
        assert_eq!(t.sim.cube_size_by_id(slime), Some(1));
        assert!(t.sim.damage_entity(slime, "minecraft:magic", 100.0));
    }
    t.sim.run(1);
    for e in t.sim.entities() {
        if let EntityKind::Item { stack, .. } = &e.kind
            && stack.item == "minecraft:slime_ball"
        {
            total += stack.count;
        }
    }
    // Uniform 0 to 2 for each of twelve: some fall.
    assert!(total > 0 && total <= 24, "{total} slime balls");
    let notes: Vec<String> = t.sim.take_notes().into_iter().map(|n| n.what).collect();
    assert!(!notes.iter().any(|n| n.contains("condition")), "{notes:?}");
}

/// `MagmaCube.jumpInLiquid(LAVA)`: in lava a magma cube's float goal jumps it up at `0.22F +
/// size * 0.05F` each time, so it rises to the surface instead of sinking.
#[test]
fn a_magma_cube_bobs_up_in_lava() {
    let mut t = T::new();
    t.fill((-3, -4, -3), (3, 0, 3), "lava[level=0]");
    let cube = t.summon("magma_cube", [0.5, -3.0, 0.5], no_spawn());
    t.sim.cube_set_size_by_id(cube, 2);
    let mut top: f64 = -10.0;
    for _ in 0..100 {
        t.sim.run(1);
        top = top.max(t.pos(cube)[1]);
    }
    assert!(t.alive(cube), "the magma cube burned");
    assert!(top > -1.0, "the magma cube stayed down at {top}");
}

// Ghasts and blazes.

/// `GhastShootFireballGoal`: with a player in sight within 64 blocks the ghast charges
/// (`isCharging` past 10 ticks) and at 20 shoots a large fireball it owns, which explodes where
/// it hits (`LargeFireball.onHit`). The explosion's damage source is `player_explosion` with the
/// ghast behind it (`DamageSources.explosion(fireball, ghast)`), so the player is hurt.
#[test]
fn a_ghast_shoots_a_fireball_at_a_player() {
    let mut t = T::new();
    let ghast = t.summon("ghast", [0.5, 6.0, 0.5], no_spawn());
    let player = t.sim.add_player([12.5, 1.0, 0.5], &PlayerOptions::default());
    let mut charged = false;
    let mut fireball = false;
    for _ in 0..200 {
        t.sim.run(1);
        charged |= t.sim.ghast_charging(ghast) == Some(true);
        fireball |= t.sim.entities().iter().any(|e| matches!(e.kind, EntityKind::LargeFireball { .. }));
        if t.health(player) < 20.0 {
            break;
        }
    }
    assert!(charged, "the ghast never charged");
    assert!(fireball, "no fireball");
    assert!(t.health(player) < 20.0, "the fireball missed");
    assert!(t.alive(ghast));
}

/// A ghast without a target drifts: `RandomFloatAroundGoal` picks `center + (nextFloat() * 2 -
/// 1) * 16` on each axis and `GhastMoveControl` pushes toward it every two to six ticks; ghasts
/// never take fall damage (`checkFallDamage` does nothing).
#[test]
fn a_ghast_floats_around() {
    let mut t = T::new();
    let ghast = t.summon("ghast", [0.5, 10.0, 0.5], no_spawn());
    let start = t.pos(ghast);
    let mut moved: f64 = 0.0;
    for _ in 0..200 {
        t.sim.run(1);
        let p = t.pos(ghast);
        moved = moved.max(((p[0] - start[0]).powi(2) + (p[1] - start[1]).powi(2) + (p[2] - start[2]).powi(2)).sqrt());
    }
    assert!(moved > 2.0, "the ghast stayed put: {moved}");
    assert_eq!(t.health(ghast), 10.0);
}

/// `BlazeAttackGoal`: once it sees its target beyond two blocks, the blaze charges for 60 ticks
/// (`setCharged(true)`), then shoots three small fireballs 6 ticks apart, each aimed by
/// `random.triangle(xd, 2.297 * sqd)` and `random.triangle(zd, ...)` on the blaze's own
/// generator, and is no longer charged after the third.
#[test]
fn a_blaze_fires_a_volley_of_three() {
    let mut t = T::new();
    let blaze = t.summon("blaze", [0.5, 1.0, 0.5], no_spawn());
    t.sim.add_player([10.5, 1.0, 0.5], &PlayerOptions::default());
    let mut shots: Vec<u64> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut charged_at = None;
    let mut uncharged_at = None;
    for tick in 0..200u64 {
        t.sim.run(1);
        let charged = t.sim.blaze_charged(blaze) == Some(true);
        if charged_at.is_none() && charged {
            charged_at = Some(tick);
        }
        if charged_at.is_some() && uncharged_at.is_none() && !charged {
            uncharged_at = Some(tick);
        }
        for e in t.sim.entities() {
            if matches!(e.kind, EntityKind::SmallFireball { .. }) && seen.insert(e.uid) {
                shots.push(tick);
            }
        }
    }
    let c = charged_at.expect("the blaze never charged");
    assert!(shots.len() >= 3, "{} shots", shots.len());
    assert_eq!(shots[0], c + 60);
    assert_eq!(shots[1], shots[0] + 6);
    assert_eq!(shots[2], shots[1] + 6);
    // `attackStep` 5 comes 6 ticks after the third shot: 100 ticks of rest, uncharged.
    assert_eq!(uncharged_at, Some(shots[2] + 6));
}

/// `Blaze.isSensitiveToWater`: standing in water hurts it by 1 (`drown`) whenever it can be hurt.
#[test]
fn water_hurts_a_blaze() {
    let mut t = T::new();
    t.fill((-2, 1, -2), (2, 1, 2), "water[level=0]");
    let blaze = t.summon("blaze", [0.5, 1.0, 0.5], no_spawn());
    t.sim.run(30);
    assert!(t.health(blaze) < 20.0);
}

// Squids.

/// `SquidRandomMovementGoal` gives a squid in water a movement vector `(cos(a) * 0.2, -0.1 +
/// nextFloat() * 0.2, sin(a) * 0.2)`, which `Squid.aiStep` takes as its velocity in the second
/// half of each tentacle stroke; so it swims.
#[test]
fn a_squid_swims() {
    let mut t = T::new();
    t.fill((-8, 1, -8), (8, 8, 8), "water[level=0]");
    let squid = t.summon("squid", [0.5, 4.0, 0.5], no_spawn());
    let start = t.pos(squid);
    t.sim.run(100);
    let v = t.sim.squid_movement_vector(squid).unwrap();
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    assert!((h - 0.2).abs() < 1e-6, "{v:?}");
    assert!(v[1] >= -0.1 && v[1] <= 0.1);
    let p = t.pos(squid);
    let moved = ((p[0] - start[0]).powi(2) + (p[2] - start[2]).powi(2)).sqrt();
    assert!(moved > 0.5, "the squid stayed put");
    assert!(t.alive(squid));
}

/// `Squid.hurtServer`: hurt by a mob, it squirts ink: `makeSound(getSquirtSound())` draws a voice
/// pitch (two floats), then 30 particles draw three floats each. Hurt with no attacker, it does
/// not; the rest of the hurt draws the same either way, so the attacked squid's generator is 92
/// floats further on.
#[test]
fn a_squid_hurt_by_a_mob_squirts_ink() {
    let run = |by_mob: bool| {
        let mut t = T::new();
        t.fill((-8, 1, -8), (8, 8, 8), "water[level=0]");
        let squid = t.summon("squid", [0.5, 4.0, 0.5], MobOptions { no_ai: true, ..no_spawn() });
        let cow = t.summon("cow", [5.5, 1.0, 5.5], MobOptions { no_ai: true, ..no_spawn() });
        if by_mob {
            // `Squid.hurtServer` is true only when a mob did it.
            assert!(t.sim.damage_entity_by(squid, "minecraft:mob_attack", 1.0, cow));
        } else {
            assert!(!t.sim.damage_entity(squid, "generic", 1.0));
        }
        t.sim.entity_random(squid).unwrap()
    };
    let mut plain = run(false);
    let mut inked = run(true);
    for _ in 0..92 {
        plain.next_float();
    }
    assert_eq!(plain.next_long(), inked.next_long());
}

/// `GlowSquid.hurtServer`: once its squid self has been hurt by a mob it goes dark for 100 ticks,
/// counted down in `aiStep`.
#[test]
fn a_glow_squid_goes_dark_when_hurt() {
    let mut t = T::new();
    t.fill((-8, 1, -8), (8, 8, 8), "water[level=0]");
    let squid = t.summon("glow_squid", [0.5, 4.0, 0.5], no_spawn());
    let cow = t.summon("cow", [5.5, 1.0, 5.5], MobOptions { no_ai: true, ..no_spawn() });
    assert!(t.sim.damage_entity_by(squid, "minecraft:mob_attack", 1.0, cow));
    assert_eq!(t.sim.glow_squid_dark_ticks(squid), Some(100));
    t.sim.run(10);
    assert_eq!(t.sim.glow_squid_dark_ticks(squid), Some(90));
}

/// `AgeableWaterCreature.handleAirSupply`: out of water a squid loses a breath a tick and, at
/// -20, takes 2 drowning damage.
#[test]
fn a_squid_chokes_on_land() {
    let mut t = T::new();
    let squid = t.summon("squid", [0.5, 1.0, 0.5], no_spawn());
    t.sim.run(330);
    assert!(t.health(squid) < 10.0);
}

// Guardians.

/// `GuardianAttackGoal`: it starts at `attackTime` -10, locks the beam on (`setActiveAttackTarget`)
/// when the count reaches 0, and at `getAttackDuration()`, 80, hurts the target with magic and a
/// melee hit and lets go.
#[test]
fn a_guardian_beam_hits_after_eighty_ticks() {
    let mut t = T::new();
    t.fill((-8, 1, -8), (8, 6, 8), "water[level=0]");
    let guardian = t.summon("guardian", [0.5, 2.0, 0.5], no_spawn());
    let player = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    let mut locked = None;
    let mut hit = None;
    for tick in 0..400u64 {
        t.sim.run(1);
        if locked.is_none() && t.sim.guardian_beam_target(guardian) == Some(player) {
            locked = Some(tick);
        }
        if hit.is_none() && t.health(player) < 20.0 {
            hit = Some(tick);
            break;
        }
    }
    let l = locked.expect("the beam never locked on");
    assert_eq!(hit, Some(l + 80));
    // The goal stops, and lets go of the beam, at the selector's next full update.
    t.sim.run(2);
    assert_eq!(t.sim.guardian_beam_target(guardian), None);
}

/// `ElderGuardian.customServerAiStep`: every 1200 ticks by `tickCount + id`, mining fatigue III
/// for 6000 ticks to survival players within 50 blocks.
#[test]
fn an_elder_guardian_tires_players_out() {
    let mut t = T::new();
    t.fill((-8, 1, -8), (8, 6, 8), "water[level=0]");
    t.summon("elder_guardian", [0.5, 2.0, 0.5], no_spawn());
    let far = t.sim.add_player([40.5, 1.0, 0.5], &PlayerOptions::default());
    let creative = t.sim.add_player([30.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    t.sim.run(1201);
    let l = t.sim.living_by_id(far).unwrap();
    let e = l.effect("minecraft:mining_fatigue").expect("no mining fatigue");
    assert_eq!(e.amplifier, 2);
    assert!(e.duration > 4800 && e.duration <= 6000);
    assert!(!t.sim.living_by_id(creative).unwrap().has_effect("minecraft:mining_fatigue"));
}

// Spiders.

/// `Spider.tick` sets `isClimbing` from `horizontalCollision`, and `onClimbable` is that flag: a
/// spider chasing a player on top of a wall goes up it.
#[test]
fn a_spider_climbs_a_wall() {
    let mut t = T::new();
    t.fill((3, 1, -3), (3, 4, 3), "stone");
    let spider = t.summon("spider", [0.5, 1.0, 0.5], no_spawn());
    let player = t.sim.add_player([3.5, 5.0, 0.5], &PlayerOptions::default());
    // `HurtByTargetGoal` ignores a hurt stamped tick 0, its own starting timestamp.
    t.sim.run(1);
    assert!(t.sim.damage_entity_by(spider, "minecraft:player_attack", 1.0, player));
    let mut climbed = false;
    let mut top: f64 = 0.0;
    for _ in 0..200 {
        t.sim.run(1);
        climbed |= t.sim.spider_climbing(spider) == Some(true);
        top = top.max(t.pos(spider)[1]);
    }
    assert!(climbed, "the spider never climbed");
    assert!(top > 2.5, "the spider stayed low at {top}");
}

/// `CaveSpider.doHurtTarget`: on normal, a hit poisons for 7 seconds (140 ticks).
#[test]
fn a_cave_spider_bite_poisons() {
    let mut t = T::on("normal");
    let spider = t.summon("cave_spider", [0.5, 1.0, 0.5], no_spawn());
    let player = t.sim.add_player([1.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    assert!(t.sim.damage_entity_by(spider, "minecraft:player_attack", 1.0, player));
    let mut poisoned = None;
    for _ in 0..100 {
        t.sim.run(1);
        if let Some(e) = t.sim.living_by_id(player).unwrap().effect("minecraft:poison") {
            poisoned = Some(e.duration);
            break;
        }
    }
    let d = poisoned.expect("no poison");
    assert!(d <= 140 && d > 130, "{d}");
}

// Happy ghasts.

/// An adult happy ghast drifts like a ghast (`Ghast.RandomFloatAroundGoal(this, 16)`, which
/// wants points near blocks) on a careful `GhastMoveControl`, and takes no fall damage.
#[test]
fn a_happy_ghast_floats_around() {
    let mut t = T::new();
    let ghast = t.summon("happy_ghast", [0.5, 6.0, 0.5], no_spawn());
    let start = t.pos(ghast);
    let mut moved: f64 = 0.0;
    for _ in 0..300 {
        t.sim.run(1);
        let p = t.pos(ghast);
        moved = moved.max(((p[0] - start[0]).powi(2) + (p[1] - start[1]).powi(2) + (p[2] - start[2]).powi(2)).sqrt());
    }
    assert!(moved > 1.0, "the happy ghast stayed put: {moved}");
    assert_eq!(t.health(ghast), 20.0);
}

/// `HappyGhast.tick`: a player standing on top (`scanPlayerAboveGhast`) holds the still timeout
/// at 10; `HappyGhastLookControl` then squares its yaw to the axes (`Mth.wrapDegrees90`), and
/// `GhastMoveControl` stops it in place. Once the player is gone it counts down for 10 ticks.
#[test]
fn a_happy_ghast_holds_still_under_a_player() {
    let mut t = T::new();
    let ghast = t.summon("happy_ghast", [0.5, 6.0, 0.5], MobOptions { living: LivingOptions { y_rot: Some(30.0), ..Default::default() }, ..no_spawn() });
    // The ghast is 4 high: its top is at 10, and the box reaches 2 above it.
    t.sim.add_player([0.5, 11.0, 0.5], &PlayerOptions::default());
    t.sim.run(1);
    assert_eq!(t.sim.happy_ghast_still(ghast), Some(true));
    t.sim.run(5);
    let l = t.sim.living_by_id(ghast).unwrap();
    assert_eq!(l.y_rot % 90.0, 0.0, "{}", l.y_rot);
    let e = t.sim.entities().iter().find(|e| e.uid == ghast).unwrap();
    assert_eq!(e.vel, [0.0; 3]);
}

/// `HappyGhast`'s brain is made for an adult too: its five sensors each draw a start delay,
/// `nextInt(20)`, from the ghast's generator after the constructor's yaw draw (`summon_living`).
/// A baby gets the ghastling's controls (`babyGhastSetup`) and no goals.
#[test]
fn a_baby_happy_ghast_has_no_goals() {
    let mut t = T::new();
    let ghast = t.summon("happy_ghast", [0.5, 6.0, 0.5], MobOptions { age: Some(-24000), ..no_spawn() });
    let m = t.sim.mob_by_id(ghast).unwrap();
    assert!(m.goals.goals.is_empty());
    let e = t.sim.entities().iter().find(|e| e.uid == ghast).unwrap();
    assert!((e.size().0 - 4.0 * 0.2375).abs() < 1e-6);
}

// Wardens.

impl T {
    fn idx(&self, uid: u64) -> usize {
        self.sim.entity_index(uid).expect("the entity")
    }

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }
}

fn no_ai() -> MobOptions {
    MobOptions { no_ai: true, ..Default::default() }
}

/// `Warden.finalizeSpawn`: a minute before it may dig, drawing nothing but `Mob`'s own on the
/// level's generator; summoned otherwise than by a shrieker, it stands.
#[test]
fn a_spawned_warden_waits_a_minute_before_it_may_dig() {
    let mut t = T::new();
    let mut r = t.sim.level_random();
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    r.triangle(0.0, 0.11485000000000001);
    r.next_float();
    assert_eq!(t.sim.level_random().next_long(), r.next_long());
    let b = t.sim.brain(t.idx(w));
    assert!(b.has_memory(Memory::DigCooldown));
    assert!(!b.has_memory(Memory::IsEmerging));
    assert_eq!(t.sim.warden_pose(w), Some(WardenPose::Standing));
    let e = t.sim.entities().iter().find(|e| e.uid == w).unwrap();
    assert!((e.size().1 - 2.9).abs() < 1e-6);
}

/// `VibrationUser.onReceiveVibration`: a block the player places six blocks off reaches the
/// warden once it has travelled; it cools down for two seconds and, calm, goes to see where
/// it came from (`setDisturbanceLocation`). Its own steps never reach it (`dampensVibrations`).
#[test]
fn a_warden_goes_to_see_a_block_placed_near_it() {
    let mut t = T::new();
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(2);
    t.place((6, 1, 0), "stone");
    let i = t.idx(w);
    let mut heard = None;
    for k in 0..20 {
        t.sim.run(1);
        if let Some(p) = t.sim.brain(i).get_pos(Memory::DisturbanceLocation) {
            heard = Some((k, p));
            break;
        }
    }
    let (k, p) = heard.expect("it never heard the block");
    assert_eq!(p, Pos::new(6, 1, 0));
    assert!(k >= 5, "the vibration travels a tick a block");
    assert!(t.sim.brain(i).has_memory(Memory::VibrationCooldown));
}

/// Runs until the warden hears something, for at most a second.
fn warden_hears(t: &mut T, w: u64) -> bool {
    (0..20).any(|_| {
        t.sim.run(1);
        t.sim.brain(t.idx(w)).has_memory(Memory::VibrationCooldown)
    })
}

/// What dies makes `ENTITY_DIE` itself, whoever broke it. `canTargetEntity` is false for an armour
/// stand, so the warden hears nothing of one a cow breaks.
#[test]
fn a_warden_does_not_hear_an_armor_stand_break() {
    let mut t = T::new();
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    let cow = t.summon("cow", [5.5, 1.0, 3.5], no_ai());
    let stand = t.sim.summon_living("armor_stand", [5.5, 1.0, 0.5], &Default::default()).unwrap();
    t.sim.run(5);
    t.sim.damage_entity_by(stand, "minecraft:generic_kill", 1.0, cow);
    assert!(!t.alive(stand));
    assert!(!warden_hears(&mut t, w));
}

/// An item frame is not living, so the warden hears it break even by a creative player, and
/// `getLastDamagingEntity` is who it angers at: by 35, and not at a creative player.
#[test]
fn a_warden_hears_a_frame_break_and_blames_who_broke_it() {
    for creative in [false, true] {
        let mut t = T::new();
        let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
        let opts = rdk_sim::PlayerOptions { creative, ..Default::default() };
        let p = t.sim.add_player([5.5, 1.0, 2.5], &opts);
        let frame = t.sim.summon_item_frame(false, Pos::new(5, 1, 0), rdk_core::Dir::Up, None, 0);
        t.sim.run(5);
        assert!(!t.sim.brain(t.idx(w)).has_memory(Memory::VibrationCooldown));
        t.sim.player_attack(p, frame);
        assert!(!t.alive(frame));
        assert!(warden_hears(&mut t, w), "creative: {creative}");
        assert_eq!(t.sim.warden_anger(w, p), Some(if creative { 0 } else { 35 }));
    }
}

/// `Warden.hurtServer`: whoever hurts it is angered at by 100, past angry, and if it strikes
/// directly becomes its target at once; it walks up and hits for 30.
#[test]
fn a_warden_hurt_by_a_mob_fights_it() {
    let mut t = T::new();
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    let pig = t.summon("pig", [4.5, 1.0, 0.5], no_ai());
    t.sim.run(2);
    assert!(t.sim.damage_entity_by(w, "minecraft:mob_attack", 1.0, pig));
    assert_eq!(t.sim.warden_anger(w, pig), Some(100));
    assert_eq!(t.sim.warden_anger_level(w), Some(AngerLevel::Angry));
    let i = t.idx(w);
    assert_eq!(t.sim.brain(i).get_entity(Memory::AttackTarget), Some(pig));
    // `setAttackTarget`: no sonic boom for ten seconds.
    assert!(t.sim.brain(i).has_memory(Memory::SonicBoomCooldown));
    for _ in 0..200 {
        t.sim.run(1);
        if !t.alive(pig) {
            break;
        }
    }
    assert!(!t.alive(pig), "the warden never killed the pig");
}

/// `doPush` and `Roar`: a mob it keeps bumping into angers it by 35 a second (and sniffing it
/// out adds more), until, angry, it roars at it for 84 ticks and then fights it.
#[test]
fn a_warden_bumped_into_roars_then_fights() {
    let mut t = T::new();
    t.fill((-3, 1, -3), (3, 3, 3), "glass");
    t.fill((-2, 1, -2), (2, 3, 2), "air");
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    let pig = t.summon("pig", [0.9, 1.0, 0.9], no_ai());
    let mut roared_at = None;
    for k in 0..2000 {
        t.sim.run(1);
        if roared_at.is_none() && t.sim.warden_pose(w) == Some(WardenPose::Roaring) {
            roared_at = Some(k);
            assert!(t.sim.warden_anger(w, pig).unwrap() >= 80);
        }
        if !t.alive(pig) {
            break;
        }
    }
    let roared = roared_at.expect("it never roared");
    assert!(!t.alive(pig), "the warden never killed the pig");
    assert!(roared > 0);
}

/// `SonicBoom`: a target it cannot reach, up on a pillar, is struck through the air once the
/// ten seconds `setAttackTarget` holds it back are over, 34 ticks into the charge, for 10.
#[test]
fn a_warden_sonic_booms_a_target_it_cannot_reach() {
    let mut t = T::new();
    t.fill((8, 1, 0), (8, 3, 0), "stone");
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    let pig = t.summon("pig", [8.5, 4.0, 0.5], no_ai());
    t.sim.run(2);
    assert!(t.sim.damage_entity_by(w, "minecraft:mob_attack", 1.0, pig));
    let mut died = None;
    for k in 0..400 {
        t.sim.run(1);
        if !t.alive(pig) {
            died = Some(k);
            break;
        }
    }
    let k = died.expect("the pig was never struck");
    assert!(k >= 200 + 34, "struck at {k}, before the sonic boom could charge");
}

/// `Digging`: with no one to fight and its dig cooldown over, it digs down for 100 ticks, a
/// block tall and unhurt meanwhile, then is gone.
#[test]
fn a_warden_left_alone_digs_down_and_is_gone() {
    let mut t = T::new();
    let w = t.summon("warden", [0.5, 1.0, 0.5], MobOptions::default());
    t.sim.run(2);
    let i = t.idx(w);
    t.sim.brain_mut(i).erase(Memory::DigCooldown);
    let mut dug = 0;
    for _ in 0..300 {
        t.sim.run(1);
        if !t.alive(w) {
            break;
        }
        if t.sim.warden_pose(w) == Some(WardenPose::Digging) {
            if dug == 0 {
                let e = t.sim.entities().iter().find(|e| e.uid == w).unwrap();
                assert!((e.size().1 - 1.0).abs() < 1e-6);
                assert!(!t.sim.damage_entity(w, "minecraft:generic", 5.0));
            }
            dug += 1;
        }
    }
    assert!(!t.alive(w), "it never dug down");
    assert!((99..=101).contains(&dug), "dug for {dug} ticks");
}

/// `SculkShriekerBlockEntity.tryShriek` and `WardenSpawnTracker.tryWarn`: a shrieker that can
/// summon answers the player a sensor heard with a warning each time, ten seconds apart at
/// least, which the player near shares; the first three answer with a warden's sound (three
/// draws for where it plays) and darkness, the fourth with a warden that emerges.
#[test]
fn a_shrieker_warns_three_times_then_a_warden_emerges() {
    let mut t = T::new();
    t.put((0, 1, 0), "sculk_shrieker[can_summon=true]");
    t.put((0, 1, 2), "sculk_sensor");
    let near = t.sim.add_player([2.5, 1.0, -3.5], &PlayerOptions::default());
    for warning in 1..=4 {
        t.place((3, 1, 2 + warning), "stone");
        t.sim.run(20);
        assert_eq!(t.sim.warden_warnings(None).unwrap().1, warning, "warning {warning}");
        assert_eq!(t.sim.warden_warnings(Some(near)).unwrap().1, warning);
        if warning < 4 {
            t.sim.run(230);
            assert!(t.all("minecraft:warden").is_empty());
            let l = t.sim.living_by_id(near).unwrap();
            assert!(l.has_effect("minecraft:darkness"));
        }
    }
    t.sim.run(100);
    let wardens = t.all("minecraft:warden");
    assert_eq!(wardens.len(), 1, "no warden emerged");
    let w = wardens[0];
    assert_eq!(t.sim.warden_pose(w), Some(WardenPose::Emerging));
    let p = t.pos(w);
    assert!((p[0] - 0.5).abs() <= 5.0 && (p[2] - 0.5).abs() <= 5.0 && p[1] == 1.0);
    t.sim.run(150);
    assert_eq!(t.sim.warden_pose(w), Some(WardenPose::Standing));
}

// Breezes.

/// `Breeze.canAttack` and `BreezeAttackEntitySensor`: it goes for an iron golem, never a pig.
#[test]
fn a_breeze_attacks_an_iron_golem_and_leaves_a_pig_alone() {
    let mut t = T::new();
    let b = t.summon("breeze", [0.5, 1.0, 0.5], MobOptions::default());
    let pig = t.summon("pig", [3.5, 1.0, 0.5], no_ai());
    t.sim.run(40);
    let i = t.idx(b);
    assert_eq!(t.sim.brain(i).get_entity(Memory::AttackTarget), None);
    let golem = t.summon("iron_golem", [-8.5, 1.0, 0.5], no_ai());
    t.sim.run(40);
    let i = t.idx(b);
    assert_eq!(t.sim.brain(i).get_entity(Memory::AttackTarget), Some(golem));
    assert!(t.alive(pig));
}

/// `Shoot`: its target close, it draws breath for 15 ticks and shoots wind charges, then
/// slides, leaps behind it (`LongJump`) and keeps on shooting.
#[test]
fn a_breeze_shoots_wind_charges_and_leaps_at_an_iron_golem() {
    let mut t = T::new();
    let b = t.summon("breeze", [0.5, 1.0, 0.5], MobOptions::default());
    let golem = t.summon("iron_golem", [-9.5, 1.0, 0.5], no_ai());
    let (mut shot, mut leapt, mut charged) = (0, false, false);
    let mut seen = Vec::new();
    for _ in 0..600 {
        t.sim.run(1);
        let charges = t
            .sim
            .entities()
            .iter()
            .filter(|e| e.alive && matches!(e.kind, EntityKind::WindCharge { breeze: true, .. }))
            .map(|e| e.uid)
            .collect::<Vec<_>>();
        for c in charges {
            if !seen.contains(&c) {
                seen.push(c);
                shot += 1;
            }
        }
        match t.sim.breeze_pose(b) {
            Some(BreezePose::LongJumping) => leapt = true,
            Some(BreezePose::Shooting) => charged = true,
            _ => {}
        }
    }
    assert!(charged, "it never drew breath to shoot");
    assert!(shot >= 2, "it shot {shot} wind charges");
    assert!(leapt, "it never leapt");
    assert!(t.health(golem) < 100.0, "the golem was never hurt");
}

/// `Breeze.deflection`: a trident thrown at it is turned back and does not hurt it.
#[test]
fn a_breeze_turns_a_trident_back() {
    let mut t = T::new();
    let b = t.summon("breeze", [0.5, 1.0, 0.5], no_ai());
    let tr = t.sim.summon_trident([-3.5, 2.0, 0.5], [1.5, 0.0, 0.0], 0, Pickup::Disallowed);
    let mut turned = false;
    for _ in 0..10 {
        t.sim.run(1);
        let e = t.sim.entities().iter().find(|e| e.uid == tr).unwrap();
        if e.vel[0] < 0.0 {
            turned = true;
            break;
        }
    }
    assert!(turned, "the trident went on");
    assert_eq!(t.health(b), 30.0);
}

/// `Breeze.deflection` and `isInvulnerableTo`: a wind charge is not turned back, and one no breeze
/// owns hurts it; whatever another breeze does to it does not.
#[test]
fn a_wind_charge_hits_a_breeze_but_another_breeze_cannot_hurt_it() {
    let mut t = T::new();
    let b = t.summon("breeze", [0.5, 1.0, 0.5], no_ai());
    let other = t.summon("breeze", [6.5, 1.0, 6.5], no_ai());
    assert!(!t.sim.damage_entity_by(b, "minecraft:mob_attack", 3.0, other));
    assert_eq!(t.health(b), 30.0);
    let c = t.sim.summon_breeze_wind_charge([-3.5, 2.0, 0.5], [1.0, 0.0, 0.0]);
    for _ in 0..10 {
        t.sim.run(1);
    }
    assert!(!t.sim.entities().iter().any(|e| e.uid == c && e.alive), "the wind charge was not spent");
    assert_eq!(t.health(b), 29.0);
}

// Creakings.

/// `Creaking.checkCanMove`: a player who looks at it from within 12 blocks wakes it and it
/// freezes while looked at; turned away from, it hunts the player.
#[test]
fn a_creaking_freezes_while_looked_at_and_hunts_when_not() {
    let mut t = T::new();
    let c = t.summon("creaking", [0.5, 1.0, 6.5], MobOptions::default());
    let p = t.sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { y_rot: 180.0, ..Default::default() });
    t.sim.run(30);
    assert_eq!(t.sim.creaking_state(c), Some((true, false, None)), "nobody looked at it yet");
    t.sim.set_player_rotation(p, 0.0, 0.0);
    t.sim.run(25);
    assert_eq!(t.sim.creaking_state(c), Some((false, true, None)), "looked at, it wakes and freezes");
    let at = t.pos(c);
    t.sim.run(20);
    assert_eq!(t.pos(c), at, "frozen, it does not move");
    t.sim.set_player_rotation(p, 180.0, 0.0);
    let mut hurt = false;
    for _ in 0..200 {
        t.sim.run(1);
        if t.health(p) < 20.0 {
            hurt = true;
            break;
        }
    }
    assert!(hurt, "it never reached the player");
    assert_eq!(t.sim.creaking_state(c).map(|s| s.1), Some(true));
}

/// A night-time heart between two pale oak logs: the heart's creaking, summoned near the
/// player.
fn heart_with_creaking() -> (T, u64, u64) {
    let mut t = T::spawning();
    t.put((0, 1, 0), "pale_oak_log[axis=y]");
    let heart = t.s("creaking_heart[axis=y,creaking_heart_state=awake,natural=true]");
    t.sim.set(Pos::new(0, 2, 0), heart);
    t.put((0, 3, 0), "pale_oak_log[axis=y]");
    t.sim.set_clock(18000);
    // Looking straight up, the player wakes nothing.
    let p = t.sim.add_player([6.5, 1.0, 0.5], &PlayerOptions::default());
    t.sim.set_player_rotation(p, 0.0, -90.0);
    let mut c = None;
    for _ in 0..60 {
        t.sim.run(1);
        if let Some(u) = t.sim.heart_creaking(Pos::new(0, 2, 0)) {
            c = Some(u);
            break;
        }
    }
    let c = c.expect("the heart summoned no creaking");
    assert_eq!(t.sim.creaking_state(c).and_then(|s| s.2), Some(Pos::new(0, 2, 0)));
    (t, c, p)
}

/// `Creaking.hurtServer` and `CreakingHeartBlockEntity.creakingHurt`: the bound creaking only
/// shudders, and the heart, awake, spreads resin on its logs.
#[test]
fn a_heart_bound_creaking_is_not_hurt_and_its_heart_spreads_resin() {
    let (mut t, c, p) = heart_with_creaking();
    assert!(t.sim.damage_entity_by(c, "minecraft:player_attack", 5.0, p));
    assert_eq!(t.health(c), 1.0);
    let mut resin = 0;
    for x in -1..=1 {
        for y in 0..=4 {
            for z in -1..=1 {
                if t.sim.data().name(t.sim.get(Pos::new(x, y, z))).starts_with("resin_clump") {
                    resin += 1;
                }
            }
        }
    }
    assert!((1..=3).contains(&resin), "{resin} resin clumps");
}

/// `CreakingHeartBlock.playerWillDestroy`: breaking the heart kills its creaking, which twitches
/// for 45 ticks and crumbles.
#[test]
fn breaking_the_heart_kills_its_creaking() {
    let (mut t, c, _) = heart_with_creaking();
    assert!(t.sim.mine(Pos::new(0, 2, 0)));
    assert!(t.sim.entities().iter().any(|e| e.uid == c && e.alive), "it twitches first");
    t.sim.run(50);
    assert!(!t.sim.entities().iter().any(|e| e.uid == c && e.alive), "it never crumbled");
}

/// `CreakingHeartBlockEntity.serverTick`: by day the heart lets its creaking crumble.
#[test]
fn a_creaking_crumbles_when_day_comes() {
    let (mut t, c, _) = heart_with_creaking();
    t.sim.set_clock(1000);
    t.sim.run(30);
    assert!(!t.alive(c), "it outlived the night");
    assert_eq!(t.sim.heart_creaking(Pos::new(0, 2, 0)), None);
}

/// `Mob.jumpInLiquid`: a mob whose navigation cannot float (an iron golem has no `FloatGoal`)
/// jumps 0.3 up in water, not 0.04.
#[test]
fn an_iron_golem_leaps_in_water() {
    let mut t = T::new();
    t.fill((-1, 1, -1), (1, 6, 1), "water[level=0]");
    let g = t.summon("iron_golem", [0.5, 2.0, 0.5], no_spawn());
    t.sim.run(2);
    let before = t.pos(g)[1];
    let i = t.idx(g);
    t.sim.mob_mut(i).jump = true;
    t.sim.run(1);
    assert!(t.pos(g)[1] - before > 0.2, "it rose {}", t.pos(g)[1] - before);
}

/// `ConversionType.SPLIT_ON_DEATH.convert`: a slime that splits lets its rider off on top of it
/// and drops its lead. A dying one loses its lead on its next tick, so here `checkDespawn` takes
/// it before that, the world being peaceful.
#[test]
fn a_splitting_slime_lets_go_of_its_rider_and_its_lead() {
    let mut d = GameData::from_json(json()).expect("game data");
    d.settings.difficulty = "peaceful".into();
    let d = Arc::new(d);
    let rules = Rules::detect(&d);
    let mut t = T { sim: Sim::new(d, rules) };
    t.fill((-4, 0, -4), (8, 0, 4), "stone");
    t.put((4, 1, 0), "oak_fence");
    let still = || MobOptions { no_ai: true, ..MobOptions::default() };
    let slime = t.summon("slime", [0.5, 1.0, 0.5], still());
    t.sim.cube_set_size_by_id(slime, 4);
    let rider = t.summon("chicken", [0.5, 3.2, 0.5], still());
    assert!(t.sim.start_riding(rider, slime));
    let knot = t.sim.summon_leash_knot(Pos::new(4, 1, 0));
    assert!(t.sim.set_leashed_to(slime, knot));
    assert_eq!(t.sim.leash_holder_of(slime), Some(knot));
    let top = t.sim.entities().iter().find(|e| e.uid == slime).unwrap().aabb()[4];
    assert!(t.sim.damage_entity(slime, "minecraft:magic", 100.0));
    t.sim.run(1);
    assert!(!t.alive(slime));
    let lead = |e: &&rdk_sim::Entity| {
        e.alive && matches!(&e.kind, rdk_sim::EntityKind::Item { stack, .. } if stack.item == "minecraft:lead")
    };
    assert_eq!(t.sim.entities().iter().filter(lead).count(), 1);
    let off = t.sim.entities().iter().find(|e| e.uid == rider).unwrap();
    assert!(off.alive);
    assert_eq!(off.pos, [0.5, top, 0.5]);
}

/// `SilverfishWakeUpFriendsGoal`: a silverfish hurt by magic breaks infested blocks around it,
/// from its own height outward, going on after each with even odds, and each lets a silverfish
/// out; without mob griefing the blocks only turn back into stone.
#[test]
fn a_hurt_silverfish_calls_its_friends() {
    // `for (int xo = 0; xo <= 10 && xo >= -10; xo = (xo <= 0 ? 1 : 0) - xo)`, along x.
    let order = [2, -2, 3, -3, 4, -4];
    let call = |griefing: bool, source: &str, seed: u64| {
        let mut d = GameData::from_json(json()).expect("game data");
        d.settings.game_rules.insert("mob_griefing".into(), griefing.to_string());
        let d = Arc::new(d);
        let mut rules = Rules::detect(&d);
        rules.random_tick_speed = 0;
        let mut t = T { sim: Sim::new(d, rules) };
        t.sim.seed(seed);
        t.fill((-8, 0, -8), (8, 0, 8), "obsidian");
        let me = t.summon("silverfish", [0.5, 1.0, 0.5], MobOptions::default());
        // Walls and a roof keep it in its place.
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            t.put((x, 1, z), "obsidian");
        }
        t.put((0, 2, 0), "obsidian");
        for x in order {
            t.put((x, 1, 0), "infested_stone");
        }
        t.sim.run(1);
        assert!(t.sim.damage_entity(me, source, 1.0));
        let infested = t.s("infested_stone");
        let gone = |t: &T| order.map(|x| t.sim.get(Pos::new(x, 1, 0)) != infested);
        for _ in 0..30 {
            t.sim.run(1);
            if gone(&t).contains(&true) {
                break;
            }
        }
        let stone = t.sim.get(Pos::new(2, 1, 0)) == t.s("stone");
        (gone(&t).map(usize::from), t.all("minecraft:silverfish").len(), stone)
    };
    let mut most = 0;
    for seed in 0..12 {
        let (gone, fish, stone) = call(true, "minecraft:magic", seed);
        let n: usize = gone.iter().sum();
        assert!(n > 0 && gone[..n].iter().all(|&g| g == 1), "in order: {gone:?}");
        assert_eq!((fish, stone), (1 + n, false));
        most = most.max(n);
    }
    assert!(most > 1, "it does not always stop at the first");
    let (gone, fish, stone) = call(false, "minecraft:magic", 1);
    assert!(gone[0] == 1 && fish == 1 && stone);
    // Neither an attacker nor `always_triggers_silverfish`.
    assert_eq!(call(true, "minecraft:generic", 1).0, [0; 6]);
}

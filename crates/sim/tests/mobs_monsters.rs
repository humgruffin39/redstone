//! Slimes, magma cubes, sulfur cubes, ghasts, happy ghasts, blazes, squids, guardians and
//! spiders. Expected draws, sizes and timings are worked out from the game's Java (named in each
//! test), not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LegacyRandom, MobOptions, PlayerOptions, Rules, Sim};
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
        let data = data();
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

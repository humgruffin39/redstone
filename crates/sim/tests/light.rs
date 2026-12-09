//! Light checks written from the game's light engine (`BlockLightEngine`, `SkyLightEngine`,
//! `ChunkSkyLightSources`), using the game data of the josanism profile.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{Rules, Sim};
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

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

impl T {
    /// A sim with a stone floor at y=0, wide enough that the open sky reaches everything near it.
    fn new() -> T {
        let mut t = T::empty();
        for x in -16..32 {
            for z in -16..16 {
                t.put((x, 0, z), "stone");
            }
        }
        t
    }

    fn empty() -> T {
        T { sim: Sim::new(data(), Rules::detect(&data())) }
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(p(at), s);
    }

    /// Fills a box with a block, both corners included.
    fn fill(&mut self, from: (i32, i32, i32), to: (i32, i32, i32), text: &str) {
        for x in from.0..=to.0 {
            for y in from.1..=to.1 {
                for z in from.2..=to.2 {
                    self.put((x, y, z), text);
                }
            }
        }
    }

    /// The hollow shell of a box, both corners included.
    fn shell(&mut self, from: (i32, i32, i32), to: (i32, i32, i32), text: &str) {
        for x in from.0..=to.0 {
            for y in from.1..=to.1 {
                for z in from.2..=to.2 {
                    let edge = [x == from.0 || x == to.0, y == from.1 || y == to.1, z == from.2 || z == to.2];
                    if edge.contains(&true) {
                        self.put((x, y, z), text);
                    }
                }
            }
        }
    }

    fn block(&mut self, at: (i32, i32, i32)) -> i32 {
        self.sim.block_light(p(at))
    }

    fn sky(&mut self, at: (i32, i32, i32)) -> i32 {
        self.sim.sky_light(p(at))
    }
}

#[test]
fn torch_gives_fourteen_falling_by_one_per_step() {
    let mut t = T::new();
    t.put((5, 1, 0), "torch");
    assert_eq!(t.block((5, 1, 0)), 14);
    for k in 0..16 {
        assert_eq!(t.block((5 + k, 1, 0)), (14 - k).max(0), "{k} east of the torch");
    }
    assert_eq!(t.block((5, 2, 0)), 13);
    assert_eq!(t.block((5, 1, -3)), 11);
    // Steps count along each axis: 4 east, 2 up and 1 south.
    assert_eq!(t.block((9, 3, 1)), 7);
    // Stone takes 15 and lets nothing through.
    assert_eq!(t.block((5, 0, 0)), 0);
    assert_eq!(t.block((5, -1, 0)), 0);
    // Block light does not touch sky light.
    assert_eq!(t.sky((5, 1, 0)), 15);
}

#[test]
fn glowstone_in_a_closed_stone_box() {
    let mut t = T::new();
    t.shell((0, 1, -2), (4, 5, 2), "stone");
    t.put((2, 3, 0), "glowstone");
    assert_eq!(t.block((2, 3, 0)), 15);
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                let at = (2 + dx, 3 + dy, dz);
                if at != (2, 3, 0) {
                    assert_eq!(t.block(at), 15 - dx.abs() - dy.abs() - dz.abs(), "{at:?}");
                    assert_eq!(t.sky(at), 0, "{at:?}");
                    assert!(!t.sim.can_see_sky(p(at)));
                }
            }
        }
    }
    // The walls and everything outside stay dark.
    assert_eq!(t.block((4, 3, 0)), 0);
    assert_eq!(t.block((5, 3, 0)), 0);
    assert_eq!(t.block((2, 6, 0)), 0);
    assert_eq!(t.sky((2, 3, 0)), 0);
    assert_eq!(t.sky((5, 3, 0)), 15);
}

#[test]
fn sky_light_under_slabs_leaves_and_glass() {
    let mut t = T::new();
    // Bottom slabs: the slabs are sources, as the edge under them is closed by their full bottom
    // face; below them light comes in from the open columns 3 steps away.
    t.fill((3, 3, -2), (7, 3, 2), "smooth_stone_slab[type=bottom]");
    assert_eq!(t.sky((5, 3, 0)), 15);
    assert_eq!(t.sky((5, 2, 0)), 12);
    assert_eq!(t.sky((5, 1, 0)), 12);
    assert_eq!(t.sky((4, 2, 0)), 13);
    assert!(!t.sim.can_see_sky(p((5, 2, 0))));
    assert!(t.sim.can_see_sky(p((2, 2, 0))));

    // Top slabs close the edge above them, so they are lit from the side at 14 and pass that on
    // down through their open bottom face.
    let mut t = T::new();
    t.fill((3, 3, -2), (7, 3, 2), "smooth_stone_slab[type=top]");
    assert_eq!(t.sky((5, 4, 0)), 15);
    assert_eq!(t.sky((5, 3, 0)), 12);
    assert_eq!(t.sky((3, 3, 0)), 14);
    assert_eq!(t.sky((5, 2, 0)), 12);

    // Leaves dampen by 1: 14 in the leaves, 13 under them.
    let mut t = T::new();
    t.fill((3, 3, -2), (7, 3, 2), "oak_leaves");
    assert_eq!(t.sky((5, 3, 0)), 14);
    assert_eq!(t.sky((5, 2, 0)), 13);
    assert_eq!(t.sky((5, 1, 0)), 12);
    assert!(!t.sim.can_see_sky(p((5, 2, 0))));

    // Glass passes sky light straight down at full 15.
    let mut t = T::new();
    t.fill((3, 3, -2), (7, 3, 2), "glass");
    assert_eq!(t.sky((5, 3, 0)), 15);
    assert_eq!(t.sky((5, 2, 0)), 15);
    assert_eq!(t.sky((5, 1, 0)), 15);
    assert!(t.sim.can_see_sky(p((5, 1, 0))));

    // A single slab: 14 under it, from the open columns beside.
    let mut t = T::new();
    t.put((5, 3, 0), "smooth_stone_slab[type=bottom]");
    assert_eq!(t.sky((5, 2, 0)), 14);
}

/// A sealed tunnel along x at y=1, z=0, from x=0 to 8, lit by a torch at its west end.
fn tunnel(middle: &str) -> T {
    let mut t = T::new();
    t.fill((-1, 1, -1), (9, 2, 1), "stone");
    t.fill((0, 1, 0), (8, 1, 0), "air");
    t.put((0, 1, 0), "torch");
    t.put((3, 1, 0), middle);
    t
}

#[test]
fn stairs_and_slabs_block_light_on_their_full_sides_only() {
    // Facing north, a stair's west and east faces are three quarters full: light goes through.
    let mut t = tunnel("oak_stairs[facing=north,half=bottom]");
    assert_eq!(t.block((2, 1, 0)), 12);
    assert_eq!(t.block((3, 1, 0)), 11);
    assert_eq!(t.block((4, 1, 0)), 10);
    assert_eq!(t.sky((4, 1, 0)), 0);

    // Facing east, its east face is full: the stair is lit through its half west face but the
    // light cannot leave east.
    let mut t = tunnel("oak_stairs[facing=east,half=bottom]");
    assert_eq!(t.block((3, 1, 0)), 11);
    assert_eq!(t.block((4, 1, 0)), 0);

    // Facing west, the full face meets the light first.
    let mut t = tunnel("oak_stairs[facing=west,half=bottom]");
    assert_eq!(t.block((3, 1, 0)), 0);
    assert_eq!(t.block((4, 1, 0)), 0);

    // A slab's sides are half full: light goes along under or over it.
    let mut t = tunnel("smooth_stone_slab[type=bottom]");
    assert_eq!(t.block((4, 1, 0)), 10);

    // Up a sealed shaft, a bottom slab's full bottom face stops the torch below it.
    let mut t = T::new();
    t.shell((-1, 1, -1), (1, 5, 1), "stone");
    t.put((0, 1, 0), "torch");
    t.put((0, 2, 0), "smooth_stone_slab[type=bottom]");
    assert_eq!(t.block((0, 2, 0)), 0);
    assert_eq!(t.block((0, 3, 0)), 0);
    // A top slab lets it in through its open bottom but not out through its full top.
    t.put((0, 2, 0), "smooth_stone_slab[type=top]");
    assert_eq!(t.block((0, 2, 0)), 13);
    assert_eq!(t.block((0, 3, 0)), 0);
}

#[test]
fn light_updates_after_a_block_is_mined() {
    let mut t = T::new();
    t.shell((0, 1, -2), (4, 5, 2), "stone");
    t.put((2, 3, 0), "glowstone");
    t.put((7, 1, 0), "torch");
    assert_eq!(t.block((4, 3, 0)), 0);
    assert_eq!(t.block((5, 3, 0)), 10);
    assert_eq!(t.sky((3, 3, 0)), 0);

    // Opening the wall lets the glowstone out and the sky in.
    assert!(t.sim.mine(p((4, 3, 0))));
    assert_eq!(t.block((4, 3, 0)), 13);
    assert_eq!(t.block((5, 3, 0)), 12);
    assert_eq!(t.sky((4, 3, 0)), 14);
    assert_eq!(t.sky((3, 3, 0)), 13);
    assert_eq!(t.sky((1, 3, 0)), 9);
    assert_eq!(t.sky((2, 3, 0)), 0);

    // Mining the torch takes its light away, leaving only the glowstone's.
    assert!(t.sim.mine(p((7, 1, 0))));
    assert_eq!(t.block((7, 1, 0)), 8);
    assert_eq!(t.block((6, 2, 0)), 10);
    assert_eq!(t.block((5, 3, 0)), 12);

    // Mining the glowstone leaves the box dark.
    assert!(t.sim.mine(p((2, 3, 0))));
    assert_eq!(t.block((3, 3, 0)), 0);
    assert_eq!(t.block((5, 3, 0)), 0);
    assert_eq!(t.sky((2, 3, 0)), 12);

    // Mining the roof opens the sky above.
    assert!(t.sim.mine(p((2, 5, 0))));
    assert_eq!(t.sky((2, 3, 0)), 15);
    assert!(t.sim.can_see_sky(p((2, 2, 0))));
}

#[test]
fn raw_brightness_takes_the_brighter_of_block_and_darkened_sky() {
    let mut t = T::new();
    t.put((5, 1, 0), "torch");
    assert_eq!(t.sim.raw_brightness(p((5, 1, 0)), 0), 15);
    assert_eq!(t.sim.raw_brightness(p((5, 1, 0)), 11), 14);
    assert_eq!(t.sim.raw_brightness(p((8, 1, 0)), 11), 11);
    assert_eq!(t.sim.raw_brightness(p((30, 1, 0)), 11), 4);
}

#[test]
fn open_world_is_lit_by_the_sky_everywhere() {
    let mut t = T::empty();
    assert_eq!(t.sky((0, 64, 0)), 15);
    assert_eq!(t.sky((0, -64, 0)), 15);
    assert_eq!(t.block((0, 64, 0)), 0);
    t.put((0, 100, 0), "stone");
    assert_eq!(t.sky((0, 101, 0)), 15);
    assert_eq!(t.sky((0, 99, 0)), 14);
}

/// A small fixed sequence of random numbers.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

const PALETTE: &[&str] = &[
    "air",
    "air",
    "air",
    "stone",
    "stone",
    "glass",
    "oak_leaves",
    "water",
    "smooth_stone_slab[type=bottom]",
    "smooth_stone_slab[type=top]",
    "oak_stairs[facing=north,half=bottom]",
    "oak_stairs[facing=east,half=top]",
    "torch",
    "glowstone",
    "redstone_torch",
];

/// Every light level in the box around the changes.
fn levels(t: &mut T) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for x in -9..13 {
        for y in -2..24 {
            for z in -9..13 {
                out.push((t.block((x, y, z)), t.sky((x, y, z))));
            }
        }
    }
    out
}

#[test]
fn settled_light_does_not_depend_on_the_order_of_changes() {
    let mut rng = Lcg(7);
    let mut t = T::new();
    let mut changes = Vec::new();
    for i in 0..1500 {
        // Across section borders at x=0, y=16 and z=0.
        let at = (rng.next(16) as i32 - 6, 1 + rng.next(20) as i32, rng.next(16) as i32 - 6);
        let block = PALETTE[rng.next(PALETTE.len() as u64) as usize];
        t.put(at, block);
        changes.push((at, block));
        if i % 7 == 0 {
            t.sim.update_light();
        }
    }
    let after_steps = levels(&mut t);

    // The same final world, lit at once.
    let mut fresh = T::new();
    let blocks: Vec<_> = t.sim.blocks().collect();
    for (pos, s) in blocks {
        fresh.sim.put(pos, s);
    }
    assert_eq!(levels(&mut fresh), after_steps);

    // The same final world, built backwards with light run all the way.
    let mut back = T::new();
    back.sim.update_light();
    let mut placed = std::collections::HashSet::new();
    for &(at, block) in changes.iter().rev() {
        if placed.insert(at) {
            back.put(at, block);
            back.sim.update_light();
        }
    }
    assert_eq!(levels(&mut back), after_steps);
}

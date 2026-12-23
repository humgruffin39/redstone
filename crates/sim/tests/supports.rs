//! What stands on, joins to and hangs from what in 26.4.1: honey, leaves, walls, mushrooms, snow,
//! lily pads and the new building blocks. Expected values are worked out from the game's Java and
//! its data, not recorded from a running game.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim};
use std::sync::{Arc, OnceLock};

fn load() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(load())).clone()
}

/// A sim with a stone floor at y 0.
fn sim_with(data: Arc<GameData>, random_tick_speed: i32) -> Sim {
    let mut s = Sim::new(data.clone(), Rules { random_tick_speed, ..Rules::detect(&data) });
    s.seed(1);
    for x in -6..=6 {
        for z in -6..=6 {
            put(&mut s, (x, 0, z), "stone");
        }
    }
    s
}

fn sim() -> Sim {
    sim_with(data(), 0)
}

fn id(s: &Sim, text: &str) -> StateId {
    s.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
}

fn p(at: (i32, i32, i32)) -> Pos {
    Pos::new(at.0, at.1, at.2)
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.put(p(at), b);
}

fn set(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.set(p(at), b);
}

fn place(s: &mut Sim, at: (i32, i32, i32), text: &str) -> bool {
    let b = id(s, text);
    s.place(p(at), b).is_some()
}

/// Uses the item of `block` on `face` of the block at `on`, as a player facing north does.
fn click(s: &mut Sim, on: (i32, i32, i32), face: Dir, block: &str) -> bool {
    let held = s.held(&format!("minecraft:{block}"));
    let Pos { x, y, z } = face.vec();
    let at = |c: i32, d: i32| c as f64 + 0.5 + d as f64 * 0.5;
    s.use_item_on(p(on), &held, face, [at(on.0, x), at(on.1, y), at(on.2, z)], Dir::North)
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(p(at))).to_string()
}

fn prop(s: &Sim, at: (i32, i32, i32), key: &str) -> String {
    s.data().get(s.get(p(at)), key).unwrap_or("-").to_string()
}

/// `HoneyBlock.getBlockSupportShape` is the full block.
#[test]
fn honey_holds_redstone_and_joins_fences() {
    let mut s = sim();
    for (x, block) in ["redstone_wire", "repeater", "comparator", "rail", "torch"].into_iter().enumerate() {
        let x = x as i32;
        put(&mut s, (x, 1, 0), "honey_block");
        assert!(place(&mut s, (x, 2, 0), block), "{block}");
    }
    put(&mut s, (0, 1, 3), "honey_block");
    assert!(click(&mut s, (1, 0, 3), Dir::Up, "oak_fence"));
    assert_eq!(prop(&s, (1, 1, 3), "west"), "true");
    assert!(click(&mut s, (-1, 0, 3), Dir::Up, "cobblestone_wall"));
    assert_eq!(prop(&s, (-1, 1, 3), "east"), "low");
}

/// `WallBlock.getShapeForConnection`: under a block in `wall_side_shape_override` the walls take
/// its outline, and honey's is full where its collision box is not.
#[test]
fn a_wall_under_honey_is_tall() {
    for (above, side) in [("honey_block", "tall"), ("stone", "tall"), ("air", "low")] {
        let mut s = sim();
        put(&mut s, (0, 2, 0), above);
        put(&mut s, (0, 1, -1), "stone");
        put(&mut s, (0, 1, 1), "stone");
        assert!(click(&mut s, (0, 0, 0), Dir::Up, "cobblestone_wall"));
        assert_eq!((prop(&s, (0, 1, 0), "north"), prop(&s, (0, 1, 0), "south")), (side.into(), side.into()), "{above}");
        // Set later, it reaches the wall by its shape update.
        set(&mut s, (0, 2, 0), "air");
        set(&mut s, (0, 2, 0), above);
        assert_eq!(prop(&s, (0, 1, 0), "north"), side, "{above}");
    }
}

/// `LeavesBlock.updateShape`: a tick only when the neighbour asks for another distance, however far
/// from a log.
#[test]
fn leaves_tick_only_for_another_distance() {
    let mut s = sim();
    put(&mut s, (0, 1, 0), "oak_log");
    put(&mut s, (1, 1, 0), "oak_leaves[distance=1,persistent=false]");
    put(&mut s, (2, 1, 0), "oak_leaves[distance=2,persistent=false]");
    set(&mut s, (0, 1, 0), "spruce_log");
    assert_eq!(s.scheduled().len(), 0, "still 1 from a log");
    set(&mut s, (1, 1, 0), "birch_leaves[distance=1,persistent=false]");
    assert_eq!(s.scheduled().len(), 0, "still 2 from a log");
    set(&mut s, (1, 1, 0), "birch_leaves[distance=3,persistent=false]");
    assert_eq!(s.scheduled().iter().map(|t| t.pos).collect::<Vec<_>>(), [p((2, 1, 0))]);
    s.run(1);
    assert_eq!(prop(&s, (2, 1, 0), "distance"), "4");
}

/// `MushroomBlock.canSurvive`: a sturdy centre below, in any light.
#[test]
fn a_mushroom_stands_on_a_sturdy_centre_in_any_light() {
    for (below, stands) in
        [("stone", true), ("glass", true), ("oak_fence", true), ("oak_leaves", false), ("air", false)]
    {
        let mut s = sim();
        put(&mut s, (0, 1, 0), below);
        assert_eq!(place(&mut s, (0, 2, 0), "brown_mushroom"), stands, "{below}");
        if stands {
            put(&mut s, (1, 2, 0), "sea_lantern");
            set(&mut s, (0, 3, 0), "stone");
            assert_eq!(name(&s, (0, 2, 0)), "brown_mushroom", "{below} in light");
        }
    }
}

/// `MushroomBlock.canSpreadTo`: not in light of 13 or more but on mycelium and the like, and in the
/// dark on any sturdy centre.
#[test]
fn a_mushroom_spreads_in_the_dark_or_over_mycelium() {
    for (floor, lit, spreads) in [
        ("stone", true, false),
        ("mycelium", true, true),
        ("glass", false, true),
        ("oak_leaves[persistent=true]", false, false),
    ] {
        let mut s = sim_with(data(), 1000);
        for x in -5..=5 {
            for z in -5..=5 {
                put(&mut s, (x, 1, z), floor);
                put(&mut s, (x, 4, z), if lit { "sea_lantern" } else { "stone" });
            }
            for y in 2..=3 {
                for z in [-6, 6] {
                    put(&mut s, (x, y, z), "stone");
                    put(&mut s, (z, y, x), "stone");
                }
            }
        }
        put(&mut s, (0, 1, 0), "stone");
        put(&mut s, (0, 2, 0), "brown_mushroom");
        s.run(3000);
        let count = s.blocks().filter(|(_, b)| s.data().name(*b) == "brown_mushroom").count();
        assert_eq!(count > 1, spreads, "{floor}, lit {lit}: {count}");
    }
}

/// `SmallDripleafBlock.isValidBonemealTarget`: half of a plant takes no bone meal.
#[test]
fn half_a_small_dripleaf_takes_no_bone_meal() {
    for (other, grows) in [("small_dripleaf[facing=north,half=upper,waterlogged=false]", true), ("air", false)] {
        let mut s = sim();
        put(&mut s, (0, 0, 0), "clay");
        put(&mut s, (0, 1, 0), "small_dripleaf[facing=north,half=lower,waterlogged=false]");
        put(&mut s, (0, 2, 0), other);
        let held = s.held("minecraft:bone_meal");
        assert_eq!(s.use_item_on(p((0, 1, 0)), &held, Dir::Up, [0.5, 1.5, 0.5], Dir::North), grows, "{other}");
        assert_eq!(name(&s, (0, 1, 0)).starts_with("big_dripleaf"), grows, "{}", name(&s, (0, 1, 0)));
    }
}

/// `CreakingHeartBlock.hasRequiredLogs`: a block of `pale_oak_logs` with no axis counts as one
/// along the heart's.
#[test]
fn a_creaking_heart_takes_logs_with_no_axis() {
    let mut d = load();
    let i = d.block_index("minecraft:oak_planks").unwrap() as usize;
    d.blocks[i].tags.push("minecraft:pale_oak_logs".into());
    let d = Arc::new(d);
    for (log, wakes) in [("oak_planks", true), ("pale_oak_log[axis=y]", true), ("pale_oak_log[axis=x]", false)] {
        let mut s = sim_with(d.clone(), 0);
        put(&mut s, (0, 1, 0), log);
        put(&mut s, (0, 3, 0), log);
        assert!(click(&mut s, (0, 1, 0), Dir::Up, "creaking_heart"));
        assert_eq!(prop(&s, (0, 2, 0), "creaking_heart_state") != "uprooted", wakes, "{log}");
        // And found by its tick when the logs come later.
        put(&mut s, (0, 2, 0), "creaking_heart[axis=y,creaking_heart_state=uprooted]");
        set(&mut s, (0, 3, 0), "air");
        set(&mut s, (0, 3, 0), log);
        s.run(2);
        assert_eq!(prop(&s, (0, 2, 0), "creaking_heart_state") != "uprooted", wakes, "{log}, later");
    }
}

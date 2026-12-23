//! What stands on, joins to and hangs from what in 26.4.1: honey, leaves, walls, mushrooms, snow,
//! lily pads and the new building blocks. Expected values are worked out from the game's Java and
//! its data, not recorded from a running game.

use rdk_core::data::{GameData, StateId, flags};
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

/// `cannot_support_snow_layer` holds ice but no more packed ice, and `supports_lily_pad` brittle
/// ice.
#[test]
fn snow_lies_on_packed_ice_and_lily_pads_on_brittle_ice() {
    for (below, snow, lily) in
        [("packed_ice", true, false), ("ice", false, true), ("brittle_ice", true, true), ("frosted_ice", true, true)]
    {
        let mut s = sim();
        put(&mut s, (0, 1, 0), below);
        assert_eq!(place(&mut s, (0, 2, 0), "snow[layers=1]"), snow, "snow on {below}");
        set(&mut s, (0, 2, 0), "air");
        assert_eq!(place(&mut s, (0, 2, 0), "lily_pad"), lily, "a lily pad on {below}");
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

/// `WaterloggedTransparentBlock.getFluidState`: a waterlogged grate holds a plain source, as the
/// other blocks that hold water do. It lets none out, being a full block.
#[test]
fn a_waterlogged_grate_holds_a_plain_source() {
    let mut s = sim();
    let fluid = |b: &str| s.data().state(id(&s, b)).fluid.clone();
    assert_eq!(fluid("copper_grate[waterlogged=true]"), fluid("oak_slab[type=bottom,waterlogged=true]"));
    assert_ne!(fluid("copper_grate[waterlogged=true]"), fluid("copper_grate[waterlogged=false]"));
    assert_eq!(fluid("copper_grate[waterlogged=true]"), fluid("water[level=0]"));
    set(&mut s, (0, 1, 0), "copper_grate[waterlogged=true]");
    set(&mut s, (1, 1, 0), "stone");
    set(&mut s, (1, 1, 0), "air");
    s.run(20);
    assert_eq!(name(&s, (1, 1, 0)), "air");
}

/// Shelves of the Nether's wood do not catch fire from lava, and wall heads do not occlude.
#[test]
fn nether_shelves_do_not_burn_and_wall_heads_do_not_occlude() {
    let s = sim();
    let has = |block: &str, flag: u32| s.data().state(id(&s, block)).flags & flag != 0;
    for (shelf, burns) in [("oak_shelf", true), ("crimson_shelf", false), ("warped_shelf", false)] {
        assert_eq!(has(shelf, flags::IGNITED_BY_LAVA), burns, "{shelf}");
    }
    for head in ["skeleton_wall_skull", "creeper_wall_head", "dragon_wall_head", "piglin_wall_head"] {
        assert!(!has(head, flags::OCCLUDES), "{head}");
    }
}

/// The blocks of ice, snow and calcite bricks behave as their classes do: slabs double, stairs
/// turn, walls join, pillars lie along the face, and packed ice chimes under a note block.
#[test]
fn the_new_building_blocks_behave_as_their_classes_do() {
    let mut s = sim();
    for (x, kind) in
        ["snow_brick", "packed_ice_brick", "calcite", "polished_calcite", "polished_calcite_brick"].iter().enumerate()
    {
        let x = x as i32;
        assert!(click(&mut s, (x, 0, 0), Dir::Up, &format!("{kind}_wall")), "{kind}");
        assert!(place(&mut s, (x, 1, 3), &format!("{kind}_stairs[facing=north]")), "{kind}");
        assert!(place(&mut s, (x, 1, -3), &format!("{kind}_slab[type=bottom]")), "{kind}");
        if x > 0 {
            assert_eq!(prop(&s, (x, 1, 0), "west"), "low", "{kind}");
        }
    }
    put(&mut s, (0, 1, 5), "calcite_stairs[facing=north]");
    put(&mut s, (0, 1, 4), "calcite_stairs[facing=west]");
    set(&mut s, (0, 1, 4), "air");
    set(&mut s, (0, 1, 4), "calcite_stairs[facing=west]");
    assert_ne!(prop(&s, (0, 1, 5), "shape"), "straight");
    put(&mut s, (6, 1, 5), "stone");
    assert!(click(&mut s, (6, 1, 5), Dir::West, "calcite_pillar"));
    assert_eq!(prop(&s, (5, 1, 5), "axis"), "x");
    for (below, sound) in [
        ("packed_ice_bricks", "chime"),
        ("brittle_ice", "chime"),
        ("polished_calcite", "basedrum"),
        ("snow_bricks", "harp"),
    ] {
        put(&mut s, (-5, 1, 5), below);
        set(&mut s, (-5, 2, 5), "air");
        assert!(place(&mut s, (-5, 2, 5), "note_block"));
        assert_eq!(prop(&s, (-5, 2, 5), "instrument"), sound, "{below}");
    }
}

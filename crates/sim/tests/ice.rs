//! Water beside blue ice, brittle and frosted ice, icicles and ice crystals. Expected values are
//! worked out from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{Area, BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim};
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

/// A sim with a stone floor at y 0, where nothing ticks at random.
fn sim() -> Sim {
    let mut s = Sim::new(data(), Rules { random_tick_speed: 0, ..Rules::detect(&data()) });
    s.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut s, (x, 0, z), "stone");
        }
    }
    s
}

fn id(s: &Sim, text: &str) -> rdk_core::data::StateId {
    s.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.put(Pos::new(at.0, at.1, at.2), b);
}

/// Sets a block as the game would, with its `onPlace` and updates.
fn set(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.set(Pos::new(at.0, at.1, at.2), b);
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(Pos::new(at.0, at.1, at.2))).to_string()
}

/// `LiquidBlock.shouldSpreadLiquid`: water put beside blue ice freezes at once and never flows,
/// in the four horizontal directions only.
#[test]
fn water_put_beside_blue_ice_freezes() {
    for at in [(1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1)] {
        let mut s = sim();
        put(&mut s, at, "blue_ice");
        set(&mut s, (0, 1, 0), "water[level=0]");
        assert_eq!(name(&s, (0, 1, 0)), "brittle_ice[age=0]", "{at:?}");
        s.run(20);
        assert_eq!(name(&s, (0, 1, 0)), "brittle_ice[age=0]", "{at:?}");
        assert_eq!(name(&s, (-at.0, 1, -at.2)), "air", "{at:?}");
    }
    for at in [(0, 0, 0), (0, 2, 0), (1, 1, 1)] {
        let mut s = sim();
        put(&mut s, at, "blue_ice");
        set(&mut s, (0, 1, 0), "water[level=0]");
        assert_eq!(name(&s, (0, 1, 0)), "water[level=0]", "{at:?}");
    }
}

/// The same for water that flows there, and (`neighborChanged`) for water that blue ice is put
/// beside. Lava stays as it is without soul soil.
#[test]
fn flowing_and_standing_water_freeze_beside_blue_ice() {
    let mut s = sim();
    put(&mut s, (3, 1, 1), "blue_ice");
    set(&mut s, (1, 1, 0), "water[level=0]");
    s.run(5);
    assert_eq!(name(&s, (2, 1, 0)), "water[level=1]");
    s.run(5);
    assert_eq!(name(&s, (3, 1, 0)), "brittle_ice[age=0]");
    set(&mut s, (1, 1, 1), "blue_ice");
    assert_eq!(name(&s, (1, 1, 0)), "brittle_ice[age=0]");

    let mut s = sim();
    put(&mut s, (1, 1, 0), "blue_ice");
    set(&mut s, (0, 1, 0), "lava[level=0]");
    assert_eq!(name(&s, (0, 1, 0)), "lava[level=0]");
}

/// An overworld or Nether in the dark of a roofless night, where every block of a section is
/// picked about once a tick.
fn quick(dimension: rdk_sim::Dimension) -> Sim {
    let mut rules = Rules { random_tick_speed: 4096, ..Rules::detect(&data()) };
    rules.set_dimension(&data(), dimension);
    let mut s = Sim::new(data(), rules);
    s.seed(1);
    s
}

const DOWN: &str = "vertical_direction=down,waterlogged=false]";
const UP: &str = "vertical_direction=up,waterlogged=false]";

/// Hangs icicles from `at` down, `n` of them.
fn hang(s: &mut Sim, at: (i32, i32, i32), n: i32) {
    for i in 0..n {
        let thickness = match n - i {
            1 => "tip",
            2 => "frustum",
            _ if i == 0 => "base",
            _ => "middle",
        };
        put(s, (at.0, at.1 - i, at.2), &format!("icicle[attached={},thickness={thickness},{DOWN}", i == 0));
    }
}

fn icicles(s: &Sim, x: i32, ys: std::ops::RangeInclusive<i32>) -> usize {
    ys.filter(|&y| name(s, (x, y, 0)).starts_with("icicle")).count()
}

/// `IcicleBlock.canGrow` and `getMaxGrowthLength`: an icicle grows from packed ice only, and the
/// tip is looked for up to 4 long, so that it ends at 5. It needs no water, and sends up no
/// stalagmite.
#[test]
fn an_icicle_grows_down_from_packed_ice_to_five_long() {
    let mut s = quick(rdk_sim::Dimension::Overworld);
    for (x, ground) in [(0, "packed_ice"), (4, "blue_ice"), (8, "stone")] {
        put(&mut s, (x, 12, 0), ground);
        put(&mut s, (x, 1, 0), "stone");
        hang(&mut s, (x, 11, 0), 1);
    }
    s.run(4000);
    assert_eq!(icicles(&s, 0, 2..=11), 5);
    assert!(name(&s, (0, 7, 0)).contains("attached=false,thickness=tip,vertical_direction=down"));
    assert!(name(&s, (0, 11, 0)).contains("attached=true,thickness=base"));
    assert_eq!((icicles(&s, 4, 2..=11), icicles(&s, 8, 2..=11)), (1, 1));
}

/// `IcicleBlock.shouldMergeTips`: an icicle that grows toward one standing below it leaves both
/// as they are, where pointed dripstone would merge.
#[test]
fn icicles_that_meet_do_not_merge() {
    let mut s = quick(rdk_sim::Dimension::Overworld);
    put(&mut s, (0, 4, 0), "packed_ice");
    hang(&mut s, (0, 3, 0), 1);
    put(&mut s, (0, 1, 0), "stone");
    let up = format!("icicle[attached=true,thickness=tip,{UP}");
    put(&mut s, (0, 2, 0), &up);
    s.run(4000);
    assert_eq!(name(&s, (0, 3, 0)), format!("icicle[attached=true,thickness=tip,{DOWN}"));
    assert_eq!(name(&s, (0, 2, 0)), up);
}

/// `IcicleBlock.wouldMelt`: block light above 4, magma one or two below, or the Nether. The one
/// it hangs from stays, and the rest falls.
#[test]
fn a_melting_icicle_falls_but_for_its_start() {
    use rdk_sim::Dimension::{Overworld, TheNether};
    for (what, dimension, at, melts) in [
        ("air", Overworld, (3, 9, 0), false),
        // At the lower one, 9 blocks on, the torch's 14 is 5, and one further it is 4.
        ("torch", Overworld, (8, 9, 0), true),
        ("torch", Overworld, (9, 9, 0), false),
        ("magma_block", Overworld, (0, 7, 0), true),
        ("magma_block", Overworld, (0, 5, 0), false),
        ("air", TheNether, (3, 9, 0), true),
    ] {
        let mut s = quick(dimension);
        put(&mut s, (0, 10, 0), "stone");
        hang(&mut s, (0, 9, 0), 2);
        if what == "torch" {
            put(&mut s, (at.0, at.1 - 1, at.2), "stone");
        }
        if at != (0, 7, 0) || what != "magma_block" {
            put(&mut s, (0, 1, 0), "stone");
        }
        set(&mut s, at, what);
        s.run(30);
        assert_eq!(icicles(&s, 0, 8..=9), if melts { 1 } else { 2 }, "{what} at {at:?} in {dimension:?}");
        assert!(name(&s, (0, 9, 0)).starts_with("icicle"), "{what} at {at:?}");
    }
}

/// `IcicleBlock.randomTick`: a standing icicle breaks where it melts, but for the one it stands
/// from, and drops itself.
#[test]
fn a_melting_standing_icicle_breaks() {
    let mut s = quick(rdk_sim::Dimension::TheNether);
    put(&mut s, (0, 0, 0), "stone");
    put(&mut s, (0, 1, 0), &format!("icicle[attached=true,thickness=frustum,{UP}"));
    put(&mut s, (0, 2, 0), &format!("icicle[attached=false,thickness=tip,{UP}"));
    s.run(30);
    assert_eq!(name(&s, (0, 1, 0)), format!("icicle[attached=true,thickness=tip,{UP}"));
    assert_eq!(name(&s, (0, 2, 0)), "air");
    assert!(!s.entities().iter().any(|e| matches!(e.kind, rdk_sim::EntityKind::FallingBlock { .. })));
}

/// `IcicleBlock.getStateForPlacement`: `attached` when it hangs from or stands on another block.
#[test]
fn a_placed_icicle_knows_whether_it_is_attached() {
    let mut s = sim();
    put(&mut s, (0, 9, 0), "stone");
    let held = s.held("minecraft:icicle");
    for (on, face, attached) in [
        ((0, 9, 0), Dir::Down, true),
        ((0, 8, 0), Dir::Down, false),
        ((3, 0, 0), Dir::Up, true),
        ((3, 1, 0), Dir::Up, false),
    ] {
        let y = if face == Dir::Up { on.1 + 1 } else { on.1 - 1 };
        let hit = [on.0 as f64 + 0.5, on.1.max(y) as f64, 0.5];
        assert!(s.use_item_on(Pos::new(on.0, on.1, on.2), &held, face, hit, Dir::North), "on {on:?}");
        let at = name(&s, (on.0, y, 0));
        assert!(at.contains(&format!("attached={attached}")) && at.contains(face.name()), "{at}");
    }
}

/// `IcicleBlock.fallOn`: a fall onto a standing icicle hurts as one onto pointed dripstone does,
/// more than one onto stone.
#[test]
fn a_fall_onto_an_icicle_hurts_as_one_onto_dripstone() {
    let left = |block: &str| {
        let mut s = sim();
        put(&mut s, (0, 1, 0), block);
        let opts = rdk_sim::LivingOptions::default();
        let uid = s.summon_living("mannequin", [0.5, 7.0, 0.5], &opts).expect("a mannequin");
        s.run(40);
        s.living_by_id(uid).expect("alive").health
    };
    let icicle = left(&format!("icicle[attached=true,thickness=tip,{UP}"));
    assert_eq!(icicle, left(&format!("pointed_dripstone[thickness=tip,{UP}")));
    assert!(icicle < left("stone") - 5.0, "{icicle}");
}

/// `AbstractCrystalClusterBlock`: an ice crystal keeps to a sturdy face, holds water, and gives
/// off light 4.
#[test]
fn an_ice_crystal_sits_on_a_face_and_breaks_with_it() {
    let mut s = sim();
    set(&mut s, (0, 1, 0), "stone");
    let crystal = "ice_crystal[facing=east,waterlogged=false]";
    let want = id(&s, crystal);
    s.place(Pos::new(1, 1, 0), want).expect("placed");
    assert_eq!(name(&s, (1, 1, 0)), crystal);
    assert_eq!(s.data().state(want).light, 4);
    set(&mut s, (0, 1, 0), "air");
    assert_eq!(name(&s, (1, 1, 0)), "air");
    assert!(s.place(Pos::new(5, 5, 0), want).is_none(), "nothing behind it");
}

/// `ReplaceDisk.apply` goes through `BlockPos.betweenClosed`: a row along x, then the next z.
#[test]
fn frost_walking_freezes_row_by_row() {
    let mut s = sim();
    for x in -4..=4 {
        for z in -4..=4 {
            put(&mut s, (x, 1, z), "water[level=0]");
        }
    }
    put(&mut s, (0, 1, 0), "stone");
    let tag = r#"{id:"minecraft:zombie",NoGravity:0b,equipment:{feet:{id:"minecraft:iron_boots",count:1,components:{"minecraft:enchantments":{"minecraft:frost_walker":1}}}}}"#;
    s.load_entity(&rdk_core::nbt::from_snbt(tag).unwrap(), Some([0.5, 2.3, 0.5])).unwrap();
    s.watch(vec![Area::new(Pos::new(-4, 1, -4), Pos::new(4, 1, 4))]);
    s.run(8);
    let ice = id(&s, "frosted_ice[age=0]");
    let froze: Vec<_> = s.take_changes().iter().filter(|c| c.to == ice).map(|c| (c.pos.z, c.pos.x)).collect();
    assert_eq!(froze.len(), 24, "{froze:?}");
    assert!(froze.is_sorted(), "{froze:?}");
}

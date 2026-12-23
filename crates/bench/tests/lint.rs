//! Designs with one weak point each, and others much like them without it.

use rdk_bench::game_data;
use rdk_bench::lint::{Finding, Options, Rule, lint};
use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{Area, BlockState, Entity, Pos, Volume};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| game_data("josanism").expect("game data")).clone()
}

type Block = ((i32, i32, i32), &'static str);

/// A floor of stone 9 by 7 at y 0 with these blocks on and in it.
fn design(blocks: &[Block]) -> Volume {
    let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), Pos::new(8, 6, 6)));
    for x in 0..=8 {
        for z in 0..=6 {
            v.set(Pos::new(x, 0, z), BlockState::parse("stone").unwrap());
        }
    }
    put(&mut v, blocks);
    v
}

fn put(v: &mut Volume, blocks: &[Block]) {
    for ((x, y, z), s) in blocks {
        let (state, tag) = s.split_at(s.find('{').unwrap_or(s.len()));
        let p = Pos::new(*x, *y, *z);
        v.set(p, BlockState::parse(state).unwrap());
        if !tag.is_empty() {
            v.block_entities.insert(p, from_snbt(tag).unwrap());
        }
    }
}

fn found(v: &Volume, rule: Rule) -> Vec<Finding> {
    let report = lint(&data(), v, &Options::default()).unwrap();
    assert_eq!(report.skipped, Vec::<String>::new());
    report.findings.into_iter().filter(|f| f.rule == rule).collect()
}

fn at(f: &[Finding]) -> Vec<(i32, i32, i32)> {
    f.iter().flat_map(|f| f.at.iter().map(|p| (p.x, p.y, p.z))).collect()
}

/// Slime that a piston in the floor pushes along between blocks it does not stick to.
const SLIDE: [Block; 5] = [
    ((1, 0, 2), "sticky_piston[facing=east]"),
    ((2, 0, 2), "slime_block"),
    ((3, 0, 2), "air"),
    ((2, 0, 1), "obsidian"),
    ((2, 0, 3), "obsidian"),
];

#[test]
fn slime_in_the_lowest_layer_sticks_to_the_ground() {
    assert_eq!(at(&found(&design(&SLIDE), Rule::StickyGround)), [(2, 0, 2)]);
}

#[test]
fn slime_above_a_floor_or_in_the_air_does_not() {
    let raised: Vec<Block> = SLIDE.iter().map(|((x, y, z), s)| ((*x, y + 1, *z), *s)).collect();
    assert_eq!(found(&design(&raised), Rule::StickyGround), []);
    // What has nothing standing in its lowest layer flies.
    let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), Pos::new(8, 6, 6)));
    put(&mut v, &SLIDE[..3]);
    assert_eq!(found(&v, Rule::StickyGround), []);
}

#[test]
fn a_torch_below_the_block_read_through_hides_the_container() {
    let mut blocks = vec![
        ((1, 1, 2), "barrel[facing=up]"),
        ((2, 1, 2), "stone"),
        ((3, 1, 2), "comparator[facing=west]"),
        ((2, 0, 2), "redstone_wall_torch[facing=north,lit=true]"),
    ];
    assert_eq!(at(&found(&design(&blocks), Rule::CoveredReading)), [(3, 1, 2)]);
    // Beside the block a torch does not power it.
    blocks[3] = ((2, 1, 1), "redstone_torch[lit=true]");
    assert_eq!(found(&design(&blocks), Rule::CoveredReading), []);
    // A comparator that touches the container does not care.
    blocks[3] = ((2, 0, 2), "redstone_wall_torch[facing=north,lit=true]");
    blocks[1] = ((2, 1, 2), "barrel[facing=up]");
    assert_eq!(found(&design(&blocks), Rule::CoveredReading), []);
}

#[test]
fn a_junction_turns_with_the_order_and_a_corner_does_not() {
    let mut blocks = vec![
        ((1, 1, 2), "rail[shape=east_west]"),
        ((2, 1, 2), "rail[shape=north_east]"),
        ((3, 1, 2), "rail[shape=east_west]"),
        ((2, 1, 1), "rail[shape=north_south]"),
    ];
    let f = found(&design(&blocks), Rule::RailOrder);
    assert!(at(&f).contains(&(2, 1, 2)), "{f:?}");
    blocks.remove(0);
    assert_eq!(found(&design(&blocks), Rule::RailOrder), []);
}

#[test]
fn a_rail_slopes_only_toward_a_rail() {
    let slope = ((2, 1, 2), "detector_rail[shape=ascending_east]");
    let mut blocks = vec![((1, 1, 2), "rail[shape=east_west]"), slope, ((3, 1, 2), "stone"), ((3, 2, 2), "stone")];
    let f = found(&design(&blocks), Rule::RailOrder);
    assert_eq!(at(&f), [(2, 1, 2)]);
    assert!(f[0].says.contains("never"), "{f:?}");
    blocks[3] = ((3, 2, 2), "rail[shape=east_west]");
    assert_eq!(found(&design(&blocks), Rule::RailOrder), []);
}

#[test]
fn whoever_lays_a_slope_looks_along_it() {
    // With rails on two sides a rail keeps the axis it was laid along, so only the upper one turns.
    let blocks = [
        ((2, 1, 2), "powered_rail[shape=ascending_east]"),
        ((3, 1, 2), "stone"),
        ((3, 2, 2), "powered_rail[shape=east_west]"),
        ((2, 1, 3), "stone"),
        ((2, 2, 3), "powered_rail[shape=east_west]"),
    ];
    assert_eq!(at(&found(&design(&blocks), Rule::RailOrder)), [(2, 2, 3)]);
}

#[test]
fn a_floor_that_lifts_somebody_into_the_ceiling_hurts() {
    let mut blocks = vec![
        ((0, 1, 2), "lever[face=wall,facing=west]"),
        ((1, 1, 2), "stone"),
        ((2, 1, 2), "piston[facing=up]"),
        ((2, 2, 2), "stone"),
        ((2, 5, 2), "stone"),
        ((1, 1, 1), "stone"),
        ((1, 1, 3), "stone"),
        ((3, 1, 2), "stone"),
    ];
    let f = found(&design(&blocks), Rule::MovingFloor);
    assert_eq!(at(&f), [(2, 3, 2)], "{f:?}");
    blocks.remove(4);
    assert_eq!(found(&design(&blocks), Rule::MovingFloor), []);
}

#[test]
fn power_beside_the_block_above_is_missed() {
    // The lever powers the block beside the one above the piston and updates nothing beside the piston.
    let mut blocks =
        vec![((2, 1, 2), "piston[facing=west]"), ((3, 2, 2), "stone"), ((4, 2, 2), "lever[face=wall,facing=east]")];
    let f = found(&design(&blocks), Rule::MissedUpdate);
    assert_eq!(at(&f), [(2, 1, 2)], "{f:?}");
    blocks[1] = ((3, 1, 2), "stone");
    blocks[2] = ((4, 1, 2), "lever[face=wall,facing=east]");
    assert_eq!(found(&design(&blocks), Rule::MissedUpdate), []);
}

/// A hopper that passes items on only while the button is down.
fn valve(button: &'static str) -> Volume {
    design(&[
        ((3, 1, 2), "hopper[facing=east,enabled=false]{Items:[{Slot:0b,id:\"minecraft:stone\",count:40}]}"),
        ((4, 1, 2), "barrel[facing=up]{Items:[]}"),
        ((3, 1, 3), "redstone_wall_torch[facing=north,lit=true]"),
        ((3, 1, 4), "stone"),
        ((3, 1, 5), button),
    ])
}

#[test]
fn an_arrow_holds_a_wooden_button_down() {
    let f = found(&valve("oak_button[face=wall,facing=south]"), Rule::ButtonHeld);
    assert_eq!(at(&f), [(3, 1, 5)], "{f:?}");
    assert_eq!(found(&valve("stone_button[face=wall,facing=south]"), Rule::ButtonHeld), []);
    // A lamp is off again whenever the button is.
    let lamp = [((3, 1, 4), "redstone_lamp"), ((3, 1, 5), "oak_button[face=wall,facing=south]")];
    assert_eq!(found(&design(&lamp), Rule::ButtonHeld), []);
}

#[test]
fn a_cart_that_rolls_off_its_detector_rail_stays_away() {
    let mut v = design(&[
        ((1, 1, 2), "detector_rail[shape=east_west,powered=true]"),
        ((2, 1, 2), "rail[shape=east_west]"),
        ((3, 1, 2), "rail[shape=east_west]"),
        ((4, 1, 2), "rail[shape=east_west]"),
        ((0, 1, 2), "stone"),
    ]);
    let nbt = from_snbt("{id:\"minecraft:minecart\"}").ok();
    v.entities.push(Entity { id: "minecraft:minecart".into(), pos: [1.5, 1.0625, 2.5], uuid: None, nbt });
    let f = found(&v, Rule::LooseCart);
    assert_eq!(at(&f), [(1, 1, 2)], "{f:?}");
    // Between two blocks it has nowhere to go.
    put(&mut v, &[((2, 1, 2), "stone"), ((3, 1, 2), "air"), ((4, 1, 2), "air")]);
    assert_eq!(found(&v, Rule::LooseCart), []);
}

/// A button that has a sticky piston push a row of blocks along x and take it back.
fn row(slime: i32, delay: u32) -> Volume {
    let mut v = design(&[
        ((0, 2, 2), "stone_button[face=floor,facing=east]"),
        ((0, 1, 2), "stone"),
        ((2, 1, 2), "stone"),
        ((3, 1, 2), "sticky_piston[facing=east]"),
        ((4, 1, 2), "stone"),
    ]);
    v.set(Pos::new(1, 1, 2), BlockState::parse(&format!("repeater[facing=west,delay={delay}]")).unwrap());
    for x in 4..4 + slime {
        put(&mut v, &[((x, 0, 2), "obsidian"), ((x, 1, 2), "slime_block"), ((x, 2, 2), "stone")]);
    }
    v
}

#[test]
fn a_chunk_border_through_a_row_that_moves_breaks_it() {
    let f = found(&row(4, 4), Rule::ChunkBorder);
    assert_eq!(at(&f), [(0, 2, 2)], "{f:?}");
    assert!(f[0].says.contains("x mod 16"), "{f:?}");
    assert_eq!(found(&row(0, 1), Rule::ChunkBorder), []);
}

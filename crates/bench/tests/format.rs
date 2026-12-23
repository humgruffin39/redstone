//! Designs with something to tidy, and others much like them that must stay as they are.

use rdk_bench::format::{Formatted, Options, Script, differs, format};
use rdk_bench::{Op, game_data};
use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{Area, BlockState, Entity, Pos, Volume};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| game_data("josanism").expect("game data")).clone()
}

type Block = ((i32, i32, i32), &'static str);

const WEST_EAST: &str = "redstone_wire[east=side,west=side]";

/// A lever that lights a lamp over a line of dust, on a floor of stone 11 by 7 with a wall round it.
fn design(blocks: &[Block]) -> Volume {
    let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), Pos::new(10, 4, 6)));
    for p in Area::new(Pos::new(0, 0, 0), Pos::new(10, 1, 6)).iter() {
        if p.y == 0 || p.x == 0 || p.x == 10 || p.z == 0 || p.z == 6 {
            v.set(p, BlockState::parse("stone").unwrap());
        }
    }
    put(&mut v, &[((1, 1, 1), "lever[face=floor]"), ((2, 1, 1), WEST_EAST), ((3, 1, 1), "redstone_lamp")]);
    put(&mut v, blocks);
    v
}

fn put(v: &mut Volume, blocks: &[Block]) {
    for ((x, y, z), s) in blocks {
        v.set(Pos::new(*x, *y, *z), BlockState::parse(s).unwrap());
    }
}

fn tidied(v: &Volume) -> Formatted {
    let f = format(&data(), v, &Options::default()).unwrap();
    assert_eq!((&f.skipped, &f.refused), (&vec![], &vec![]));
    let after = f.apply(&data(), v);
    let again = format(&data(), &after, &Options::default()).unwrap();
    assert!(again.changed.is_empty(), "a second time: {:?}", again.changed);
    assert!(again.area.is_none_or(|a| a == after.area), "a second time: {:?}", again.area);
    f
}

/// Places that changed, and to what.
fn changes(v: &Volume) -> Vec<((i32, i32, i32), String)> {
    tidied(v).changed.iter().map(|(p, s)| ((p.x, p.y, p.z), s.short_name().to_string())).collect()
}

/// Dust from a second lever that ends at the wall, with a repeater in it.
const NOWHERE: [Block; 4] =
    [((4, 1, 4), WEST_EAST), ((5, 1, 4), "repeater[facing=west]"), ((6, 1, 4), WEST_EAST), ((7, 1, 4), WEST_EAST)];

#[test]
fn dust_and_repeaters_that_lead_nowhere_go() {
    let air = |x| ((x, 1, 4), "air".to_string());
    assert_eq!(changes(&design(&NOWHERE)), [air(4), air(5), air(6), air(7)]);
}

#[test]
fn they_stay_with_anything_to_power_at_the_end() {
    // Straight ahead, through the block ahead, and a piston that feels the power a block higher.
    for more in [
        &[((8, 1, 4), "redstone_lamp")][..],
        &[((8, 1, 4), "stone"), ((8, 2, 4), "redstone_lamp")],
        &[((7, 0, 5), "piston[facing=down]")],
    ] {
        let v = design(&[&NOWHERE[..], more].concat());
        assert_eq!(changes(&v), [], "with {more:?}");
    }
}

#[test]
fn dust_in_a_part_without_an_input_stays() {
    let mut v = design(&NOWHERE);
    put(&mut v, &[((1, 1, 1), "air")]);
    assert_eq!(changes(&v), []);
}

#[test]
fn nothing_is_swapped_near_explosives() {
    assert_eq!(changes(&design(&[((2, 0, 1), "iron_block"), ((8, 1, 3), "tnt")])), []);
}

#[test]
fn a_dead_end_of_a_line_in_use_goes_alone() {
    // The line lights a second lamp on its way, too far from the last dust to hear of it.
    let line = [
        ((1, 1, 4), "lever[face=floor]"),
        ((2, 1, 4), WEST_EAST),
        ((3, 1, 4), WEST_EAST),
        ((3, 0, 4), "redstone_lamp"),
    ];
    let v = design(&[&line[..], &[((4, 1, 4), WEST_EAST), ((5, 1, 4), WEST_EAST), ((6, 1, 4), WEST_EAST)]].concat());
    let air = |x| ((x, 1, 4), "air".to_string());
    assert_eq!(changes(&v), [air(5), air(6)]);
}

#[test]
fn an_end_that_points_out_of_the_design_stays() {
    let mut v = design(&NOWHERE);
    put(&mut v, &[((8, 1, 4), WEST_EAST), ((9, 1, 4), WEST_EAST), ((10, 1, 4), "air")]);
    assert_eq!(changes(&v), []);
}

#[test]
fn a_block_that_only_held_dust_goes_with_it() {
    let v = design(&[((6, 3, 3), "stone"), ((6, 4, 3), "redstone_wire"), ((5, 4, 1), "stone"), ((7, 4, 5), "stone")]);
    let mut v = v;
    // Walled in, so that the dust does not point out of the design.
    put(&mut v, &[((0, 4, 3), "stone"), ((10, 4, 3), "stone"), ((6, 4, 0), "stone"), ((6, 4, 6), "stone")]);
    assert_eq!(changes(&v), [((6, 3, 3), "air".to_string()), ((6, 4, 3), "air".to_string())]);
}

#[test]
fn dear_supports_become_the_common_block() {
    let v = design(&[((2, 0, 1), "iron_block"), ((1, 0, 1), "diamond_block")]);
    assert_eq!(changes(&v), [((1, 0, 1), "stone".to_string()), ((2, 0, 1), "stone".to_string())]);
}

#[test]
fn dear_blocks_that_mean_something_stay() {
    // On show, sounding under a note block, and below a beacon.
    for blocks in [
        &[((2, 0, 1), "iron_block"), ((5, 1, 5), "iron_block")][..],
        &[((2, 0, 1), "iron_block"), ((5, 1, 5), "iron_block"), ((5, 1, 4), "stone_slab")],
        &[((2, 0, 1), "gold_block"), ((2, 1, 1), "note_block")],
        &[((2, 0, 1), "iron_block"), ((8, 1, 3), "beacon")],
        // The game does something else with these: it gives power, and it slides.
        &[((2, 0, 1), "redstone_block")],
        &[((2, 0, 1), "packed_ice")],
        &[((2, 0, 1), "glass")],
    ] {
        assert_eq!(changes(&design(blocks)), [], "with {blocks:?}");
    }
}

#[test]
fn empty_space_is_cut_but_not_where_something_moves() {
    let still = tidied(&design(&[]));
    assert_eq!(still.area, Some(Area::new(Pos::new(0, 0, 0), Pos::new(10, 1, 6))));
    // The head comes up to y 3 when the lever is pulled.
    let piston = design(&[
        ((3, 1, 1), "stone"),
        ((3, 2, 1), "piston[facing=up]"),
        ((2, 2, 1), "redstone_wire"),
        ((2, 1, 1), "stone"),
        ((1, 2, 1), "lever[face=floor]"),
        ((1, 1, 1), "stone"),
    ]);
    assert_eq!(tidied(&piston).area, Some(Area::new(Pos::new(0, 0, 0), Pos::new(10, 3, 6))));
}

#[test]
fn a_design_that_never_rests_keeps_its_blocks() {
    let mut blocks = NOWHERE.to_vec();
    blocks.extend([
        ((5, 1, 2), "hopper[facing=east]"),
        ((6, 1, 2), "hopper[facing=west]"),
        // It reads the first hopper, which has the one item every other time.
        ((5, 1, 3), "comparator[facing=north]"),
        ((2, 0, 1), "iron_block"),
    ]);
    let mut v = design(&blocks);
    let item = "{id:\"minecraft:hopper\",Items:[{Slot:0b,id:\"minecraft:stone\",count:1}]}";
    v.block_entities.insert(Pos::new(5, 1, 2), from_snbt(item).unwrap());
    let f = format(&data(), &v, &Options::default()).unwrap();
    assert!(f.changed.is_empty(), "{:?}", f.changed);
    assert!(f.skipped.iter().any(|s| s.contains("never rests")), "{:?}", f.skipped);
    assert_eq!(f.area, v.bounds());
}

#[test]
fn block_entities_without_a_block_and_unused_kinds_are_dropped() {
    let mut v = design(&[((5, 1, 3), "barrel"), ((5, 1, 5), "gold_block"), ((5, 1, 5), "air")]);
    for p in [Pos::new(5, 1, 3), Pos::new(6, 1, 3)] {
        v.block_entities.insert(p, from_snbt("{id:\"minecraft:barrel\"}").unwrap());
    }
    let out = tidied(&v).apply(&data(), &v);
    assert_eq!(out.block_entities.keys().copied().collect::<Vec<_>>(), [Pos::new(5, 1, 3)]);
    assert!(!out.palette.iter().any(|s| s.short_name() == "gold_block"), "{:?}", out.palette);
}

#[test]
fn an_entity_outside_of_the_blocks_is_kept() {
    let mut v = design(&[]);
    v.entities.push(Entity { id: "armor_stand".into(), pos: [-3.5, 1.0, 2.5], uuid: None, nbt: None });
    let f = tidied(&v);
    assert_eq!(f.area, Some(Area::new(Pos::new(0, 0, 0), Pos::new(10, 1, 6))));
    assert_eq!(f.apply(&data(), &v).entities.iter().map(|e| e.pos).collect::<Vec<_>>(), [[-3.5, 1.0, 2.5]]);
}

#[test]
fn a_comparison_sees_another_delay_and_another_content() {
    let use_lever = Op::Use { at: Pos::new(1, 1, 1), face: None, item: None, sneak: false };
    let script = Script { ops: vec![use_lever, Op::Tick { n: 30 }], ..Script::default() };
    let v = design(&[((2, 1, 1), "repeater[facing=west]")]);
    assert_eq!(differs(&data(), &v, &v, &script).unwrap(), None);
    let mut slow = v.clone();
    put(&mut slow, &[((2, 1, 1), "repeater[facing=west,delay=2]")]);
    assert!(differs(&data(), &v, &slow, &script).unwrap().is_some());
    // Dust in place of the repeater gives the lamp the same power two ticks early.
    let mut quick = v.clone();
    put(&mut quick, &[((2, 1, 1), WEST_EAST)]);
    assert!(differs(&data(), &v, &quick, &script).unwrap().is_some());
}

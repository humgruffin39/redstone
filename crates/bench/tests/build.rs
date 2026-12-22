//! Building machines by hand in the simulator: orders found, orders gone wrong.

use rdk_bench::Op;
use rdk_bench::build::{Act, Options, Plan, Rehearsal, TroubleKind, by_layer, ops, paste, plan, rehearse, replay};
use rdk_core::data::GameData;
use rdk_core::nbt::Nbt;
use rdk_core::{Area, BlockState, Pos, StatePattern, Volume};
use rdk_sim::{Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> &'static Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
}

fn at(x: i32, y: i32, z: i32) -> Pos {
    Pos::new(x, y, z)
}

fn design(blocks: &[((i32, i32, i32), &str)]) -> Volume {
    let all = blocks.iter().map(|&((x, y, z), _)| Area::point(at(x, y, z)));
    let mut v = Volume::new(all.reduce(|a, b| a.union(&b)).unwrap());
    for &((x, y, z), s) in blocks {
        // Every property is there, as in a file.
        let id = data().id_of(&BlockState::parse(s).unwrap()).unwrap();
        v.set(at(x, y, z), data().to_state(id));
    }
    v
}

/// Plans the design, builds it again by the plan alone and expects both to go without a hitch.
fn builds(v: &Volume) -> (Plan, Rehearsal) {
    let opts = Options::default();
    let p = plan(data(), v, &opts).unwrap();
    assert!(p.is_clean(), "{}", p.text());
    let r = replay(data(), v, &p.steps, &opts).unwrap();
    assert!(r.is_same(), "{}\n{}", p.text(), r.text());
    (p, r)
}

fn when(p: &Plan, q: Pos) -> usize {
    p.steps.iter().rposition(|s| s.at == q && !s.helper).unwrap_or_else(|| panic!("no step at {q}\n{}", p.text()))
}

#[test]
fn a_lamp_circuit_is_put_and_set_as_drawn() {
    let v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 1, 0), "lever[face=floor,facing=north]"),
        ((1, 0, 0), "redstone_wire[west=side,east=side]"),
        ((2, 0, 0), "repeater[facing=west,delay=3]"),
        ((3, 0, 0), "redstone_lamp"),
        ((3, 0, 1), "comparator[facing=north,mode=subtract]"),
        ((5, 0, 0), "oak_stairs[facing=east,half=top]"),
        ((5, 1, 0), "smooth_stone_slab[type=double]"),
        ((6, 0, 0), "oak_door[facing=west,half=lower,hinge=right]"),
        ((6, 1, 0), "oak_door[facing=west,half=upper,hinge=right]"),
    ]);
    let (p, r) = builds(&v);
    let clicks = p.steps.iter().find(|s| s.at == at(2, 0, 0) && matches!(s.act, Act::Use { .. })).unwrap();
    assert_eq!(clicks.act, Act::Use { item: None, times: 2 });
    assert_eq!(p.items()["minecraft:smooth_stone_slab"], 2);
    assert_eq!(p.items()["minecraft:oak_door"], 1);
    assert_eq!(r.inputs.len(), 1);
    assert!(r.inputs[0].changes >= 8, "{}", r.text());
}

/// An observer that watches a wire and drives a piston that throws a block.
#[test]
fn an_observer_goes_in_after_what_it_watches() {
    let v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 0, 1), "stone"),
        ((0, 1, 0), "redstone_wire"),
        ((0, 1, 1), "observer[facing=north]"),
        ((0, 1, 2), "piston[facing=east]"),
        ((1, 1, 2), "glass"),
        ((1, 0, 2), "stone"),
        ((0, 0, 2), "stone"),
    ]);
    let (p, _) = builds(&v);
    assert!(when(&p, at(0, 1, 1)) > when(&p, at(0, 1, 0)), "{}", p.text());

    // The wire put last sets the observer off, which throws the glass.
    let mut order = by_layer(&v);
    order.retain(|q| *q != at(0, 1, 0));
    let r = rehearse(data(), &v, &order, &Options::default()).unwrap();
    let t = r.troubles.iter().find(|t| t.kind == TroubleKind::Broke).unwrap_or_else(|| panic!("{}", r.text()));
    assert_eq!(t.at, at(1, 1, 2));
    assert_eq!(r.steps[t.step.unwrap()].at, at(0, 1, 0));
    assert!(t.why.as_ref().unwrap().contains("piston"), "{:?}", t.why);
    assert!(!r.is_same());
}

/// Row by row a button comes before the wall it is on, and a lantern before its ceiling. A helper block
/// in the place of the wall would take them along when it goes.
#[test]
fn what_hangs_waits_for_the_block_it_hangs_on() {
    let v = design(&[
        ((1, 0, 0), "stone"),
        ((1, 1, 0), "stone_button[face=wall,facing=north]"),
        ((1, 0, 1), "stone"),
        ((1, 1, 1), "stone"),
        ((0, 1, 1), "redstone_wall_torch[facing=west]"),
        ((2, 1, 1), "lever[face=wall,facing=east]"),
        ((4, 0, 1), "stone"),
        ((4, 1, 1), "lantern[hanging=true]"),
        ((4, 2, 1), "stone"),
        ((3, 2, 1), "stone"),
        ((2, 2, 1), "stone"),
        ((1, 2, 1), "stone"),
    ]);
    let r = rehearse(data(), &v, &by_layer(&v), &Options::default()).unwrap();
    assert!(r.is_same() && r.troubles.is_empty(), "{}", r.text());
    assert_eq!(r.waited, [at(1, 1, 0), at(0, 1, 1), at(4, 1, 1)], "{}", r.text());
    let again = replay(data(), &v, &r.steps, &Options::default()).unwrap();
    assert!(again.is_same() && again.troubles.is_empty(), "{}", again.text());
}

/// The lever being on is what keeps the TNT from being lit, so the TNT must wait for it.
#[test]
fn tnt_waits_for_the_lever_that_keeps_it_unlit() {
    let v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 1, 0), "lever[face=floor,facing=north,powered=true]"),
        ((1, 0, 0), "redstone_wall_torch[facing=east,lit=false]"),
        ((2, 0, 0), "redstone_wire[west=side,east=side]"),
        ((3, 0, 0), "tnt"),
    ]);
    let (p, _) = builds(&v);
    assert!(when(&p, at(3, 0, 0)) > when(&p, at(0, 1, 0)), "{}", p.text());
    let care = p.cares.iter().find(|c| c.at == at(3, 0, 0)).unwrap_or_else(|| panic!("{}", p.text()));
    assert_eq!(care.block, "tnt");

    let r = rehearse(data(), &v, &by_layer(&v), &Options::default()).unwrap();
    assert!(r.troubles.iter().any(|t| t.what == "TNT is lit"), "{}", r.text());
}

#[test]
fn what_falls_waits_for_what_holds_it() {
    let v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 1, 0), "redstone_torch"),
        ((1, 0, 0), "stone"),
        ((1, 1, 0), "stone"),
        ((1, 2, 0), "sand"),
        ((1, 3, 0), "gravel"),
    ]);
    builds(&v);
    let mut order = by_layer(&v);
    order.reverse();
    let r = rehearse(data(), &v, &order, &Options::default()).unwrap();
    assert!(!r.is_same(), "{}", r.text());
    assert!(!r.troubles.is_empty(), "{}", r.text());
}

#[test]
fn water_is_poured_once_its_walls_stand() {
    let mut blocks =
        vec![((1, 0, 1), "water"), ((3, 0, 1), "redstone_wire"), ((1, 0, 4), "oak_slab[type=bottom,waterlogged=true]")];
    for p in [(0, 0, 1), (2, 0, 1), (1, 0, 0), (1, 0, 2), (0, 0, 4), (2, 0, 4), (1, 0, 3), (1, 0, 5)] {
        blocks.push((p, "stone"));
    }
    let v = design(&blocks);
    let (p, _) = builds(&v);
    assert!(when(&p, at(1, 0, 1)) > when(&p, at(2, 0, 1)));
    // Poured first, the water washes the dust away.
    let mut order = vec![at(3, 0, 1), at(1, 0, 1)];
    order.extend(by_layer(&v).into_iter().filter(|q| *q != at(3, 0, 1) && *q != at(1, 0, 1)));
    let r = rehearse(data(), &v, &order, &Options::default()).unwrap();
    assert!(r.troubles.iter().any(|t| t.at == at(3, 0, 1) && t.kind == TroubleKind::Broke), "{}", r.text());
}

/// Lava between signs, as mob killers have it: the signs are clicked, sneaking.
#[test]
fn lava_is_poured_between_signs() {
    let v = design(&[
        ((1, 0, 0), "oak_wall_sign[facing=south]"),
        ((1, 1, 0), "lava"),
        ((1, 0, 1), "oak_sign"),
        ((1, 0, -1), "stone"),
        ((1, 1, -1), "oak_wall_sign[facing=south]"),
        ((1, 1, -2), "stone"),
        ((1, 0, -2), "stone"),
        ((1, 1, 1), "oak_wall_sign[facing=north]"),
        ((1, 1, 2), "stone"),
        ((1, 0, 2), "stone"),
        ((0, 1, 0), "stone"),
        ((0, 0, 0), "stone"),
        ((2, 1, 0), "stone"),
        ((2, 0, 0), "stone"),
        ((0, 2, 0), "stone"),
        ((0, 2, 1), "stone"),
    ]);
    let (p, _) = builds(&v);
    assert!(matches!(p.steps[when(&p, at(1, 1, 0))].act, Act::Pour { .. }));
}

#[test]
fn a_block_high_in_the_air_is_reached() {
    builds(&design(&[((0, 0, 0), "stone"), ((0, 30, 0), "glass"), ((1, 30, 0), "glass")]));
}

#[test]
fn a_block_in_the_air_gets_one_to_click_against() {
    let v = design(&[((0, 0, 0), "stone"), ((0, 3, 0), "glass"), ((3, 2, 0), "observer[facing=up]")]);
    let (p, _) = builds(&v);
    let (put, taken): (Vec<_>, Vec<_>) = p.steps.iter().filter(|s| s.helper).partition(|s| s.act != Act::Remove);
    assert!(!put.is_empty());
    assert_eq!(put.len(), taken.len());
}

/// An observer that watches the sky is put looking up, which on the ground takes a hole to stand in.
#[test]
fn an_observer_facing_up_is_put_from_below() {
    let v = design(&[((0, 0, 0), "observer[facing=up]"), ((2, 0, 0), "stone")]);
    let (p, _) = builds(&v);
    let hand = p.steps[when(&p, at(0, 0, 0))].hand.unwrap();
    assert!(hand.pitch < -45.0 && hand.feet[1] < 0.0, "{}", p.text());
    assert!(p.steps.iter().filter(|s| s.at == at(0, -1, 0)).count() == 0, "{}", p.text());
}

/// Rails put beside each other bend to meet; the one that is to run on alone goes in once more.
#[test]
fn a_rail_beside_a_track_is_put_again() {
    let v = design(&[
        ((0, 0, 0), "rail[shape=north_south]"),
        ((1, 0, -1), "rail[shape=north_south]"),
        ((1, 0, 0), "rail[shape=north_south]"),
        ((1, 0, 1), "rail[shape=north_south]"),
    ]);
    builds(&v);
}

/// The way a lone rail runs is the way the person looks; a bend comes of the rails beside it.
#[test]
fn rails_run_as_drawn() {
    let v = design(&[
        ((0, 0, 0), "rail[shape=south_east]"),
        ((1, 0, 0), "rail[shape=east_west]"),
        ((0, 0, 1), "rail[shape=north_south]"),
        ((4, 0, 0), "rail[shape=north_south]"),
        ((4, 0, 3), "powered_rail[shape=east_west]"),
        ((6, 0, 3), "rail[shape=ascending_east]"),
        ((7, 0, 3), "stone"),
        ((7, 1, 3), "rail[shape=east_west]"),
    ]);
    builds(&v);
}

#[test]
fn what_is_walled_in_goes_in_before_the_walls() {
    let mut blocks = vec![((2, 1, 2), "repeater[facing=north,delay=4]")];
    for p in Area::new(at(1, 0, 1), at(3, 2, 3)).iter().filter(|p| *p != at(2, 1, 2)) {
        blocks.push(((p.x, p.y, p.z), "stone"));
    }
    let (p, _) = builds(&design(&blocks));
    assert!(when(&p, at(2, 1, 2)) < when(&p, at(2, 2, 2)));
}

#[test]
fn an_extended_piston_is_built_with_its_head_out() {
    let v = design(&[
        ((0, 0, 0), "redstone_block"),
        ((1, 0, 0), "sticky_piston[facing=east,extended=true]"),
        ((2, 0, 0), "piston_head[facing=east,type=sticky]"),
        ((3, 0, 0), "slime_block"),
        ((3, 1, 0), "stone"),
    ]);
    let (p, r) = builds(&v);
    assert!(p.steps.iter().all(|s| s.at != at(2, 0, 0)), "{}", p.text());
    assert_eq!(r.stale, 0);
}

#[test]
fn a_filter_is_filled_after_it_is_built() {
    let mut v = design(&[
        ((0, 0, 0), "hopper[facing=east]"),
        ((1, 0, 0), "chest[facing=north]"),
        ((0, 1, 0), "hopper[facing=down]"),
        ((0, 0, 1), "comparator[facing=north]"),
        ((0, 0, 2), "stone"),
        ((0, 0, 3), "redstone_wall_torch[facing=south]"),
        ((0, 1, 4), "stone"),
        ((0, 1, 3), "redstone_lamp"),
    ]);
    let items = |list: &[(i8, &str, i32)]| {
        let one = |&(slot, id, count): &(i8, &str, i32)| {
            Nbt::Compound(
                [
                    ("Slot".to_string(), Nbt::Byte(slot)),
                    ("id".into(), Nbt::String(format!("minecraft:{id}"))),
                    ("count".into(), Nbt::Int(count)),
                ]
                .into(),
            )
        };
        Nbt::Compound(
            [
                ("id".to_string(), Nbt::String("minecraft:hopper".into())),
                ("Items".into(), Nbt::List(list.iter().map(one).collect())),
            ]
            .into(),
        )
    };
    v.block_entities.insert(at(1, 0, 0), items(&[(0, "gold_ingot", 3), (4, "stick", 1)]));
    let (p, _) = builds(&v);
    let fill = &p.steps[when(&p, at(1, 0, 0))];
    let Act::Fill { items } = &fill.act else { panic!("{}", p.text()) };
    assert_eq!(items.iter().map(|i| i.0).collect::<Vec<_>>(), [0, 4]);
}

/// A piston powered from above its head stands still when pasted, and moves at the next update.
#[test]
fn a_paste_hides_what_an_update_would_set_off() {
    let v = design(&[
        ((0, 0, 0), "piston[facing=east]"),
        ((0, 1, 0), "glass"),
        ((0, 2, 0), "glass"),
        ((1, 1, 0), "redstone_block"),
        ((0, 0, 2), "stone"),
    ]);
    let r = paste(data(), &v, &Options::default()).unwrap();
    let t = r.troubles.iter().find(|t| t.at == at(0, 0, 0)).unwrap_or_else(|| panic!("{}", r.text()));
    assert!(t.what.starts_with("stays only until a neighbour changes"), "{}", t.what);
    // A design that is at rest tells nothing.
    let calm = design(&[((0, 0, 0), "redstone_block"), ((1, 0, 0), "redstone_lamp[lit=true]")]);
    let r = paste(data(), &calm, &Options::default()).unwrap();
    assert!(r.is_same(), "{}", r.text());
}

#[test]
fn a_clock_is_built_though_it_never_rests() {
    let v = design(&[((0, 0, 0), "observer[facing=east]"), ((1, 0, 0), "observer[facing=west]"), ((3, 0, 0), "stone")]);
    let opts = Options::default();
    let p = plan(data(), &v, &opts).unwrap();
    assert!(p.is_clean(), "{}", p.text());
    let r = replay(data(), &v, &p.steps, &opts).unwrap();
    assert_eq!(r.restless, 2, "{}", r.text());
    assert!(r.is_same(), "{}", r.text());
}

/// The machines the simulator is checked with against the game.
#[test]
fn the_machines_of_the_corpus_are_built() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    // The random cases (`fuzz-1`, `filled-fuzz-1`) have blocks that nothing holds, or that hold something.
    files.retain(|f| !f.file_stem().unwrap().to_string_lossy().contains("fuzz-"));
    assert!(files.len() >= 8);
    for f in files {
        let case: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let mut sim = Sim::new(data().clone(), Rules::detect(data()));
        let mut area = Area::point(Pos::ZERO);
        let setup = case["setup"].as_array().into_iter().flatten().map(|b| (b, &b[3]));
        let steps = case["steps"].as_array().into_iter().flatten().map(|b| (&b["at"], &b["state"]));
        for (p, s) in setup.chain(steps) {
            let Some(s) = s.as_str() else { continue };
            let c = |i: usize| p[i].as_i64().unwrap() as i32;
            let p = at(c(0), c(1), c(2));
            area = area.union(&Area::point(p));
            sim.set(p, data().id_of(&BlockState::parse(s).unwrap()).unwrap());
        }
        sim.run(100);
        eprintln!("{}", f.display());
        builds(&taken(&sim, area));
    }
}

fn taken(sim: &Sim, area: Area) -> Volume {
    let mut v = Volume::new(area);
    for p in area.iter() {
        v.set(p, data().to_state(sim.get(p)));
    }
    v
}

/// A floor of stone with parts thrown on it, at rest.
fn random_machine(seed: u64, size: i32, layers: i32) -> Volume {
    const PARTS: &[&str] = &[
        "redstone_wire",
        "redstone_wire",
        "redstone_wire",
        "stone",
        "stone",
        "glass",
        "redstone_torch",
        "redstone_lamp",
        "repeater[facing=?]",
        "repeater[facing=?,delay=3]",
        "comparator[facing=?]",
        "comparator[facing=?,mode=subtract]",
        "observer[facing=?]",
        "observer[facing=up]",
        "piston[facing=?]",
        "sticky_piston[facing=?]",
        "sticky_piston[facing=up]",
        "slime_block",
        "redstone_block",
        "target",
        "lever[face=floor,facing=?]",
        "stone_button[face=floor,facing=?]",
        "smooth_stone_slab[type=top]",
        "smooth_stone_slab[type=double]",
        "sand",
        "rail",
        "powered_rail",
        "dropper[facing=?]",
        "hopper[facing=down]",
        "note_block[note=7]",
        "oak_trapdoor[facing=?,half=top]",
        "tnt",
        "chest[facing=?]",
    ];
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 20) as usize % n
    };
    let mut sim = Sim::new(data().clone(), Rules::detect(data()));
    let area = Area::new(Pos::ZERO, at(size - 1, layers + 1, size - 1));
    for p in area.iter().filter(|p| p.y == 0) {
        sim.put(p, data().id_of(&BlockState::parse("stone").unwrap()).unwrap());
    }
    for p in area.iter().filter(|p| p.y > 0 && p.y <= layers) {
        if next(100) < 45 {
            continue;
        }
        let part = PARTS[next(PARTS.len())].replace('?', ["north", "east", "south", "west"][next(4)]);
        sim.place_like_player(p, &StatePattern::parse(&part).unwrap());
        sim.run(2);
    }
    sim.run(200);
    // Pistons at the edge reach out.
    taken(&sim, Area::new(area.min - at(1, 0, 1), area.max + at(1, 1, 1)))
}

fn with_items(v: &mut Volume, p: Pos, snbt: &str) {
    v.block_entities.insert(p, rdk_core::nbt::from_snbt(snbt).unwrap());
}

/// The block put for a moment above an open hopper drops nothing for it to take when it goes.
#[test]
fn a_helper_leaves_nothing_in_a_hopper() {
    let v = design(&[
        ((0, 0, 0), "barrel[facing=up]"),
        ((0, 1, 0), "hopper[facing=down]"),
        ((0, 3, 0), "observer[facing=east]"),
    ]);
    let (p, r) = builds(&v);
    assert!(p.steps.iter().any(|s| s.helper), "{}", p.text());
    assert_eq!(r.outcome.differences().count(), 0);
}

/// A book turns the lectern's state, which a comparator reads.
#[test]
fn a_book_goes_into_its_lectern() {
    let mut v = design(&[
        ((0, 0, 0), "lectern[facing=north,has_book=true]"),
        ((1, 0, 0), "comparator[facing=west,powered=true]"),
        ((2, 0, 0), "redstone_wire[east=side,power=1,west=side]"),
    ]);
    let book = r#"{Book:{id:"minecraft:writable_book",count:1},Page:0}"#;
    with_items(&mut v, at(0, 0, 0), book);
    let (p, _) = builds(&v);
    let put = p.steps.iter().find(|s| matches!(s.act, Act::Fill { .. })).unwrap();
    assert!(put.text().contains("writable_book"), "{}", put.text());
}

/// A composter is a signal strength as often as not.
#[test]
fn a_composter_is_filled_to_its_level() {
    let v = design(&[
        ((0, 0, 0), "composter[level=3]"),
        ((1, 0, 0), "comparator[facing=west,powered=true]"),
        ((2, 0, 0), "redstone_wire[east=side,power=3,west=side]"),
    ]);
    let (p, _) = builds(&v);
    assert!(p.text().contains("until it is at level 3"), "{}", p.text());
    let sets = |o: &Op| matches!(o, Op::Set { state, .. } if state.contains("level=3"));
    assert!(ops(&v, &p.steps, 20).iter().any(sets));
}

/// A cart on a rail holds it down, in the replay too.
#[test]
fn a_cart_is_put_on_its_rail() {
    let mut v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 1, 0), "detector_rail[powered=true,shape=north_south]"),
        ((1, 0, 0), "redstone_lamp[lit=true]"),
        ((1, 1, 0), "redstone_wire[power=15,west=side,east=side]"),
    ]);
    v.entities.push(rdk_core::Entity { id: "minecart".into(), pos: [0.5, 1.0625, 0.5], uuid: None, nbt: None });
    let (p, r) = builds(&v);
    assert!(p.steps.iter().any(|s| matches!(s.act, Act::Entity { .. })));
    // Without the cart the build is not the design, and that is seen.
    let bare: Vec<_> = p.steps.iter().filter(|s| !matches!(s.act, Act::Entity { .. })).cloned().collect();
    let less = replay(data(), &v, &bare, &Options::default()).unwrap();
    assert!(r.is_same() && !less.is_same(), "{}", less.text());
}

/// A piston drawn out with nothing to power it goes back at the first update, and a sticky one takes
/// what is before it along, so no plan of it is clean, and it says why.
/// Two layers of a farm for sugar cane: water between two rows of cane under a roof, walls all
/// around, and pistons in the walls that look inwards.
fn cane_farm() -> Volume {
    let mut blocks: Vec<((i32, i32, i32), &str)> = Vec::new();
    for layer in 0..2 {
        let y = 4 * layer;
        for x in 0..5 {
            for z in 0..5 {
                let wall = x == 0 || x == 4;
                blocks.push(((x, y, z), if wall || z != 2 { "dirt" } else { "water" }));
                if wall || z == 0 || z == 4 {
                    let piston = !wall && z == 0;
                    blocks.push(((x, y + 1, z), "glass"));
                    blocks.push(((x, y + 2, z), if piston { "piston[facing=south]" } else { "glass" }));
                    blocks.push(((x, y + 3, z), "glass"));
                } else if z != 2 {
                    blocks.push(((x, y + 1, z), "sugar_cane"));
                }
            }
        }
    }
    for x in 0..5 {
        for z in 0..5 {
            blocks.push(((x, -1, z), "stone"));
            blocks.push(((x, 8, z), "glass"));
        }
    }
    design(&blocks)
}

/// A mushroom stays in the dark only, and in the dark there is no way to it left.
#[test]
fn what_needs_a_roof_first_goes_in_through_a_gap() {
    let mut blocks = Vec::new();
    for p in Area::new(at(0, 0, 0), at(4, 3, 4)).iter() {
        let inside = (1..4).contains(&p.x) && (1..3).contains(&p.y) && (1..4).contains(&p.z);
        if !inside {
            blocks.push(((p.x, p.y, p.z), "dirt"));
        }
    }
    blocks.push(((2, 1, 2), "red_mushroom"));
    builds(&design(&blocks));
}

/// Bamboo goes in as a sapling, which more bamboo on it makes a stalk.
#[test]
fn bamboo_is_planted() {
    let (p, _) = builds(&design(&[
        ((0, 0, 0), "dirt"),
        ((0, 1, 0), "bamboo[age=1]"),
        ((0, 2, 0), "bamboo[age=1,leaves=small]"),
        ((2, 0, 0), "dirt"),
        ((2, 1, 0), "bamboo"),
    ]));
    assert_eq!(p.items()["minecraft:bamboo"], 3, "{}", p.text());
}

/// Plants are put young, and what hangs in the air is put before the roof keeps the hands out.
#[test]
fn a_farm_that_hangs_in_the_air_is_planted_too() {
    let mut blocks = vec![((0, 0, 2), "stone"), ((6, 0, 2), "stone")];
    for x in 0..7 {
        blocks.extend([((x, -1, 2), "stone"), ((x, 3, 0), "glass"), ((x, 3, 4), "glass")]);
        blocks.extend((0..5).map(|z| ((x, 4, z), "glass")));
        blocks.extend([1, 2, 3].into_iter().flat_map(|y| [((x, y, 0), "glass"), ((x, y, 4), "glass")]));
        if (1..6).contains(&x) {
            blocks.extend([((x, 0, 2), "water"), ((x, 0, 1), "dirt"), ((x, 0, 3), "dirt")]);
            blocks.extend([((x, 1, 1), "sugar_cane[age=7]"), ((x, 1, 3), "sugar_cane[age=3]")]);
        }
    }
    for y in 1..4 {
        blocks.extend((1..4).flat_map(|z| [((0, y, z), "glass"), ((6, y, z), "glass")]));
    }
    builds(&design(&blocks));
}

#[test]
fn a_farm_is_planted_before_it_is_closed() {
    let (p, _) = builds(&cane_farm());
    for y in [0, 4] {
        let water = p.steps.iter().rposition(|s| s.at == at(1, y, 2)).unwrap();
        let cane = when(&p, at(1, y + 1, 1));
        assert!(water < cane, "{}", p.text());
        assert!(cane < when(&p, at(1, y + 4, 1)), "{}", p.text());
    }
}

/// A clock of two hoppers that pass their items back and forth and a block of redstone that two
/// sticky pistons throw over them, as farms are timed with.
fn hopper_clock() -> Volume {
    // Enough for a turn to take a minute and a half.
    let stack = |slot: i32| format!(r#"{{Slot:{slot}b,id:"minecraft:cobblestone",count:64}}"#);
    let items = format!("{{Items:[{}]}}", [0, 1, 2].map(stack).join(","));
    let mut blocks = vec![
        ((0, 0, 0), "stone"),
        ((5, 0, 0), "stone"),
        ((1, 0, 0), "comparator[facing=east,powered=true]"),
        ((2, 0, 0), "hopper[facing=east]"),
        ((3, 0, 0), "hopper[facing=west,enabled=false]"),
        ((4, 0, 0), "comparator[facing=west]"),
        ((0, 1, 0), "redstone_wire[east=side,west=side,power=1]"),
        ((1, 1, 0), "sticky_piston[facing=east,extended=true]"),
        ((2, 1, 0), "piston_head[facing=east,type=sticky]"),
        ((3, 1, 0), "redstone_block"),
        ((4, 1, 0), "sticky_piston[facing=west]"),
        ((5, 1, 0), "redstone_wire[east=side,west=side]"),
    ];
    for x in 0..6 {
        blocks.push(((x, -1, 0), "stone"));
    }
    let mut v = design(&blocks);
    with_items(&mut v, at(2, 0, 0), &items);
    v
}

#[test]
fn a_clock_of_hoppers_is_filled_last_and_may_run() {
    let (p, _) = builds(&hopper_clock());
    let last = p.steps.last().unwrap();
    assert!(matches!(last.act, Act::Fill { .. }), "{}", p.text());
    assert!(last.note.as_ref().is_some_and(|n| n.contains("starts the machine")), "{}", p.text());
}

#[test]
fn what_no_build_can_give_is_told() {
    let v = design(&[
        ((0, 0, 0), "stone"),
        ((0, 1, 0), "sticky_piston[facing=up,extended=true]"),
        ((0, 2, 0), "piston_head[facing=up,type=sticky]"),
        ((0, 3, 0), "stone"),
    ]);
    let p = plan(data(), &v, &Options::default()).unwrap();
    assert!(!p.is_clean());
    assert!(p.text().contains("only until a neighbour changes"), "{}", p.text());
}

#[test]
fn blocks_that_no_step_makes_are_told() {
    for (drawn, said) in
        [("oak_door[facing=west,half=upper]", "other half"), ("bedrock", "survival"), ("end_portal", "end_portal")]
    {
        let v = design(&[((0, 0, 0), "stone"), ((2, 0, 0), drawn)]);
        let p = plan(data(), &v, &Options::default()).unwrap();
        let t = p.troubles.iter().find(|t| t.at == at(2, 0, 0)).unwrap_or_else(|| panic!("{drawn}: {}", p.text()));
        assert!(t.what.contains(said), "{drawn}: {}", t.what);
    }
}

/// A bucket used on a trapdoor or a chest opens it, so the water is there first; kelp and the
/// plants that hang grow from their ends.
#[test]
fn what_sits_in_water_goes_into_water() {
    let mut blocks: Vec<((i32, i32, i32), &str)> = Vec::new();
    for y in 0..3 {
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            if y == 0 || (x, z) != (0, 0) {
                blocks.push(((x, y, z), "stone"));
            }
        }
    }
    let within = |parts: &[(i32, &'static str)]| {
        let mut all = blocks.clone();
        all.extend(parts.iter().map(|&(y, s)| ((0, y, 0), s)));
        design(&all)
    };
    for part in [
        "oak_trapdoor[facing=north,half=bottom,waterlogged=true]",
        "chest[facing=north,waterlogged=true]",
        "smooth_stone_slab[type=bottom,waterlogged=true]",
    ] {
        builds(&within(&[(1, part)]));
    }
    builds(&within(&[(1, "kelp_plant"), (2, "kelp")]));
}

/// The words name the part of the face to click where its middle would not do.
#[test]
fn the_words_tell_the_part_of_a_face_that_matters() {
    let v = design(&[((0, 0, 0), "stone"), ((1, 0, 0), "smooth_stone_slab[type=top]")]);
    let (p, _) = builds(&v);
    let slab = p.steps.iter().find(|s| s.at == at(1, 0, 0) && !s.helper).unwrap();
    assert!(slab.text().contains("click the upper"), "{}", slab.text());
    let v = design(&[((0, 0, 0), "stone"), ((0, 1, 0), "oak_sign[rotation=3]")]);
    let (p, _) = builds(&v);
    let sign = p.steps.iter().find(|s| s.at == at(0, 1, 0)).unwrap();
    assert!(sign.text().contains(", yaw "), "{}", sign.text());
}

/// Whatever a plan calls clean goes without a hitch and gives the machine drawn.
#[test]
fn clean_plans_of_random_machines_hold() {
    let opts = Options::default();
    let (mut clean, mut wrong) = (0, Vec::new());
    let count = std::env::var("RDK_MACHINES").map_or(3, |n| n.parse().unwrap());
    for seed in 1..=count {
        let v = random_machine(seed, 5, 2);
        let start = std::time::Instant::now();
        let p = plan(data(), &v, &opts).unwrap();
        let took = start.elapsed();
        let r = replay(data(), &v, &p.steps, &opts).unwrap();
        eprintln!(
            "== {seed}: {} blocks, {took:?}, {} passes, clean {}, same {}",
            v.count_solid(),
            p.passes,
            p.is_clean(),
            r.is_same()
        );
        let told = p.troubles.iter().map(|t| format!("  PLAN {} {}\n", t.at, t.what)).collect::<String>() + &r.text();
        if !p.is_clean() || !r.is_same() {
            eprintln!("{told}");
        }
        clean += usize::from(p.is_clean() && r.is_same());
        if p.is_clean() && !r.is_same() {
            wrong.push(seed);
        }
    }
    eprintln!("{clean} of {count} clean, wrong: {wrong:?}");
    assert!(wrong.is_empty());
}

/// Plans machines of the sizes `RDK_SIZES` names, such as `14x4,28x5`, for ten minutes at most.
#[test]
#[ignore]
fn how_long_a_big_machine_takes() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(590));
        eprintln!("== not done after 590 seconds");
        std::process::exit(3);
    });
    for size in std::env::var("RDK_SIZES").as_deref().unwrap_or("8x3,14x4").split(',') {
        let (size, layers) = size.split_once('x').expect("a width and layers, as 14x4");
        let v = random_machine(5, size.parse().unwrap(), layers.parse().unwrap());
        eprintln!("-- {} blocks", v.count_solid());
        let start = std::time::Instant::now();
        let p = plan(data(), &v, &Options::default()).unwrap();
        eprintln!(
            "== {} blocks: {:?}, {} passes, {} troubles",
            v.count_solid(),
            start.elapsed(),
            p.passes,
            p.troubles.len()
        );
    }
}

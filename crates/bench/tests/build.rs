//! Building machines by hand in the simulator: orders found, orders gone wrong.

use rdk_bench::build::{Act, Options, Plan, Rehearsal, TroubleKind, by_layer, paste, plan, rehearse, replay};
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
    // The random cases have blocks that nothing holds.
    files.retain(|f| !f.file_stem().unwrap().to_string_lossy().starts_with("fuzz"));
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

#[test]
#[ignore]
fn how_long_a_big_machine_takes() {
    for (size, layers) in [(8, 3), (14, 4)] {
        let v = random_machine(5, size, layers);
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

/// Plans the designs in the folder `RDK_DESIGNS`, those of up to `RDK_MOST` blocks, `RDK_COUNT` of
/// them spread over all, and tells how each went.
#[test]
#[ignore]
fn designs_of_a_folder_are_planned() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "litematic") {
                out.push(p);
            }
        }
    }
    let number = |k: &str, or: usize| std::env::var(k).map_or(or, |n| n.parse().unwrap());
    let (most, count) = (number("RDK_MOST", 300), number("RDK_COUNT", 40));
    let mut files = Vec::new();
    walk(std::path::Path::new(&std::env::var("RDK_DESIGNS").expect("RDK_DESIGNS names a folder")), &mut files);
    files.sort();
    let step = (files.len() / (count * 6)).max(1);
    let (mut tried, mut clean, mut same, mut wrong) = (0, 0, 0, 0);
    for f in files.iter().step_by(step) {
        if tried == count {
            break;
        }
        let Ok(s) = rdk_schematic::read(f) else { continue };
        let v = s.volume;
        if !(10..=most).contains(&v.count_solid()) || v.area.volume() > 200_000 {
            continue;
        }
        let start = std::time::Instant::now();
        // A design from another version may hold blocks this game does not know.
        let Ok(p) = plan(data(), &v, &Options::default()) else { continue };
        let took = start.elapsed();
        let r = replay(data(), &v, &p.steps, &Options::default()).unwrap();
        tried += 1;
        clean += usize::from(p.is_clean());
        same += usize::from(p.is_clean() && r.is_same());
        wrong += usize::from(p.is_clean() && !r.is_same());
        let name = f.file_name().unwrap().to_string_lossy();
        eprintln!("== {name}: {} blocks, {took:?}, clean {}, same {}", v.count_solid(), p.is_clean(), r.is_same());
        for t in p.troubles.iter().take(6) {
            eprintln!("  PLAN {} {}", t.at, t.what);
        }
        if !r.is_same() {
            eprintln!("{}", r.text().lines().take(12).collect::<Vec<_>>().join("\n"));
        }
    }
    eprintln!("{tried} tried, {clean} clean, {same} the same after, {wrong} called clean but not");
}

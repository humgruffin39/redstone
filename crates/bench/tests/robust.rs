//! Machines whose weak points are known, and whether the check finds those and no others.

use anyhow::Result;
use rdk_bench::robust::{Against, Away, Axes, Condition, Late, Options, Outcome, Report, Trial, check, outcomes_in};
use rdk_bench::{Check, Op, Setup, World, at, game_data};
use rdk_core::data::GameData;
use rdk_core::transform::{Mirror, Rotation, Turn};
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_sim::ChunkSystem;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| game_data("josanism").expect("game data")).clone()
}

/// The same game with one more mod.
fn with_mod(id: &str) -> Arc<GameData> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(!d.has_mod(id));
    d.mods.push((id.into(), "1".into()));
    Arc::new(d)
}

/// The same game with the Alternate Current mod.
fn with_alternate_current() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| with_mod("alternate-current")).clone()
}

const LOW: Pos = Pos { x: -2, y: 0, z: -2 };
const HIGH: Pos = Pos { x: 10, y: 4, z: 4 };

fn build(blocks: &[(Pos, &str)]) -> Arc<Volume> {
    let mut v = Volume::new(Area::new(LOW, HIGH));
    for (p, s) in blocks {
        let (state, tag) = s.split_at(s.find('{').unwrap_or(s.len()));
        v.set(*p, BlockState::parse(state).unwrap());
        if !tag.is_empty() {
            v.block_entities.insert(*p, rdk_core::nbt::from_snbt(tag).unwrap());
        }
    }
    Arc::new(v)
}

fn setup() -> Setup {
    Setup::new((LOW.x, LOW.y, LOW.z), (HIGH.x, HIGH.y, HIGH.z))
}

fn set(p: Pos, state: &str) -> Op {
    Op::Set { at: p, state: state.into(), strict: false }
}

fn trial(blocks: &[(Pos, &str)], ops: Vec<Op>) -> Trial {
    Trial::new(setup(), Some(build(blocks)), ops, Vec::new())
}

fn tried(d: &Arc<GameData>, t: &Trial) -> Report {
    check(d, t, &Options::default()).unwrap()
}

fn changes(r: &Report) -> Vec<&str> {
    r.breaks.iter().map(|b| b.change.as_str()).collect()
}

fn show(r: &Report) -> String {
    let one = |b: &rdk_bench::robust::Break| {
        let p = b.example.parting.as_ref().map_or(String::new(), |p| p.to_string());
        format!(
            "{} {:?} {:?} of {}: {} {p} {:?} {:?}",
            b.change, b.systems, b.values, b.tried, b.example.condition, b.example.wrong, b.example.left
        )
    };
    format!(
        "{} of {} failed\n{}\n{:?}",
        r.failed,
        r.tried,
        r.breaks.iter().map(one).collect::<Vec<_>>().join("\n"),
        r.notes
    )
}

/// Dust, repeaters and a torch in a row.
fn line() -> Vec<(Pos, &'static str)> {
    let mut b: Vec<(Pos, &str)> = (0..8).map(|x| (at(x, 0, 0), "stone")).collect();
    b.extend([
        (at(1, 1, 0), "redstone_wire[east=side,west=side]"),
        (at(2, 1, 0), "repeater[facing=west,delay=2]"),
        (at(3, 1, 0), "redstone_wire[east=side,west=side]"),
        (at(4, 1, 0), "repeater[facing=west,delay=1]"),
        (at(5, 1, 0), "stone"),
        (at(6, 1, 0), "redstone_wall_torch[facing=east]"),
        (at(7, 1, 0), "redstone_lamp[lit=true]"),
    ]);
    b
}

#[test]
fn a_plain_line_works_everywhere() {
    let t = trial(
        &line(),
        vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 20 }, set(at(0, 1, 0), "air"), Op::Tick { n: 20 }],
    );
    for d in [data(), with_alternate_current()] {
        let r = tried(&d, &t);
        assert!(r.ok && r.tried == 200 && r.parted == 0, "{}", show(&r));
        assert!(r.ticks == 40 && r.plain.ok);
    }
}

#[test]
fn a_piston_loses_a_tick_to_a_restart_and_nothing_else() {
    let blocks = [(at(0, 0, 0), "piston[facing=east]"), (at(1, 0, 0), "stone")];
    let r = tried(&data(), &trial(&blocks, vec![set(at(0, 0, 1), "redstone_block"), Op::Tick { n: 10 }]));
    assert_eq!(changes(&r), ["restart"], "{}", show(&r));
    let p = r.breaks[0].example.parting.as_ref().unwrap();
    // The blocks it moved are set down in the third tick; after the restart, in the fourth.
    assert!(p.meets_again && p.tick == 3 && p.got.starts_with("moving_piston"), "{p}");
}

/// Two pistons that push into the same gap, each beside a block that one piece of dust powers.
fn rivals() -> Trial {
    let b = [
        (at(1, 1, 0), "piston[facing=east]"),
        (at(3, 1, 0), "piston[facing=west]"),
        (at(1, 1, 1), "stone"),
        (at(3, 1, 1), "stone"),
        (at(2, 0, 1), "stone"),
        (at(2, 1, 1), "redstone_wire[east=side,north=side,south=side,west=side]"),
    ];
    trial(&b, vec![set(at(2, 0, 1), "redstone_block"), Op::Tick { n: 10 }])
}

#[test]
fn dust_that_two_pistons_race_for_depends_on_its_place() {
    // `DefaultRedstoneWireEvaluator` updates around the positions of a `HashSet`, in the order of
    // their hashes, which every offset can change.
    let r = tried(&data(), &rivals());
    let found = changes(&r);
    assert!(["turn", "x", "y", "z"].iter().all(|c| found.contains(c)), "{}", show(&r));
    let x = r.breaks.iter().find(|b| b.change == "x").unwrap();
    assert!(x.values.len() < x.tried, "{}", show(&r));
    let p = x.example.parting.as_ref().unwrap();
    assert!(p.tick == 1 && !p.meets_again && p.at == at(1, 1, 0), "{p}");
    assert_eq!(p.placed, p.at + setup().origin + x.example.condition.shift);

    // Alternate Current goes by direction, so only the way it faces matters.
    let r = tried(&with_alternate_current(), &rivals());
    let found = changes(&r);
    assert!(found.contains(&"turn") && !["x", "y", "z"].iter().any(|c| found.contains(c)), "{}", show(&r));
}

/// Two hoppers under a chest with an odd item.
fn hoppers() -> Trial {
    let blocks = [
        (at(1, 2, 0), "chest[facing=north,type=left]{Items:[{Slot:0b,id:\"minecraft:stone\",count:1}]}"),
        (at(2, 2, 0), "chest[facing=north,type=right]"),
        (at(1, 1, 0), "hopper[facing=down]"),
        (at(2, 1, 0), "hopper[facing=down]"),
        (at(1, 0, 0), "barrel"),
        (at(2, 0, 0), "barrel"),
    ];
    trial(&blocks, vec![Op::Tick { n: 40 }])
}

#[test]
fn hoppers_that_share_a_chest_depend_on_which_was_put_down_first() {
    let r = tried(&data(), &hoppers());
    let found = changes(&r);
    assert!(found.contains(&"turn") && !["x", "seed", "start"].iter().any(|c| found.contains(c)), "{}", show(&r));
    let e = &r.breaks[0].example;
    assert!(
        e.parting.is_none() && e.left == ["1 0 0 holds nothing, not 0: 1 stone", "2 0 0 holds 0: 1 stone, not nothing"]
    );
    assert!(r.notes.iter().any(|n| n.ends_with(": chest")), "{}", show(&r));
}

#[test]
fn a_restart_puts_hoppers_in_the_order_of_their_places() {
    // Until then they tick in the order they were put down; after it, in that of the chunk's
    // table, which the place in the world decides.
    let mut t = hoppers();
    let Some(v) = t.build.as_mut().map(Arc::make_mut) else { unreachable!() };
    v.block_entities.remove(&at(1, 2, 0));
    let give = Op::Insert { at: at(1, 2, 0), item: "stone".into(), count: None, slot: None };
    t.ops = vec![Op::Tick { n: 5 }, give, Op::Tick { n: 40 }];
    let axes = Axes { shifts: (1..16).map(|x| at(x, 0, 0)).collect(), restarts: vec![2], ..Axes::default() };
    let r = check(&data(), &t, &Options { axes: Some(axes), ..Options::default() }).unwrap();
    assert_eq!(changes(&r), ["restart"], "{}", show(&r));
    // With the restart, some places go one way and some the other.
    assert!((2..16).contains(&r.failed), "{}", show(&r));
}

#[test]
fn a_dropper_draws_what_it_throws() {
    let blocks = [
        (
            at(0, 0, 0),
            "dropper[facing=east]{Items:[{Slot:0b,id:\"minecraft:stone\",count:1},{Slot:1b,id:\"minecraft:dirt\",count:1}]}",
        ),
        (at(1, 0, 0), "barrel"),
    ];
    let mut t = trial(&blocks, vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 10 }]);
    let r = tried(&data(), &t);
    assert_eq!(changes(&r), ["seed"], "{}", show(&r));
    // Either will do if that is all that is asked for.
    let holds = |item: &str| Check { at: Some(at(1, 0, 0)), item: Some(item.into()), ..Check::default() };
    t.checks = vec![Check { any: vec![holds("stone"), holds("dirt")], ..Check::default() }];
    t.same = false;
    let r = tried(&data(), &t);
    assert!(r.ok && r.parted > 0, "{}", show(&r));
    // A plain run that fails is told, and nothing else is tried.
    t.checks = vec![holds("gravel")];
    let r = tried(&data(), &t);
    assert!(!r.ok && r.tried == 0 && r.plain.wrong == ["1 0 0 holds 0 gravel; there are 1 dirt"], "{:?}", r.plain);
}

#[test]
fn a_detector_goes_by_the_game_time() {
    let blocks = [(at(0, 0, 0), "daylight_detector"), (at(1, 0, 0), "redstone_lamp")];
    let r = tried(&data(), &trial(&blocks, vec![Op::Tick { n: 30 }]));
    assert_eq!(changes(&r), ["start"], "{}", show(&r));
    // `DaylightDetectorBlock.tickEntity` looks every 20 ticks of game time.
    assert!(!r.breaks[0].values.iter().any(|v| v == "+20" || v == "+40"), "{}", show(&r));
}

#[test]
fn two_signals_in_a_row_must_keep_their_distance() {
    let mut b = line();
    b.extend([(at(3, 0, 1), "stone"), (at(3, 1, 1), "repeater[facing=south,delay=1]")]);
    let ops = vec![
        set(at(0, 1, 0), "redstone_block"),
        Op::Tick { n: 3 },
        set(at(3, 1, 2), "redstone_block"),
        Op::Tick { n: 20 },
    ];
    let r = tried(&data(), &trial(&b, ops));
    assert_eq!(changes(&r), ["late"], "{}", show(&r));
    assert!(r.breaks[0].values.iter().all(|v| v.starts_with("op 2 by ")), "{}", show(&r));
}

#[test]
fn operations_turn_with_the_build() {
    // The same machine built by operations, clicked and asked about in each of the ways.
    let layers = ["sss", "wrl"].map(|r| vec!["...".to_string(), r.to_string()]).to_vec();
    let legend = [
        ('s', "stone"),
        ('w', "lever[face=floor,facing=east]"),
        ('r', "repeater[facing=west,delay=3]"),
        ('l', "observer[facing=up]"),
    ];
    let legend = legend.map(|(c, s)| (c, s.to_string())).into();
    let on = Check { at: Some(at(1, 1, 1)), is: Some("repeater[facing=west,powered=true]".into()), ..Check::default() };
    let ops = vec![
        Op::Build { at: at(0, 0, 0), legend, layers, strict: false },
        Op::Tick { n: 10 },
        Op::Use { at: at(0, 1, 1), face: None, item: None, sneak: false },
        Op::Until { check: on.clone(), max: 6 },
        Op::Fill {
            from: at(3, 0, 0),
            to: at(4, 0, 1),
            state: "oak_stairs[facing=east]".into(),
            only: None,
            strict: true,
        },
        Op::Summon {
            entity: "armor_stand".into(),
            pos: [3.25, 1.0, 0.75],
            nbt: Some("{NoGravity:1b,Rotation:[90f,0f]}".into()),
        },
        Op::Tick { n: 5 },
    ];
    let mut t = Trial::new(setup(), None, ops, vec![on]);
    t.same = true;
    let r = tried(&data(), &t);
    assert!(r.ok && r.tried > 150, "{}", show(&r));
    t.ops.push(Op::Command { cmd: "setblock 1 100 1 stone".into() });
    let turned = Condition { turn: Turn::new(Mirror::X, Rotation::None), ..Condition::default() };
    assert!(outcomes_in(&mut World::sim(data(), 0, Vec::new()), &t, &[turned]).is_err());
}

#[test]
fn what_fails_only_together_is_told_as_such() {
    let axes = Axes {
        turns: vec![Turn::new(Mirror::None, Rotation::Cw90)],
        shifts: vec![at(1, 0, 0)],
        late: vec![Late { op: 0, by: 1 }],
        ..Axes::default()
    };
    let all = axes.conditions(100);
    assert_eq!(all.len(), 7);
    assert_eq!(all[6].to_string(), "turn 90, x +1, late op 0 by +1");
    assert_eq!(axes.conditions(3).len(), 3);
}

/// The same trials on the real game: each condition must come out as it does in the simulator.
/// Tells of each condition as it goes, with the time the game took, and fails at the end. Needs
/// Java, so it runs only when asked for:
/// `cargo test -p rdk-bench --test robust -- --ignored --nocapture`.
#[test]
#[ignore]
fn the_game_agrees_on_what_breaks() {
    use rdk_real::{Instance, Profile, Server, home};
    let profile = Profile::load(&home(), "josanism").expect("profile");
    let inst = Instance::prepare(&home(), &profile, &mut |m| eprintln!("{m}")).expect("instance");
    inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    let mut server = Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server");
    let ends =
        vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 20 }, set(at(0, 1, 0), "air"), Op::Tick { n: 20 }];
    let detector = [(at(0, 0, 0), "daylight_detector"), (at(1, 0, 0), "redstone_lamp")];
    let trials = [
        ("line", trial(&line(), ends)),
        ("rivals", rivals()),
        ("hoppers", hoppers()),
        ("detector", trial(&detector, vec![Op::Tick { n: 30 }])),
    ];
    let (mut agree, mut bad) = (0, Vec::new());
    let started = Instant::now();
    for (name, t) in &trials {
        let mut axes = Axes::usual(t, &Default::default(), 40);
        for (why, n) in axes.keep_for_game() {
            println!("{name}: {n} conditions left out: {why}");
        }
        let (mut real, mut own) = (World::game(&mut server, data()), World::sim(data(), 0, Vec::new()));
        let begun = Instant::now();
        let plain = (Against::plain_run(&mut real, t), Against::plain_run(&mut own, t));
        let (game, sim) = match plain {
            (Ok(g), Ok(s)) => (g, s),
            (g, s) => {
                let why = [g.err(), s.err()].into_iter().flatten().map(|e| format!("{e:#}")).collect::<Vec<_>>();
                println!("DISAGREE {name} as it is: {}", why.join("; "));
                bad.push(format!("{name} as it is"));
                continue;
            }
        };
        let mut tell = |c: &Condition, game: Result<Outcome>, sim: Result<Outcome>, took: Duration| {
            let differ = match (&game, &sim) {
                (Ok(g), Ok(s)) if (&g.parting, &g.wrong, &g.left) == (&s.parting, &s.wrong, &s.left) => None,
                (Ok(g), Ok(s)) => Some(format!("game {g:?} | sim {s:?}")),
                _ => {
                    let one = |r: &Result<Outcome>| r.as_ref().map_or_else(|e| format!("{e:#}"), |_| "fine".into());
                    Some(format!("game {} | sim {}", one(&game), one(&sim)))
                }
            };
            let secs = took.as_secs_f64();
            match differ {
                None => {
                    agree += 1;
                    println!("AGREE {name} {secs:.2}s {c}");
                }
                Some(how) => {
                    println!("DISAGREE {name} {secs:.2}s {c}: {how}");
                    bad.push(format!("{name} with {c}"));
                }
            }
        };
        tell(&Condition::default(), Ok(game.plain()), Ok(sim.plain()), begun.elapsed());
        for c in axes.conditions(80) {
            let begun = Instant::now();
            let g = game.outcome(&mut real, &c);
            let took = begun.elapsed();
            tell(&c, g, sim.outcome(&mut own, &c), took);
        }
    }
    println!("{agree} agree, {} disagree, in {:.0}s", bad.len(), started.elapsed().as_secs_f64());
    assert!(bad.is_empty(), "{} of {} disagree:\n{}", bad.len(), agree + bad.len(), bad.join("\n"));
}

#[test]
fn what_the_game_cannot_try_is_left_out() {
    let t = trial(&line(), vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 20 }]);
    let mut axes = Axes::usual(&t, &Default::default(), 20);
    let out = axes.keep_for_game();
    assert!(out.len() == 3 && out.values().all(|n| *n > 0), "{out:?}");
    let left = axes.conditions(200);
    assert!(left.len() > 100 && left.iter().all(|c| c.beyond_game().is_none()));
}

#[test]
fn what_is_left_alone_goes_on_where_it_was() {
    let r = tried(&data(), &trial(&line(), vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 20 }]));
    assert!(r.ok, "{}", show(&r));
    let away = |after, near| Condition { away: Some(Away { after, ticks: 40, near }), ..Condition::default() };
    let piston = [(at(0, 0, 0), "piston[facing=east]"), (at(1, 0, 0), "stone")];
    let mut t = trial(&piston, vec![set(at(0, 0, 1), "redstone_block"), Op::Tick { n: 3 }]);
    let run = |t: &Trial, c: &[Condition]| outcomes_in(&mut World::sim(data(), 0, Vec::new()), t, c).unwrap();
    // The piston stops halfway while its chunk is gone, and beside the chunk that stays it does
    // not: block entities tick there. Stopped or not, it has moved in the end.
    let all = run(&t, &[away(1, None), away(1, Some((-1, 0)))]);
    assert!(!all[1].ok && all[1].parting.as_ref().is_some_and(|p| p.got.starts_with("moving_piston")), "{all:?}");
    t.ops.push(Op::Tick { n: 10 });
    assert!(run(&t, &[away(1, None), away(1, Some((-1, 0)))]).iter().all(|o| o.ok));
}

const EW: &str = "redstone_wire[east=side,west=side]";
const NS: &str = "redstone_wire[north=side,south=side]";

/// The same with stone under everything.
fn grounded(mut b: Vec<(Pos, &'static str)>) -> Vec<(Pos, &'static str)> {
    let under: Vec<Pos> = b.iter().map(|(p, _)| p.below()).filter(|p| b.iter().all(|(q, _)| q != p)).collect();
    b.extend(under.into_iter().map(|p| (p, "stone")));
    b
}

/// Two pistons beside one source that push into the same block.
fn race() -> Vec<(Pos, &'static str)> {
    vec![(at(1, 1, 0), "piston[facing=south]"), (at(0, 1, 1), "piston[facing=east]")]
}

/// A latch of two torches that both come on in the tick a source between them goes: whichever
/// ticks first keeps the other off.
fn latch() -> Trial {
    let mut b = vec![
        (at(4, 1, 0), "redstone_block"),
        (at(3, 1, 0), "repeater[facing=east,powered=true]"),
        (at(5, 1, 0), "repeater[facing=west,powered=true]"),
        (at(2, 1, 0), "stone"),
        (at(6, 1, 0), "stone"),
        (at(2, 1, 1), "redstone_wall_torch[facing=south,lit=false]"),
        (at(6, 1, -1), "redstone_wall_torch[facing=north,lit=false]"),
        (at(2, 1, 2), "redstone_wire[east=side,north=side]"),
        (at(6, 1, 2), "redstone_wire[west=side,north=side]"),
        (at(6, 1, 1), NS),
        (at(6, 1, -2), "redstone_wire[west=side,south=side]"),
        (at(2, 1, -2), "redstone_wire[east=side,south=side]"),
        (at(2, 1, -1), NS),
    ];
    for x in 3..6 {
        b.extend([(at(x, 1, 2), EW), (at(x, 1, -2), EW)]);
    }
    trial(&grounded(b), vec![set(at(4, 1, 0), "air"), Op::Tick { n: 20 }])
}

/// A signal that must reach a repeater before another signal, two blocks beside it, locks it.
fn halves() -> Trial {
    let mut b = vec![
        (at(0, 1, 1), NS),
        (at(0, 1, 0), "redstone_wire[east=side,south=side]"),
        (at(0, 1, 2), "redstone_wire[east=side,north=side]"),
        (at(8, 1, 0), "repeater[facing=west]"),
        (at(8, 1, 1), "repeater[facing=south]"),
        (at(8, 1, 2), "redstone_wire[west=side,north=side]"),
        (at(9, 1, 0), "redstone_lamp"),
    ];
    for x in 1..8 {
        b.push((at(x, 1, 0), "repeater[facing=west]"));
        b.push((at(x, 1, 2), if x == 4 { "repeater[facing=west,delay=3]" } else { "repeater[facing=west]" }));
    }
    trial(&grounded(b), vec![set(at(-1, 1, 1), "redstone_block"), Op::Tick { n: 40 }])
}

/// The break by `change`, which must be there.
fn by<'a>(r: &'a Report, change: &str) -> &'a rdk_bench::robust::Break {
    r.breaks.iter().find(|b| b.change == change).unwrap_or_else(|| panic!("no break by {change}: {}", show(r)))
}

#[test]
fn pistons_go_in_the_order_they_were_told() {
    // `Level.updateNeighborsAt` goes west, east, down, up, north, south.
    let r = tried(&data(), &trial(&race(), vec![set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 10 }]));
    assert!(by(&r, "turn").lasting > 0, "{}", show(&r));
    // The same after so many actions that each cannot be tried at every other time.
    let mut b = race();
    b.push((at(9, 1, 0), "redstone_lamp"));
    let toggles =
        (0..60).flat_map(|i| [set(at(8, 1, 0), if i % 2 == 0 { "redstone_block" } else { "air" }), Op::Tick { n: 4 }]);
    let ops: Vec<Op> = toggles.chain([set(at(0, 1, 0), "redstone_block"), Op::Tick { n: 10 }]).collect();
    let t = trial(&b, ops);
    let r = tried(&data(), &t);
    assert!(by(&r, "turn").tried == 3 && r.tried <= 200, "{}", show(&r));
}

#[test]
fn a_latch_let_go_on_both_sides_depends_on_which_tick_comes_first() {
    let r = tried(&data(), &latch());
    assert!(by(&r, "turn").lasting > 0 && !changes(&r).contains(&"restart"), "{}", show(&r));
    // The ticks of two chunks are only told apart by the order they were scheduled in, which a
    // restart forgets.
    assert!(by(&r, "x + restart").lasting > 0, "{}", show(&r));
}

#[test]
fn a_machine_half_of_which_stands_still_is_found() {
    let r = tried(&data(), &halves());
    // Nothing but a chunk border between the two signals breaks it.
    assert!(changes(&r).iter().all(|c| c.contains("away")) && by(&r, "z + away").lasting > 0, "{}", show(&r));
}

/// The lever's chunk is marked, the repeater's only has a tick scheduled in it.
#[test]
fn a_repeater_across_a_chunk_border_breaks_only_without_moonrise() {
    let b = grounded(vec![(at(1, 1, 0), "repeater[facing=west,delay=4]"), (at(2, 1, 0), "redstone_lamp")]);
    let lever = |on: bool| format!("lever[face=floor,facing=east,powered={on}]");
    let ops = vec![set(at(0, 1, 0), &lever(false)), Op::Tick { n: 2 }, set(at(0, 1, 0), &lever(true)), Op::Tick { n: 20 }];
    let t = trial(&b, ops);
    let border = -(t.setup.origin.x + 1).rem_euclid(16);
    let away = Some(Away { after: 4, ticks: 40, near: None });
    let c = Condition { shift: Pos::new(border, 0, 0), away, ..Condition::default() };
    let axes = Axes { also: vec![c], ..Axes::default() };
    let r = check(&with_mod("moonrise"), &t, &Options { axes: Some(axes), ..Options::default() }).unwrap();
    assert!((r.failed, r.tried) == (1, 1) && r.breaks[0].systems == [ChunkSystem::Vanilla], "{}", show(&r));
    assert!(r.breaks[0].lasting == 1 && r.system == ChunkSystem::Moonrise, "{}", show(&r));
}

#[test]
fn a_torch_that_burns_out_goes_on_after_a_restart() {
    let b = [
        (at(0, 0, 0), "stone"),
        (at(1, 0, 0), "redstone_wall_torch[facing=east]"),
        (at(1, 1, 0), "stone"),
        (at(0, 1, 0), "redstone_wire"),
    ];
    let r = tried(&data(), &trial(&b, vec![set(at(0, 1, 1), "stone"), Op::Tick { n: 80 }]));
    let why = &by(&r, "restart").example.why;
    assert!(why.iter().any(|w| w.contains("flickered: 1 0 0")), "{why:?}");
}

#[test]
fn a_pulse_of_one_tick_is_found_wanting() {
    let b = [(at(0, 0, 0), "sticky_piston[facing=east]"), (at(1, 0, 0), "stone")];
    let ops = vec![set(at(0, 0, 1), "redstone_block"), Op::Tick { n: 1 }, set(at(0, 0, 1), "air"), Op::Tick { n: 10 }];
    let r = tried(&data(), &trial(&b, ops));
    assert!(by(&r, "late").lasting > 0, "{}", show(&r));
}

#[test]
fn a_piston_told_to_move_by_an_entity_forgets_it_in_a_restart() {
    // Entities tick after block events, so what they set off waits for the next tick.
    let b = [(at(2, 0, 0), "stone"), (at(2, 1, 0), "stone_pressure_plate"), (at(3, 1, 0), "piston[facing=up]")];
    let stand = Op::Summon { entity: "armor_stand".into(), pos: [2.5, 3.0, 0.5], nbt: None };
    let r = tried(&data(), &trial(&b, vec![stand, Op::Tick { n: 30 }]));
    let b = by(&r, "restart");
    assert!(b.lasting > 0 && b.example.why.iter().any(|w| w.contains("block event) at 3 1 0")), "{}", show(&r));
}

#[test]
fn what_happens_once_beside_a_clock_is_not_lost() {
    let b = [(at(0, 0, 0), "piston[facing=east]"), (at(1, 0, 0), "stone"), (at(5, 1, 0), "observer[facing=east]")];
    let ops = vec![
        set(at(6, 1, 0), "observer[facing=west]"),
        Op::Tick { n: 701 },
        set(at(0, 0, 1), "redstone_block"),
        Op::Tick { n: 700 },
    ];
    let r = tried(&data(), &trial(&b, ops));
    // The clock goes on by its own time when the piston is late.
    assert!(changes(&r) == ["restart"], "{}", show(&r));
    let b = by(&r, "restart");
    assert!(b.lasting == 0 && b.example.why.iter().any(|w| w.ends_with("up to 1 ticks later")), "{}", show(&r));
}

#[test]
fn a_clock_may_be_at_another_beat_after_an_unloading() {
    let b = [(at(5, 1, 0), "observer[facing=east]")];
    let r = tried(&data(), &trial(&b, vec![set(at(6, 1, 0), "observer[facing=west]"), Op::Tick { n: 61 }]));
    assert!(r.ok && r.notes.iter().any(|n| n.starts_with("2 blocks and 0 containers never rest")), "{}", show(&r));
    // Items that go round between hoppers.
    let b = [
        (at(1, 1, 0), "hopper[facing=east]{Items:[{Slot:0b,id:\"minecraft:stone\",count:3}]}"),
        (at(2, 1, 0), "hopper[facing=west]"),
    ];
    let t = trial(&b, vec![Op::Tick { n: 100 }]);
    let away = |after| Condition { away: Some(Away { after, ticks: 40, near: None }), ..Condition::default() };
    let axes = Axes { also: (0..60).step_by(7).map(away).collect(), ..Axes::default() };
    let r = check(&data(), &t, &Options { axes: Some(axes), ..Options::default() }).unwrap();
    assert!(r.ok && r.tried == 9, "{}", show(&r));
}

#[test]
fn draws_are_not_blamed_on_the_way_a_machine_faces_alone() {
    let items =
        "dropper[facing=up]{Items:[{Slot:0b,id:\"minecraft:stone\",count:1},{Slot:1b,id:\"minecraft:dirt\",count:1}]}";
    let b = [(at(1, 0, 0), items), (at(3, 0, 0), items), (at(1, 1, 0), "barrel"), (at(3, 1, 0), "barrel")];
    let r = tried(&data(), &trial(&b, vec![set(at(2, 0, 0), "redstone_block"), Op::Tick { n: 10 }]));
    assert!(changes(&r).contains(&"turn") && changes(&r).contains(&"seed"), "{}", show(&r));
    assert!(r.notes.iter().any(|n| n.starts_with("random numbers decide something here")), "{}", show(&r));
}

#[test]
fn the_places_tried_meet_the_usual_orders_of_dust() {
    // `BlockPos.hashCode`, spread by `HashMap.hash`, in a table of 16: the order the
    // `HashSet` of `DefaultRedstoneWireEvaluator` lists the dust and the blocks around it in.
    let order = |p: Pos| {
        let around = [(0, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
        let bin = |(x, y, z): (i32, i32, i32)| {
            let q = p + Pos::new(x, y, z);
            let h = (q.y + q.z * 31) * 31 + q.x;
            (h ^ ((h as u32) >> 16) as i32) & 15
        };
        let mut list: Vec<usize> = (0..7).collect();
        list.sort_by_key(|i| bin(around[*i]));
        list
    };
    let t = trial(&line(), Vec::new());
    let shifts = Axes::usual(&t, &Default::default(), 0).shifts;
    let met: std::collections::HashSet<_> = shifts.iter().map(|s| order(at(3, 101, 0) + *s)).collect();
    let (mut known, mut all) = (0, 0);
    for x in (-30_000..30_000).step_by(997) {
        for z in (-30_000..30_000).step_by(991) {
            all += 1;
            known += met.contains(&order(at(x, 64 + (x ^ z) % 60, z))) as i32;
        }
    }
    assert!(known * 100 > all * 90, "{known} of {all}");
}

#[test]
fn what_waits_to_run_cannot_be_copied() {
    let mut w = World::sim(data(), 0, Vec::new());
    w.reset(&setup()).unwrap();
    w.put(&[(at(0, 0, 0), "piston[facing=east]", "")]).unwrap();
    assert!(Trial::of(&mut w, setup(), Vec::new(), Vec::new()).is_ok());
    // The block event waits for the next tick.
    w.set(at(0, 0, 1), "redstone_block").unwrap();
    assert!(Trial::of(&mut w, setup(), Vec::new(), Vec::new()).is_err());
    w.tick(10).unwrap();
    assert!(Trial::of(&mut w, setup(), Vec::new(), Vec::new()).is_ok());
}

/// Command blocks in the Nether and the End that set one block each tick: the last to tick wins,
/// and which that is the game's code does not fix.
#[test]
fn a_machine_that_needs_the_order_of_the_dimensions_is_found_out() {
    use rdk_sim::Dimension::{Overworld, TheEnd, TheNether};
    let writes = |block: &str| {
        let cmd = format!("execute in overworld run setblock 0 101 0 {block}");
        set(at(0, 1, 0), &format!("repeating_command_block{{auto:1b,Command:\"{cmd}\"}}"))
    };
    let ops = |end: &str| {
        vec![
            Op::Enter(TheNether),
            writes("stone"),
            Op::Enter(TheEnd),
            writes(end),
            Op::Enter(Overworld),
            Op::Tick { n: 10 },
        ]
    };
    let one = |end: &str| {
        let setup = Setup { levels: true, ..setup() };
        tried(&data(), &Trial::new(setup, None, ops(end), Vec::new()))
    };
    let r = one("glass");
    assert!(r.plain.ok);
    assert!(changes(&r).contains(&"levels"), "{:?}", changes(&r));
    assert!(!changes(&one("stone")).contains(&"levels"));
}

/// The chunks forced in each dimension load there alone.
#[test]
fn chunks_are_forced_by_dimension() {
    use rdk_sim::Dimension::{Overworld, TheEnd, TheNether};
    use rdk_sim::{ChunkRules, FullStatus};
    let setup = Setup {
        levels: true,
        chunks: Some(ChunkRules { forced: vec![(0, 0)], ..ChunkRules::default() }),
        forced_elsewhere: vec![(TheNether, vec![(9, 9)])],
        ..setup()
    };
    let mut w = World::sim(data(), 1, Vec::new());
    w.reset(&setup).unwrap();
    w.tick(2).unwrap();
    let mut running = Vec::new();
    for d in [Overworld, TheNether, TheEnd] {
        w.enter(d).unwrap();
        let sim = w.simulator().unwrap();
        running.push([(0, 0), (9, 9)].map(|(x, z)| sim.chunk_status(x, z) == FullStatus::EntityTicking));
    }
    assert_eq!(running, [[true, false], [false, true], [false, false]]);
}

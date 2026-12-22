//! Machines whose weak points are known, and whether the check finds those and no others.

use rdk_bench::robust::{Away, Axes, Condition, Late, Options, Report, Trial, check, outcomes_in};
use rdk_bench::{Check, Op, Setup, World, at, game_data};
use rdk_core::data::GameData;
use rdk_core::transform::{Mirror, Rotation, Turn};
use rdk_core::{Area, BlockState, Pos, Volume};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| game_data("josanism").expect("game data")).clone()
}

/// The same game with the Alternate Current mod.
fn with_alternate_current() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(!d.has_mod("alternate-current"));
        d.mods.push(("alternate-current".into(), "1".into()));
        Arc::new(d)
    })
    .clone()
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
            "{} {:?} of {}: {} {p} {:?} {:?}",
            b.change, b.values, b.tried, b.example.condition, b.example.wrong, b.example.left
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
    assert!(!r.ok && r.tried == 0 && r.plain.wrong == ["1 0 0 holds 0 gravel"], "{:?}", r.plain);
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
/// Needs Java, so it runs only when asked for: `cargo test -p rdk-bench --test robust -- --ignored`.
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
    let mut bad = Vec::new();
    for (name, t) in &trials {
        // Neither side shares its random numbers, and the game cannot be restarted halfway.
        let mut axes = Axes::usual(t, &Default::default(), 0);
        (axes.seeds, axes.restarts) = (Vec::new(), Vec::new());
        let conditions = axes.conditions(80);
        let game = outcomes_in(&mut World::game(&mut server, data()), t, &conditions).expect("game");
        let sim = outcomes_in(&mut World::sim(data(), 0, Vec::new()), t, &conditions).expect("sim");
        for (g, s) in game.iter().zip(&sim) {
            if (&g.parting, &g.wrong, &g.left) != (&s.parting, &s.wrong, &s.left) {
                bad.push(format!("{name} with {}:\n  game {g:?}\n  sim  {s:?}", g.condition));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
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

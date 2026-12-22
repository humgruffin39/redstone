//! Builds the machines by their plans in the real game and compares each change with the simulator.
//! Needs Java, so ignored by default:
//!
//! `cargo test -p rdk-bench --test live_build -- --ignored --nocapture --test-threads=1`

use rdk_bench::build::{Options, ops, plan};
use rdk_bench::diff::diff;
use rdk_bench::{Op, Setup, World, compare, game_data};
use rdk_core::{Area, BlockState, Pos, Volume};
use rdk_real::{Instance, Profile, Server, home};
use rdk_schematic::compare as schematic;

const PROFILE: &str = "josanism";

type Blocks = &'static [((i32, i32, i32), &'static str)];

/// An observer that throws a block once its wire changes, and TNT that a lever keeps unlit.
const MACHINES: &[Blocks] = &[
    &[
        ((0, 1, 0), "stone"),
        ((0, 1, 1), "stone"),
        ((0, 1, 2), "stone"),
        ((1, 1, 2), "stone"),
        ((0, 2, 0), "redstone_wire"),
        ((0, 2, 1), "observer[facing=north]"),
        ((0, 2, 2), "piston[facing=east]"),
        ((1, 2, 2), "glass"),
    ],
    &[
        ((0, 1, 0), "stone"),
        ((0, 2, 0), "lever[face=floor,facing=north,powered=true]"),
        ((1, 1, 0), "redstone_wall_torch[facing=east,lit=false]"),
        ((2, 1, 0), "redstone_wire[west=side,east=side]"),
        ((3, 1, 0), "tnt"),
    ],
];

#[test]
#[ignore]
fn plans_go_the_same_in_the_game() {
    let home = home();
    let profile = Profile::load(&home, PROFILE).expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    let mut server = Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server");
    let data = game_data(PROFILE).expect("game data");
    let mut wrong = Vec::new();
    for (n, blocks) in MACHINES.iter().enumerate() {
        let all = blocks.iter().map(|&((x, y, z), _)| Area::point(Pos::new(x, y, z)));
        let mut design = Volume::new(all.reduce(|a, b| a.union(&b)).unwrap());
        for &((x, y, z), s) in *blocks {
            let id = data.id_of(&BlockState::parse(s).unwrap()).unwrap();
            design.set(Pos::new(x, y, z), data.to_state(id));
        }
        let p = plan(&data, &design, &Options::default()).expect("plan");
        assert!(p.is_clean(), "{}", p.text());
        let mut todo = vec![Op::Fill {
            from: Pos::new(-2, 0, -2),
            to: Pos::new(6, 0, 6),
            state: "stone".into(),
            only: None,
            strict: false,
        }];
        todo.extend(ops(&design, &p.steps, 20));
        let run = |w: &mut World| {
            w.reset(&Setup::new((-3, 0, -3), (7, 6, 7))).expect("reset");
            for op in &todo {
                let done = w.run(op).expect("operation");
                assert!(!done.failed, "{op:?}: {:?}", done.said);
            }
            let end = diff(w, &design, None, &schematic::Options::in_world()).expect("the build");
            (w.changes().expect("changes"), end)
        };
        let mut game = World::game(&mut server, data.clone());
        let (real, end) = run(&mut game);
        let starts = game.starts.clone();
        let (simulated, _) = run(&mut World::sim(data.clone(), 0, starts));
        eprintln!("machine {n}: {} changes; {}", real.len(), end.text(9));
        if !end.is_same() {
            wrong.push(format!("machine {n} is not as designed: {}", end.text(9)));
        }
        if let Some(m) = compare(&real, &simulated) {
            wrong.push(format!("machine {n}: {m:?}"));
        }
    }
    server.stop();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

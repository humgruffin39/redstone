//! Times designs on a real server. Slow and need Java, so they run only when asked:
//! `cargo test --release -p rdk-real --test timing -- --ignored --nocapture --test-threads=1`.
//! Nothing else should run on the machine meanwhile; each test prints what speaks against its times.

use rdk_core::{Area, Pos};
use rdk_real::timing::{Plan, Rig, Standing, Timing, measure};
use rdk_real::{Instance, Profile, Server, home};
use serde_json::{Value, json};

const SIDE: i32 = 16;

fn server() -> Server {
    let home = home();
    let profile = Profile::load(&home, "josanism").expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server")
}

/// What stands at `x` of each row: a block and its tag.
type Row = fn(i32) -> Option<(&'static str, Option<Value>)>;

/// Times one layer of 16 by 16 blocks at y=100, every row along x as `row` says.
fn time(server: &mut Server, name: &str, row: Row) -> Timing {
    let area = Area::new(Pos::new(0, 99, 0), Pos::new(SIDE - 1, 104, SIDE - 1));
    let corners = json!([[area.min.x, area.min.y, area.min.z], [area.max.x, area.max.y, area.max.z]]);
    server.call("clear", json!({ "area": corners })).unwrap();
    let mut blocks = Vec::new();
    for z in 0..SIDE {
        for (x, (block, tag)) in (0..SIDE).filter_map(|x| Some((x, row(x)?))) {
            let mut b = vec![json!(x), json!(100), json!(z), json!(block)];
            b.extend(tag);
            blocks.push(Value::Array(b));
        }
    }
    server.call("set", json!({ "blocks": blocks, "update": false })).unwrap();
    let mut rig = Standing::new(server, area).unwrap();
    let t = measure(server, &mut rig, &Plan::new(area)).unwrap();
    if !t.doubts.is_empty() {
        eprintln!("== {name}: DOUBTFUL, run it again when the machine is idle: {:?}", t.doubts);
    }
    let short = Timing { singles: t.singles.iter().take(5).cloned().collect(), ..t.clone() };
    eprintln!("== {name}\n{}", serde_json::to_string_pretty(&short).unwrap());
    t
}

/// A hopper's tag with one stone in it, as the bench protocol carries it.
fn one_stone() -> Value {
    use base64::Engine;
    let tag = rdk_core::nbt::from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1}]}"#).unwrap();
    json!(base64::engine::general_purpose::STANDARD.encode(fastnbt::to_bytes(&tag).unwrap()))
}

/// The hooks fit the game with its mods, the parts add up to the whole, nothing has no single times
/// in its box, and 128 pairs of hoppers passing an item to and fro cost block entity time.
#[test]
#[ignore]
fn times_hoppers() {
    let mut server = server();
    // A design is put back as it stood before each round, with what its containers hold.
    let area = Area::new(Pos::new(0, 99, 0), Pos::new(1, 101, 1));
    server
        .call("set", json!({ "blocks": [[0, 100, 0, "hopper[facing=down]", one_stone()]], "update": false }))
        .unwrap();
    let mut rig = Standing::new(&mut server, area).unwrap();
    let stands = |server: &mut Server| server.call("get", json!({ "area": [[0, 100, 0], [0, 100, 0]] })).unwrap();
    let before = stands(&mut server);
    rig.ready(&mut server, false).unwrap();
    assert_ne!(stands(&mut server), before);
    rig.ready(&mut server, true).unwrap();
    assert_eq!(stands(&mut server), before);

    let nothing = time(&mut server, "nothing", |_| None);
    assert!(!nothing.notes.iter().any(|n| n.contains("did not fit")), "{:?}", nothing.notes);
    assert!(nothing.singles.iter().all(|s| s.pos.is_none()), "{:?}", nothing.singles);
    let split: f64 = nothing.parts.values().map(|c| c.design.median).sum();
    let ratio = split / nothing.whole.design.median;
    assert!((0.5..2.0).contains(&ratio), "the parts come to {split} of {:?}", nothing.whole.design);

    let clocks = time(&mut server, "hopper clocks", |x| {
        Some(if x % 2 == 0 {
            ("hopper[facing=east,enabled=true]", Some(one_stone()))
        } else {
            ("hopper[facing=west,enabled=true]", None)
        })
    });
    let idle = time(&mut server, "idle hoppers", |_| Some(("hopper[facing=down,enabled=true]", None)));
    for t in [&clocks, &idle] {
        eprintln!("whole {:?}, block entities {:?}", t.whole.added, t.parts["block_entities"].added);
    }
    assert!(clocks.singles.iter().any(|s| s.kind == "block_entity" && s.what == "hopper" && s.pos.is_some()));
    let added = clocks.parts["block_entities"];
    assert!(added.clear && added.added.median > 0.0, "{added:?}");
    // Nothing adds nothing: what it is said to add is the least that can be told at all.
    let least = nothing.whole.added;
    eprintln!("nothing adds {:.0} ns, {:.0} to {:.0}", least.median, least.low, least.high);
    assert!(clocks.whole.added.median > 3.0 * least.median.abs(), "{least:?} of {:?}", clocks.whole.added);
}

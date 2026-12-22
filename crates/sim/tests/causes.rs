//! What led to a change, against what the game's own code sends and in which order.

use rdk_core::data::{GameData, StateId};
use rdk_core::{Area, BlockState, Dir, Pos};
use rdk_sim::{ChunkRules, Dimension, Levels, Restart, Rules, Sim, Start, Step, Via, Wires, describe};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new(wires: Wires) -> T {
        let mut rules = Rules::detect(&data());
        rules.wires = wires;
        T::with(rules)
    }

    fn with(rules: Rules) -> T {
        let data = data();
        let mut sim = Sim::new(data, rules);
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..24 {
            for z in -3..4 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn use_at(&mut self, at: (i32, i32, i32)) {
        assert!(self.sim.use_block(Pos::new(at.0, at.1, at.2), Dir::North));
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }
}

type At = (i32, i32, i32);

fn traced(wires: Wires) -> T {
    let mut t = T::new(wires);
    ready(&mut t);
    t
}

fn ready(t: &mut T) {
    t.sim.trace_causes(true);
    t.sim.watch(vec![Area::new(Pos::new(-20, 0, -20), Pos::new(20, 12, 20))]);
}

fn why(t: &T, at: At) -> Vec<Step> {
    let chain = t.sim.why_changed(Pos::new(at.0, at.1, at.2), None).expect("a recorded change");
    eprintln!("{}", describe(&chain));
    chain
}

/// The changed blocks from the last back to the first.
fn places(chain: &[Step]) -> Vec<At> {
    chain.iter().filter(|s| s.what.contains(" -> ")).map(|s| (s.pos.x, s.pos.y, s.pos.z)).collect()
}

/// A lever, four wires in a row and a lamp on the last one's way.
fn line(t: &mut T) {
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    for x in 1..=4 {
        t.place((x, 1, 0), "redstone_wire");
    }
    t.put((5, 1, 0), "redstone_lamp");
    t.use_at((0, 1, 0));
    assert_eq!(t.prop((5, 1, 0), "lit"), "true");
}

/// `DefaultRedstoneWireEvaluator.updatePowerStrength` sets a wire and then tells what is around
/// it, so each wire is what the next one hears from.
#[test]
fn a_lamp_goes_back_through_every_plain_wire() {
    let mut t = traced(Wires::Vanilla);
    line(&mut t);
    let chain = why(&t, (5, 1, 0));
    assert_eq!(places(&chain), [(5, 1, 0), (4, 1, 0), (3, 1, 0), (2, 1, 0), (1, 1, 0), (0, 1, 0)]);
    assert!(chain[..5].iter().all(|s| s.via == Via::Neighbor), "{chain:?}");
    assert_eq!(chain[5].start, Some(Start::Outside));
}

/// `ExperimentalRedstoneWireEvaluator.causeNeighborUpdates` sets every wire first and then lets
/// each tell its neighbours; the wires themselves all change on the lever's update.
#[test]
fn a_lamp_goes_back_to_the_wire_that_told_it_in_the_experiment() {
    let mut t = T::with(Rules { redstone_experiments: true, ..T::new(Wires::Vanilla).sim.rules().clone() });
    ready(&mut t);
    line(&mut t);
    assert_eq!(places(&why(&t, (5, 1, 0))), [(5, 1, 0), (4, 1, 0), (0, 1, 0)]);
}

/// `WireHandler.powerNetwork` sets a wire, queues its neighbours, and tells each later on behalf
/// of that wire (`Node.neighborWire`).
#[test]
fn a_lamp_goes_back_to_the_wire_that_told_it_in_alternate_current() {
    let mut t = traced(Wires::AlternateCurrent);
    line(&mut t);
    assert_eq!(places(&why(&t, (5, 1, 0))), [(5, 1, 0), (4, 1, 0), (0, 1, 0)]);
}

/// Blocks that change and then tell what is around them or around the block they power through.
#[test]
fn what_a_block_tells_after_it_changed_goes_back_to_it() {
    let press = |t: &mut T| t.use_at((0, 2, 0));
    // `ButtonBlock.press`, `LeverBlock.pull`: through the block below, two away from the lamp.
    for what in ["stone_button[face=floor]", "lever[face=floor,facing=east]"] {
        let mut t = traced(Wires::Vanilla);
        t.put((0, 1, 0), "stone");
        t.place((0, 2, 0), what);
        t.put((1, 1, 0), "redstone_lamp");
        press(&mut t);
        let chain = why(&t, (1, 1, 0));
        assert_eq!(places(&chain), [(1, 1, 0), (0, 2, 0)], "{what}");
        assert_eq!(chain[0].via, Via::Neighbor, "{what}");
    }
    // `ObserverBlock.tick`, then `updateNeighborsInFront`: straight on and through a block.
    let mut t = traced(Wires::Vanilla);
    t.put((0, 1, 0), "observer[facing=west]");
    t.put((1, 1, 0), "stone");
    t.put((2, 1, 0), "redstone_lamp");
    t.place((-1, 1, 0), "stone");
    t.sim.run(3);
    let chain = why(&t, (2, 1, 0));
    assert_eq!(places(&chain), [(2, 1, 0), (0, 1, 0), (-1, 1, 0)]);
    assert_eq!(chain[2].what, "scheduled tick of observer");
    assert_eq!(chain[2].after, Some(Via::Shape));
    // `DiodeBlock.tick` of a repeater, told from `onPlace`-like updates while it is set.
    let mut t = traced(Wires::Vanilla);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "repeater[facing=west]");
    t.put((2, 1, 0), "stone");
    t.put((3, 1, 0), "redstone_lamp");
    t.use_at((0, 1, 0));
    t.sim.run(3);
    assert_eq!(places(&why(&t, (3, 1, 0))), [(3, 1, 0), (1, 1, 0), (0, 1, 0)]);
    // `ComparatorBlock.refreshOutputState` sets itself with flag 2 and tells the front after.
    let mut t = traced(Wires::Vanilla);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "comparator[facing=west]");
    t.put((2, 1, 0), "stone");
    t.put((3, 1, 0), "redstone_lamp");
    t.use_at((0, 1, 0));
    t.sim.run(4);
    assert_eq!(places(&why(&t, (3, 1, 0))), [(3, 1, 0), (1, 1, 0), (0, 1, 0)]);
    // `PoweredRailBlock.updateState`: the rail along the line hears from the one before it.
    let mut t = traced(Wires::Vanilla);
    for x in 0..4 {
        t.place((x, 1, 0), "powered_rail[shape=east_west]");
    }
    t.place((0, 1, 1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, 1));
    assert_eq!(t.prop((3, 1, 0), "powered"), "true");
    assert_eq!(places(&why(&t, (3, 1, 0))), [(3, 1, 0), (2, 1, 0), (1, 1, 0), (0, 1, 0), (0, 1, 1)]);
}

/// `PistonBaseBlock.moveBlocks` sets every block and then tells what is around each.
#[test]
fn a_piston_s_updates_go_back_to_the_block_that_left() {
    let mut t = traced(Wires::Vanilla);
    t.place((0, 1, 0), "piston[facing=east]");
    t.put((1, 1, 0), "redstone_block");
    t.put((1, 1, 1), "redstone_lamp[lit=true]");
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(8);
    assert_eq!(t.prop((1, 1, 1), "lit"), "false");
    let chain = why(&t, (1, 1, 1));
    // The lamp's tick was scheduled on the update around the place the redstone block left.
    let from = chain.iter().position(|s| s.what == "scheduled tick of redstone_lamp").expect("the lamp waits");
    assert_eq!(chain[from].after, Some(Via::Neighbor));
    assert_eq!(chain[from + 1].pos, Pos::new(1, 1, 0), "{chain:?}");
    assert!(chain[from + 1].what.starts_with("redstone_block") || chain[from + 1].what.contains("moving_piston"));
}

/// The reasons a chain has no more steps are told apart.
#[test]
fn the_start_of_a_chain_tells_why_it_is_one() {
    let last = |t: &T, at: At| why(t, at).last().unwrap().clone();
    // Waiting before causes were recorded.
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "repeater[facing=west,delay=4]");
    t.use_at((0, 1, 0));
    ready(&mut t);
    t.sim.run(9);
    let s = last(&t, (1, 1, 0));
    assert_eq!((s.via, s.start), (Via::Scheduled, Some(Start::Before)));
    // A step let go of.
    t.use_at((0, 1, 0));
    t.sim.forget_causes(0);
    t.sim.run(9);
    assert_eq!(last(&t, (1, 1, 0)).start, Some(Start::Forgotten));
    // A player, told by who acts through the simulator.
    t.sim.begin_action(Some((Pos::new(0, 1, 0), "clicks")));
    t.use_at((0, 1, 0));
    t.sim.end_action();
    let s = last(&t, (0, 1, 0));
    assert_eq!((s.via, s.what.as_str(), s.start), (Via::Player, "a player clicks", None));
    // A function that runs every tick, and commands.
    t.sim.add_function("test:mark", "setblock 5 5 5 gold_block").unwrap();
    t.sim.add_function_tag("minecraft:tick", &["test:mark"]);
    t.sim.run(1);
    let s = last(&t, (5, 5, 5));
    assert_eq!((s.via, s.what.as_str(), s.phase), (Via::Command, "function test:mark", rdk_sim::Phase::Tick));
    // A chain cut by the depth asked for says that there is more.
    let id = t.sim.take_changes().iter().rfind(|c| c.pos == Pos::new(5, 5, 5)).unwrap().cause.unwrap();
    assert!(describe(&t.sim.why_upto(id, 1)).contains("goes further back"));
}

/// Commands stand between a command block and what they change, a chain's each its own.
#[test]
fn a_command_block_s_changes_go_back_to_its_command() {
    let mut t = traced(Wires::Vanilla);
    let block = |t: &mut T, at: At, kind: &str, command: &str, auto: i32| {
        let (x, y, z) = at;
        let line = format!("setblock {x} {y} {z} {kind}[facing=east]{{Command:\"{command}\",auto:{auto}b}}");
        assert!(t.sim.run_command(Pos::ZERO, &line).is_empty());
    };
    block(&mut t, (1, 1, 0), "chain_command_block", "setblock 1 5 0 stone", 1);
    block(&mut t, (0, 1, 0), "repeating_command_block", "setblock 0 5 0 stone", 1);
    t.sim.run(4);
    for (x, command) in [(0, "/setblock 0 5 0 stone"), (1, "/setblock 1 5 0 stone")] {
        let chain = why(&t, (x, 5, 0));
        assert_eq!((chain[1].via, chain[1].what.as_str()), (Via::Command, command));
        assert_eq!(chain[2].what, "scheduled tick of repeating_command_block");
        assert_eq!(chain.last().unwrap().start, None, "it starts at the command that set the block: {chain:?}");
    }
}

/// Ticks of entities and block entities that nothing came of leave no step.
#[test]
fn idle_ticks_are_not_recorded() {
    let mut t = traced(Wires::Vanilla);
    t.put((0, 1, 0), "hopper[facing=down,enabled=true]");
    t.sim.summon_item([4.5, 1.0, 4.5], [0.0; 3], "minecraft:stone", 1, 900);
    t.sim.run(40);
    let kept = t.sim.causes_kept();
    t.sim.run(200);
    assert_eq!(t.sim.causes_kept(), kept);
}

/// `TripWireHookBlock.calculateState` sets every wire and both hooks and tells both ends after.
#[test]
fn a_tripwire_s_lamps_go_back_to_the_hooks() {
    let mut t = traced(Wires::Vanilla);
    for (x, lamp, facing) in [(0_i32, -1, "east"), (4, 5, "west")] {
        t.put((x + (lamp - x).signum(), 1, 0), "stone");
        t.put((lamp + (lamp - x).signum(), 1, 0), "redstone_lamp");
        t.place((x, 1, 0), &format!("tripwire_hook[facing={facing}]"));
    }
    for x in 1..4 {
        t.place((x, 1, 0), "tripwire");
    }
    t.sim.summon_item([2.5, 1.05, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
    t.sim.run(5);
    for (lamp, hook) in [(-2, 0), (6, 4)] {
        assert_eq!(t.prop((lamp, 1, 0), "lit"), "true");
        let chain = why(&t, (lamp, 1, 0));
        assert_eq!(places(&chain)[..2], [(lamp, 1, 0), (hook, 1, 0)]);
        assert_eq!(chain.iter().find(|s| s.via == Via::Entity).unwrap().what, "tick of the entity item");
    }
}

/// `DetectorRailBlock.checkPressed` sets the rail and tells what is below it, in a world with the
/// minecart experiment as in one without.
#[test]
fn a_detector_rail_s_lamp_goes_back_to_the_rail_and_the_cart() {
    for improved in [false, true] {
        let mut t = T::with(Rules { minecart_improvements: improved, ..T::new(Wires::Vanilla).sim.rules().clone() });
        ready(&mut t);
        t.put((0, 1, 0), "detector_rail[shape=east_west]");
        t.put((0, 0, 1), "redstone_lamp");
        t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0625, 0.5], [0.0; 3]).expect("a cart");
        t.sim.run(2);
        assert_eq!(t.prop((0, 0, 1), "lit"), "true");
        let chain = why(&t, (0, 0, 1));
        assert_eq!(places(&chain), [(0, 0, 1), (0, 1, 0)], "{improved}");
        assert_eq!(chain[2].what, "tick of the entity minecart", "{improved}");
    }
}

/// `BasePressurePlateBlock.checkPressed` tells the block it stands on, from two away.
#[test]
fn a_pressure_plate_s_lamp_goes_back_to_the_plate() {
    let mut t = traced(Wires::Vanilla);
    t.place((0, 1, 0), "oak_pressure_plate");
    t.put((1, 0, 0), "redstone_lamp");
    t.sim.summon_item([0.5, 1.0, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
    t.sim.run(2);
    let chain = why(&t, (1, 0, 0));
    assert_eq!(places(&chain), [(1, 0, 0), (0, 1, 0)]);
    assert_eq!(chain[2].via, Via::Entity);
}

/// The same place in another dimension is another block, and a chain that leaves its dimension
/// says where it went.
#[test]
fn causes_keep_to_their_dimension() {
    let mut levels = Levels::new(data(), Rules::detect(&data()));
    let at = Pos::new(0, 1, 0);
    levels.level(Dimension::Overworld).trace_causes(true);
    for (d, block) in [(Dimension::Overworld, "stone"), (Dimension::TheNether, "gold_block")] {
        assert_eq!(levels.level(d).run_command(at, &format!("setblock 0 1 0 {block}")), []);
    }
    let last = |sim: &Sim| sim.why_changed(at, None).unwrap()[0].what.clone();
    assert_eq!(last(levels.level(Dimension::Overworld)), "air -> stone");
    assert_eq!(last(levels.level(Dimension::TheNether)), "air -> gold_block");
    let across = "execute in minecraft:the_end run setblock 0 1 0 stone";
    assert_eq!(levels.level(Dimension::Overworld).run_command(at, across), []);
    let chain = levels.level(Dimension::TheEnd).why_changed(at, None).unwrap();
    assert_eq!((chain[0].dimension, chain[1].dimension), (None, Some(Dimension::Overworld)), "{chain:?}");
    assert!(describe(&chain).contains("in minecraft:overworld"), "{}", describe(&chain));
}

/// What a restart or an unloaded chunk leaves waiting keeps what scheduled it; entities read from
/// a save have nothing before them.
#[test]
fn causes_go_on_over_a_restart_and_an_unloaded_chunk() {
    let mut t = traced(Wires::Vanilla);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "repeater[facing=west,delay=4]");
    t.put((4, 1, 0), "oak_pressure_plate");
    t.sim.summon_item([4.5, 4.0, 0.5], [0.0; 3], "minecraft:stone", 1, 900);
    t.use_at((0, 1, 0));
    t.sim.run(2);
    t.sim.restart(&Restart::default());
    t.sim.run(30);
    assert_eq!(places(&why(&t, (1, 1, 0))), [(1, 1, 0), (0, 1, 0)]);
    let plate = why(&t, (4, 1, 0));
    assert_eq!((plate[1].via, plate[1].start), (Via::Entity, Some(Start::Before)), "{plate:?}");

    let forced = Some(ChunkRules { forced: vec![(0, 0)], ..Default::default() });
    let mut t = T::with(Rules { chunks: forced, random_tick_speed: 0, ..T::new(Wires::Vanilla).sim.rules().clone() });
    t.sim.load_chunks();
    ready(&mut t);
    t.place((8, 1, 0), "lever[face=floor,facing=east]");
    t.place((9, 1, 0), "repeater[facing=west,delay=4]");
    t.use_at((8, 1, 0));
    t.sim.set_chunk_forced((0, 0), false);
    t.sim.run(60);
    assert_eq!(t.sim.data().get(t.sim.peek(Pos::new(9, 1, 0)), "powered"), Some("false"), "its chunk is gone");
    t.sim.set_chunk_forced((0, 0), true);
    t.sim.run(30);
    assert_eq!(places(&why(&t, (9, 1, 0))), [(9, 1, 0), (8, 1, 0)]);
}

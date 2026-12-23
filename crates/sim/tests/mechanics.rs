//! Behaviour checks against what the game does, using the game data of the josanism profile.
//! The data comes from `cargo test -p rdk-real -- --ignored`, which starts the server once.

use rdk_core::data::{GameData, StateId};
use rdk_core::{Area, BlockState, Dir, Pos};
use rdk_sim::{Rules, Sim, Wires};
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

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }
}

fn both(f: impl Fn(Wires)) {
    f(Wires::Vanilla);
    f(Wires::AlternateCurrent);
}

#[test]
fn wire_carries_fifteen_blocks_and_lamp_turns_off_after_four_ticks() {
    both(|w| {
        let mut t = T::new(w);
        t.place((0, 1, 0), "lever[face=floor,facing=east]");
        for x in 1..=15 {
            t.place((x, 1, 0), "redstone_wire");
        }
        t.place((16, 1, 0), "redstone_lamp");
        t.use_at((0, 1, 0));
        assert_eq!(t.prop((1, 1, 0), "power"), "15", "{w:?}");
        assert_eq!(t.prop((15, 1, 0), "power"), "1", "{w:?}");
        assert_eq!(t.prop((16, 1, 0), "lit"), "true", "{w:?}");
        t.use_at((0, 1, 0));
        assert_eq!(t.prop((15, 1, 0), "power"), "0", "{w:?}");
        t.sim.run(3);
        assert_eq!(t.prop((16, 1, 0), "lit"), "true", "{w:?}");
        t.sim.run(1);
        assert_eq!(t.prop((16, 1, 0), "lit"), "false", "{w:?}");
    });
}

#[test]
fn repeater_delays_by_its_setting() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "repeater[facing=west]");
    t.use_at((1, 1, 0));
    assert_eq!(t.prop((1, 1, 0), "delay"), "2");
    t.place((2, 1, 0), "redstone_lamp");
    t.use_at((0, 1, 0));
    t.sim.run(3);
    assert_eq!(t.prop((2, 1, 0), "lit"), "false");
    t.sim.run(1);
    assert_eq!(t.prop((1, 1, 0), "powered"), "true");
    assert_eq!(t.prop((2, 1, 0), "lit"), "true");
}

#[test]
fn torch_turns_off_two_ticks_after_its_block_is_powered() {
    let mut t = T::new(Wires::Vanilla);
    t.place((1, 1, 0), "stone");
    t.place((0, 1, 0), "lever[face=wall,facing=west]");
    t.place((2, 1, 0), "redstone_wall_torch[facing=east]");
    assert_eq!(t.prop((2, 1, 0), "lit"), "true");
    t.use_at((0, 1, 0));
    t.sim.run(1);
    assert_eq!(t.prop((2, 1, 0), "lit"), "true");
    t.sim.run(1);
    assert_eq!(t.prop((2, 1, 0), "lit"), "false");
}

#[test]
fn piston_pushes_and_sticky_piston_pulls() {
    for (piston, back) in [("piston", false), ("sticky_piston", true)] {
        let mut t = T::new(Wires::Vanilla);
        t.place((0, 1, 0), &format!("{piston}[facing=east]"));
        t.place((1, 1, 0), "stone");
        t.place((0, 1, -1), "lever[face=floor,facing=east]");
        t.use_at((0, 1, -1));
        t.sim.run(2);
        assert_eq!(t.name((2, 1, 0)), "moving_piston[facing=east,type=normal]");
        t.sim.run(1);
        assert_eq!(t.name((2, 1, 0)), "stone");
        assert_eq!(t.prop((1, 1, 0), "type"), if back { "sticky" } else { "normal" });
        assert_eq!(t.prop((0, 1, 0), "extended"), "true");
        t.use_at((0, 1, -1));
        t.sim.run(3);
        assert_eq!(t.prop((0, 1, 0), "extended"), "false");
        let (here, there) = if back { ("stone", "air") } else { ("air", "stone") };
        assert_eq!(t.name((1, 1, 0)), here, "{piston}");
        assert_eq!(t.name((2, 1, 0)), there, "{piston}");
    }
}

#[test]
fn lever_on_a_piston_pops_off_when_it_extends() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "piston[facing=east]");
    t.place((0, 2, 0), "lever[face=floor,facing=east]");
    t.use_at((0, 2, 0));
    t.sim.run(1);
    assert_eq!(t.name((0, 2, 0)), "air");
    assert!(t.sim.take_dropped().iter().any(|d| d.state.starts_with("lever")));
}

#[test]
fn piston_is_powered_through_quasi_connectivity() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "piston[facing=east]");
    t.place((0, 3, 0), "redstone_block");
    assert_eq!(t.prop((0, 1, 0), "extended"), "false");
    t.place((0, 1, 1), "stone");
    t.sim.run(3);
    assert_eq!(t.prop((0, 1, 0), "extended"), "true");
}

#[test]
fn observer_sends_a_two_tick_pulse() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "observer[facing=west]");
    t.place((1, 1, 0), "redstone_lamp");
    t.put((-1, 1, 0), "stone");
    t.sim.mine(Pos::new(-1, 1, 0));
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 0), "powered"), "true");
    assert_eq!(t.prop((1, 1, 0), "lit"), "true");
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 0), "powered"), "false");
}

#[test]
fn torch_burns_out_after_eight_toggles() {
    let mut t = T::new(Wires::Vanilla);
    t.place((1, 1, 0), "stone");
    t.place((2, 1, 0), "redstone_wall_torch[facing=east]");
    t.place((0, 1, 0), "lever[face=wall,facing=west]");
    let mut offs = 0;
    for _ in 0..12 {
        t.use_at((0, 1, 0));
        t.sim.run(3);
        if t.prop((2, 1, 0), "lit") == "false" {
            offs += 1;
        }
        t.use_at((0, 1, 0));
        t.sim.run(3);
    }
    assert_eq!(t.prop((2, 1, 0), "lit"), "false", "burnt out");
    assert!(offs >= 8);
}

#[test]
fn comparator_subtracts_its_side() {
    let mut t = T::new(Wires::Vanilla);
    t.place((-1, 1, 0), "redstone_block");
    t.place((0, 1, 0), "comparator[facing=west]");
    t.use_at((0, 1, 0));
    assert_eq!(t.prop((0, 1, 0), "mode"), "subtract");
    t.place((0, 1, 1), "redstone_wire");
    t.place((0, 1, 2), "redstone_wire");
    t.place((-1, 1, 2), "redstone_wire");
    t.place((-2, 1, 2), "redstone_wire");
    t.place((-2, 1, 1), "redstone_block");
    t.sim.run(4);
    let side: i32 = t.prop((0, 1, 1), "power").parse().unwrap();
    assert_eq!(side, 12);
    let out = t.sim.block_entity(Pos::new(0, 1, 0)).map(|b| format!("{:?}", b.data)).unwrap();
    assert!(out.contains("output: 3"), "{out}");
}

#[test]
fn rules_come_from_the_server_settings() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let mut with_josanism = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    with_josanism.mods.push(("josanism".into(), "1.0".into()));
    assert!(!Rules::detect(&data()).double_doors);
    let r = Rules::detect(&with_josanism);
    assert!(r.double_doors, "josanism's doubleDoors is on by default");
    assert_eq!((r.quasi_connectivity, r.push_limit, r.rail_power_limit), (1, 12, 9));
    assert!(Rules::unmodelled(&data()).is_empty());
}

#[test]
fn quasi_connectivity_follows_the_rule() {
    for (qc, height, fires) in [(0, 3, false), (1, 3, true), (1, 4, false), (2, 4, true)] {
        let mut t = T::with(Rules { quasi_connectivity: qc, ..Rules::default() });
        t.place((0, 1, 0), "piston[facing=east]");
        t.place((0, height, 0), "redstone_block");
        t.place((0, 1, 1), "stone");
        t.sim.run(3);
        assert_eq!(t.prop((0, 1, 0), "extended"), fires.to_string(), "qc {qc}, block at y {height}");
    }
}

#[test]
fn push_limit_follows_the_rule() {
    for (limit, moves) in [(12, false), (13, true)] {
        let mut t = T::with(Rules { push_limit: limit, ..Rules::default() });
        t.place((0, 1, 0), "piston[facing=east]");
        for x in 1..=13 {
            t.put((x, 1, 0), "stone");
        }
        t.place((0, 1, 1), "redstone_block");
        t.sim.run(3);
        assert_eq!(t.prop((0, 1, 0), "extended"), moves.to_string(), "limit {limit}");
    }
}

#[test]
fn fences_walls_and_panes_join_their_neighbours() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "oak_fence");
    t.place((1, 1, 0), "oak_fence");
    t.place((0, 1, -1), "stone");
    assert_eq!((t.prop((0, 1, 0), "east"), t.prop((0, 1, 0), "north")), ("true".into(), "true".into()));
    t.place((5, 1, 0), "cobblestone_wall");
    assert_eq!(t.prop((5, 1, 0), "up"), "true", "a lone wall has a post");
    t.place((6, 1, 0), "cobblestone_wall");
    t.place((4, 1, 0), "cobblestone_wall");
    assert_eq!((t.prop((5, 1, 0), "east"), t.prop((5, 1, 0), "up")), ("low".into(), "false".into()));
    t.place((5, 2, 0), "stone");
    assert_eq!(t.prop((5, 1, 0), "east"), "tall", "covered from above");
    t.place((10, 1, 0), "glass_pane");
    t.place((11, 1, 0), "iron_bars");
    assert_eq!((t.prop((10, 1, 0), "east"), t.prop((11, 1, 0), "west")), ("true".into(), "true".into()));
}

#[test]
fn stairs_turn_corners_and_chests_pair() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "oak_stairs[facing=north]");
    t.place((0, 1, -1), "oak_stairs[facing=west]");
    let shape = t.prop((0, 1, 0), "shape");
    assert!(shape.starts_with("outer"), "{shape}");
    t.put((5, 1, 0), "chest[facing=north,type=single]");
    t.put((6, 1, 0), "chest[facing=north,type=single]");
    t.sim.set(Pos::new(6, 1, 0), t.s("chest[facing=north,type=right]"));
    assert_eq!(t.prop((5, 1, 0), "type"), "left");
}

fn items(id: &str, count: i32) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::Nbt;
    let item = |slot: i8| {
        Nbt::Compound(
            [
                ("Slot".to_string(), Nbt::Byte(slot)),
                ("id".to_string(), Nbt::String(id.to_string())),
                ("count".to_string(), Nbt::Int(count)),
            ]
            .into_iter()
            .collect(),
        )
    };
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![item(0)]))].into_iter().collect())
}

#[test]
fn hoppers_move_an_item_every_eight_ticks() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 3, 0), "chest[facing=north]");
    t.sim.load_block_entity(Pos::new(0, 3, 0), items("minecraft:stone", 3));
    t.place((0, 2, 0), "hopper[facing=down]");
    t.place((0, 1, 0), "chest[facing=north]");
    t.place((1, 1, 0), "comparator[facing=west]");
    let count = |t: &T, y: i32| match &t.sim.block_entity(Pos::new(0, y, 0)).unwrap().data {
        rdk_sim::world::Data::Container(inv) => inv.items.iter().flatten().map(|s| s.count).sum::<u32>(),
        _ => 0,
    };
    t.sim.run(1);
    assert_eq!(count(&t, 3), 2, "pulled at once");
    t.sim.run(8);
    assert_eq!(count(&t, 1), 1, "pushed after the cooldown");
    t.sim.run(30);
    assert_eq!((count(&t, 3), count(&t, 1)), (0, 3));
    assert_eq!(t.prop((1, 1, 0), "powered"), "true");
}

#[test]
fn water_flows_seven_blocks_down_a_channel() {
    let mut t = T::new(Wires::Vanilla);
    for x in -1..12 {
        t.put((x, 1, -1), "stone");
        t.put((x, 1, 1), "stone");
    }
    t.put((-1, 1, 0), "stone");
    t.place((0, 1, 0), "water");
    t.sim.run(60);
    assert_eq!(t.prop((1, 1, 0), "level"), "1");
    assert_eq!(t.prop((7, 1, 0), "level"), "7");
    assert_eq!(t.name((8, 1, 0)), "air");
    t.place((5, 1, 0), "oak_slab[type=bottom]");
    t.sim.run(30);
    assert_eq!(t.name((7, 1, 0)), "air", "the slab holds the flow back");
}

#[test]
fn a_piston_traces_back_to_the_lever_that_moved_it() {
    both(|w| {
        let mut t = T::new(w);
        t.sim.trace_causes(true);
        t.place((0, 1, 0), "lever[face=floor,facing=east]");
        t.place((1, 1, 0), "repeater[facing=west]");
        t.place((2, 1, 0), "piston[facing=up]");
        t.use_at((0, 1, 0));
        t.sim.run(4);
        assert_eq!(t.prop((2, 1, 0), "extended"), "true");
        let chain = t.sim.why_changed(Pos::new(2, 1, 0), None).expect("a recorded change");
        eprint!("{}", rdk_sim::describe(&chain));
        let last = chain.last().unwrap();
        assert_eq!(last.pos, Pos::new(0, 1, 0));
        assert_eq!(last.via, rdk_sim::Via::Action);
        assert!(chain.iter().any(|s| s.pos == Pos::new(1, 1, 0) && s.what.starts_with("scheduled tick")));
        assert!(chain.iter().any(|s| s.what.starts_with("block event")));
    });
}

/// Sand dug out from under falls, and the change where it lands goes back through the entity.
#[test]
fn causes_follow_a_falling_block_and_a_random_tick() {
    use rdk_core::Area;
    use rdk_sim::Via;
    let mut t = T::new(Wires::Vanilla);
    t.sim.trace_causes(true);
    t.sim.watch(vec![Area::new(Pos::new(-2, 0, -2), Pos::new(8, 9, 2))]);
    t.put((0, 4, 0), "stone");
    t.put((0, 5, 0), "sand");
    t.sim.mine(Pos::new(0, 4, 0));
    t.sim.run(40);
    let changes = t.sim.take_changes();
    let h = t.sim.history(&changes);
    assert_eq!(h.changes.len(), changes.len());
    let landed = h.changes.iter().rfind(|c| c.to == "sand").expect("the sand lands");
    let chain = h.why_changed(landed.pos, None).unwrap();
    let vias: Vec<Via> = chain.iter().map(|s| s.via).collect();
    assert_eq!(chain[1].what, "tick of the entity falling_block", "{chain:?}");
    assert_eq!(vias[1], Via::Entity, "{chain:?}");
    assert!(chain.iter().any(|s| s.what == "scheduled tick of sand"), "{chain:?}");
    let first = chain.last().unwrap();
    assert_eq!((first.via, first.pos), (Via::Action, Pos::new(0, 4, 0)), "{chain:?}");
    assert_eq!(rdk_sim::split(&h, &h), None);
    // With the first step let go of, what is left still belongs to the same changes.
    t.sim.forget_causes(t.sim.causes_kept() - 1);
    let left = t.sim.history(&changes);
    let mut kept = chain[..chain.len() - 1].to_vec();
    kept.last_mut().unwrap().start = Some(rdk_sim::Start::Forgotten);
    assert_eq!(left.why_changed(landed.pos, None).unwrap(), kept);

    // A lit ore goes out at a random tick, which starts the chain.
    let mut t = T::with(rdk_sim::Rules { random_tick_speed: 400, ..T::new(Wires::Vanilla).sim.rules().clone() });
    t.sim.trace_causes(true);
    t.put((4, 1, 0), "redstone_ore[lit=true]");
    t.sim.run(100);
    let chain = t.sim.why_changed(Pos::new(4, 1, 0), None).expect("the ore goes out");
    let text = rdk_sim::describe(&chain);
    assert_eq!((chain.len(), chain[1].via), (2, Via::Random), "{text}");
    assert_eq!(chain[1].what, "random tick of redstone_ore");
    assert!(!text.contains("an action"), "{text}");
}

#[test]
fn causes_let_go_are_not_taken_for_later_ones() {
    let mut t = T::new(Wires::Vanilla);
    t.sim.trace_causes(true);
    t.sim.watch(vec![Area::new(Pos::new(-3, 0, -3), Pos::new(9, 9, 9))]);
    t.place((0, 1, 0), "lever[face=floor,facing=east]");
    t.place((1, 1, 0), "repeater[facing=west,delay=4]");
    t.use_at((0, 1, 0));
    let old = t.sim.take_changes().last().and_then(|c| c.cause).expect("a traced change");
    t.sim.forget_causes(0);
    assert_eq!(t.sim.causes_kept(), 0);
    // The repeater's tick was scheduled by a step that is gone.
    t.sim.run(9);
    let change = t.sim.take_changes().into_iter().find(|c| c.pos == Pos::new(1, 1, 0)).expect("the repeater turns on");
    // By now there are more steps than when the old ones went.
    for _ in 0..old {
        t.use_at((0, 1, 0));
    }
    let chain = t.sim.why(change.cause.unwrap());
    assert_eq!(chain.len(), 2, "the change and the tick it came in: {chain:?}");
    assert!(t.sim.why(old).is_empty(), "a step that is gone has no chain");
    assert_eq!(t.sim.why_changed(Pos::new(1, 1, 0), Some(change.tick)), Some(chain));
}

#[test]
fn shape_changes_do_not_send_neighbour_updates() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "iron_trapdoor[facing=north,open=true,powered=true]");
    t.put((1, 1, 0), "glass_pane");
    t.place((2, 1, 0), "stone");
    assert_eq!(t.prop((1, 1, 0), "east"), "true");
    assert_eq!(t.prop((0, 1, 0), "open"), "true", "a pane joining stone must not wake the trapdoor beside it");
}

#[test]
fn sand_falls_onto_stone_but_breaks_on_a_slab() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 6, 0), "sand");
    t.put((2, 1, 0), "smooth_stone_slab[type=bottom]");
    t.place((2, 6, 0), "sand");
    t.sim.run(1);
    assert_eq!(t.name((0, 6, 0)), "sand");
    t.sim.run(1);
    assert_eq!(t.name((0, 6, 0)), "air", "falls on its second tick");
    // Five blocks down, gaining 0.04 a tick and losing 2% to drag, it lands 16 ticks later.
    t.sim.run(15);
    assert_eq!(t.name((0, 1, 0)), "air");
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "sand");
    assert_eq!(t.name((2, 2, 0)), "air");
    let left: Vec<_> = t.sim.entities().iter().map(|e| &e.kind).collect();
    assert!(
        matches!(left.as_slice(), [rdk_sim::EntityKind::Item { stack, .. }] if stack.item == "minecraft:sand"),
        "only the sand item is left: {left:?}"
    );
}

#[test]
fn concrete_powder_hardens_in_water() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "water");
    t.place((0, 1, 1), "white_concrete_powder");
    assert_eq!(t.name((0, 1, 1)), "white_concrete");
}

#[test]
fn a_lever_on_a_retracting_piston_stays_on() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 3, 0), "sticky_piston[facing=down]");
    t.place((0, 4, 0), "lever[face=floor,facing=north]");
    t.use_at((0, 4, 0));
    t.sim.run(4);
    assert_eq!(t.name((0, 2, 0)), "piston_head[facing=down,short=false,type=sticky]");
    t.use_at((0, 4, 0));
    t.sim.run(1);
    assert_eq!(t.prop((0, 4, 0), "powered"), "false", "the extended base still holds the lever up");
    t.sim.run(3);
    assert_eq!(t.prop((0, 3, 0), "extended"), "false");
    assert_eq!(t.prop((0, 4, 0), "face"), "floor");
}

fn dispenser_items(t: &T, at: (i32, i32, i32)) -> Vec<(String, u32)> {
    match t.sim.block_entity(Pos::new(at.0, at.1, at.2)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => {
            inv.items.iter().flatten().map(|s| (s.item.trim_start_matches("minecraft:").to_string(), s.count)).collect()
        }
        _ => Vec::new(),
    }
}

#[test]
fn a_dispenser_pours_and_picks_up_water() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:water_bucket", 1));
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(5);
    assert_eq!(t.name((1, 1, 0)), "water[level=0]");
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("bucket".to_string(), 1)]);
    t.use_at((0, 1, -1));
    t.sim.run(2);
    t.use_at((0, 1, -1));
    t.sim.run(5);
    assert_eq!(t.name((1, 1, 0)), "air");
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("water_bucket".to_string(), 1)]);
}

#[test]
fn a_dispenser_places_a_shulker_box_with_its_items() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "dispenser[facing=east]");
    let tag = rdk_core::nbt::from_snbt(
        r#"{Items:[{Slot:0b,id:"minecraft:red_shulker_box",count:1,components:{"minecraft:container":[{slot:0,item:{id:"minecraft:stone",count:64}}]}}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(5);
    assert_eq!(t.name((1, 1, 0)), "red_shulker_box[facing=up]");
    assert!(dispenser_items(&t, (0, 1, 0)).is_empty());
    assert_eq!(dispenser_items(&t, (1, 1, 0)), vec![("stone".to_string(), 64)]);
}

#[test]
fn a_crafter_crafts_into_the_chest_in_front_and_keeps_remainders() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "crafter[orientation=east_up]");
    t.place((1, 1, 0), "chest[facing=north]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:honey_bottle", 2));
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(5);
    let mut got = dispenser_items(&t, (1, 1, 0));
    got.sort();
    assert_eq!(got, vec![("glass_bottle".to_string(), 1), ("sugar".to_string(), 3)]);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("honey_bottle".to_string(), 1)]);
    assert!(t.name((0, 1, 0)).contains("crafting=true"));
}

#[test]
fn a_dispensed_pumpkin_on_snow_blocks_makes_a_snow_golem() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "snow_block");
    t.place((0, 2, 0), "snow_block");
    t.place((0, 3, 1), "dispenser[facing=north]");
    t.sim.load_block_entity(Pos::new(0, 3, 1), items("minecraft:carved_pumpkin", 1));
    t.place((1, 2, 1), "stone");
    t.place((1, 3, 1), "lever[face=floor,facing=east]");
    t.use_at((1, 3, 1));
    t.sim.run(5);
    for y in 2..=3 {
        assert_eq!(t.name((0, y, 0)), "air");
    }
    // The golem stands where the bottom block was and leaves snow there.
    assert_eq!(t.name((0, 1, 0)), "snow[layers=1]");
    assert!(dispenser_items(&t, (0, 3, 1)).is_empty());
}

#[test]
fn a_hopper_fills_a_composter_and_the_hopper_below_takes_the_bone_meal() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 3, 0), "hopper[facing=down]");
    t.place((0, 2, 0), "composter[level=0]");
    t.place((0, 1, 0), "hopper[facing=down]");
    t.sim.load_block_entity(Pos::new(0, 3, 0), items("minecraft:cake", 7));
    t.sim.run(7 * 8 + 2);
    assert_eq!(t.name((0, 2, 0)), "composter[level=7]");
    t.sim.run(25);
    assert_eq!(t.name((0, 2, 0)), "composter[level=0]");
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("bone_meal".to_string(), 1)]);
}

#[test]
fn a_dropped_item_falls_into_a_hopper_two_blocks_down() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "hopper[facing=down,enabled=true]");
    t.put((0, 4, 0), "dropper[facing=down,triggered=false]");
    t.sim.load_block_entity(Pos::new(0, 4, 0), items("minecraft:cobblestone", 2));
    t.place((1, 4, 0), "stone");
    t.place((1, 5, 0), "lever[face=floor,facing=east]");
    t.use_at((1, 5, 0));
    t.sim.run(4);
    assert_eq!(dispenser_items(&t, (0, 4, 0)), vec![("cobblestone".to_string(), 1)]);
    assert_eq!(t.sim.entities().iter().filter(|e| e.alive).count(), 1, "one item is in the air");
    t.sim.run(30);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("cobblestone".to_string(), 1)]);
    assert!(t.sim.entities().iter().all(|e| !e.alive), "the hopper took it");
}

#[test]
fn scaffolding_counts_its_distance_and_breaks_when_its_support_goes() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "stone");
    t.place((0, 2, 0), "scaffolding");
    t.place((1, 2, 0), "scaffolding");
    t.place((2, 2, 0), "scaffolding");
    t.sim.run(2);
    assert_eq!(t.name((0, 2, 0)), "scaffolding[bottom=false,distance=0,waterlogged=false]");
    assert_eq!(t.name((2, 2, 0)), "scaffolding[bottom=true,distance=2,waterlogged=false]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    // They count each other up, one step a tick, until they reach 7 and break.
    t.sim.run(20);
    assert_eq!(t.name((0, 2, 0)), "air");
    assert_eq!(t.name((2, 2, 0)), "air");
}

#[test]
fn glow_lichen_comes_off_when_its_wall_goes_and_a_head_shows_power() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "stone");
    t.put((1, 1, 0), "glow_lichen[west=true]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    assert_eq!(t.name((1, 1, 0)), "air");
    t.place((3, 1, 0), "stone");
    t.place((4, 1, 0), "skeleton_skull");
    t.place((4, 1, 1), "lever[face=floor,facing=south]");
    t.use_at((4, 1, 1));
    assert!(t.name((4, 1, 0)).contains("powered=true"), "{}", t.name((4, 1, 0)));
}

#[test]
fn a_lectern_that_says_it_has_a_book_but_holds_none_reads_14() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 0, 0), "stone");
    t.put((0, 0, 1), "stone");
    t.put((0, 0, 2), "stone");
    t.put((0, 1, 0), "lectern[facing=north,has_book=true,powered=false]");
    t.place((0, 1, 1), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 2), "redstone_wire");
    t.sim.run(4);
    assert!(t.name((0, 1, 1)).contains("powered=true"), "{}", t.name((0, 1, 1)));
    assert!(t.name((0, 1, 2)).contains("power=14"), "{}", t.name((0, 1, 2)));
}

#[test]
fn a_decorated_pot_with_shears_reads_full() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 0, 0), "stone");
    t.put((0, 0, 1), "stone");
    t.put((0, 1, 0), "decorated_pot[cracked=false,facing=north,waterlogged=false]");
    let tag = rdk_core::nbt::from_snbt(r#"{item:{id:"minecraft:shears",count:1}}"#).unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.place((0, 1, 1), "comparator[facing=north,mode=compare,powered=false]");
    t.sim.run(4);
    assert!(t.name((0, 1, 1)).contains("powered=true"), "{}", t.name((0, 1, 1)));
}

#[test]
fn powered_shelves_link_up_three_in_a_row() {
    let mut t = T::new(Wires::Vanilla);
    for x in 0..4 {
        t.put((x, 1, 0), "oak_shelf[facing=south,powered=false,side_chain=unconnected,waterlogged=false]");
    }
    // Powered one by one from the east; facing south, west is their left.
    for x in (0..4).rev() {
        t.place((x, 1, -1), "redstone_block");
    }
    let part = |t: &T, x| t.name((x, 1, 0)).split("side_chain=").nth(1).unwrap().split(',').next().unwrap().to_string();
    let parts: Vec<String> = (0..4).map(|x| part(&t, x)).collect();
    assert_eq!(parts, ["unconnected", "left", "center", "right"]);
    t.sim.mine(Pos::new(2, 1, -1));
    let parts: Vec<String> = (0..4).map(|x| part(&t, x)).collect();
    assert_eq!(parts, ["unconnected", "unconnected", "unconnected", "unconnected"]);
}

#[test]
fn water_over_soul_sand_turns_into_a_bubble_column_and_back() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "soul_sand");
    for y in 2..=4 {
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            t.place((x, y, z), "glass");
        }
        let w = t.s("water");
        assert!(t.sim.set(Pos::new(0, y, 0), w));
    }
    t.sim.run(19);
    assert_eq!(t.name((0, 4, 0)), "water[level=0]", "a second has not passed yet");
    t.sim.run(2);
    for y in 2..=4 {
        assert_eq!(t.name((0, y, 0)), "bubble_column[drag=false]");
    }
    let m = t.s("magma_block");
    assert!(t.sim.set(Pos::new(0, 1, 0), m));
    t.sim.run(6);
    assert_eq!(t.name((0, 4, 0)), "bubble_column[drag=true]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(6);
    assert_eq!(t.name((0, 2, 0)), "water[level=0]");
    assert_eq!(t.name((0, 4, 0)), "water[level=0]");
}

#[test]
fn blocks_held_by_a_neighbour_drop_off_when_it_goes() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "stone");
    t.put((0, 1, 1), "oak_wall_sign[facing=south]");
    t.put((3, 3, 0), "stone");
    t.put((3, 2, 0), "lantern[hanging=true]");
    t.put((6, 1, 0), "stone");
    t.put((6, 1, 1), "ladder[facing=south]");
    for at in [(0, 1, 0), (3, 3, 0), (6, 1, 0)] {
        assert!(t.sim.mine(Pos::new(at.0, at.1, at.2)));
    }
    assert_eq!(t.name((0, 1, 1)), "air");
    assert_eq!(t.name((3, 2, 0)), "air");
    assert_eq!(t.name((6, 1, 1)), "air");
}

#[test]
fn cactus_and_farmland_check_again_a_tick_later() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "sand");
    t.put((0, 2, 0), "cactus");
    t.put((4, 0, 0), "farmland");
    t.place((1, 2, 0), "stone");
    t.place((4, 1, 0), "stone");
    assert_eq!(t.prop((0, 2, 0), "age"), "0");
    assert!(t.name((4, 0, 0)).starts_with("farmland"));
    t.sim.run(1);
    assert_eq!(t.name((0, 2, 0)), "air");
    assert_eq!(t.name((4, 0, 0)), "dirt");
}

#[test]
fn leaves_count_their_way_to_seven_when_the_log_goes() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "oak_log");
    t.put((1, 1, 0), "oak_leaves[distance=1,persistent=false]");
    t.put((2, 1, 0), "oak_leaves[distance=2,persistent=false]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(20);
    assert_eq!(t.prop((1, 1, 0), "distance"), "7");
    assert_eq!(t.prop((2, 1, 0), "distance"), "7");
}

#[test]
fn a_brewing_stand_shows_its_bottles_and_brews_in_400_ticks() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "brewing_stand");
    let water = r#"components:{"minecraft:potion_contents":{potion:"minecraft:water"}}"#;
    let tag = rdk_core::nbt::from_snbt(&format!(
        r#"{{Items:[{{Slot:0b,id:"minecraft:potion",count:1,{water}}},{{Slot:2b,id:"minecraft:potion",count:1,{water}}},{{Slot:3b,id:"minecraft:nether_wart",count:2}},{{Slot:4b,id:"minecraft:blaze_powder",count:1}}]}}"#
    ))
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.sim.run(1);
    assert_eq!(t.prop((0, 1, 0), "has_bottle_0"), "true");
    assert_eq!(t.prop((0, 1, 0), "has_bottle_1"), "false");
    assert_eq!(t.prop((0, 1, 0), "has_bottle_2"), "true");
    // The fuel went into the stand at once; the wart is used when the brew ends.
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![
        ("potion".to_string(), 1),
        ("potion".to_string(), 1),
        ("nether_wart".to_string(), 2)
    ]);
    t.sim.run(399);
    assert_eq!(dispenser_items(&t, (0, 1, 0))[2], ("nether_wart".to_string(), 2));
    t.sim.run(1);
    assert_eq!(dispenser_items(&t, (0, 1, 0))[2], ("nether_wart".to_string(), 1));
    let inv = match t.sim.block_entity(Pos::new(0, 1, 0)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => inv.clone(),
        _ => panic!("a brewing stand"),
    };
    let potion = inv.items[0].as_ref().unwrap().components.clone().unwrap();
    assert!(potion.contains("minecraft:awkward"), "{potion}");
}

/// The recipe `brewing/potion_awkward_ice_ball`.
#[test]
fn an_ice_ball_brews_a_potion_of_freezing() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "brewing_stand");
    let awkward = r#"components:{"minecraft:potion_contents":{potion:"minecraft:awkward"}}"#;
    let tag = rdk_core::nbt::from_snbt(&format!(
        r#"{{Items:[{{Slot:0b,id:"minecraft:potion",count:1,{awkward}}},{{Slot:3b,id:"minecraft:ice_ball",count:1}},{{Slot:4b,id:"minecraft:blaze_powder",count:1}}]}}"#
    ))
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.sim.run(401);
    let Some(rdk_sim::world::Data::Container(inv)) = t.sim.block_entity(Pos::new(0, 1, 0)).map(|b| &b.data) else {
        panic!("a brewing stand");
    };
    let potion = inv.items[0].as_ref().unwrap().components.clone().unwrap();
    assert!(potion.contains("minecraft:freezing"), "{potion}");
    assert!(inv.items[3].is_none());
}

/// `ItemStack.MAP_CODEC` knows `count` alone: a stack written the way of 1.20.4 and before is one
/// item, which a comparator measures.
#[test]
fn an_old_count_is_not_read() {
    for (key, signal) in [("count:41", "2"), ("Count:41b", "1")] {
        let mut t = T::new(Wires::Vanilla);
        t.place((0, 1, 0), "hopper[facing=down]");
        t.place((1, 1, 0), "comparator[facing=west]");
        t.place((2, 1, 0), "redstone_wire");
        let tag = format!("{{Items:[{{Slot:0b,id:\"minecraft:diamond\",{key}}}]}}");
        t.sim.load_block_entity_in_level(Pos::new(0, 1, 0), rdk_core::nbt::from_snbt(&tag).unwrap());
        t.sim.block_entity_changed(Pos::new(0, 1, 0));
        t.sim.run(4);
        assert_eq!(t.prop((2, 1, 0), "power"), signal, "{key}");
    }
}

/// `FireworkRocketRecipe.assemble`: three rockets with the fuel's flights and the explosions of the
/// stars in the order of the grid; one without an explosion adds none. What equals the item's own
/// component is not kept.
#[test]
fn a_crafter_makes_rockets_of_paper_gunpowder_and_stars() {
    let star = |slot: u8, shape: &str| {
        let explosion = format!(r#"{{"minecraft:firework_explosion":{{shape:"{shape}"}}}}"#);
        format!(r#"{{Slot:{slot}b,id:"minecraft:firework_star",count:1,components:{explosion}}}"#)
    };
    let plain = |slot: u8, item: &str| format!(r#"{{Slot:{slot}b,id:"minecraft:{item}",count:1}}"#);
    let [burst, ball, blank] = [star(0, "burst"), star(8, "large_ball"), plain(5, "firework_star")];
    let [paper, one, two] = [plain(1, "paper"), plain(3, "gunpowder"), plain(4, "gunpowder")];
    let cases = [
        (
            vec![&burst, &paper, &one, &two, &blank, &ball],
            Some(r#"{flight_duration:2b,explosions:[{shape:"burst"},{shape:"large_ball"}]}"#),
        ),
        (vec![&paper, &one, &two], Some("{flight_duration:2b}")),
        (vec![&paper, &one, &blank], None),
    ];
    for (items, fireworks) in cases {
        let mut t = T::new(Wires::Vanilla);
        t.place((0, 1, 0), "crafter[orientation=east_up]");
        t.place((1, 1, 0), "barrel[facing=up]");
        let items: Vec<&str> = items.into_iter().map(String::as_str).collect();
        let tag = rdk_core::nbt::from_snbt(&format!("{{Items:[{}]}}", items.join(","))).unwrap();
        t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
        t.place((0, 1, -1), "lever[face=floor,facing=east]");
        t.use_at((0, 1, -1));
        t.sim.run(5);
        let inv = match t.sim.block_entity(Pos::new(1, 1, 0)).map(|b| &b.data) {
            Some(rdk_sim::world::Data::Container(inv)) => inv.clone(),
            _ => panic!("a barrel"),
        };
        let made = inv.items[0].as_ref().unwrap();
        assert_eq!((made.item.as_str(), made.count), ("minecraft:firework_rocket", 3));
        let snbt = |s: &str| rdk_core::nbt::from_snbt(s).unwrap();
        let expected = fireworks.map(|f| snbt(&format!(r#"{{"minecraft:fireworks":{f}}}"#)));
        assert_eq!(made.components.as_deref().map(snbt), expected);
        assert!(t.sim.notes().iter().all(|n| !n.what.contains("craft")), "{:?}", t.sim.notes());
    }
}

#[test]
fn a_crafter_dyes_boots_but_not_dye() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "crafter[orientation=east_up]");
    let tag = rdk_core::nbt::from_snbt(
        r#"{Items:[{Slot:0b,id:"minecraft:light_blue_dye",count:1},{Slot:1b,id:"minecraft:light_blue_dye",count:1}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.place((2, 1, 0), "crafter[orientation=east_up]");
    let tag = rdk_core::nbt::from_snbt(
        r#"{Items:[{Slot:0b,id:"minecraft:leather_boots",count:1},{Slot:1b,id:"minecraft:red_dye",count:1}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(2, 1, 0), tag);
    for x in [0, 2] {
        t.place((x, 1, -1), "lever[face=floor,facing=east]");
        t.use_at((x, 1, -1));
    }
    t.sim.run(5);
    let notes: Vec<String> = t.sim.notes().iter().map(|n| format!("{:?} {}", n.pos, n.what)).collect();
    assert!(!notes.iter().any(|n| n.contains("craft")), "{notes:?}");
    assert_eq!(t.prop((2, 1, 0), "crafting"), "true");
    assert_eq!(t.prop((0, 1, 0), "crafting"), "false");
}

#[test]
fn flint_and_steel_from_a_dispenser_lights_a_portal_that_goes_out_with_its_frame() {
    let mut t = T::new(Wires::Vanilla);
    for (x, y) in [(1, 1), (2, 1), (0, 2), (0, 3), (0, 4), (3, 2), (3, 3), (3, 4), (1, 5), (2, 5)] {
        t.put((x, y, 0), "obsidian");
    }
    t.place((1, 2, 1), "dispenser[facing=north]");
    t.sim.load_block_entity(Pos::new(1, 2, 1), items("minecraft:flint_and_steel", 1));
    t.place((1, 3, 1), "lever[face=floor,facing=east]");
    t.use_at((1, 3, 1));
    t.sim.run(5);
    for (x, y) in [(1, 2), (2, 2), (1, 4), (2, 4)] {
        assert_eq!(t.name((x, y, 0)), "nether_portal[axis=x]", "at {x} {y}");
    }
    let held = match t.sim.block_entity(Pos::new(1, 2, 1)).map(|b| &b.data) {
        Some(rdk_sim::world::Data::Container(inv)) => inv.items.iter().flatten().next().cloned(),
        _ => None,
    };
    assert_eq!(held.and_then(|s| s.components).as_deref(), Some("{\"minecraft:damage\":1}"));
    assert!(t.sim.mine(Pos::new(0, 3, 0)));
    t.sim.run(1);
    for (x, y) in [(1, 2), (2, 2), (1, 4), (2, 4)] {
        assert_eq!(t.name((x, y, 0)), "air", "at {x} {y}");
    }
}

#[test]
fn a_furnace_smelts_in_200_ticks_and_lights_while_it_burns() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "furnace[facing=north]");
    let tag = rdk_core::nbt::from_snbt(
        // As the game saves a furnace given its input: the total already set to the recipe's.
        r#"{cooking_total_time:200,Items:[{Slot:0b,id:"minecraft:raw_iron",count:2},{Slot:1b,id:"minecraft:coal",count:1}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.sim.run(199);
    assert!(t.name((0, 1, 0)).contains("lit=true"));
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("raw_iron".to_string(), 2)]);
    t.sim.run(1);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("raw_iron".to_string(), 1), ("iron_ingot".to_string(), 1)]);
}

/// `getBurnDuration` and `getSpeedMultiplier` over coal's `COOKING_FUEL` in a blast furnace:
/// `cooking/time_coal` divides 1600 by 2 and `cooking/speed_default` gives 2 where
/// `block/fast_cooking` matches, so the 200-tick blasting recipe takes `ceil(200 / 2)` = 100.
#[test]
fn a_blast_furnace_burns_coal_twice_as_fast() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "blast_furnace[facing=north]");
    let tag = rdk_core::nbt::from_snbt(
        r#"{cooking_total_time:200,Items:[{Slot:0b,id:"minecraft:raw_iron",count:2},{Slot:1b,id:"minecraft:coal",count:1}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.sim.run(99);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("raw_iron".to_string(), 2)]);
    t.sim.run(1);
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("raw_iron".to_string(), 1), ("iron_ingot".to_string(), 1)]);
}

#[test]
fn snow_stays_on_a_full_block_and_vines_and_bamboo_go_with_their_support() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "snow[layers=1]");
    t.place((1, 1, 0), "stone");
    assert_eq!(t.name((0, 1, 0)), "snow[layers=1]");
    t.put((8, 1, 0), "stone");
    t.put((9, 1, 0), "vine[east=false,north=false,south=false,up=false,west=true]");
    t.put((9, 2, 0), "vine[east=false,north=false,south=false,up=false,west=true]");
    assert!(t.sim.mine(Pos::new(8, 1, 0)));
    assert_eq!(t.name((9, 1, 0)), "vine[east=false,north=false,south=false,up=false,west=true]", "held by the vine above");
    t.put((9, 2, 0), "air");
    t.place((9, 1, 1), "stone");
    assert_eq!(t.name((9, 1, 0)), "air", "nothing holds it once a neighbour changes");
    t.put((6, 1, 2), "dirt");
    t.put((6, 2, 2), "bamboo[age=0,leaves=none,stage=0]");
    assert!(t.sim.mine(Pos::new(6, 1, 2)));
    assert!(t.name((6, 2, 2)).starts_with("bamboo"));
    t.sim.run(2);
    assert_eq!(t.name((6, 2, 2)), "air");
}

#[test]
fn a_dispenser_fills_a_glass_bottle_from_water() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:glass_bottle", 2));
    t.put((1, 1, 0), "water[level=0]");
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(5);
    let mut got = dispenser_items(&t, (0, 1, 0));
    got.sort();
    assert_eq!(got, vec![("glass_bottle".to_string(), 1), ("potion".to_string(), 1)]);
}

#[test]
fn cane_flowers_beds_and_banners_go_with_what_holds_them() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "sand");
    t.put((1, 1, 0), "water[level=0]");
    t.put((0, 2, 0), "sugar_cane[age=0]");
    t.put((0, 3, 0), "sugar_cane[age=0]");
    t.place((1, 1, 0), "stone");
    assert_eq!(t.name((0, 2, 0)), "sugar_cane[age=0]", "the water's going is not next to the cane");
    t.place((1, 2, 0), "stone");
    assert_eq!(t.name((0, 2, 0)), "sugar_cane[age=0]", "the cane waits for its tick");
    t.sim.run(2);
    assert_eq!(t.name((0, 2, 0)), "air");
    t.sim.run(2);
    assert_eq!(t.name((0, 3, 0)), "air");
    t.put((3, 1, 0), "grass_block[snowy=false]");
    t.put((3, 2, 0), "rose_bush[half=lower]");
    t.put((3, 3, 0), "rose_bush[half=upper]");
    assert!(t.sim.mine(Pos::new(3, 2, 0)));
    assert_eq!(t.name((3, 3, 0)), "air");
    t.put((5, 1, 0), "red_bed[facing=east,occupied=false,part=foot]");
    t.put((6, 1, 0), "red_bed[facing=east,occupied=false,part=head]");
    assert!(t.sim.mine(Pos::new(5, 1, 0)));
    assert_eq!(t.name((6, 1, 0)), "air");
    t.put((8, 1, 0), "stone");
    t.put((8, 2, 0), "white_banner[rotation=0]");
    assert!(t.sim.mine(Pos::new(8, 1, 0)));
    assert_eq!(t.name((8, 2, 0)), "air");
}

#[test]
fn plants_keep_to_the_ground_their_own_class_allows() {
    let mut t = T::new(Wires::Vanilla);
    // A stem whose pumpkin goes turns back into a grown stem.
    t.put((0, 1, 0), "farmland[moisture=7]");
    t.put((0, 2, 0), "attached_pumpkin_stem[facing=east]");
    t.put((1, 2, 0), "pumpkin");
    assert!(t.sim.mine(Pos::new(1, 2, 0)));
    assert_eq!(t.name((0, 2, 0)), "pumpkin_stem[age=7]");
    // Cocoa goes with its log.
    t.put((3, 2, 0), "jungle_log[axis=y]");
    t.put((3, 2, 1), "cocoa[age=0,facing=north]");
    assert!(t.sim.mine(Pos::new(3, 2, 0)));
    assert_eq!(t.name((3, 2, 1)), "air");
    // Hanging roots go with the block above.
    t.put((5, 3, 0), "dirt");
    t.put((5, 2, 0), "hanging_roots[waterlogged=false]");
    assert!(t.sim.mine(Pos::new(5, 3, 0)));
    assert_eq!(t.name((5, 2, 0)), "air");
    // A fungus stays on nylium and goes when it is mined away.
    t.put((7, 1, 0), "crimson_nylium");
    t.put((7, 2, 0), "crimson_fungus");
    t.place((8, 1, 0), "stone");
    assert_eq!(t.name((7, 2, 0)), "crimson_fungus");
    assert!(t.sim.mine(Pos::new(7, 1, 0)));
    assert_eq!(t.name((7, 2, 0)), "air");
}

fn tripwire_line(t: &mut T) {
    t.put((0, 1, 0), "stone");
    t.put((5, 1, 0), "stone");
    for x in [2, 3] {
        t.put((x, 1, 0), "tripwire[attached=false,disarmed=false,east=true,north=false,powered=false,south=false,west=true]");
    }
    t.place((1, 1, 0), "tripwire_hook[attached=false,facing=east,powered=false]");
    t.place((4, 1, 0), "tripwire_hook[attached=false,facing=west,powered=false]");
}

#[test]
fn an_item_on_a_tripwire_powers_both_hooks() {
    let mut t = T::new(Wires::Vanilla);
    tripwire_line(&mut t);
    assert_eq!(t.prop((1, 1, 0), "attached"), "true");
    assert_eq!(t.prop((4, 1, 0), "attached"), "true");
    assert_eq!(t.prop((2, 1, 0), "attached"), "true");
    t.sim.summon_item([2.5, 1.5, 0.5], [0.0, 0.0, 0.0], "minecraft:stone", 1, 1);
    t.sim.run(10);
    assert_eq!(t.prop((2, 1, 0), "powered"), "true");
    assert_eq!(t.prop((1, 1, 0), "powered"), "true");
    assert_eq!(t.prop((4, 1, 0), "powered"), "true");
}

/// `TripWireBlock.entityInside` checks only the entity in it: a bat, which ignores block
/// triggers, trips nothing.
#[test]
fn a_bat_in_a_tripwire_trips_nothing() {
    let mut t = T::new(Wires::Vanilla);
    tripwire_line(&mut t);
    let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
    let b = t.sim.summon_mob("bat", [2.5, 1.0, 0.5], &opts).expect("a bat");
    t.sim.run(5);
    assert!(t.sim.entities().iter().any(|e| e.uid == b && e.alive && e.pos[1] < 1.5));
    assert_eq!(t.prop((2, 1, 0), "powered"), "false");
    assert_eq!(t.prop((1, 1, 0), "powered"), "false");
}

#[test]
fn cutting_a_tripwire_pulses_its_hooks() {
    let mut t = T::new(Wires::Vanilla);
    tripwire_line(&mut t);
    assert!(t.sim.mine(Pos::new(3, 1, 0)));
    assert_eq!(t.prop((4, 1, 0), "powered"), "true", "the hook takes the cut wire as pressed");
    t.sim.run(11);
    assert_eq!(t.prop((4, 1, 0), "powered"), "false");
    assert_eq!(t.prop((4, 1, 0), "attached"), "false");
    assert_eq!(t.prop((1, 1, 0), "attached"), "false");
}

fn noted(t: &T, what: &str) -> bool {
    t.sim.notes().iter().any(|n| n.what.contains(what))
}

#[test]
fn big_dripleaf_tilts_under_an_item_and_power_sets_it_back() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "dirt");
    t.put((0, 2, 0), "big_dripleaf_stem[facing=north,waterlogged=false]");
    t.put((0, 3, 0), "big_dripleaf[facing=north,tilt=none,waterlogged=false]");
    t.sim.summon_item([0.5, 4.2, 0.5], [0.0, 0.0, 0.0], "minecraft:stone", 1, 1);
    let mut n = 0;
    while t.prop((0, 3, 0), "tilt") == "none" && n < 40 {
        t.sim.run(1);
        n += 1;
    }
    assert_eq!(t.prop((0, 3, 0), "tilt"), "unstable");
    t.sim.run(9);
    assert_eq!(t.prop((0, 3, 0), "tilt"), "unstable");
    t.sim.run(1);
    assert_eq!(t.prop((0, 3, 0), "tilt"), "partial");
    t.sim.run(10);
    assert_eq!(t.prop((0, 3, 0), "tilt"), "full");
    t.sim.run(100);
    assert_eq!(t.prop((0, 3, 0), "tilt"), "none");
    // A signal sets a tilted leaf back at once.
    t.put((3, 1, 0), "dirt");
    t.put((3, 2, 0), "big_dripleaf[facing=north,tilt=partial,waterlogged=false]");
    t.place((4, 2, 0), "redstone_block");
    assert_eq!(t.prop((3, 2, 0), "tilt"), "none");
}

#[test]
fn big_dripleaf_grows_a_stem_and_falls_with_its_ground() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "dirt");
    t.put((0, 2, 0), "big_dripleaf[facing=east,tilt=none,waterlogged=false]");
    t.place((0, 3, 0), "big_dripleaf[facing=east,tilt=none,waterlogged=false]");
    assert_eq!(t.name((0, 2, 0)), "big_dripleaf_stem[facing=east,waterlogged=false]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    assert_eq!(t.name((0, 2, 0)), "big_dripleaf_stem[facing=east,waterlogged=false]", "the stem waits for its tick");
    t.sim.run(1);
    assert_eq!(t.name((0, 2, 0)), "air");
    assert_eq!(t.name((0, 3, 0)), "air", "the leaf goes at once with nothing under it");
}

#[test]
fn chorus_connects_and_falls_without_end_stone() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "end_stone");
    t.put((0, 2, 0), "chorus_plant[down=true,east=false,north=false,south=false,up=true,west=false]");
    t.put((0, 3, 0), "chorus_flower[age=0]");
    t.place((1, 2, 0), "chorus_flower[age=5]");
    assert_eq!(t.prop((0, 2, 0), "east"), "true");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    assert_eq!(t.name((0, 2, 0)), "chorus_plant[down=true,east=true,north=false,south=false,up=true,west=false]");
    t.sim.run(1);
    assert_eq!(t.name((0, 2, 0)), "air");
    t.sim.run(1);
    assert_eq!(t.name((0, 3, 0)), "air");
    assert_eq!(t.name((1, 2, 0)), "air");
}

#[test]
fn pale_moss_hangs_from_a_full_face_and_carpet_climbs_walls() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 4, 0), "stone");
    t.put((0, 3, 0), "pale_hanging_moss[tip=true]");
    t.place((0, 2, 0), "pale_hanging_moss[tip=true]");
    assert_eq!(t.prop((0, 3, 0), "tip"), "false");
    assert!(t.sim.mine(Pos::new(0, 4, 0)));
    t.sim.run(1);
    assert_eq!(t.name((0, 3, 0)), "air");
    t.sim.run(1);
    assert_eq!(t.name((0, 2, 0)), "air");
    t.put((3, 1, 0), "pale_moss_carpet[bottom=true,east=none,north=none,south=none,west=none]");
    t.place((4, 1, 0), "stone");
    assert_eq!(t.prop((3, 1, 0), "east"), "low");
    assert!(t.sim.mine(Pos::new(4, 1, 0)));
    assert_eq!(t.prop((3, 1, 0), "east"), "none");
    assert!(t.sim.mine(Pos::new(3, 0, 0)));
    assert_eq!(t.name((3, 1, 0)), "air");
}

#[test]
fn a_path_turns_to_dirt_under_a_solid_block_but_not_a_fence_gate() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "dirt_path");
    t.put((2, 1, 0), "dirt_path");
    t.place((0, 2, 0), "stone");
    t.place((2, 2, 0), "oak_fence_gate[facing=north,in_wall=false,open=false,powered=false]");
    assert_eq!(t.name((0, 1, 0)), "dirt_path");
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "dirt");
    assert_eq!(t.name((2, 1, 0)), "dirt_path");
}

#[test]
fn dripstone_thickens_and_a_stalagmite_breaks_off_its_ground() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 5, 0), "stone");
    t.put((0, 4, 0), "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
    t.place((0, 3, 0), "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
    assert_eq!(t.prop((0, 4, 0), "thickness"), "frustum");
    t.put((2, 1, 0), "pointed_dripstone[thickness=tip,vertical_direction=up,waterlogged=false]");
    assert!(t.sim.mine(Pos::new(2, 0, 0)));
    assert_eq!(t.prop((2, 1, 0), "thickness"), "tip", "it waits for its tick");
    t.sim.run(1);
    assert_eq!(t.name((2, 1, 0)), "air");
    // A stalactite whose ceiling goes waits two ticks, then falls.
    assert!(t.sim.mine(Pos::new(0, 5, 0)));
    t.sim.run(1);
    assert_eq!(t.name((0, 4, 0)), "pointed_dripstone[thickness=frustum,vertical_direction=down,waterlogged=false]");
    t.sim.run(1);
    assert_eq!(t.name((0, 4, 0)), "air");
    assert_eq!(t.name((0, 3, 0)), "air");
}

#[test]
fn a_stalactite_falls_whole_and_its_tip_carries_the_damage() {
    let mut t = T::new(Wires::Vanilla);
    let tip = "pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=true]";
    t.put((0, 12, 0), "stone");
    t.put((0, 11, 0), "pointed_dripstone[thickness=base,vertical_direction=down,waterlogged=false]");
    t.put((0, 10, 0), "pointed_dripstone[thickness=frustum,vertical_direction=down,waterlogged=false]");
    t.put((0, 9, 0), tip);
    // A stalagmite standing under it is not part of the chain.
    t.put((0, 8, 0), "pointed_dripstone[thickness=tip,vertical_direction=up,waterlogged=false]");
    t.sim.schedule_tick(Pos::new(0, 11, 0), 1);
    t.sim.run(1);
    assert_eq!(t.name((0, 11, 0)), "air");
    assert_eq!(t.name((0, 10, 0)), "air");
    // The water in the tip stays behind.
    assert_eq!(t.name((0, 9, 0)), "water[level=0]");
    assert_eq!(t.prop((0, 8, 0), "vertical_direction"), "up");
    let falling: Vec<_> = t
        .sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            rdk_sim::EntityKind::FallingBlock { state, hurts, .. } => {
                Some((t.sim.data().get(*state, "thickness").unwrap().to_string(), *hurts))
            }
            _ => None,
        })
        .collect();
    // Three long, but it hurts as one of six.
    assert_eq!(
        falling,
        [("base".to_string(), None), ("frustum".to_string(), None), ("tip".to_string(), Some((6.0, 40)))]
    );
    assert!(entity_names(&t).iter().all(|n| n.ends_with("waterlogged=false]")));
}

#[test]
fn block_events_reach_block_entities() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "decorated_pot[cracked=false,facing=north,waterlogged=false]");
    t.place((2, 1, 0), "bell[attachment=floor,facing=north,powered=false]");
    t.use_at((0, 1, 0));
    t.place((3, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((3, 1, 0));
    assert_eq!(t.prop((2, 1, 0), "powered"), "true");
    t.sim.run(1);
    assert!(!noted(&t, "block event"));
}

fn be_flag(t: &T, at: (i32, i32, i32), key: &str) -> Option<String> {
    let be = t.sim.block_entity(Pos::new(at.0, at.1, at.2))?;
    match be.nbt.as_ref()? {
        rdk_core::nbt::Nbt::Compound(m) => m.get(key).map(|v| format!("{v:?}")),
        _ => None,
    }
}

#[test]
fn a_test_block_keeps_its_power_and_a_start_block_gives_its_own() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "test_block[mode=fail]");
    t.place((1, 1, 0), "lever[face=floor,facing=east]");
    assert_eq!(be_flag(&t, (0, 1, 0), "powered"), None);
    t.use_at((1, 1, 0));
    assert_eq!(be_flag(&t, (0, 1, 0), "powered"), Some("Byte(1)".into()));
    assert_eq!(be_flag(&t, (0, 1, 0), "mode"), Some("String(\"fail\")".into()));
    assert!(noted(&t, "test block is triggered"));
    t.use_at((1, 1, 0));
    assert_eq!(be_flag(&t, (0, 1, 0), "powered"), Some("Byte(0)".into()));

    // A start block is powered only by a running test, here by its saved tag; it is no signal
    // source, but powers what reads its signal, until its tick resets it.
    t.place((4, 1, 0), "test_block[mode=start]");
    let tag = rdk_core::nbt::from_snbt(r#"{mode:"start",powered:1b,message:""}"#).unwrap();
    t.sim.load_block_entity(Pos::new(4, 1, 0), tag);
    t.place((5, 1, 0), "redstone_lamp[lit=false]");
    assert_eq!(t.prop((5, 1, 0), "lit"), "true");
    t.place((3, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((3, 1, 0));
    assert_eq!(be_flag(&t, (4, 1, 0), "powered"), Some("Byte(1)".into()), "a signal does not trigger a start block");
    t.sim.schedule_tick(Pos::new(4, 1, 0), 1);
    t.sim.run(1);
    assert_eq!(be_flag(&t, (4, 1, 0), "powered"), Some("Byte(0)".into()));
    t.sim.run(4);
    assert_eq!(t.prop((5, 1, 0), "lit"), "false");
}

#[test]
fn a_structure_block_keeps_its_power_and_without_a_name_does_nothing() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "structure_block[mode=load]");
    t.place((1, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((1, 1, 0));
    assert_eq!(be_flag(&t, (0, 1, 0), "powered"), Some("Byte(1)".into()));
    assert_eq!(be_flag(&t, (0, 1, 0), "mode"), Some("String(\"LOAD\")".into()));
    t.use_at((1, 1, 0));
    assert_eq!(be_flag(&t, (0, 1, 0), "powered"), Some("Byte(0)".into()));

    // A corner block does nothing in the world.
    t.place((4, 1, 0), "structure_block[mode=corner]");
    t.place((5, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((5, 1, 0));
    assert_eq!(be_flag(&t, (4, 1, 0), "powered"), Some("Byte(1)".into()));
    assert_eq!(t.sim.notes().iter().filter(|n| n.what.contains("structure")).count(), 0);
}

/// The data holds a moved block's shapes as at the origin, where pointed dripstone sits 2 pixels
/// toward the north west: its hanging tip, `Block.column(6, 5, 16)`, spans 5 to 11 pixels.
#[test]
fn the_data_holds_offset_shapes_as_at_the_origin() {
    let t = T::new(Wires::Vanilla);
    let tip = t.s("pointed_dripstone[thickness=tip,vertical_direction=down,waterlogged=false]");
    let b = t.sim.data().boxes(tip);
    assert_eq!(b.len(), 1);
    assert_eq!([b[0][0], b[0][2], b[0][3], b[0][5]], [3.0 / 16.0, 3.0 / 16.0, 9.0 / 16.0, 9.0 / 16.0]);
}

#[test]
fn a_long_stalactite_hurts_by_its_length() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 20, 0), "stone");
    t.put((0, 19, 0), "pointed_dripstone[thickness=base,vertical_direction=down,waterlogged=false]");
    for y in 13..19 {
        t.put((0, y, 0), "pointed_dripstone[thickness=middle,vertical_direction=down,waterlogged=false]");
    }
    t.put((0, 12, 0), "pointed_dripstone[thickness=frustum,vertical_direction=down,waterlogged=false]");
    t.put((0, 11, 0), "pointed_dripstone[thickness=tip_merge,vertical_direction=down,waterlogged=false]");
    t.sim.schedule_tick(Pos::new(0, 19, 0), 1);
    t.sim.run(1);
    let hurts: Vec<_> = t
        .sim
        .entities()
        .iter()
        .filter_map(|e| match &e.kind {
            rdk_sim::EntityKind::FallingBlock { hurts: Some(h), .. } => Some(*h),
            _ => None,
        })
        .collect();
    // A merged tip ends the chain too.
    assert_eq!(hurts, [(9.0, 40)]);
    assert_eq!(t.sim.entities().len(), 9);
}

#[test]
fn coral_out_of_water_dies() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "tube_coral_block");
    t.place((1, 1, 0), "stone");
    t.place((3, 1, 0), "tube_coral[waterlogged=false]");
    t.put((5, 1, 0), "stone");
    t.place((6, 1, 0), "tube_coral_wall_fan[facing=east,waterlogged=false]");
    t.place((8, 1, 0), "tube_coral_fan[waterlogged=true]");
    assert!(noted(&t, "drawn by chance, 60 to 99 ticks"));
    t.sim.run(59);
    assert_eq!(t.name((0, 1, 0)), "tube_coral_block");
    assert_eq!(t.name((3, 1, 0)), "tube_coral[waterlogged=false]");
    t.sim.run(40);
    assert_eq!(t.name((0, 1, 0)), "dead_tube_coral_block");
    assert_eq!(t.name((3, 1, 0)), "dead_tube_coral[waterlogged=false]");
    assert_eq!(t.name((6, 1, 0)), "dead_tube_coral_wall_fan[facing=east,waterlogged=false]");
    assert_eq!(t.name((8, 1, 0)), "tube_coral_fan[waterlogged=true]");
}

#[test]
fn frogspawn_and_sniffer_eggs_hatch_within_their_waits() {
    let mut t = T::new(Wires::Vanilla);
    for x in -1..=1 {
        for z in -1..=1 {
            t.put((x, 1, z), "stone");
        }
    }
    t.put((0, 1, 0), "water[level=0]");
    t.place((0, 2, 0), "frogspawn");
    t.put((4, 1, 0), "moss_block");
    t.place((4, 2, 0), "sniffer_egg[hatch=0]");
    t.place((6, 1, 0), "sniffer_egg[hatch=0]");
    t.sim.run(3599);
    assert_eq!(t.name((0, 2, 0)), "frogspawn");
    assert_eq!(t.prop((4, 2, 0), "hatch"), "0");
    t.sim.run(700);
    assert_eq!(t.prop((4, 2, 0), "hatch"), "1", "a boosted egg cracks after 4000 to 4299 ticks");
    t.sim.run(3700);
    assert_eq!(t.prop((4, 2, 0), "hatch"), "1");
    assert_eq!(t.prop((6, 1, 0), "hatch"), "0", "an egg on stone waits at least 8000 ticks");
    t.sim.run(600);
    assert_eq!(t.prop((4, 2, 0), "hatch"), "2");
    assert_eq!(t.prop((6, 1, 0), "hatch"), "1");
    t.sim.run(3402);
    assert_eq!(t.name((0, 2, 0)), "air", "frogspawn hatches within 11999 ticks");
    assert!(noted(&t, "tadpoles"));
    t.sim.run(900);
    assert_eq!(t.name((4, 2, 0)), "air");
    assert!(noted(&t, "sniffer"));
}

#[test]
fn potent_sulfur_follows_the_water_above_and_what_lies_below() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "magma_block");
    t.put((0, 2, 0), "potent_sulfur[potent_sulfur_state=dry]");
    t.put((3, 1, 0), "lava[level=0]");
    t.put((3, 2, 0), "potent_sulfur[potent_sulfur_state=dry]");
    t.put((6, 2, 0), "potent_sulfur[potent_sulfur_state=dry]");
    t.place((0, 3, 0), "water[level=0]");
    t.place((3, 3, 0), "water[level=0]");
    t.place((6, 3, 0), "water[level=0]");
    assert_eq!(t.prop((0, 2, 0), "potent_sulfur_state"), "dormant");
    assert_eq!(t.prop((3, 2, 0), "potent_sulfur_state"), "continuous");
    assert_eq!(t.prop((6, 2, 0), "potent_sulfur_state"), "wet");
    t.sim.run(1);
    assert!(!noted(&t, "block event"), "the eruption's block event is the sulfur's own");
    t.put((8, 1, 0), "sand");
    t.place((8, 2, 0), "turtle_egg[eggs=1,hatch=0]");
    assert!(!noted(&t, "being placed"));
}

fn notes_of(t: &T) -> Vec<String> {
    t.sim.notes().iter().map(|n| format!("{:?} {}", n.pos, n.what)).collect()
}

#[test]
fn a_powered_lightning_rod_turns_off_after_eight_ticks_and_updates_its_support() {
    let mut t = T::new(Wires::Vanilla);
    t.put((1, 0, 0), "redstone_lamp[lit=true]");
    t.place((0, 1, 0), "lightning_rod[facing=up,powered=true,waterlogged=false]");
    t.sim.run(7);
    assert_eq!(t.prop((0, 1, 0), "powered"), "true");
    t.sim.run(1);
    assert_eq!(t.prop((0, 1, 0), "powered"), "false");
    assert_eq!(t.prop((1, 0, 0), "lit"), "true", "the lamp waits four ticks");
    t.sim.run(4);
    assert_eq!(t.prop((1, 0, 0), "lit"), "false", "the rod updated the block it stands on");
}

#[test]
fn removing_a_powered_lightning_rod_updates_its_support() {
    let mut t = T::new(Wires::Vanilla);
    t.put((1, 0, 0), "redstone_lamp[lit=true]");
    t.put((0, 1, 0), "lightning_rod[facing=up,powered=true,waterlogged=false]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(4);
    assert_eq!(t.prop((1, 0, 0), "lit"), "false");
}

#[test]
fn a_sponge_soaks_up_water_six_steps_deep_and_turns_wet() {
    let mut t = T::new(Wires::Vanilla);
    for x in 1..=8 {
        t.put((x, 1, 0), "water[level=0]");
    }
    t.put((0, 1, 1), "kelp[age=0]");
    t.put((0, 2, 0), "oak_slab[type=bottom,waterlogged=true]");
    t.place((0, 1, 0), "sponge");
    assert_eq!(t.name((0, 1, 0)), "wet_sponge");
    for x in 1..=6 {
        assert_eq!(t.name((x, 1, 0)), "air", "x {x}");
    }
    assert_eq!(t.prop((7, 1, 0), "level"), "0", "seven steps away is out of reach");
    assert_eq!(t.name((0, 1, 1)), "air");
    assert!(t.sim.take_dropped().iter().any(|d| d.state.starts_with("kelp")));
    assert_eq!(t.prop((0, 2, 0), "waterlogged"), "false");
}

#[test]
fn a_sponge_without_water_stays_dry_until_water_comes_next_to_it() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "sponge");
    assert_eq!(t.name((0, 1, 0)), "sponge");
    t.put((1, 1, 0), "water[level=0]");
    t.place((0, 1, 1), "stone");
    assert_eq!(t.name((0, 1, 0)), "wet_sponge", "a neighbour update makes it look again");
    assert_eq!(t.name((1, 1, 0)), "air");
    t.place((0, 2, 0), "wet_sponge");
    assert_eq!(t.name((0, 2, 0)), "wet_sponge", "water does not evaporate in the overworld");
}

#[test]
fn a_lectern_turns_off_on_its_tick_and_updates_below_when_removed_powered() {
    let mut t = T::new(Wires::Vanilla);
    t.put((1, 0, 0), "redstone_lamp[lit=true]");
    t.put((0, 1, 0), "lectern[facing=north,has_book=true,powered=true]");
    t.sim.schedule_tick(Pos::new(0, 1, 0), 2);
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 0), "powered"), "false");
    t.sim.run(4);
    assert_eq!(t.prop((1, 0, 0), "lit"), "false");

    t.put((1, 0, 0), "redstone_lamp[lit=true]");
    t.put((0, 1, 0), "lectern[facing=north,has_book=false,powered=true]");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(4);
    assert_eq!(t.prop((1, 0, 0), "lit"), "false");
}

fn comparator_through_stone(t: &mut T, block: &str) {
    t.put((0, 1, 0), block);
    t.put((0, 1, 1), "stone");
    t.place((0, 1, 2), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 3), "redstone_wire");
    t.sim.run(4);
}

#[test]
fn removing_a_statue_or_a_pot_tells_comparators_through_a_block() {
    let mut t = T::new(Wires::Vanilla);
    comparator_through_stone(&mut t, "copper_golem_statue[copper_golem_pose=sitting,facing=north,waterlogged=false]");
    assert_eq!(t.prop((0, 1, 3), "power"), "2");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 3), "power"), "0");

    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "decorated_pot[cracked=false,facing=north,waterlogged=false]");
    let tag = rdk_core::nbt::from_snbt(r#"{item:{id:"minecraft:shears",count:1}}"#).unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.put((0, 1, 1), "stone");
    t.place((0, 1, 2), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 3), "redstone_wire");
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 3), "power"), "15");
    assert!(t.sim.mine(Pos::new(0, 1, 0)));
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 3), "power"), "0");
}

#[test]
fn a_creaking_heart_between_logs_wakes_from_uprooted_a_tick_after_a_shape_update() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "pale_oak_log[axis=y]");
    t.put((0, 2, 0), "creaking_heart[axis=y,creaking_heart_state=uprooted,natural=false]");
    t.place((0, 3, 0), "pale_oak_log[axis=x]");
    t.sim.run(1);
    assert_eq!(t.prop((0, 2, 0), "creaking_heart_state"), "uprooted", "a log across the heart does not count");
    t.sim.set(Pos::new(0, 3, 0), t.s("pale_oak_log[axis=y]"));
    t.sim.run(1);
    assert_eq!(t.prop((0, 2, 0), "creaking_heart_state"), "dormant");
}

#[test]
fn a_copper_chest_takes_the_oxidation_of_its_other_half_and_keeps_its_items() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "copper_chest[facing=north,type=left,waterlogged=false]");
    t.put((1, 1, 0), "copper_chest[facing=north,type=right,waterlogged=false]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:stone", 64));
    t.sim.set(Pos::new(1, 1, 0), t.s("exposed_copper_chest[facing=north,type=right,waterlogged=false]"));
    assert_eq!(t.name((0, 1, 0)), "exposed_copper_chest[facing=north,type=left,waterlogged=false]");
    let be = t.sim.block_entity(Pos::new(0, 1, 0)).expect("kept");
    match &be.data {
        rdk_sim::world::Data::Container(inv) => assert_eq!(inv.items[0].as_ref().map(|s| s.count), Some(64)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn chests_barrels_and_ender_chests_recheck_with_nobody_inside() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "chest[facing=north,type=single,waterlogged=false]");
    t.put((2, 1, 0), "barrel[facing=up,open=false]");
    t.put((4, 1, 0), "ender_chest[facing=north,waterlogged=false]");
    t.put((6, 1, 0), "trapped_chest[facing=north,type=single,waterlogged=false]");
    t.put((7, 1, 0), "redstone_lamp[lit=true]");
    for x in [0, 2, 4, 6] {
        t.sim.schedule_tick(Pos::new(x, 1, 0), 1);
    }
    t.sim.run(6);
    assert!(t.sim.scheduled().is_empty(), "with no openers none checks again");
    assert_eq!(t.prop((7, 1, 0), "lit"), "true", "the trapped chest's count did not change");
    assert!(notes_of(&t).is_empty(), "{:?}", notes_of(&t));
}

#[test]
fn suspicious_sand_falls_and_vanishes_where_it_lands() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 3, 0), "suspicious_sand[dusted=0]");
    t.sim.run(1);
    assert_eq!(t.name((0, 3, 0)), "suspicious_sand[dusted=0]");
    t.sim.run(1);
    assert_eq!(t.name((0, 3, 0)), "air");
    t.sim.run(20);
    assert_eq!(t.name((0, 1, 0)), "air");
    assert!(t.sim.entities().is_empty());
    t.put((0, 1, 1), "suspicious_gravel[dusted=0]");
    t.place((1, 1, 1), "stone");
    t.sim.run(2);
    assert_eq!(t.name((0, 1, 1)), "suspicious_gravel[dusted=0]", "it rests on the floor");
}

#[test]
fn fire_beside_a_beehive_sends_its_bees_out() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "beehive[facing=north,honey_level=0]");
    let tag = rdk_core::nbt::from_snbt(
        r#"{bees:[{entity_data:{id:"minecraft:bee"},min_ticks_in_hive:600,ticks_in_hive:0}]}"#,
    )
    .unwrap();
    t.sim.load_block_entity(Pos::new(0, 1, 0), tag);
    t.place((1, 1, 0), "fire");
    let bee = |e: &&rdk_sim::Entity| matches!(&e.kind, rdk_sim::EntityKind::Living(l) if l.id == "minecraft:bee");
    assert_eq!(t.sim.entities().iter().filter(bee).count(), 1, "the bee is out");
    let left = match t.sim.block_entity(Pos::new(0, 1, 0)).and_then(|b| b.nbt.clone()) {
        Some(rdk_core::nbt::Nbt::Compound(m)) => m.get("bees").cloned(),
        _ => None,
    };
    assert!(matches!(&left, Some(rdk_core::nbt::Nbt::List(l)) if l.is_empty()), "{left:?}");
}

fn command_block(t: &mut T, at: (i32, i32, i32), state: &str, tag: &str) {
    t.put(at, state);
    t.sim.load_block_entity(Pos::new(at.0, at.1, at.2), rdk_core::nbt::from_snbt(tag).unwrap());
}

fn success_count(t: &T, at: (i32, i32, i32)) -> Option<i32> {
    match t.sim.block_entity(Pos::new(at.0, at.1, at.2))?.nbt.as_ref()? {
        rdk_core::nbt::Nbt::Compound(m) => match m.get("SuccessCount")? {
            rdk_core::nbt::Nbt::Int(n) => Some(*n),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn a_command_block_runs_its_chain_a_tick_after_power_and_comparators_read_its_success() {
    let mut t = T::new(Wires::Vanilla);
    command_block(&mut t, (0, 1, 0), "command_block[conditional=false,facing=east]", r#"{Command:"Searge"}"#);
    command_block(&mut t, (1, 1, 0), "chain_command_block[conditional=true,facing=east]", r#"{Command:"searge",auto:1b}"#);
    command_block(&mut t, (2, 1, 0), "chain_command_block[conditional=false,facing=east]", r#"{Command:"reload",auto:1b}"#);
    command_block(&mut t, (3, 1, 0), "chain_command_block[conditional=true,facing=east]", r#"{Command:"Searge",auto:1b}"#);
    t.put((4, 1, 0), "chain_command_block[conditional=false,facing=east]");
    t.place((0, 1, 1), "comparator[facing=north,mode=compare,powered=false]");
    t.place((0, 1, 2), "redstone_wire");
    t.place((-1, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((-1, 1, 0));
    assert_eq!(success_count(&t, (0, 1, 0)), None, "it runs a tick later");
    t.sim.run(1);
    assert_eq!(success_count(&t, (0, 1, 0)), Some(1));
    assert_eq!(success_count(&t, (1, 1, 0)), Some(1), "its condition behind it is met");
    assert_eq!(success_count(&t, (2, 1, 0)), Some(0), "a command the simulator cannot run fails");
    assert_eq!(success_count(&t, (3, 1, 0)), Some(0), "the block behind failed");
    assert_eq!(success_count(&t, (4, 1, 0)), Some(0), "a chain block made in the world is automatic");
    assert!(notes_of(&t).iter().any(|n| n.contains("reload")));
    t.sim.run(2);
    assert_eq!(t.prop((0, 1, 2), "power"), "1");
}

#[test]
fn a_repeating_command_block_runs_every_tick_while_powered() {
    let mut t = T::new(Wires::Vanilla);
    command_block(&mut t, (0, 1, 0), "repeating_command_block[conditional=false,facing=east]", r#"{Command:""}"#);
    command_block(&mut t, (1, 1, 0), "chain_command_block[conditional=false,facing=east]", r#"{Command:"Searge",auto:1b,SuccessCount:0}"#);
    t.place((-1, 1, 0), "lever[face=floor,facing=east]");
    t.use_at((-1, 1, 0));
    t.sim.run(1);
    assert_eq!(success_count(&t, (0, 1, 0)), Some(0));
    assert_eq!(success_count(&t, (1, 1, 0)), Some(1));
    assert_eq!(t.sim.scheduled().len(), 1, "it ticks again");
    t.use_at((-1, 1, 0));
    t.sim.run(1);
    assert!(t.sim.scheduled().is_empty(), "unpowered and not automatic, it stops");
}

/// The kinds of the entities alive, as short names: `falling:<block>` or `item:<item>`.
fn entity_names(t: &T) -> Vec<String> {
    t.sim
        .entities()
        .iter()
        .map(|e| match &e.kind {
            rdk_sim::EntityKind::FallingBlock { state, .. } => format!("falling:{}", t.sim.data().name(*state)),
            rdk_sim::EntityKind::Item { stack, .. } => format!("item:{}", stack.item.trim_start_matches("minecraft:")),
            rdk_sim::EntityKind::Minecart(c) => format!("minecart:{}", c.kind.id().trim_start_matches("minecraft:")),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn sand_landing_on_a_torch_drops_as_an_item() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "torch");
    t.place((0, 3, 0), "sand");
    // Falls on tick 2; two blocks down, the tenth entity tick reaches the stone, in the torch.
    t.sim.run(10);
    assert_eq!(entity_names(&t), ["falling:sand"]);
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "torch", "a torch cannot be replaced");
    assert_eq!(entity_names(&t), ["item:sand"]);
}

#[test]
fn concrete_powder_falling_into_water_hardens() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "water");
    t.place((0, 4, 0), "white_concrete_powder");
    // Once its feet are below y 2 it stands in the water, which counts as landing.
    t.sim.run(10);
    assert_eq!(t.name((0, 1, 0)), "water[level=0]");
    t.sim.run(1);
    assert_eq!(t.name((0, 1, 0)), "white_concrete");
    assert!(t.sim.entities().is_empty());
}

#[test]
fn fast_concrete_powder_stops_in_water_it_passes_through() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 60, 0), "white_concrete_powder");
    t.put((0, 6, 0), "oak_sign[rotation=0,waterlogged=true]");
    // Faster than a block a tick, its 61st tick takes it from y 7.42 past the sign's water to
    // 5.99; the ray back finds the water, where the sign cannot be replaced.
    t.sim.run(62);
    assert_eq!(entity_names(&t), ["falling:white_concrete_powder"]);
    t.sim.run(1);
    assert_eq!(entity_names(&t), ["item:white_concrete_powder"]);
    assert_eq!(t.name((0, 6, 0)), "oak_sign[rotation=0,waterlogged=true]");
    assert_eq!(t.name((0, 1, 0)), "air");
}

#[test]
fn the_dragon_egg_waits_five_ticks_to_fall() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 3, 0), "dragon_egg");
    t.sim.run(4);
    assert_eq!(t.name((0, 3, 0)), "dragon_egg");
    t.sim.run(1);
    assert_eq!(t.name((0, 3, 0)), "air");
}

#[test]
fn sand_replaces_one_snow_layer_but_not_two() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "snow[layers=1]");
    t.put((2, 1, 0), "snow[layers=2]");
    t.place((0, 3, 0), "sand");
    t.place((2, 3, 0), "sand");
    t.sim.run(20);
    assert_eq!(t.name((0, 1, 0)), "sand");
    assert_eq!(t.name((2, 1, 0)), "snow[layers=2]", "only a single layer can be replaced");
    assert_eq!(entity_names(&t), ["item:sand"]);
}

#[test]
fn sand_stands_on_powder_snow_unless_it_falls_far() {
    let mut t = T::new(Wires::Vanilla);
    t.put((0, 1, 0), "powder_snow");
    t.put((2, 1, 0), "powder_snow");
    t.place((0, 4, 0), "sand");
    // From four blocks up it has fallen more than 2.5 and meets the snow's lower falling shape.
    t.place((2, 6, 0), "sand");
    t.sim.run(30);
    assert_eq!(t.name((0, 2, 0)), "sand");
    assert_eq!(t.name((2, 1, 0)), "powder_snow");
    assert_eq!(t.name((2, 2, 0)), "air");
    assert_eq!(entity_names(&t), ["item:sand"]);
}

#[test]
fn a_falling_anvil_cracks_by_chance_and_a_damaged_one_breaks() {
    // Two blocks down, `fallDistanceInt` is 1: one in ten cracks.
    let (mut cracked, mut broken) = (0, 0);
    for seed in 0..400 {
        let mut t = T::new(Wires::Vanilla);
        t.sim.seed(seed);
        t.place((0, 3, 0), "anvil[facing=east]");
        t.place((2, 3, 0), "damaged_anvil[facing=east]");
        t.sim.run(20);
        match t.name((0, 1, 0)).as_str() {
            "chipped_anvil[facing=east]" => cracked += 1,
            other => assert_eq!(other, "anvil[facing=east]"),
        }
        match t.name((2, 1, 0)).as_str() {
            "air" => broken += 1,
            other => assert_eq!(other, "damaged_anvil[facing=east]"),
        }
        assert!(t.sim.entities().is_empty(), "a broken anvil drops nothing");
        let noted = t.sim.notes().iter().filter(|n| n.what.contains("anvil cracked")).count();
        assert_eq!(noted, (t.name((0, 1, 0)) != "anvil[facing=east]") as usize + (t.name((2, 1, 0)) == "air") as usize);
    }
    assert!((20..=60).contains(&cracked), "{cracked} of 400 cracked");
    assert!((20..=60).contains(&broken), "{broken} of 400 broke");
}

#[test]
fn a_falling_block_is_in_the_way_of_placing() {
    let mut t = T::new(Wires::Vanilla);
    t.place((0, 10, 0), "sand");
    t.sim.run(3);
    let stone = t.s("stone");
    assert_eq!(t.sim.place(Pos::new(0, 9, 0), stone), None);
    assert!(t.sim.place(Pos::new(0, 8, 0), stone).is_some());
}

#[test]
fn sand_falling_into_the_void_drops_after_a_hundred_ticks() {
    let mut t = T::new(Wires::Vanilla);
    t.place((40, 0, 0), "sand");
    // Below the world after 69 ticks, but it gives up only when its time passes 100.
    t.sim.run(101);
    assert_eq!(entity_names(&t), ["falling:sand"]);
    t.sim.run(1);
    assert_eq!(entity_names(&t), ["item:sand"]);
}

/// Walls around a channel from (0, 1, 0) to (3, 1, 0), so that a fluid in it flows one way.
fn channel(t: &mut T) {
    for x in -1..=4 {
        t.put((x, 1, -1), "stone");
        t.put((x, 1, 1), "stone");
    }
    t.put((-1, 1, 0), "stone");
    t.put((4, 1, 0), "stone");
}

/// `FlowingFluid.spreadTo`: water and lava alike break a block with its drops
/// (`Level.destroyBlock(pos, true)`), which leaves air, and then flow in. Breaking is heard
/// (`BLOCK_DESTROY`).
#[test]
fn flowing_water_and_lava_break_what_is_in_their_way_and_then_flow_in() {
    for fluid in ["water[level=0]", "lava[level=0]"] {
        let mut t = T::new(Wires::Vanilla);
        channel(&mut t);
        t.place((1, 1, 0), "redstone_wire[east=none,north=none,power=0,south=none,west=none]");
        t.put((0, 1, 0), fluid);
        t.put((1, 3, 0), "sculk_sensor");
        t.sim.watch(vec![Area::new(Pos::new(1, 1, 0), Pos::new(1, 1, 0))]);
        t.sim.set(Pos::new(0, 1, 0), t.s("air"));
        t.sim.set(Pos::new(0, 1, 0), t.s(fluid));
        t.sim.take_changes();
        let dust = |e: &&rdk_sim::Entity| {
            matches!(&e.kind, rdk_sim::EntityKind::Item { stack, .. } if stack.item == "minecraft:redstone")
        };
        // The dust that lava lets drop burns in it soon after.
        let (mut heard, mut dropped) = (false, 0);
        for _ in 0..34 {
            t.sim.run(1);
            heard |= t.prop((1, 3, 0), "sculk_sensor_phase") == "active";
            dropped = dropped.max(t.sim.entities().iter().filter(dust).count());
        }
        assert!(heard, "{fluid}");
        let to: Vec<String> = t.sim.take_changes().iter().map(|c| t.sim.data().name(c.to).to_string()).collect();
        assert_eq!(to[0], "air", "{fluid}: {to:?}");
        assert!(to[1].starts_with(fluid.split('[').next().unwrap()), "{to:?}");
        assert!(t.name((1, 1, 0)).starts_with(fluid.split('[').next().unwrap()), "{}", t.name((1, 1, 0)));
        assert_eq!(dropped, 1, "{fluid}");
    }
}

/// `LavaFluid.isFastLava` in the Nether: a step every 10 ticks, losing one level a block, where
/// the overworld's takes 30 and loses two.
#[test]
fn lava_in_the_nether_flows_fast_and_far() {
    for (dimension, delay, next) in
        [(rdk_sim::Dimension::Overworld, 30, "level=2"), (rdk_sim::Dimension::TheNether, 10, "level=1")]
    {
        let mut rules = Rules::detect(&data());
        rules.set_dimension(&data(), dimension);
        let mut t = T::with(rules);
        channel(&mut t);
        t.place((0, 1, 0), "lava[level=0]");
        t.sim.run(delay - 1);
        assert_eq!(t.name((1, 1, 0)), "air", "{dimension:?}");
        t.sim.run(1);
        assert!(t.name((1, 1, 0)).contains(next), "{dimension:?}: {}", t.name((1, 1, 0)));
    }
}

/// `BucketItem.emptyContents` where `WATER_EVAPORATES`: the bucket empties and no water is left.
#[test]
fn a_dispensed_water_bucket_dries_up_in_the_nether() {
    let mut rules = Rules::detect(&data());
    rules.set_dimension(&data(), rdk_sim::Dimension::TheNether);
    let mut t = T::with(rules);
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:water_bucket", 1));
    t.place((0, 1, 1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, 1));
    t.sim.run(5);
    assert_eq!(t.name((1, 1, 0)), "air");
    assert_eq!(dispenser_items(&t, (0, 1, 0)), vec![("bucket".to_string(), 1)]);
}

/// `DaylightDetectorBlock.getTicker` gives none in a dimension without sky light, so an inverted
/// detector, which would read 15 there, stays as it was put.
#[test]
fn a_daylight_detector_does_not_tick_in_the_nether() {
    let mut rules = Rules::detect(&data());
    rules.set_dimension(&data(), rdk_sim::Dimension::TheNether);
    let mut t = T::with(rules);
    t.put((0, 1, 0), "daylight_detector[inverted=true,power=3]");
    t.sim.run(41);
    assert_eq!(t.prop((0, 1, 0), "power"), "3");
}

/// `FallingBlockEntity.causeFallDamage`: an anvil deals `floor(ceil(fall - 1) * 2)` to the
/// living entity it lands on, 4 after the 2.5 blocks down to a slab. Sand deals none.
#[test]
fn a_falling_anvil_hurts_what_it_lands_on() {
    for (block, hurts) in [("anvil[facing=north]", true), ("sand", false)] {
        let mut t = T::new(Wires::Vanilla);
        let opts = rdk_sim::MobOptions { reason: None, no_ai: true, ..Default::default() };
        t.put((0, 1, 0), "smooth_stone_slab[type=bottom]");
        let cow = t.sim.summon_mob("cow", [0.5, 1.5, 0.5], &opts).expect("a cow");
        t.place((0, 4, 0), block);
        t.sim.run(25);
        assert_eq!(t.sim.living_by_id(cow).unwrap().health, if hurts { 6.0 } else { 10.0 }, "{block}");
    }
}

/// The game data with one game rule set.
fn data_with_rule(rule: &str, on: bool) -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let mut d = GameData::from_json(&std::fs::read_to_string(path).expect("game data")).expect("game data");
    d.settings.game_rules.insert(rule.into(), on.to_string());
    d
}

/// `FallingBlockEntity.tick` drops nothing with `entity_drops` off.
#[test]
fn a_broken_falling_block_drops_only_with_entity_drops() {
    for on in [true, false] {
        let d = data_with_rule("entity_drops", on);
        let rules = Rules::detect(&d);
        let mut sim = Sim::new(Arc::new(d), rules);
        let id = |sim: &Sim, s: &str| sim.data().id_of(&BlockState::parse(s).unwrap()).unwrap();
        let (slab, sand) = (id(&sim, "smooth_stone_slab[type=bottom]"), id(&sim, "sand"));
        sim.put(Pos::new(0, 1, 0), slab);
        sim.place(Pos::new(0, 3, 0), sand).expect("placeable");
        sim.run(25);
        assert_eq!(sim.entities().iter().filter(|e| e.alive).count(), on as usize);
    }
}

/// `DirectionalPlaceContext.canPlace` asks `SnowLayerBlock.canBeReplaced`, true for one layer only.
#[test]
fn a_dispensed_shulker_box_replaces_a_single_snow_layer_only() {
    for (layers, placed) in [(1, true), (2, false)] {
        let mut t = T::new(Wires::Vanilla);
        t.place((0, 1, 0), "dispenser[facing=east]");
        t.put((1, 1, 0), &format!("snow[layers={layers}]"));
        t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:shulker_box", 1));
        t.place((0, 1, 1), "lever[face=floor,facing=east]");
        t.use_at((0, 1, 1));
        t.sim.run(5);
        assert_eq!(t.name((1, 1, 0)).starts_with("shulker_box"), placed, "{layers} layers");
        assert_eq!(dispenser_items(&t, (0, 1, 0)).is_empty(), placed);
    }
}

/// `ServerExplosion.canTriggerBlocks`: a breeze's wind charge flips no lever with `mob_griefing`
/// off, a player's does.
#[test]
fn a_breezes_wind_charge_triggers_blocks_only_with_mob_griefing() {
    for (breeze, griefing, flips) in [(true, true, true), (true, false, false), (false, false, true)] {
        let d = data_with_rule("mob_griefing", griefing);
        let rules = Rules::detect(&d);
        let mut sim = Sim::new(Arc::new(d), rules);
        let id = |sim: &Sim, s: &str| sim.data().id_of(&BlockState::parse(s).unwrap()).unwrap();
        let (stone, lever) = (id(&sim, "stone"), id(&sim, "lever[face=floor,facing=north,powered=false]"));
        for (x, y) in [(3, 1), (3, 2), (2, 0)] {
            sim.put(Pos::new(x, y, 0), stone);
        }
        sim.put(Pos::new(2, 1, 0), lever);
        let c = sim.summon_breeze_wind_charge([0.5, 1.8, 0.5], [0.5, 0.0, 0.0]);
        for e in sim.entities_mut_for_tests() {
            if let rdk_sim::EntityKind::WindCharge { breeze: b, .. } = &mut e.kind {
                *b = breeze;
            }
        }
        sim.run(20);
        assert!(!sim.entities().iter().any(|e| e.uid == c && e.alive), "it burst");
        let on = sim.data().get(sim.get(Pos::new(2, 1, 0)), "powered") == Some("true");
        assert_eq!(on, flips, "breeze {breeze}, griefing {griefing}");
    }
}

/// `Level.getEntities` passes spectators by: a wire one stands in lets go as if it were not there,
/// a piston leaves it where it is, and a falling anvil hurts neither it nor a creative player.
#[test]
fn spectators_hold_no_tripwire_and_are_not_pushed_or_crushed() {
    let ghost = rdk_sim::PlayerOptions { spectator: true, ..Default::default() };
    let mut t = T::new(Wires::Vanilla);
    tripwire_line(&mut t);
    t.sim.summon_item([2.5, 1.5, 0.5], [0.0, 0.0, 0.0], "minecraft:stone", 1, 1);
    t.sim.add_player([2.5, 1.0, 0.5], &ghost);
    t.sim.run(10);
    assert_eq!(t.prop((2, 1, 0), "powered"), "true");
    assert!(t.sim.run_command(Pos::new(0, 5, 0), "kill @e[type=item]").is_empty());
    t.sim.run(11);
    assert_eq!((t.prop((2, 1, 0), "powered"), t.prop((1, 1, 0), "powered")), ("false".into(), "false".into()));

    let mut t = T::new(Wires::Vanilla);
    t.place((0, 1, 0), "piston[facing=east]");
    let p = t.sim.add_player([1.5, 1.0, 0.5], &ghost);
    t.place((0, 1, -1), "redstone_block");
    t.sim.run(4);
    assert_eq!(t.prop((0, 1, 0), "extended"), "true");
    assert_eq!(t.sim.entities().iter().find(|e| e.uid == p).unwrap().pos, [1.5, 1.0, 0.5]);

    for (creative, spectator, health) in [(false, false, 16.0), (true, false, 20.0), (false, true, 20.0)] {
        let mut t = T::new(Wires::Vanilla);
        t.put((0, 1, 0), "smooth_stone_slab[type=bottom]");
        assert!(t.sim.run_command(Pos::new(0, 9, 0), "gamerule natural_health_regeneration false").is_empty());
        let p = t.sim.add_player([0.5, 1.5, 0.5], &rdk_sim::PlayerOptions { creative, spectator, ..Default::default() });
        t.place((0, 4, 0), "anvil[facing=north]");
        t.sim.run(25);
        assert_eq!(t.sim.living_by_id(p).unwrap().health, health, "creative {creative}, spectator {spectator}");
    }
}

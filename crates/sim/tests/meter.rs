//! What the meter counts, against numbers worked out from the game's Java.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{Area, BlockState, Dir, Pos};
use rdk_sim::meter::{Counts, Work};
use rdk_sim::path::{EvaluatorKind, NodeEvaluator, PathFinder, PathMob};
use rdk_sim::{Rules, Sim, Wires};
use std::sync::{Arc, OnceLock};

fn sim() -> Sim {
    sim_with(Wires::Vanilla)
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn sim_with(wires: Wires) -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    rules.wires = wires;
    let mut sim = Sim::new(data.clone(), rules);
    sim.seed(1);
    sim
}

const fn at(x: i32, y: i32, z: i32) -> Pos {
    Pos::new(x, y, z)
}

fn put(sim: &mut Sim, pos: Pos, block: &str) {
    sim.put(pos, sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap());
}

fn floor(sim: &mut Sim) {
    for x in -4..=12 {
        for z in -4..=4 {
            put(sim, at(x, 0, z), "stone");
        }
    }
}

/// How often `work` was done by `what` at `pos`.
fn of(c: &Counts, work: Work, what: &str, pos: Pos) -> u64 {
    c.rows.iter().filter(|r| r.work == work && r.what == what && r.pos == Some(pos)).map(|r| r.idle + r.active).sum()
}

fn rows_add_up(c: &Counts) {
    for w in Work::ALL {
        let (idle, active) = c.rows.iter().filter(|r| r.work == w).fold((0, 0), |(i, a), r| (i + r.idle, a + r.active));
        assert_eq!((idle, active), (c.total_when(w, false), c.total_when(w, true)), "{w:?}");
    }
}

const LEVER: Pos = at(0, 1, 0);
const LAMP: Pos = at(1, 1, 0);

/// `LeverBlock.pull` sets the lever with flags 3 (six neighbours, six shapes) and then updates
/// around itself and around the block it stands on, six each. `RedstoneLampBlock.neighborChanged`
/// lights the lamp with flags 2: shapes only. Turned off, the lamp waits for a scheduled tick four
/// game ticks later.
#[test]
fn a_lever_and_a_lamp_send_the_updates_the_game_does() {
    let mut s = sim();
    put(&mut s, at(0, 0, 0), "stone");
    put(&mut s, LEVER, "lever[face=floor,facing=east,powered=false]");
    put(&mut s, LAMP, "redstone_lamp[lit=false]");
    s.measure(None);
    s.run(3);
    assert!(s.use_block(LEVER, Dir::North));
    s.run(2);
    let on = s.take_counts();
    rows_add_up(&on);
    assert_eq!((on.ticks_when(false), on.ticks_when(true)), (4, 1), "the tick after the click is the active one");
    assert_eq!(on.ticks.iter().find(|t| t.active).unwrap().tick, 4);
    assert_eq!(on.total(Work::NeighborUpdate), 18);
    assert_eq!(on.total(Work::ShapeUpdate), 12);
    assert_eq!(on.total_when(Work::NeighborUpdate, false), 0);
    assert_eq!(on.peak(Work::NeighborUpdate), Some((18, 4)));
    // The lamp is next to the lever and not next to the block under it.
    assert_eq!(of(&on, Work::NeighborUpdate, "redstone_lamp", LAMP), 2);
    assert_eq!(of(&on, Work::NeighborUpdate, "lever", LEVER), 1);
    assert_eq!(of(&on, Work::ShapeUpdate, "lever", LEVER), 1);
    assert_eq!(on.total(Work::BlockChange), 2);
    assert_eq!(on.total(Work::BlockTick), 0);
    // Only the lamp gives other light than before.
    assert_eq!(on.total(Work::LightCheck), 1);
    assert_eq!(of(&on, Work::LightCheck, "redstone_lamp", LAMP), 1);
    assert!(on.total(Work::LightStep) > 0);
    // Both in one chunk section, so in one packet.
    assert_eq!((on.total(Work::BlockSent), on.total(Work::BlockPacket)), (2, 1));

    s.use_block(LEVER, Dir::North);
    s.run(6);
    let off = s.take_counts();
    let active: Vec<u64> = off.ticks.iter().filter(|t| t.active).map(|t| t.tick).collect();
    assert_eq!(active, [6, 9], "the lever, then the lamp four ticks on");
    assert_eq!(off.total(Work::BlockTick), 1);
    assert_eq!(of(&off, Work::BlockTick, "redstone_lamp", LAMP), 1);
    assert_eq!((off.total(Work::NeighborUpdate), off.total(Work::ShapeUpdate)), (18, 12));
}

/// Both wire evaluators write each wire once as power arrives, though Alternate Current stores its
/// states without `Level.setBlock`.
#[test]
fn wire_changes_count_whichever_mod_makes_them() {
    for wires in [Wires::Vanilla, Wires::AlternateCurrent] {
        let mut s = sim_with(wires);
        floor(&mut s);
        put(&mut s, LEVER, "lever[face=floor,facing=east,powered=false]");
        for x in 1..=3 {
            put(&mut s, at(x, 1, 0), "redstone_wire[east=side,north=none,power=0,south=none,west=side]");
        }
        s.measure(None);
        s.use_block(LEVER, Dir::North);
        s.run(1);
        let c = s.take_counts();
        for x in 1..=3 {
            assert_eq!(of(&c, Work::BlockChange, "redstone_wire", at(x, 1, 0)), 1, "{wires:?}");
            assert_eq!(of(&c, Work::BlockSent, "redstone_wire", at(x, 1, 0)), 1, "{wires:?}");
        }
    }
}

/// `HopperBlockEntity.pushItemsTick`: a new hopper has a cooldown of -1 and so tries at once; a
/// move sets it to 8, which the seven ticks after count down and the eighth ends. One item goes in
/// on tick 1 and out on tick 9; from tick 17 on there is nothing to move, so every tick tries.
#[test]
fn a_hopper_cools_moves_and_idles_as_its_cooldown_says() {
    let mut s = sim();
    let (above, hopper, below) = (at(0, 3, 0), at(0, 2, 0), at(0, 1, 0));
    put(&mut s, above, "barrel[facing=up,open=false]");
    put(&mut s, hopper, "hopper[facing=down,enabled=true]");
    put(&mut s, below, "barrel[facing=up,open=false]");
    s.load_block_entity(above, from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1}]}"#).unwrap());
    s.measure(None);
    s.run(20);
    let c = s.take_counts();
    rows_add_up(&c);
    let n = |w| of(&c, w, "hopper", hopper);
    assert_eq!(n(Work::BlockEntityTick), 20);
    assert_eq!((n(Work::HopperMoved), n(Work::HopperCooling), n(Work::HopperIdle)), (2, 14, 4));
    // It looks into the barrel above on every try: ticks 1, 9 and 17 to 20.
    assert_eq!((n(Work::HopperPull), n(Work::HopperSearch), n(Work::ContainerSearch)), (6, 0, 0));
    assert_eq!((c.ticks_when(true), c.ticks_when(false)), (2, 18));
    assert_eq!(c.total_when(Work::HopperCooling, true), 0);
}

/// `suckInItems`: with no container above, `getEntityContainer` looks for a minecart and then,
/// unless a full block covers the hopper, `getItemsAtAndAbove` for items. An empty hopper does not
/// look where it points, and a locked one looks at nothing.
#[test]
fn what_covers_a_hopper_decides_what_it_searches() {
    let look = |cover: &str, enabled: bool| {
        let mut s = sim();
        put(&mut s, at(0, 1, 0), &format!("hopper[facing=down,enabled={enabled}]"));
        put(&mut s, at(0, 2, 0), cover);
        s.measure(None);
        s.run(10);
        let c = s.take_counts();
        let n = |w| of(&c, w, "hopper", at(0, 1, 0));
        assert_eq!(c.ticks_when(true), 0);
        [Work::HopperIdle, Work::HopperLocked, Work::ContainerSearch, Work::HopperSearch, Work::HopperPull].map(n)
    };
    assert_eq!(look("air", true), [10, 0, 10, 10, 0]);
    assert_eq!(look("stone", true), [10, 0, 10, 0, 0]);
    assert_eq!(look("composter[level=0]", true), [10, 0, 0, 0, 10]);
    assert_eq!(look("air", false), [0, 10, 0, 0, 0]);
}

/// `PistonBaseBlock.triggerEvent` answers one block event, which is sent to the players near, and
/// the head's `PistonMovingBlockEntity` ticks in the same game tick (0.5), the next (1.0) and the
/// one after, which ends it.
#[test]
fn a_piston_runs_one_event_and_its_head_ticks_three_times() {
    let mut s = sim();
    floor(&mut s);
    put(&mut s, LEVER, "lever[face=floor,facing=east,powered=false]");
    put(&mut s, LAMP, "piston[facing=east,extended=false]");
    s.measure(None);
    s.use_block(LEVER, Dir::North);
    s.run(6);
    let c = s.take_counts();
    assert_eq!((c.total(Work::BlockEvent), c.total(Work::EventPacket)), (1, 1));
    assert_eq!(of(&c, Work::BlockEvent, "piston", LAMP), 1);
    assert_eq!(c.total(Work::BlockEntityTick), 3);
    assert_eq!(of(&c, Work::BlockEntityTick, "moving_piston", at(2, 1, 0)), 3);
}

/// `ItemEntity.tick` moves an item lying still only when `(tickCount + getId()) % 4 == 0`.
/// `ServerEntity.sendChanges` looks at an item every 20 ticks and then sends one that has not
/// moved only every 60 (`tickCount % 60 == 0`).
#[test]
fn an_item_lying_still_moves_every_fourth_tick() {
    let mut s = sim();
    floor(&mut s);
    s.summon_item([0.5, 1.0, 0.5], [0.0; 3], "stone", 1, 1);
    s.run(8);
    s.measure(None);
    s.run(61);
    let c = s.take_counts();
    rows_add_up(&c);
    assert_eq!(of(&c, Work::EntityTick, "item", LEVER), 61);
    let moves = c.total(Work::EntityMove);
    assert!((15..=16).contains(&moves), "{moves}");
    assert_eq!(c.total(Work::EntityCollide), moves);
    assert_eq!(c.total(Work::EntityPacket), 2);
    assert_eq!(c.ticks_when(true), 0);
}

/// `LivingEntity.pushEntities`: each of the mobs in one place shoves each of the others.
#[test]
fn mobs_in_one_place_all_shove_each_other() {
    let mut s = sim();
    floor(&mut s);
    for _ in 0..4 {
        s.load_entity(&from_snbt("{id:\"minecraft:pig\",NoAI:1b}").unwrap(), Some([0.5, 1.0, 0.5])).unwrap();
    }
    s.measure(None);
    s.run(5);
    let c = s.take_counts();
    assert_eq!(c.total(Work::EntityTick), 20);
    assert_eq!(c.total(Work::EntityPush), 5 * 4 * 3);
    assert_eq!(of(&c, Work::EntityPush, "pig", LEVER), 60);
}

/// `PathFinder.findPath` over open floor takes the start and the five nodes to the target.
#[test]
fn a_path_search_counts_its_nodes() {
    let mut s = sim();
    floor(&mut s);
    s.measure(None);
    let mut mob = PathMob::new([0.5, 1.0, 0.5], 0.6, 1.8);
    let mut finder = PathFinder::new(NodeEvaluator::new(EvaluatorKind::Walk), 256);
    let region = (at(-16, -16, -16), at(16, 16, 16));
    let mut random = rdk_sim::LegacyRandom::new(1);
    let path = finder.find_path(&s, &mut mob, &mut random, region, &[at(5, 1, 0)], 16.0, 0, 1.0).unwrap();
    assert!(path.can_reach());
    s.run(1);
    let c = s.take_counts();
    assert_eq!((c.total(Work::PathSearch), c.total(Work::PathNode)), (1, 6));
}

/// Only what is in the measured area counts.
#[test]
fn work_outside_the_area_is_left_out() {
    let mut s = sim();
    put(&mut s, at(0, 1, 0), "hopper[facing=down,enabled=true]");
    put(&mut s, at(5, 1, 0), "hopper[facing=down,enabled=true]");
    s.measure(Some(Area::new(at(4, 0, 0), at(6, 2, 0))));
    s.run(3);
    let c = s.take_counts();
    assert_eq!(c.total(Work::BlockEntityTick), 3);
    assert_eq!(of(&c, Work::BlockEntityTick, "hopper", at(5, 1, 0)), 3);
    s.stop_measuring();
    s.run(3);
    assert_eq!(s.take_counts(), Counts::default());
}

/// A clock, a piston, a hopper line, items and mobs give the same changes, entities and random
/// draws measured or not.
#[test]
fn measuring_changes_nothing() {
    let run = |measured: bool| {
        let mut s = sim();
        floor(&mut s);
        put(&mut s, at(0, 1, 0), "observer[facing=east,powered=false]");
        put(&mut s, at(1, 1, 0), "observer[facing=west,powered=false]");
        put(&mut s, at(-1, 1, 0), "redstone_wire[east=side,north=none,power=0,south=none,west=side]");
        put(&mut s, at(-2, 1, 0), "sticky_piston[facing=up,extended=false]");
        put(&mut s, at(-2, 2, 0), "redstone_lamp[lit=false]");
        put(&mut s, at(4, 1, 0), "hopper[facing=east,enabled=true]");
        put(&mut s, at(5, 1, 0), "barrel[facing=up,open=false]");
        for i in 0..5 {
            s.summon_item([4.5, 3.0 + i as f64, 0.5], [0.0; 3], "stone", 3, 100 + i);
        }
        for i in 0..3 {
            let pig = from_snbt("{id:\"minecraft:pig\"}").unwrap();
            s.load_entity(&pig, Some([8.5 + 0.2 * i as f64, 1.0, 0.5])).unwrap();
        }
        s.watch(vec![Area::new(at(-8, 0, -8), at(16, 16, 8))]);
        if measured {
            s.measure(None);
        }
        s.place(at(2, 1, 0), s.data().id_of(&BlockState::parse("stone").unwrap()).unwrap()).unwrap();
        s.run(120);
        let light = s.block_light(at(-2, 4, 0));
        let changes: Vec<_> = s.take_changes().iter().map(|c| (c.tick, c.phase, c.pos, c.from, c.to)).collect();
        let entities: Vec<_> = s.entities().iter().map(|e| (e.uid, e.pos, e.vel)).collect();
        (changes, entities, light)
    };
    let (plain, measured) = (run(false), run(true));
    assert!(!plain.0.is_empty());
    assert_eq!(plain, measured);
}

/// Every dimension ticks once in a game tick and counts for itself.
#[test]
fn each_level_counts_its_own() {
    let data = data();
    let mut levels = rdk_sim::Levels::new(data, Rules::default());
    for (d, x) in [(rdk_sim::Dimension::Overworld, 0), (rdk_sim::Dimension::TheNether, 3)] {
        let level = levels.level(d);
        put(level, at(x, 1, 0), "hopper[facing=down,enabled=true]");
        level.measure(None);
    }
    levels.tick();
    levels.tick();
    for (d, x) in [(rdk_sim::Dimension::Overworld, 0), (rdk_sim::Dimension::TheNether, 3)] {
        let c = levels.level(d).take_counts();
        assert_eq!(c.ticks.iter().map(|t| t.tick).collect::<Vec<_>>(), [1, 2], "{d:?}");
        assert_eq!(c.total(Work::BlockEntityTick), 2);
        assert_eq!(of(&c, Work::BlockEntityTick, "hopper", at(x, 1, 0)), 2);
    }
}

/// Entities tick before block entities, so an item in a hopper's bowl is taken as it touches it
/// (`HopperBlockEntity.entityInside`). One that falls from above is within the hopper's own search,
/// which reaches a block over it, before it touches anything.
#[test]
fn an_item_in_the_bowl_of_a_hopper_is_taken_by_touch() {
    for (y, work, other) in
        [(1.7, Work::HopperTouched, Work::HopperMoved), (3.5, Work::HopperMoved, Work::HopperTouched)]
    {
        let mut s = sim();
        put(&mut s, at(0, 1, 0), "hopper[facing=down,enabled=true]");
        s.measure(None);
        s.summon_item([0.5, y, 0.5], [0.0; 3], "stone", 1, 1);
        s.run(20);
        let c = s.take_counts();
        assert_eq!((of(&c, work, "hopper", at(0, 1, 0)), c.total(other)), (1, 0), "from {y}");
        assert_eq!(c.ticks_when(true), 1);
    }
}

/// `MinecartHopper.suckInItems` looks for items above the cart, unless a container is there, and
/// then for items that touch it.
#[test]
fn a_hopper_minecart_searches_twice_in_the_open() {
    for (above, searches) in [("air", 20), ("chest", 10)] {
        let mut s = sim();
        floor(&mut s);
        put(&mut s, at(0, 2, 0), above);
        s.summon_minecart("hopper_minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
        s.measure(None);
        s.run(10);
        let c = s.take_counts();
        assert_eq!(of(&c, Work::HopperSearch, "hopper_minecart", at(0, 1, 0)), searches, "under {above}");
    }
}

/// `LiquidBlock.onPlace` schedules water's tick for 5 game ticks on (`WaterFluid.getTickDelay`),
/// and the water it spreads to ticks 5 after that.
#[test]
fn water_ticks_every_fifth_tick_as_it_spreads() {
    let mut s = sim();
    floor(&mut s);
    let water = s.data().id_of(&BlockState::parse("water[level=0]").unwrap()).unwrap();
    s.measure(None);
    s.set(at(0, 1, 0), water);
    s.run(9);
    let c = s.take_counts();
    assert_eq!((c.total(Work::FluidTick), of(&c, Work::FluidTick, "water", at(0, 1, 0))), (1, 1));
    assert_eq!(c.peak(Work::FluidTick), Some((1, 5)));
}

/// `ServerLevel.tickChunk` picks `randomTickSpeed` blocks of each section that has any to tick.
/// Lit redstone ore goes out at its first.
#[test]
fn a_section_gets_as_many_random_ticks_as_the_game_rule_says() {
    let mut rules = sim().rules().clone();
    rules.random_tick_speed = 3;
    let mut s = Sim::new(data(), rules);
    s.seed(1);
    for (x, y, z) in (0..4096).map(|n| (n % 16, n / 256, n / 16 % 16)) {
        put(&mut s, at(x, y, z), "redstone_ore[lit=true]");
    }
    s.measure(None);
    s.run(1);
    let c = s.take_counts();
    assert_eq!((c.total(Work::RandomTick), c.total(Work::BlockChange)), (3, 3));
    assert!(c.rows.iter().filter(|r| r.work == Work::RandomTick).all(|r| r.what == "redstone_ore"));
}

/// A block written as a load does is no work of the machine's, but it is light to spread.
#[test]
fn a_loaded_block_counts_for_its_light_only() {
    let mut s = sim();
    s.measure(None);
    put(&mut s, at(0, 1, 0), "glowstone");
    s.run(1);
    let c = s.take_counts();
    assert_eq!((c.total(Work::BlockChange), c.total(Work::LightCheck)), (0, 0));
    assert!(c.total(Work::LightStep) > 0);
}

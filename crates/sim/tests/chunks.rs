//! Chunk tickets and what they load, against `TicketType`, `TicketStorage` and `ChunkMap`.

use rdk_core::data::{GameData, StateId};
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{ChunkRules, ChunkSystem, Dimension, FullStatus, Levels, PlayerOptions, Restart, Rules, Sim, TicketType};
use ChunkSystem::{Moonrise, Vanilla};
use std::sync::{Arc, OnceLock};

fn read() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(read())).clone()
}

fn sim() -> Sim {
    Sim::new(data(), Rules::detect(&data()))
}

/// The flags and timeouts `TicketType` registers its types with.
#[test]
fn ticket_types_are_the_games() {
    use TicketType::*;
    let types = [
        (PlayerSpawn, 20, 2),
        (SpawnSearch, 1, 2),
        (Dragon, 0, 6),
        (PlayerLoading, 0, 2),
        (PlayerSimulation, 0, 12),
        (Forced, 0, 15),
        (Portal, 300, 15),
        (EnderPearl, 40, 14),
        (Unknown, 1, 18),
    ];
    for (t, timeout, flags) in types {
        let bit = |on: bool, b: i32| if on { b } else { 0 };
        let got = bit(t.loads(), 2) | bit(t.simulates(), 4) | bit(t.keeps_dimension_active(), 8) | bit(t.persists(), 1);
        assert_eq!((t.timeout(), got), (timeout, flags & 15), "{t:?}");
    }
}

/// `TicketStorage.updateChunkForced` tells whether a ticket was added or removed.
#[test]
fn forcing_a_chunk_twice_changes_nothing() {
    let mut s = sim();
    assert!(s.set_chunk_forced((3, -2), true));
    assert!(!s.set_chunk_forced((3, -2), true));
    s.place_portal_ticket(Pos::new(50, 60, -20));
    assert_eq!(s.forced_chunks(), [(3, -2)]);
    assert!(s.set_chunk_forced((3, -2), false));
    assert!(!s.set_chunk_forced((3, -2), false));
    assert!(s.forced_chunks().is_empty());
}

fn sim_with(chunks: ChunkRules) -> Sim {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    rules.chunks = Some(ChunkRules { system: chunks.system.or(Some(ChunkSystem::Vanilla)), ..chunks });
    let mut s = Sim::new(data(), rules);
    s.seed(1);
    s
}

/// Chunks load, with chunk (0, 0) forced, which has been running a while.
fn forced() -> Sim {
    let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], ..Default::default() });
    s.load_chunks();
    s
}

fn id(s: &Sim, text: &str) -> StateId {
    s.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
}

fn put(s: &mut Sim, p: Pos, text: &str) {
    let state = id(s, text);
    s.put(p, state);
}

fn seen(s: &Sim, p: Pos) -> String {
    s.data().to_state(s.peek(p)).to_string().trim_start_matches("minecraft:").to_string()
}

/// A place in the middle of the chunk (`cx`, 0).
fn mid(cx: i32) -> Pos {
    Pos::new(cx * 16 + 8, 1, 8)
}

fn item(s: &mut Sim, p: Pos) -> u64 {
    let st = Stack { item: "minecraft:stone".into(), count: 1, max: 64, components: None };
    s.summon_stack([p.x as f64 + 0.5, p.y as f64 + 40.0, p.z as f64 + 0.5], [0.0; 3], st)
}

fn age(s: &Sim, uid: u64) -> Option<i64> {
    match s.entity_data(uid)? {
        Nbt::Compound(m) => match m.get("Age") {
            Some(Nbt::Short(n)) => Some(*n as i64),
            _ => None,
        },
        _ => None,
    }
}

/// A forced chunk's level is 31, and each chunk further away is one more: 32 still ticks blocks,
/// 33 is only loaded (`ChunkLevel.fullStatus`).
#[test]
fn chunks_around_a_forced_one_run_less_and_less() {
    let mut s = forced();
    let want = [FullStatus::EntityTicking, FullStatus::BlockTicking, FullStatus::Full, FullStatus::Inaccessible];
    for (d, status) in want.into_iter().enumerate() {
        let d = d as i32;
        assert_eq!((s.chunk_status(d, -d), s.chunk_status(0, d)), (status, status), "{d}");
    }
    assert_eq!((s.chunk_levels(1, 1), s.chunk_levels(13, 0), s.chunk_levels(14, 0)), ((32, 32), (44, 33), (45, 33)));
    s.set_chunk_forced((0, 0), false);
    s.run(1);
    assert_eq!((s.chunk_status(0, 0), s.chunk_levels(0, 0)), (FullStatus::Inaccessible, (45, 33)));
}

/// Scheduled ticks and block entities need level 32, entities level 31.
#[test]
fn what_runs_follows_the_level() {
    let mut s = forced();
    let mut items = Vec::new();
    for cx in 0..=3 {
        let p = mid(cx);
        put(&mut s, p.below(), "stone");
        put(&mut s, p, "repeater[facing=west,delay=1]");
        put(&mut s, p + Pos::new(0, 4, 0), "chest");
        put(&mut s, p + Pos::new(0, 5, 0), "hopper[facing=down]");
        let tag = from_snbt(r#"{Items:[{Slot:0b,id:"minecraft:stone",count:1}]}"#).unwrap();
        s.load_block_entity(p + Pos::new(0, 5, 0), tag);
        items.push(item(&mut s, p));
    }
    s.run(2);
    let power = id(&s, "redstone_block");
    for cx in 0..=2 {
        s.set(mid(cx) + Pos::new(-1, 0, 0), power);
    }
    s.run(10);
    let powered = |s: &Sim, cx: i32| seen(s, mid(cx)).contains("powered=true");
    let moved = |s: &Sim, cx: i32| format!("{:?}", s.block_entity_data(mid(cx) + Pos::new(0, 4, 0))).contains("stone");
    assert_eq!([0, 1, 2].map(|cx| powered(&s, cx)), [true, true, false]);
    assert_eq!([0, 1, 2, 3].map(|cx| moved(&s, cx)), [true, true, false, false]);
    assert_eq!([0, 1, 2, 3].map(|i| age(&s, items[i])), [Some(12), Some(0), Some(0), None]);
    assert_eq!(s.unloaded_entities(), 1);
}

/// `ServerLevel.runBlockEvents` puts events past the simulation distance back in the queue.
#[test]
fn a_piston_waits_for_its_chunk_to_tick() {
    let mut s = forced();
    put(&mut s, mid(2), "piston[facing=up]");
    let power = id(&s, "redstone_block");
    s.set(mid(2) + Pos::new(1, 0, 0), power);
    s.run(5);
    assert_eq!(seen(&s, mid(2)), "piston[extended=false,facing=up]");
    s.set_chunk_forced((1, 0), true);
    s.run(1);
    assert_eq!(seen(&s, mid(2)), "piston[extended=true,facing=up]");
}

/// `ServerChunkCache.getChunk` leaves an `unknown` ticket, which goes in the second
/// `purgeStaleTickets` after it: the chunk is there meanwhile, and nothing in it runs.
#[test]
fn reading_a_block_loads_its_chunk_for_two_ticks() {
    let mut s = forced();
    s.peek(mid(9));
    assert_eq!(s.chunk_status(9, 0), FullStatus::Inaccessible);
    s.get(mid(9));
    assert_eq!((s.chunk_status(9, 0), s.chunk_levels(9, 0)), (FullStatus::Full, (33, 33)));
    s.run(1);
    assert_eq!(s.chunk_status(9, 0), FullStatus::Full);
    s.run(1);
    assert_eq!(s.chunk_status(9, 0), FullStatus::Inaccessible);
}

/// Neighbour updates read past the edge and so load it; `updateNeighbourForOutputSignal` asks
/// `hasChunkAt` first and does not.
#[test]
fn neighbour_updates_load_chunks_and_comparator_updates_do_not() {
    let edge = Pos::new(2 * 16 + 15, 1, 8);
    let mut s = forced();
    put(&mut s, edge, "chest");
    s.block_entity_changed(edge);
    assert_eq!(s.chunk_status(3, 0), FullStatus::Inaccessible);
    let stone = id(&s, "stone");
    s.set(edge + Pos::new(0, 1, 0), stone);
    assert_eq!(s.chunk_status(3, 0), FullStatus::Full);
}

/// `LevelChunkTicks.pack` saves how long a tick has left and `unpack` counts it from when the
/// chunk ticks again; items keep their age and themselves.
#[test]
fn an_unloaded_chunk_goes_on_where_it_stopped() {
    let mut s = forced();
    let p = mid(0);
    put(&mut s, p.below(), "stone");
    put(&mut s, p, "repeater[facing=west,delay=4]");
    let uid = item(&mut s, p);
    s.run(1);
    let power = id(&s, "redstone_block");
    s.set(p + Pos::new(-1, 0, 0), power);
    // Eight ticks of delay, of which three go by.
    s.run(3);
    s.set_chunk_forced((0, 0), false);
    // The time goes on in the tick that saves the chunk, so four of the eight are left.
    s.run(1);
    assert!(s.scheduled().is_empty(), "the tick is saved with the chunk");
    assert_eq!((age(&s, uid), s.unloaded_entities()), (None, 1));
    s.run(50);
    assert!(seen(&s, p).contains("powered=false"));
    s.set_chunk_forced((0, 0), true);
    s.load_chunks();
    assert_eq!(age(&s, uid), Some(4));
    let left: Vec<_> = s.scheduled().iter().map(|t| (t.pos, t.sub)).collect();
    assert_eq!(left, [(p, -1)]);
    s.run(3);
    assert!(seen(&s, p).contains("powered=false"));
    s.run(1);
    assert!(seen(&s, p).contains("powered=true"));
}

/// `ServerChunkCache.getChunk` puts a ticket only where none of the last four chunks it found is the
/// one asked for. What an entity does first in its tick is to find its chunks without a ticket
/// (`EntityFluidInteraction.hasFluidAndLoaded`), and a block entity has its chunk.
#[test]
fn what_ticks_in_a_chunk_does_not_keep_it_loaded() {
    for system in [Vanilla, Moonrise] {
        let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], system: Some(system), ..Default::default() });
        s.load_chunks();
        let p = mid(0);
        put(&mut s, p, "stone");
        put(&mut s, p + Pos::new(2, 0, 0), "hopper[facing=down]");
        s.load_block_entity(p + Pos::new(2, 0, 0), from_snbt("{TransferCooldown:1000}").unwrap());
        s.run_command(p, "summon item ~ ~1 ~ {Item:{id:\"minecraft:stone\",count:1}}");
        s.run(20);
        assert_eq!((s.entities().len(), s.chunk_levels(0, 0)), (1, (31, 31)));
        s.set_chunk_forced((0, 0), false);
        s.run(1);
        assert_eq!(s.chunk_status(0, 0), FullStatus::Inaccessible, "{system:?}");
    }
}

/// `Entity.placePortalTicket`: radius 3, for 300 ticks, gone once they are less than none.
#[test]
fn a_portal_keeps_its_chunks_for_300_ticks() {
    let mut s = sim_with(ChunkRules::default());
    s.place_portal_ticket(mid(4));
    s.run(300);
    assert_eq!((s.chunk_levels(4, 0), s.chunk_status(3, 1)), ((30, 30), FullStatus::EntityTicking));
    s.run(1);
    assert_eq!(s.chunk_status(4, 0), FullStatus::Inaccessible);
}

/// `DistanceManager`: every chunk in view gets a ticket of level 31, and the player's own one of
/// 31 less the simulation distance.
#[test]
fn players_load_what_they_see_and_run_what_is_near() {
    let mut s = sim_with(ChunkRules { view_distance: 4, simulation_distance: 2, ..Default::default() });
    put(&mut s, Pos::new(8, 0, 8), "stone");
    let player = s.add_player([8.5, 1.0, 8.5], &PlayerOptions::default());
    let near = item(&mut s, mid(2));
    let far = item(&mut s, mid(3));
    s.load_chunks();
    let levels = [0, 2, 3, 4, 5, 6, 7].map(|d| s.chunk_levels(d, 0));
    assert_eq!(levels, [(31, 29), (31, 31), (31, 32), (31, 33), (32, 33), (33, 33), (34, 33)]);
    s.run(5);
    assert_eq!((age(&s, near), age(&s, far)), (Some(5), Some(0)));
    assert_eq!((s.inhabited_time(7, 0), s.inhabited_time(4, 0), s.inhabited_time(5, 0)), (0, 5, 5));
    assert_eq!(s.inhabited_time(6, 0), 0, "a chunk that does not tick blocks is not lived in");
    assert!(s.run_command(Pos::new(8, 1, 8), "tp @a 808 1 8").is_empty());
    // In its first tick there the player still reads the block that held it up, and what is read
    // stays for a tick more.
    s.run(3);
    assert_eq!((s.chunk_status(0, 0), s.chunk_status(50, 0)), (FullStatus::Inaccessible, FullStatus::EntityTicking));
    assert!(s.entity_data(player).is_some());
}

/// `ServerLevel.tick`: a level whose tickets do not keep it active, as the dragon's do not,
/// stops its entities once 300 ticks have gone by.
#[test]
fn a_level_nobody_is_in_stops_its_entities() {
    let mut s = sim_with(ChunkRules::default());
    s.add_ticket_with_radius(TicketType::Dragon, (0, 0), 9);
    let uid = item(&mut s, mid(0));
    put(&mut s, mid(0) + Pos::new(0, 30, 0), "stone");
    s.load_chunks();
    s.run(320);
    assert_eq!(age(&s, uid), Some(299));
    s.set_chunk_forced((0, 0), true);
    s.run(1);
    assert_eq!(age(&s, uid), Some(300));
}

/// `ThrownEnderpearl.tick`: a player's pearl brings a ticket of radius 2 along.
#[test]
fn a_players_pearl_loads_the_chunks_it_flies_through() {
    let rules = ChunkRules { view_distance: 2, simulation_distance: 2, ..Default::default() };
    let mut s = sim_with(rules);
    put(&mut s, Pos::new(8, 0, 8), "stone");
    let player = s.add_player([8.5, 1.0, 8.5], &PlayerOptions::default());
    let Some(Nbt::Compound(of)) = s.entity_data(player) else { panic!("the player is there") };
    let mut pearl = |z: f64, owner: Option<&Nbt>| {
        let text = format!("{{id:\"minecraft:ender_pearl\",Pos:[8.5d,200d,{z}d],Motion:[3d,1d,0d]}}");
        let Ok(Nbt::Compound(mut m)) = from_snbt(&text) else { panic!("{text}") };
        m.extend(owner.map(|o| ("Owner".to_string(), o.clone())));
        s.load_entity(&Nbt::Compound(m), None).unwrap()
    };
    let (own, stray) = (pearl(8.5, of.get("UUID")), pearl(20.5, None));
    s.load_chunks();
    s.run(40);
    let x = |uid: u64| s.entities().iter().find(|e| e.uid == uid).unwrap().pos[0];
    assert!(x(own) > 90.0, "{}", x(own));
    // The other stops in the first chunk past the simulation distance.
    assert!((48.0..64.0).contains(&x(stray)), "{}", x(stray));
}

/// `BlockPosArgument.getLoadedBlockPos` and `ExecuteCommand.isChunkLoaded`.
#[test]
fn commands_ask_whether_a_chunk_is_loaded() {
    let mut s = forced();
    let run = |s: &mut Sim, c: &str| s.run_command(Pos::new(8, 1, 8), c).into_iter().map(|e| e.message).collect::<Vec<_>>();
    assert_eq!(run(&mut s, "setblock 200 1 8 stone"), ["argument.pos.unloaded"]);
    assert!(run(&mut s, "setblock 40 1 8 stone").is_empty());
    run(&mut s, "execute if loaded 8 1 8 run setblock 1 1 1 stone");
    run(&mut s, "execute if loaded 24 1 8 run setblock 2 1 1 stone");
    assert_eq!((seen(&s, Pos::new(1, 1, 1)), seen(&s, Pos::new(2, 1, 1))), ("stone".into(), "air".into()));
}

/// `EntityStorage` saves a vehicle with its riders, and what a block entity does not save starts
/// anew: a hopper keeps its `TransferCooldown`.
#[test]
fn riders_and_block_entities_come_back() {
    let mut s = forced();
    let p = mid(0);
    put(&mut s, p.below(), "stone");
    put(&mut s, p + Pos::new(3, 0, 0), "hopper[facing=down]");
    s.load_block_entity(p + Pos::new(3, 0, 0), from_snbt("{TransferCooldown:7}").unwrap());
    let boat = r#"{id:"minecraft:oak_boat",Pos:[8.5d,1d,8.5d],Tags:["kept"],Passengers:[{id:"minecraft:pig"}]}"#;
    let boat = s.load_entity(&from_snbt(boat).unwrap(), None).unwrap();
    let pig = s.entities().iter().find(|e| e.uid != boat).unwrap().uid;
    s.run(2);
    s.set_chunk_forced((0, 0), false);
    s.run(5);
    assert_eq!((s.entities().len(), s.unloaded_entities()), (0, 1), "the pig is saved in the boat");
    s.set_chunk_forced((0, 0), true);
    s.load_chunks();
    let tag = |s: &Sim, uid: u64| format!("{:?}", s.entity_data(uid));
    assert!(tag(&s, boat).contains("kept") && tag(&s, boat).contains("minecraft:pig"));
    assert!(s.entity_data(pig).is_some());
    let hopper = |s: &Sim| match s.block_entity_data(p + Pos::new(3, 0, 0)) {
        Some(Nbt::Compound(m)) => m.get("TransferCooldown").cloned(),
        _ => None,
    };
    let before = hopper(&s);
    s.run(1);
    let after = hopper(&s);
    let (Some(Nbt::Int(before)), Some(Nbt::Int(after))) = (before, after) else { panic!("no cooldown") };
    // The first tick saved the chunk before the hopper ran. Cooling down marks nothing, so the
    // chunk is not saved again.
    assert_eq!((before, after), (7, 6));
}

/// In how many ticks a chunk that is not forced any more is unloaded: Moonrise unloads 50 a tick,
/// and those of two forced chunks and of the 13 chunks around them are 756.
fn gone(system: ChunkSystem) -> u64 {
    if system == Moonrise { 16 } else { 3 }
}

/// A repeater in chunk (1, 0) whose input is across the edge, in chunk (0, 0), and which begins
/// to turn on; both chunks then unload and come back. Whether it turned on in the end.
fn repeater_across_the_edge(input: [&str; 2], also: Option<&str>, system: ChunkSystem) -> (bool, Sim) {
    let mut s =
        sim_with(ChunkRules { forced: vec![(0, 0), (1, 0)], system: Some(system), ..Default::default() });
    s.load_chunks();
    let p = Pos::new(16, 1, 8);
    for x in 14..=17 {
        put(&mut s, Pos::new(x, 0, 8), "stone");
    }
    put(&mut s, p, "repeater[facing=west,delay=4]");
    put(&mut s, p + Pos::new(-1, 0, 0), input[0]);
    s.run(2);
    let on = id(&s, input[1]);
    s.set(p + Pos::new(-1, 0, 0), on);
    if let Some(block) = also {
        let block = id(&s, block);
        s.set(p + Pos::new(8, 0, 0), block);
    }
    s.run(3);
    assert_eq!(s.scheduled().len(), 1);
    for c in [(0, 0), (1, 0)] {
        s.set_chunk_forced(c, false);
    }
    s.run(gone(system));
    assert_eq!((s.chunk_status(1, 0), s.scheduled().len()), (FullStatus::Inaccessible, 0));
    for c in [(0, 0), (1, 0)] {
        s.set_chunk_forced(c, true);
    }
    s.run(20);
    (seen(&s, p).contains("powered=true"), s)
}

const LEVER: [&str; 2] = ["lever[face=floor,facing=east]", "lever[face=floor,facing=east,powered=true]"];

/// `ChunkMap.save` writes only chunks that `tryMarkSaved`, and scheduling a tick marks none: the
/// lever's chunk is saved with the lever on, the repeater's is not saved with its tick.
#[test]
fn a_tick_scheduled_from_the_next_chunk_is_lost_when_nothing_marks_its_own() {
    let (on, s) = repeater_across_the_edge(LEVER, None, Vanilla);
    assert!(!on && seen(&s, Pos::new(15, 1, 8)).contains("powered=true"));
    assert!(s.notes().iter().any(|n| n.what.contains("this scheduled tick is lost")), "{:?}", s.notes());
}

/// `LevelChunk.setBlockState` marks the chunk, and so does light that changes in it
/// (`ChunkHolder.sectionLightChanged`): a block of redstone shades the block beside it.
#[test]
fn a_chunk_marked_by_a_block_or_by_light_is_saved_with_its_ticks() {
    assert!(repeater_across_the_edge(LEVER, Some("stone"), Vanilla).0);
    assert!(repeater_across_the_edge(["air", "redstone_block"], None, Vanilla).0);
}

/// A hopper with a cooldown of 10000 ticks, as it comes back after its chunk ran `ticks` ticks,
/// was marked once in the fifth, and unloaded.
fn cooldown_after(ticks: u64, autosave_in: u32, system: ChunkSystem) -> i32 {
    let system = Some(system);
    let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], autosave_in, system, ..Default::default() });
    s.load_chunks();
    let p = mid(0);
    put(&mut s, p, "hopper[facing=down]");
    s.load_block_entity(p, from_snbt("{TransferCooldown:10000}").unwrap());
    s.run(4);
    put(&mut s, p + Pos::new(0, 5, 0), "stone");
    s.run(ticks - 4);
    s.set_chunk_forced((0, 0), false);
    s.run(gone(system.unwrap()));
    assert_eq!(s.chunk_status(0, 0), FullStatus::Inaccessible);
    match s.block_entity_data(p) {
        Some(Nbt::Compound(m)) => match m.get("TransferCooldown") {
            Some(Nbt::Int(n)) => *n,
            _ => panic!("no cooldown"),
        },
        _ => panic!("no hopper"),
    }
}

/// `saveChunksEagerly` saves a marked chunk again ten seconds after the last time, and
/// `MinecraftServer.autoSave` all that are marked, whenever they were saved.
#[test]
fn a_marked_chunk_is_saved_after_ten_seconds_or_with_all_others() {
    // Unloaded with its mark, it is saved as it is.
    assert_eq!(cooldown_after(100, 6000, Vanilla), 9900);
    // The 201st tick saves it before its block entities run.
    assert_eq!(cooldown_after(210, 6000, Vanilla), 9800);
    // The tenth tick ends with the server saving all.
    assert_eq!(cooldown_after(100, 10, Vanilla), 9990);
}

/// With `load_delay`, what is asked for comes that many ticks later, and a portal's ticket does
/// not run out before its chunk is there (`TicketStorage.canTicketExpire`).
#[test]
fn chunks_that_take_ticks_to_load_come_later() {
    let ticks_until_back = |load_delay: u32| {
        let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], load_delay, ..Default::default() });
        s.load_chunks();
        put(&mut s, mid(0), "stone");
        let uid = item(&mut s, mid(0));
        s.run(1);
        s.set_chunk_forced((0, 0), false);
        s.run(5);
        assert_eq!(age(&s, uid), None);
        s.set_chunk_forced((0, 0), true);
        (1..20).find(|_| {
            s.run(1);
            age(&s, uid).is_some()
        })
    };
    assert_eq!((ticks_until_back(0), ticks_until_back(3)), (Some(1), Some(4)));
    let mut s = sim_with(ChunkRules { load_delay: 5, ..Default::default() });
    s.place_portal_ticket(mid(4));
    s.run(305);
    assert_eq!(s.chunk_status(4, 0), FullStatus::EntityTicking);
    s.run(1);
    assert_eq!(s.chunk_status(4, 0), FullStatus::Inaccessible);
}

/// `TicketStorage.packTickets`: a server started again has the forced chunks and what a portal's
/// ticket had left; what was not loaded stays so, with its ticks and entities.
#[test]
fn a_restart_loads_what_the_saved_tickets_ask_for() {
    let mut s = forced();
    let p = mid(20);
    put(&mut s, mid(0), "stone");
    put(&mut s, p.below(), "stone");
    put(&mut s, p, "repeater[facing=west,delay=4]");
    let hopper = p + Pos::new(3, 0, 0);
    put(&mut s, hopper, "hopper[facing=down]");
    s.set_chunk_forced((20, 0), true);
    s.load_chunks();
    let (near, far) = (item(&mut s, mid(0)), item(&mut s, p));
    s.run(1);
    let power = id(&s, "redstone_block");
    s.set(p + Pos::new(-1, 0, 0), power);
    s.set_chunk_forced((20, 0), false);
    s.place_portal_ticket(mid(-20));
    s.run(10);
    assert_eq!((s.chunk_status(20, 0), s.scheduled().len()), (FullStatus::Inaccessible, 0));
    s.run(90);
    // One that has not run when the server stops waits as long as it had left.
    let q = mid(0) + Pos::new(0, 1, 4);
    put(&mut s, q.below(), "stone");
    put(&mut s, q, "repeater[facing=west,delay=4]");
    s.set(q + Pos::new(-1, 0, 0), power);
    s.run(3);
    s.restart(&Restart { idle: 5, ..Default::default() });
    let status = |s: &Sim, x: i32| s.chunk_status(x, 0);
    assert_eq!(status(&s, 0), FullStatus::EntityTicking);
    assert_eq!((status(&s, 20), s.unloaded_entities()), (FullStatus::Inaccessible, 1));
    let left: Vec<_> = s.scheduled().iter().map(|t| (t.pos, t.sub, s.delay(t))).collect();
    assert_eq!(left, [(q, -1, 5)]);
    assert_eq!((age(&s, near), age(&s, far)), (Some(104), None));
    s.run(197);
    assert_eq!(status(&s, -20), FullStatus::EntityTicking);
    s.run(1);
    assert_eq!(status(&s, -20), FullStatus::Inaccessible);
    assert_eq!((status(&s, 20), age(&s, near)), (FullStatus::Inaccessible, Some(302)));
    s.set_chunk_forced((20, 0), true);
    s.load_chunks();
    assert_eq!((s.scheduled().len(), age(&s, far).is_some()), (1, true));
    s.run(8);
    assert!(seen(&s, p).contains("powered=true"));
}

/// Each level of a server has chunks of its own.
#[test]
fn levels_load_their_own_chunks() {
    let mut rules = Rules::detect(&data());
    rules.chunks =
        Some(ChunkRules { forced: vec![(0, 0)], system: Some(ChunkSystem::Vanilla), ..Default::default() });
    let mut l = Levels::new(data(), rules);
    l.level(Dimension::TheNether).place_portal_ticket(mid(20));
    l.tick();
    let status = |l: &mut Levels, d: Dimension, cx: i32| l.level(d).chunk_status(cx, 0);
    assert_eq!(status(&mut l, Dimension::Overworld, 0), FullStatus::EntityTicking);
    assert_eq!(status(&mut l, Dimension::Overworld, 20), FullStatus::Inaccessible);
    assert_eq!(status(&mut l, Dimension::TheNether, 0), FullStatus::Inaccessible);
    assert_eq!(status(&mut l, Dimension::TheNether, 20), FullStatus::EntityTicking);
}

/// Without the setting every chunk runs, whatever the tickets are.
#[test]
fn every_chunk_runs_by_default() {
    let mut s = sim();
    let uid = item(&mut s, mid(50));
    s.set_chunk_forced((0, 0), true);
    s.set_chunk_forced((0, 0), false);
    s.run(5);
    assert_eq!((s.chunk_status(50, 0), age(&s, uid)), (FullStatus::EntityTicking, Some(5)));
    assert!(s.notes().is_empty(), "{:?}", s.notes());
}

fn with_moonrise() -> Sim {
    let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], system: Some(Moonrise), ..Default::default() });
    s.load_chunks();
    s
}

/// `ChunkHolderManager.processUnloads` takes 50 of the 729 chunks a tick. They wait in four
/// sections of 64 chunks a side, in the order the level reaches them: (-1, -1), (0, -1), (-1, 0) and
/// (0, 0), with 169, 182, 182 and 196 chunks. In each, those that were loaded come last, so 720 go
/// before chunk (0, 0). A tick that waits there goes on counting.
#[test]
fn moonrise_unloads_the_chunks_around_a_forced_one_first() {
    let run = |away: u64| {
        let mut s = with_moonrise();
        let p = mid(0);
        put(&mut s, p.below(), "stone");
        put(&mut s, p, "repeater[facing=west,delay=4]");
        s.run(1);
        let power = id(&s, "redstone_block");
        s.set(p + Pos::new(-1, 0, 0), power);
        s.set_chunk_forced((0, 0), false);
        s.run(away);
        assert_eq!(s.chunk_status(0, 0), FullStatus::Inaccessible);
        let left = s.scheduled().len();
        s.set_chunk_forced((0, 0), true);
        s.run(1);
        (left, seen(&s, p).contains("powered=true"))
    };
    // Eight ticks of delay are over by then, and it runs in the first tick that the chunk does.
    assert_eq!((run(5), run(14), run(15)), ((1, false), (1, true), (0, true)));
}

/// `removeTicketAtLevel` leaves an `UNKNOWN` ticket for the one removed, which `tickTicket` takes
/// away after the scheduled ticks of the next tick.
#[test]
fn moonrise_lets_go_of_a_chunk_in_the_middle_of_a_tick() {
    for (system, turns_on) in [(Vanilla, false), (Moonrise, true)] {
        let mut s = sim_with(ChunkRules { forced: vec![(0, 0)], system: Some(system), ..Default::default() });
        s.load_chunks();
        let p = mid(0);
        put(&mut s, p.below(), "stone");
        put(&mut s, p, "repeater[facing=west,delay=1]");
        s.run(1);
        let power = id(&s, "redstone_block");
        s.set(p + Pos::new(-1, 0, 0), power);
        s.run(1);
        s.set_chunk_forced((0, 0), false);
        s.run(1);
        assert_eq!(seen(&s, p).contains("powered=true"), turns_on, "{system:?}");
    }
}

/// `LevelChunkMixin.isUnsaved` also asks `LevelChunkTicks.moonrise$isDirty`.
#[test]
fn moonrise_saves_a_chunk_for_its_scheduled_ticks() {
    let (on, s) = repeater_across_the_edge(LEVER, None, Moonrise);
    assert!(on, "{:?}", s.notes());
}

/// Nothing is saved every ten seconds. What is marked by nothing still goes back to when the server
/// saved all, or to the chunk's own `autoSave`: 25 chunks are due in the 6000th tick after they
/// loaded, of which the first 12 are saved, (0, 0) the eleventh by `CoordinateUtils.getChunkKey`.
#[test]
fn moonrise_saves_each_chunk_after_five_minutes() {
    assert_eq!(cooldown_after(210, 10_000, Moonrise), 9790);
    assert_eq!(cooldown_after(100, 10, Moonrise), 9990);
    assert_eq!(cooldown_after(6100, 10_000, Moonrise), 10_000 - 5999);
}

/// `ServerChunkCacheMixin.syncLoad` holds a chunk only until it is there; what it leaves lasts
/// until tickets run out next.
#[test]
fn moonrise_loads_a_chunk_that_is_read_for_one_tick() {
    let mut s = with_moonrise();
    s.get(mid(9));
    assert_eq!((s.chunk_status(9, 0), s.chunk_levels(9, 0)), (FullStatus::Full, (33, 33)));
    s.run(1);
    assert_eq!(s.chunk_status(9, 0), FullStatus::Inaccessible);
}

/// `NewChunkHolder.unloadStage2` saves entities with their chunk, and they are there as soon as it
/// is; until then they are only out of reach.
#[test]
fn moonrise_keeps_entities_with_their_chunk() {
    let mut s = with_moonrise();
    let uid = item(&mut s, mid(0));
    s.run(3);
    s.set_chunk_forced((0, 0), false);
    // The falling item read blocks in the last tick, but asks for nothing where the chunk is there.
    s.run(14);
    assert_eq!((age(&s, uid), s.unloaded_entities(), s.entities().len()), (None, 1, 0));
    s.run(20);
    s.set_chunk_forced((0, 0), true);
    s.run(1);
    assert_eq!((age(&s, uid), s.unloaded_entities()), (Some(4), 0));
}

/// `ServerEntityLookup.addEnderPearl`: a pearl nobody threw keeps its chunk too.
#[test]
fn moonrise_keeps_the_chunk_a_pearl_is_in() {
    let mut s = with_moonrise();
    let pearl = r#"{id:"minecraft:ender_pearl",Pos:[8.5d,200d,8.5d],Motion:[3d,1d,0d]}"#;
    let pearl = s.load_entity(&from_snbt(pearl).unwrap(), None).unwrap();
    s.run(40);
    let x = s.entities().iter().find(|e| e.uid == pearl).unwrap().pos[0];
    assert!(x > 90.0, "{x}");
    assert_eq!(s.chunk_status(x as i32 >> 4, 0), FullStatus::EntityTicking);
}

/// C2ME has a chunk system of its own, which the simulator does not copy: a world whose chunks load
/// as it runs says so where the game has the mod, and only there.
#[test]
fn a_game_with_c2me_is_told_of() {
    for has in [true, false] {
        let mut data = read();
        data.mods.retain(|(id, _)| id != "c2me");
        if has {
            data.mods.push(("c2me".into(), "0.4.2".into()));
        }
        let mut rules = Rules::detect(&data);
        rules.chunks = Some(ChunkRules { forced: vec![(0, 0)], ..Default::default() });
        let mut s = Sim::new(Arc::new(data), rules);
        s.load_chunks();
        s.run(2);
        assert!(!s.notes().iter().any(|n| n.what.contains("C2ME")), "{:?}", s.notes());
        assert!(s.set_chunk_forced((20, 0), true));
        s.run(2);
        assert_eq!(s.notes().iter().any(|n| n.what.contains("C2ME")), has, "{:?}", s.notes());
    }
}

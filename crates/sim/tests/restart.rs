//! Stopping and starting the server in the middle of things. What survives is worked out from
//! `SerializableChunkData`, `LevelChunkTicks`, `PistonMovingBlockEntity` and `Entity.load`.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path, to_snbt};
use rdk_core::{Area, BlockState, Pos};
use rdk_sim::{Forgotten, PlayerOptions, Restart, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    sim
}

fn at(x: i32, y: i32, z: i32) -> Pos {
    Pos::new(x, y, z)
}

fn id(sim: &Sim, text: &str) -> u32 {
    sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
}

fn put(sim: &mut Sim, p: Pos, text: &str) {
    let s = id(sim, text);
    sim.put(p, s);
}

fn set(sim: &mut Sim, p: Pos, text: &str) {
    let s = id(sim, text);
    sim.set(p, s);
}

fn name(sim: &Sim, p: Pos) -> String {
    sim.data().name(sim.get(p)).to_string()
}

/// Every change in the box, as its tick, place and new state.
fn changes(sim: &mut Sim, ticks: u64) -> Vec<(u64, Pos, String)> {
    sim.run(ticks);
    sim.take_changes().iter().map(|c| (c.tick, c.pos, sim.data().name(c.to).to_string())).collect()
}

fn watch(sim: &mut Sim) {
    sim.watch(vec![Area::new(at(-40, 0, -40), at(40, 20, 40))]);
}

#[test]
fn scheduled_ticks_go_on_with_the_time_they_had_left() {
    let line = || {
        let mut s = sim();
        for x in 0..8 {
            put(&mut s, at(x, 0, 0), "stone");
        }
        for x in 1..8 {
            put(&mut s, at(x, 1, 0), "repeater[facing=west,delay=3]");
        }
        watch(&mut s);
        set(&mut s, at(0, 1, 0), "redstone_block");
        s
    };
    let whole = changes(&mut line(), 60);
    assert!(whole.len() > 7);
    for stop in 0..45 {
        let mut s = line();
        let mut seen = changes(&mut s, stop);
        let left: Vec<i64> = s.scheduled().iter().map(|t| s.delay(t)).collect();
        assert_eq!(s.restart(&Restart { seed: Some(9), order: 3, idle: 7 }), Forgotten::default());
        // Time that passes with the chunk away does not count.
        assert_eq!(s.scheduled().iter().map(|t| s.delay(t)).collect::<Vec<_>>(), left);
        seen.extend(changes(&mut s, 60 - stop));
        assert_eq!(seen, whole, "stopped after {stop}");
    }
}

#[test]
fn a_moving_piston_starts_its_last_step_again() {
    // The event moves the block in the tick after the power; its block entity steps in that tick
    // and the next, and the one after sets the block down.
    let push = |restart_after: Option<u64>| {
        let mut s = sim();
        put(&mut s, at(0, 0, 0), "piston[facing=east]");
        put(&mut s, at(1, 0, 0), "stone");
        watch(&mut s);
        set(&mut s, at(-1, 0, 0), "redstone_block");
        let mut lost = Forgotten::default();
        for t in 0..12 {
            if restart_after == Some(t) {
                lost = s.restart(&Restart::default());
            }
            s.tick();
            if name(&s, at(2, 0, 0)) == "stone" {
                return (t + 1, lost);
            }
        }
        (0, lost)
    };
    let (done, _) = push(None);
    assert_eq!(done, 3);
    // `progressO` alone is saved: 0 after the first step, 0.5 after the second.
    for after in [1, 2] {
        let (late, lost) = push(Some(after));
        assert_eq!(late, done + 1, "after {after}");
        assert_eq!(lost.moving, vec![at(1, 0, 0), at(2, 0, 0)]);
    }
}

#[test]
fn a_block_event_not_yet_run_is_lost() {
    let mut s = sim();
    put(&mut s, at(0, 0, 0), "piston[facing=east]");
    set(&mut s, at(-1, 0, 0), "redstone_block");
    let lost = s.restart(&Restart::default());
    assert_eq!(lost.block_events, vec![at(0, 0, 0)]);
    s.run(10);
    assert_eq!(name(&s, at(0, 0, 0)), "piston[extended=false,facing=east]");
    // Any update makes it look again.
    set(&mut s, at(0, 0, 1), "stone");
    s.run(1);
    assert_eq!(name(&s, at(0, 0, 0)), "piston[extended=true,facing=east]");
}

#[test]
fn a_hopper_keeps_its_cooldown_and_items() {
    let run = |stop: u64| {
        let mut s = sim();
        put(&mut s, at(0, 1, 0), "hopper[facing=down]");
        put(&mut s, at(0, 0, 0), "barrel");
        s.load_block_entity(
            at(0, 1, 0),
            from_snbt("{TransferCooldown:5,Items:[{Slot:0b,id:\"minecraft:stone\",count:9}]}").unwrap(),
        );
        s.run(stop);
        s.restart(&Restart::default());
        s.run(40 - stop);
        [at(0, 1, 0), at(0, 0, 0)].map(|p| to_snbt(&s.block_entity_data(p).unwrap()))
    };
    let first = run(0);
    assert!(first[1].contains("count:5"), "{}", first[1]);
    for stop in 1..30 {
        assert_eq!(run(stop), first, "stopped after {stop}");
    }
}

#[test]
fn a_torch_forgets_that_it_flickered() {
    // A torch that feeds its own block burns out at its eighth flip within 60 ticks.
    let clock = |restart_every: Option<u64>| {
        let mut s = sim();
        put(&mut s, at(0, 0, 0), "stone");
        put(&mut s, at(1, 0, 0), "redstone_wall_torch[facing=east]");
        put(&mut s, at(1, 1, 0), "stone");
        put(&mut s, at(0, 1, 0), "redstone_wire");
        set(&mut s, at(0, 1, 1), "stone");
        watch(&mut s);
        let mut flips = 0;
        for t in 0..80 {
            if restart_every.is_some_and(|n| t % n == n - 1) {
                s.restart(&Restart::default());
            }
            s.tick();
            flips += s.take_changes().iter().filter(|c| c.pos == at(1, 0, 0)).count();
        }
        flips
    };
    let burnt = clock(None);
    assert!((10..20).contains(&burnt), "{burnt}");
    assert!(clock(Some(12)) > 30, "{}", clock(Some(12)));
}

#[test]
fn entities_go_on_with_their_ids_and_riders() {
    let mut s = sim();
    for x in -3..12 {
        put(&mut s, at(x, 0, 0), "stone");
        put(&mut s, at(x, 1, 0), "rail[shape=east_west]");
    }
    let load = |s: &mut Sim, t: &str| s.load_entity(&from_snbt(t).unwrap(), None).unwrap();
    let cart = load(
        &mut s,
        "{id:\"minecart\",Pos:[0.5d,1.0625d,0.5d],Motion:[0.3d,0d,0d],UUID:[I;5,6,7,8],Passengers:[{id:\"pig\",Pos:[0.5d,1.2d,0.5d],NoAI:1b}]}",
    );
    let item =
        load(&mut s, "{id:\"item\",Pos:[5.5d,3d,5.5d],Age:40s,PickupDelay:20s,Item:{id:\"minecraft:stone\",count:2}}");
    s.run(3);
    let before = s.entity_data(cart).unwrap();
    s.restart(&Restart { seed: Some(5), order: 1, idle: 0 });
    assert_eq!(s.entity_type(item).as_deref(), Some("minecraft:item"));
    let tag = s.entity_data(item).unwrap();
    assert_eq!(path(&tag, &["Age"]), Some(&Nbt::Short(43)));
    assert_eq!(path(&tag, &["PickupDelay"]), Some(&Nbt::Short(17)));
    let after = s.entity_data(cart).unwrap();
    for k in ["Pos", "Motion", "UUID"] {
        assert_eq!(path(&after, &[k]), path(&before, &[k]), "{k}");
    }
    let Some(Nbt::List(riders)) = path(&after, &["Passengers"]) else { panic!("no riders") };
    assert_eq!(riders.len(), 1);
}

#[test]
fn a_player_finds_its_own_minecart_again() {
    let mut s = sim();
    put(&mut s, at(0, 0, 0), "stone");
    let cart = s.load_entity(&from_snbt("{id:\"minecart\",Pos:[0.5d,1d,0.5d]}").unwrap(), None).unwrap();
    let player = s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    assert!(s.start_riding(player, cart));
    s.run(2);
    let rides = |s: &Sim| s.entity_data(cart).is_some() && s.vehicle_of(player) == Some(cart);
    assert!(rides(&s));
    s.restart(&Restart::default());
    assert!(rides(&s));
}

#[test]
fn nothing_saved_changes_by_itself() {
    // Whatever a block entity saves it reads again.
    let d = data();
    let mut s = sim();
    let mut placed = Vec::new();
    for (i, b) in d.blocks.iter().filter(|b| b.id.starts_with("minecraft:")).enumerate() {
        let p = at((i as i32 % 40) * 2, 4, i as i32 / 40 * 2);
        if d.state(b.default_state).has(rdk_core::data::flags::BLOCK_ENTITY) {
            s.put(p, b.default_state);
            placed.push((p, b.id.clone()));
        }
    }
    assert!(placed.len() > 100);
    let read = |s: &Sim| -> Vec<String> {
        placed.iter().map(|(p, _)| s.block_entity_data(*p).map_or(String::new(), |t| to_snbt(&t))).collect()
    };
    let before = read(&s);
    s.restart(&Restart::default());
    for ((b, a), (_, id)) in before.iter().zip(read(&s)).zip(&placed) {
        assert_eq!(&a, b, "{id}");
    }
}

/// The keys two compounds differ in.
fn differing(a: &Nbt, b: &Nbt) -> Vec<String> {
    let (Nbt::Compound(a), Nbt::Compound(b)) = (a, b) else { return vec!["?".into()] };
    let mut keys: Vec<String> = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).cloned().collect();
    keys.sort();
    keys.dedup();
    keys
}

#[test]
fn every_entity_type_reads_what_it_saves() {
    let d = data();
    let mut bad = Vec::new();
    for (id, _) in &d.entities {
        let mut s = sim();
        for x in -4..5 {
            for z in -4..5 {
                put(&mut s, at(x, 0, z), "stone");
            }
        }
        let tag =
            format!("{{id:\"{id}\",Pos:[0.5d,1d,0.5d],Tags:[\"it\"],Item:{{id:\"minecraft:stone\",count:1}},NoAI:1b}}");
        let Some(uid) = s.load_entity(&from_snbt(&tag).unwrap(), None) else { continue };
        s.run(3);
        let Some(before) = s.entity_data(uid) else { continue };
        s.restart(&Restart::default());
        match s.entity_data(uid) {
            Some(after) => {
                let mut keys = differing(&before, &after);
                // Reading `VillagerData` finalises it (`Villager.readAdditionalSaveData`).
                keys.retain(|k| k != "VillagerDataFinalized");
                if !keys.is_empty() {
                    let get =
                        |t: &Nbt| keys.iter().map(|k| path(t, &[k]).map_or("-".into(), to_snbt)).collect::<Vec<_>>();
                    bad.push(format!("{id} {keys:?} {:?} {:?}", get(&before), get(&after)));
                }
            }
            // `EntityType.canSerialize`: these two are not saved.
            None if ["minecraft:leash_knot", "minecraft:lightning_bolt"].contains(&&**id) => {}
            None => bad.push(format!("{id} gone")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn after_a_restart_chunks_tie_for_their_ticks() {
    // `LevelChunkTicks.unpack` numbers each chunk's ticks from its own end, so the first of two
    // chunks may now run second: the order is that of the level's table of chunks.
    let order = |restart: bool, first: i32| {
        let mut s = sim();
        let places = [at(first * 16, 1, 0), at((1 - first) * 16, 1, 0)];
        for p in places {
            put(&mut s, p.below(), "stone");
            put(&mut s, p, "repeater[facing=west,delay=4]");
        }
        watch(&mut s);
        for p in places {
            set(&mut s, at(p.x - 1, 1, 0), "redstone_block");
        }
        s.take_changes();
        if restart {
            s.restart(&Restart::default());
        }
        s.run(8);
        let on = |c: &rdk_sim::Change| (c.pos.x % 16 == 0).then_some(c.pos.x / 16);
        s.take_changes().iter().filter_map(on).collect::<Vec<_>>()
    };
    assert_eq!([order(false, 0), order(false, 1)], [[0, 1], [1, 0]]);
    // Chunk (0, 0), whose key is 0, is the first the table lists.
    assert_eq!([order(true, 0), order(true, 1)], [[0, 1], [0, 1]]);
}

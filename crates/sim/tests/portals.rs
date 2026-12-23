//! Portals between the levels of one server. Expected places are worked out from
//! `NetherPortalBlock`, `EndPortalBlock`, `PortalForcer`, `PortalShape` and `Entity.teleport`.

use rdk_core::data::GameData;
use rdk_core::nbt::from_snbt;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{ChunkRules, ChunkSystem, Dimension, EntityKind, FullStatus, Levels, MobOptions, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

use Dimension::{Overworld, TheEnd, TheNether};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

/// Three levels where nothing happens by chance.
fn levels() -> Levels {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut levels = Levels::new(data(), rules);
    levels.seed(5);
    levels
}

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

fn floor(sim: &mut Sim, y: i32, r: i32) {
    for x in -r..=r {
        for z in -r..=r {
            put(sim, (x, y, z), "stone");
        }
    }
}

fn name(sim: &Sim, at: (i32, i32, i32)) -> String {
    sim.data().name(sim.get(Pos::new(at.0, at.1, at.2))).to_string()
}

/// A whole portal whose lowest, first inner block is `at`, `w` by `h` inside.
fn portal(sim: &mut Sim, at: (i32, i32, i32), axis: &str, w: i32, h: i32) {
    for a in -1..=w {
        for y in -1..=h {
            let p = if axis == "x" { (at.0 + a, at.1 + y, at.2) } else { (at.0, at.1 + y, at.2 + a) };
            let inside = (0..w).contains(&a) && (0..h).contains(&y);
            put(sim, p, &if inside { format!("nether_portal[axis={axis}]") } else { "obsidian".to_string() });
        }
    }
}

/// The first tick finds an entity in the portal and the second takes it through.
fn go(levels: &mut Levels) {
    levels.tick();
    levels.tick();
}

fn still(sim: &mut Sim, id: &str, at: [f64; 3]) -> u64 {
    sim.summon_mob(id, at, &MobOptions { no_ai: true, ..Default::default() }).expect("a mob")
}

fn at(sim: &Sim, uid: u64) -> Option<[f64; 3]> {
    sim.entities().iter().find(|e| e.uid == uid && e.alive).map(|e| e.pos)
}

fn near(a: [f64; 3], b: [f64; 3]) {
    assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1.0e-6), "{a:?} is not {b:?}");
}

fn y_rot(sim: &Sim, uid: u64) -> f32 {
    match &sim.entities().iter().find(|e| e.uid == uid && e.alive).expect("an entity").kind {
        EntityKind::Living(l) => l.y_rot,
        _ => panic!("not living"),
    }
}

/// The Nether holds a portal at an eighth of the place: the mob comes out in it as far across as it
/// stood in its own (`getRelativePosition`), turned by 90 degrees as the axes differ, and keeps its
/// UUID, its cooldown of 300 and its health.
#[test]
fn a_mob_comes_out_of_the_linked_portal() {
    let mut l = levels();
    portal(l.level(TheNether), (10, 40, 3), "z", 2, 3);
    floor(l.level(TheNether), 38, 20);
    let sim = l.level(Overworld);
    floor(sim, 0, 3);
    portal(sim, (80, 1, 24), "x", 4, 5);
    // `width` is 4 - 0.9: 0.775 of the way across.
    let pig = still(sim, "minecraft:pig", [80.0 + 0.45 + 3.1 * 0.775, 1.0, 24.5]);
    sim.run_command(Pos::new(0, 1, 0), "data merge entity @e[type=pig,limit=1] {Health:4f,Tags:[\"gone\"],Rotation:[30f,10f]}");
    go(&mut l);
    assert_eq!(at(l.level(Overworld), pig), None);
    let nether = l.level(TheNether);
    let pos = at(nether, pig).expect("the pig in the Nether");
    near(pos, [10.5, 40.0, 3.0 + 0.45 + 1.1 * 0.775]);
    assert_eq!(y_rot(nether, pig), 120.0);
    let e = nether.entities().iter().find(|e| e.uid == pig).unwrap();
    assert_eq!(e.tags, ["gone"]);
    let saved = nether.entity_data(pig).unwrap();
    let get = |k: &str| rdk_core::nbt::to_snbt(rdk_core::nbt::path(&saved, &[k]).unwrap());
    assert_eq!(get("Health"), "4f");
    // The Nether ticks after the overworld, and the portal it stands in holds the cooldown up.
    assert_eq!(get("PortalCooldown"), "300");
    // It stays there while it stands in the portal.
    for _ in 0..400 {
        l.tick();
    }
    assert!(at(l.level(TheNether), pig).is_some());
}

/// `findClosestPortalPosition`: 128 blocks to the overworld and 16 to the Nether, across only; the
/// nearest wins.
#[test]
fn the_nearest_portal_in_reach_is_taken() {
    let mut l = levels();
    let sim = l.level(Overworld);
    portal(sim, (208, 1, 0), "x", 2, 3);
    portal(sim, (0, 200, 0), "x", 2, 3);
    portal(sim, (-60, 90, 0), "x", 2, 3);
    let sim = l.level(TheNether);
    portal(sim, (10, 50, 0), "x", 2, 3);
    let pig = still(sim, "minecraft:pig", [11.0, 50.0, 0.5]);
    go(&mut l);
    // 11 * 8 = 88: 120 away from the first; 150 up from the second; the third is past 128.
    near(at(l.level(Overworld), pig).unwrap(), [209.0, 1.0, 0.5]);
}

/// `createPortal`: the nearest place with room for the frame, one block thicker on each side, on
/// solid ground; the portal has the axis of the one entered.
#[test]
fn a_portal_is_made_where_there_is_room() {
    let mut l = levels();
    let nether = l.level(TheNether);
    floor(nether, 40, 24);
    // A wall over the middle leaves room from x = 3 on.
    for x in -24..=1 {
        for z in -24..=24 {
            for y in 41..46 {
                put(nether, (x, y, z), "stone");
            }
        }
    }
    let sim = l.level(Overworld);
    floor(sim, 40, 3);
    portal(sim, (0, 41, 0), "x", 2, 3);
    let pig = still(sim, "minecraft:pig", [1.0, 41.0, 0.5]);
    go(&mut l);
    let nether = l.level(TheNether);
    // The frame's left post stands one before its origin, so the origin is 3 east of the middle.
    assert_eq!(name(nether, (3, 41, 0)), "nether_portal[axis=x]");
    assert_eq!(name(nether, (4, 43, 0)), "nether_portal[axis=x]");
    for p in [(2, 41, 0), (5, 43, 0), (3, 40, 0), (4, 44, 0)] {
        assert_eq!(name(nether, p), "obsidian", "{p:?}");
    }
    assert_eq!(name(nether, (3, 41, 1)), "air");
    near(at(nether, pig).unwrap(), [4.0, 41.0, 0.5]);
}

/// Without ground a portal floats between y 70 and nine below the top, on six obsidian with air
/// around, one before the place across.
#[test]
fn a_portal_over_nothing_brings_its_platform() {
    let mut l = levels();
    let sim = l.level(Overworld);
    portal(sim, (80, 1, 0), "z", 2, 3);
    let pig = still(sim, "minecraft:pig", [80.5, 1.0, 1.0]);
    go(&mut l);
    let nether = l.level(TheNether);
    // 80.5 / 8 is in block 10, 1 / 8 in block 0; the origin is one north of it.
    for (x, z) in [(9, -1), (9, 0), (10, -1), (10, 0), (11, -1), (11, 0), (10, -2), (10, 1)] {
        assert_eq!(name(nether, (x, 69, z)), "obsidian", "{x} {z}");
    }
    assert_eq!(name(nether, (9, 69, -2)), "air");
    assert_eq!(name(nether, (10, 70, -1)), "nether_portal[axis=z]");
    near(at(nether, pig).unwrap(), [10.5, 70.0, 0.0]);
}

/// `handlePortal` makes the exit before `isAllowedToEnterPortal` turns the entity back.
#[test]
fn a_portal_is_made_though_the_nether_is_closed() {
    let mut l = levels();
    let sim = l.level(Overworld);
    sim.run_command(Pos::new(0, 1, 0), "gamerule allow_entering_nether_using_portals false");
    portal(sim, (0, 1, 0), "x", 2, 3);
    let pig = still(sim, "minecraft:pig", [1.0, 1.0, 0.5]);
    go(&mut l);
    assert!(at(l.level(Overworld), pig).is_some());
    assert_eq!(l.level(TheNether).entities().len(), 0);
    assert_eq!(name(l.level(TheNether), (-1, 70, 0)), "nether_portal[axis=x]");
}

/// A minecart takes its rider along, who sits in it again there. The cart waits 10 ticks, its rider
/// none.
#[test]
fn a_vehicle_takes_its_passengers() {
    let mut l = levels();
    portal(l.level(TheNether), (0, 40, 0), "x", 2, 3);
    let sim = l.level(Overworld);
    portal(sim, (0, 1, 0), "x", 2, 3);
    let cart = sim.summon_minecart("minecraft:minecart", [1.0, 1.0, 0.5], [0.0; 3]).unwrap();
    let pig = still(sim, "minecraft:pig", [1.0, 1.0, 0.5]);
    sim.run_command(Pos::new(0, 1, 0), "ride @e[type=pig,limit=1] mount @e[type=minecart,limit=1]");
    go(&mut l);
    assert!(l.level(Overworld).entities().is_empty());
    let nether = l.level(TheNether);
    let data = nether.entity_data(cart).expect("the cart in the Nether");
    let riders = rdk_core::nbt::to_snbt(rdk_core::nbt::path(&data, &["Passengers"]).unwrap());
    assert!(riders.contains("minecraft:pig"), "{riders}");
    assert!(at(nether, pig).is_some());
}

/// `removeAfterChangingDimensions` takes the leash off without a lead, and the holder left behind is
/// not found on the other side: after 100 ticks the lead drops there.
#[test]
fn a_lead_is_lost_on_the_way() {
    let mut l = levels();
    let nether = l.level(TheNether);
    portal(nether, (0, 40, 0), "x", 2, 3);
    let sim = l.level(Overworld);
    floor(sim, 0, 4);
    portal(sim, (0, 1, 0), "x", 2, 3);
    let pig = still(sim, "minecraft:pig", [1.0, 1.0, 0.5]);
    put(sim, (3, 1, 0), "oak_fence");
    let holder = still(sim, "minecraft:cow", [3.5, 1.0, 2.5]);
    let uuid = rdk_core::nbt::path(&sim.entity_data(holder).unwrap(), &["UUID"]).cloned().unwrap();
    let uuid = rdk_core::nbt::to_snbt(&uuid);
    sim.run_command(Pos::new(0, 1, 0), &format!("data merge entity @e[type=pig,limit=1] {{leash:{{UUID:{uuid}}}}}"));
    go(&mut l);
    let leads = |s: &Sim| s.entities().iter().filter(|e| matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:lead")).count();
    assert!(at(l.level(TheNether), pig).is_some());
    for _ in 0..99 {
        l.tick();
    }
    assert_eq!((leads(l.level(Overworld)), leads(l.level(TheNether))), (0, 0));
    for _ in 0..3 {
        l.tick();
    }
    // It falls in the portal, and may be through it already.
    assert_eq!(leads(l.level(Overworld)) + leads(l.level(TheNether)), 1);
}

/// A survival player waits 80 ticks and then goes on in the Nether as the same entity; its later
/// ticks run there.
#[test]
fn a_player_goes_through() {
    let mut l = levels();
    portal(l.level(TheNether), (0, 40, 0), "x", 2, 3);
    let sim = l.level(Overworld);
    portal(sim, (0, 1, 0), "x", 2, 3);
    let player = sim.add_player([1.0, 1.0, 0.5], &PlayerOptions { y_rot: 45.0, ..Default::default() });
    for _ in 0..80 {
        l.tick();
    }
    assert!(at(l.level(Overworld), player).is_some());
    let ticks = |s: &Sim| s.entities().iter().find(|e| e.uid == player).map(|e| e.ticks);
    let before = ticks(l.level(Overworld)).unwrap();
    for _ in 0..3 {
        l.tick();
    }
    assert_eq!(at(l.level(Overworld), player), None);
    let nether = l.level(TheNether);
    near(at(nether, player).unwrap(), [1.0, 40.0, 0.5]);
    assert_eq!(ticks(nether), Some(before + 3));
    assert_eq!(y_rot(nether, player), 45.0);
}

/// `EndPortalBlock.getPortalDestination`: the platform is made whole, what stood in the way drops,
/// and the entity faces west with its movement turned.
#[test]
fn the_end_portal_leads_to_the_platform() {
    let mut l = levels();
    let end = l.level(TheEnd);
    put(end, (101, 50, 0), "stone");
    put(end, (102, 48, 2), "obsidian");
    let sim = l.level(Overworld);
    put(sim, (0, 1, 0), "end_portal");
    let pig = still(sim, "minecraft:pig", [0.5, 1.0, 0.5]);
    go(&mut l);
    let end = l.level(TheEnd);
    near(at(end, pig).unwrap(), [100.5, 50.0, 0.5]);
    assert_eq!(y_rot(end, pig), 90.0);
    for (x, z) in [(98, -2), (102, 2), (100, 0)] {
        assert_eq!(name(end, (x, 48, z)), "obsidian");
    }
    assert_eq!(name(end, (101, 50, 0)), "air");
    assert_eq!(name(end, (103, 48, 0)), "air");
    assert_eq!(end.take_dropped().len(), 1);
}

/// A player that turns spectator once it has touched the portal goes there too, but makes no
/// platform.
#[test]
fn a_spectator_makes_no_platform_in_the_end() {
    for spectator in [false, true] {
        let mut l = levels();
        let sim = l.level(Overworld);
        floor(sim, 0, 2);
        put(sim, (0, 1, 0), "end_portal");
        let p = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
        l.tick();
        if spectator {
            assert_eq!(l.level(Overworld).run_command(Pos::new(0, 1, 0), "gamemode spectator @a"), []);
        }
        l.tick();
        let end = l.level(TheEnd);
        assert!(at(end, p).is_some(), "spectator {spectator}");
        assert_eq!(name(end, (100, 48, 0)), if spectator { "air" } else { "obsidian" });
    }
}

/// From the End to the world's spawn point: over the highest block that is not leaves
/// (`adjustSpawnLocation`), facing as `/setworldspawn` said on top of its own rotation.
#[test]
fn the_end_s_portal_leads_to_the_world_s_spawn() {
    let mut l = levels();
    let sim = l.level(Overworld);
    put(sim, (7, 20, -3), "stone");
    put(sim, (7, 25, -3), "oak_leaves[persistent=true]");
    assert_eq!(sim.run_command(Pos::new(0, 1, 0), "setworldspawn 7 90 -3 30 0"), []);
    let end = l.level(TheEnd);
    put(end, (0, 60, 0), "end_portal");
    let pig = still(end, "minecraft:pig", [0.5, 60.0, 0.5]);
    let before = y_rot(end, pig);
    go(&mut l);
    near(at(l.level(Overworld), pig).unwrap(), [7.5, 21.0, -2.5]);
    assert_eq!(y_rot(l.level(Overworld), pig), before + 30.0);
}

/// A player who has seen the credits goes from the End to where it comes back
/// (`ServerPlayer.findRespawnAndUseSpawnBlock`): beside its bed or its anchor, turned to it, or at
/// the very place `/spawnpoint` gave. An anchor keeps its charge. With its bed gone it goes to the
/// world's spawn.
#[test]
fn a_player_goes_from_the_end_to_where_it_comes_back() {
    let from_end = |forced: bool, build: &dyn Fn(&mut Levels), command: &str| {
        let mut l = levels();
        floor(l.level(Overworld), 0, 12);
        floor(l.level(TheNether), 40, 12);
        build(&mut l);
        assert_eq!(l.level(Overworld).run_command(Pos::new(0, 1, 0), "setworldspawn 9 90 9 0 0"), []);
        let end = l.level(TheEnd);
        floor(end, 59, 2);
        let p = end.add_player([0.5, 60.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
        assert_eq!(end.run_command(Pos::new(0, 60, 0), command), []);
        let state = end.player_by_id_mut(p).unwrap();
        state.seen_credits = true;
        state.respawn.as_mut().unwrap().forced = forced;
        put(end, (0, 60, 0), "end_portal");
        go(&mut l);
        let found = [Overworld, TheNether, TheEnd].into_iter().find_map(|d| {
            let sim = l.level(d);
            at(sim, p).map(|pos| (d, pos, y_rot(sim, p)))
        });
        (l, found.expect("the player"))
    };
    let bed = |l: &mut Levels| {
        put(l.level(Overworld), (3, 1, 3), "red_bed[facing=north,part=head]");
        put(l.level(Overworld), (3, 1, 4), "red_bed[facing=north,part=foot]");
    };
    let to_bed = "execute in overworld run spawnpoint @a 3 1 3 0 0";
    let (_, (d, pos, yaw)) = from_end(false, &bed, to_bed);
    assert_eq!((d, pos, yaw), (Overworld, [4.5, 1.0, 3.5], 90.0));

    let anchor = |charges: i32| {
        move |l: &mut Levels| put(l.level(TheNether), (3, 41, 3), &format!("respawn_anchor[charges={charges}]"))
    };
    let to_anchor = "execute in the_nether run spawnpoint @a 3 41 3 0 0";
    let (mut l, (d, pos, yaw)) = from_end(false, &anchor(2), to_anchor);
    assert_eq!((d, pos, yaw), (TheNether, [3.5, 41.0, 2.5], 0.0));
    let nether = l.level(TheNether);
    assert_eq!(nether.data().get(nether.get(Pos::new(3, 41, 3)), "charges"), Some("2"));

    // The last chance is over the world's spawn point.
    let world = (Overworld, [9.5, 1.0, 9.5], 0.0);
    assert_eq!(from_end(false, &anchor(0), to_anchor).1, world);
    assert_eq!(from_end(false, &|_| (), to_bed).1, world);

    let to_place = "execute in overworld run spawnpoint @a -4 1 3 35 0";
    let (_, (d, pos, yaw)) = from_end(true, &|_| (), to_place);
    assert_eq!((d, yaw), (Overworld, 35.0));
    assert_eq!([pos[0], pos[2]], [-3.5, 3.5]);
    let blocked = |l: &mut Levels| put(l.level(Overworld), (-4, 2, 3), "stone");
    assert_eq!(from_end(true, &blocked, to_place).1, world);
}

/// `forceTickAfterTeleportToDuplicate`: a block that lands in an End portal is both here and there.
#[test]
fn a_falling_block_is_doubled() {
    let mut l = levels();
    let sim = l.level(Overworld);
    floor(sim, 0, 2);
    put(sim, (0, 1, 0), "end_portal");
    put(sim, (0, 6, 0), "sand");
    let sand = sim.data().id_of(&BlockState::parse("air").unwrap()).unwrap();
    // The block under it goes, and it falls.
    put(sim, (0, 5, 0), "stone");
    sim.set(Pos::new(0, 5, 0), sand);
    let mut sands = 0;
    for _ in 0..60 {
        l.tick();
        sands = sands.max(l.level(TheEnd).entities().iter().filter(|e| matches!(e.kind, EntityKind::FallingBlock { .. })).count());
    }
    assert_eq!(sands, 1);
    assert_eq!(name(l.level(TheEnd), (100, 49, 0)), "sand");
}

/// `ThrownEnderpearl.onHit` finds its owner in any level and takes it to the pearl's.
#[test]
fn a_pearl_fetches_its_owner_from_another_level() {
    let mut l = levels();
    floor(l.level(TheNether), 38, 16);
    portal(l.level(TheNether), (0, 40, 0), "x", 2, 3);
    let sim = l.level(Overworld);
    floor(sim, 0, 6);
    portal(sim, (0, 1, 0), "x", 2, 3);
    let player = sim.add_player([1.0, 1.0, 5.5], &PlayerOptions::default());
    let uuid = rdk_core::nbt::path(&sim.entity_data(player).unwrap(), &["UUID"]).cloned().unwrap();
    let uuid = rdk_core::nbt::to_snbt(&uuid);
    let tag = format!("{{id:\"minecraft:ender_pearl\",Pos:[1.0d,2.0d,2.5d],Motion:[0.0d,0.0d,-1.0d],Owner:{uuid}}}");
    let pearl = sim.load_entity(&from_snbt(&tag).unwrap(), None).unwrap();
    for _ in 0..40 {
        l.tick();
        if at(l.level(TheNether), player).is_some() {
            break;
        }
    }
    assert_eq!(at(l.level(Overworld), pearl), None);
    assert_eq!(at(l.level(Overworld), player), None);
    let nether = l.level(TheNether);
    let pos = at(nether, player).expect("the player in the Nether");
    assert!(pos[1] < 41.0 && pos[2] < 0.6, "{pos:?}");
    let EntityKind::Living(state) = &nether.entities().iter().find(|e| e.uid == player).unwrap().kind else { panic!() };
    assert_eq!(state.health, 15.0);
}

/// An item keeps its stack, its age and its thrower.
#[test]
fn an_item_goes_through_as_it_is() {
    let mut l = levels();
    portal(l.level(TheNether), (0, 40, 0), "x", 2, 3);
    let sim = l.level(Overworld);
    portal(sim, (0, 1, 0), "x", 2, 3);
    let tag = "{id:\"minecraft:item\",Pos:[1.0d,1.0d,0.5d],Age:77s,Item:{id:\"minecraft:diamond\",count:5}}";
    let item = sim.load_entity(&from_snbt(tag).unwrap(), None).unwrap();
    go(&mut l);
    let nether = l.level(TheNether);
    let e = nether.entities().iter().find(|e| e.uid == item).expect("the item in the Nether");
    let EntityKind::Item { stack, age, .. } = &e.kind else { panic!() };
    assert_eq!((stack.item.as_str(), stack.count), ("minecraft:diamond", 5));
    assert!((77..=79).contains(age), "{age}");
    let _: &Stack = stack;
}

/// `Entity.placePortalTicket`: with chunks that load by their tickets, who comes through loads the
/// chunks it comes out in, and they go again 300 ticks after it left the portal alone.
#[test]
fn a_portal_loads_the_other_side() {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    rules.chunks = Some(ChunkRules {
        forced: vec![(5, 1)],
        system: Some(ChunkSystem::Vanilla),
        ..Default::default()
    });
    let mut l = Levels::new(data(), rules);
    l.seed(5);
    portal(l.level(TheNether), (10, 40, 3), "z", 2, 3);
    floor(l.level(TheNether), 38, 20);
    let sim = l.level(Overworld);
    portal(sim, (80, 1, 24), "x", 4, 5);
    let pig = still(sim, "minecraft:pig", [82.0, 1.0, 24.5]);
    sim.load_chunks();
    let status = |l: &mut Levels| l.level(TheNether).chunk_status(0, 0);
    assert_eq!(status(&mut l), FullStatus::Inaccessible);
    go(&mut l);
    assert_eq!(status(&mut l), FullStatus::EntityTicking);
    assert!(at(l.level(TheNether), pig).is_some());
    for _ in 0..299 {
        l.tick();
    }
    assert_eq!(status(&mut l), FullStatus::EntityTicking);
    for _ in 0..5 {
        l.tick();
    }
    assert_eq!((status(&mut l), at(l.level(TheNether), pig)), (FullStatus::Inaccessible, None));
    assert_eq!(l.level(TheNether).unloaded_entities(), 1);
}

fn with_chunks(forced: Vec<(i32, i32)>) -> Levels {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let system = Some(ChunkSystem::Vanilla);
    rules.chunks =
        Some(ChunkRules { view_distance: 2, simulation_distance: 2, forced, system, ..ChunkRules::default() });
    let mut l = Levels::new(data(), rules);
    l.seed(5);
    l
}

fn command(l: &mut Levels, d: Dimension, command: &str) {
    assert_eq!(l.level(d).run_command(Pos::new(0, 1, 0), command), [], "{command}");
}

fn uuid_of(sim: &Sim, uid: u64) -> String {
    rdk_core::nbt::to_snbt(rdk_core::nbt::path(&sim.entity_data(uid).unwrap(), &["UUID"]).unwrap())
}

/// A player with its feet on a block of its own in the Nether.
fn player_in_the_nether(l: &mut Levels) -> u64 {
    let nether = l.level(TheNether);
    floor(nether, 40, 3);
    nether.add_player([0.5, 41.0, 0.5], &PlayerOptions::default())
}

fn health(sim: &Sim, uid: u64) -> f32 {
    sim.living_by_id(uid).expect("a living entity").health
}

/// `LivingEntity.resolvePlayerResponsibleForDamage` finds the player by its UUID in any level: what
/// it kills from the Nether drops what only a player's kill drops, and counts for it.
#[test]
fn a_player_in_another_level_is_credited_with_a_kill() {
    let mut l = levels();
    player_in_the_nether(&mut l);
    let sim = l.level(Overworld);
    floor(sim, 0, 6);
    for k in 0..12 {
        still(sim, "minecraft:blaze", [k as f64 - 5.5, 1.0, 0.5]);
    }
    command(&mut l, Overworld, "scoreboard objectives add kills minecraft.killed:minecraft.blaze");
    command(&mut l, Overworld, "execute as @e[type=blaze] run damage @s 100 minecraft:arrow by @a[limit=1]");
    l.tick();
    let rods = l.level(Overworld).entities().iter();
    let rods = rods.filter(|e| matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:blaze_rod"));
    assert!(rods.count() > 0);
    command(&mut l, Overworld, "execute if score @a[limit=1] kills matches 12 run setblock 0 9 0 stone");
    assert_eq!(name(l.level(Overworld), (0, 9, 0)), "stone");
}

/// `Entity.hurtServer` of who thorns hit back takes the player's own level, whichever that is.
#[test]
fn thorns_reach_a_player_in_another_level() {
    let mut l = levels();
    let player = player_in_the_nether(&mut l);
    let sim = l.level(Overworld);
    floor(sim, 0, 3);
    let zombie = still(sim, "minecraft:zombie", [0.5, 1.0, 0.5]);
    command(&mut l, Overworld, "item replace entity @e[type=zombie] armor.chest with diamond_chestplate[enchantments={thorns:100}]");
    let owner = uuid_of(l.level(TheNether), player);
    let tag = format!("{{id:\"minecraft:arrow\",Pos:[0.5d,5.0d,0.5d],Motion:[0.0d,-1.5d,0.0d],Owner:{owner}}}");
    l.level(Overworld).load_entity(&from_snbt(&tag).unwrap(), None).unwrap();
    for _ in 0..5 {
        l.tick();
    }
    assert!(health(l.level(Overworld), zombie) < 20.0);
    assert!(health(l.level(TheNether), player) < 20.0);
}

/// `Mob.getTarget` keeps a player that went to another level, whom the mob does not see there
/// (`LivingEntity.hasLineOfSight`), until it has not seen it for 60 ticks (`TargetGoal`).
#[test]
fn a_mob_loses_a_player_in_another_level_after_a_while() {
    let mut l = levels();
    floor(l.level(TheNether), 8, 3);
    let sim = l.level(Overworld);
    floor(sim, 0, 12);
    let tag = "{id:\"minecraft:zombie\",Pos:[0.5d,1.0d,-6.5d],PersistenceRequired:1b,attributes:[{id:\"minecraft:movement_speed\",base:0.0d}]}";
    let zombie = sim.load_entity(&from_snbt(tag).unwrap(), None).unwrap();
    let player = sim.add_player([0.5, 1.0, 2.5], &PlayerOptions::default());
    let target = |l: &mut Levels| l.level(Overworld).living_by_id(zombie).unwrap().mob.as_ref().unwrap().target;
    for _ in 0..200 {
        l.tick();
        if target(&mut l).is_some() {
            break;
        }
    }
    assert_eq!(target(&mut l), Some(player));
    command(&mut l, Overworld, "execute in the_nether run tp @a 0.5 9 0.5");
    assert!(at(l.level(TheNether), player).is_some());
    for _ in 0..20 {
        l.tick();
    }
    assert_eq!(target(&mut l), Some(player));
    for _ in 0..120 {
        l.tick();
    }
    assert_eq!(target(&mut l), None);
}

/// `Entity.canUsePortal` is false for a sleeper.
#[test]
fn a_sleeper_does_not_go_through() {
    let gone = |asleep: bool| {
        let mut l = levels();
        portal(l.level(TheNether), (0, 40, 0), "x", 2, 3);
        let sim = l.level(Overworld);
        portal(sim, (0, 1, 0), "x", 2, 3);
        let villager = still(sim, "minecraft:villager", [1.0, 1.0, 0.5]);
        l.tick();
        if asleep {
            let sim = l.level(Overworld);
            put(sim, (8, 1, 8), "red_bed[facing=north,part=head]");
            put(sim, (8, 1, 9), "red_bed[facing=north,part=foot]");
            let i = sim.entities().iter().position(|e| e.uid == villager).unwrap();
            assert!(sim.start_sleeping(i, Pos::new(8, 1, 8)));
        }
        l.tick();
        at(l.level(Overworld), villager).is_none()
    };
    assert!(gone(false));
    assert!(!gone(true));
}

/// `ThrownEnderpearl.tick`: a pearl goes with the death of its owner, whichever level that is in.
#[test]
fn a_pearl_vanishes_with_an_owner_dead_in_another_level() {
    let left = |dies: bool| {
        let mut l = levels();
        let player = player_in_the_nether(&mut l);
        let owner = uuid_of(l.level(TheNether), player);
        let tag = format!("{{id:\"minecraft:ender_pearl\",Pos:[0.5d,250.0d,0.5d],Owner:{owner}}}");
        let pearl = l.level(Overworld).load_entity(&from_snbt(&tag).unwrap(), None).unwrap();
        l.tick();
        if dies {
            command(&mut l, TheNether, "kill @a");
        }
        for _ in 0..3 {
            l.tick();
        }
        at(l.level(Overworld), pearl).is_some()
    };
    assert!(left(false));
    assert!(!left(true));
}

/// `ServerPlayer.registerAndUpdateEnderPearlTicket`: a pearl keeps its chunks though its owner is
/// in another level.
#[test]
fn a_pearl_loads_chunks_with_its_owner_in_another_level() {
    let mut l = with_chunks(vec![(20, 20)]);
    let player = player_in_the_nether(&mut l);
    let sim = l.level(Overworld);
    sim.load_chunks();
    let owner = uuid_of(l.level(TheNether), player);
    let tag = format!("{{id:\"minecraft:ender_pearl\",Pos:[328.5d,300.0d,328.5d],Owner:{owner}}}");
    let pearl = l.level(Overworld).load_entity(&from_snbt(&tag).unwrap(), None).unwrap();
    l.tick();
    assert!(l.level(Overworld).set_chunk_forced((20, 20), false));
    for _ in 0..80 {
        l.tick();
    }
    let sim = l.level(Overworld);
    assert_eq!(sim.chunk_status(20, 20), FullStatus::EntityTicking);
    assert!(at(sim, pearl).is_some());
}

/// `EndPortalBlock.getPortalDestination` gives a player from the End the transition of a respawn,
/// which places no portal ticket.
#[test]
fn a_player_from_the_end_leaves_no_ticket() {
    let mut l = with_chunks(vec![]);
    floor(l.level(Overworld), 0, 6);
    command(&mut l, Overworld, "setworldspawn 0 1 0 0 0");
    let end = l.level(TheEnd);
    floor(end, 59, 2);
    let player = end.add_player([0.5, 60.0, 0.5], &PlayerOptions { creative: true, ..Default::default() });
    end.player_by_id_mut(player).unwrap().seen_credits = true;
    l.level(TheEnd).load_chunks();
    put(l.level(TheEnd), (0, 60, 0), "end_portal");
    for _ in 0..4 {
        l.tick();
    }
    assert!(at(l.level(Overworld), player).is_some());
    assert_eq!(l.level(Overworld).chunk_status(0, 0), FullStatus::EntityTicking);
    command(&mut l, Overworld, "tp @a 3000 200 3000");
    for _ in 0..60 {
        l.tick();
    }
    assert_eq!(l.level(Overworld).chunk_status(0, 0), FullStatus::Inaccessible);
}

/// An item that goes round through two portals keeps both ends loaded with nobody there, as a chunk
/// loader does, and stops with it.
#[test]
fn an_item_in_a_portal_loads_the_chunks_beyond_it() {
    let mut l = with_chunks(vec![(0, 0)]);
    portal(l.level(TheNether), (40, 40, 0), "x", 2, 3);
    floor(l.level(TheNether), 30, 2);
    let sim = l.level(Overworld);
    portal(sim, (1, 1, 0), "x", 2, 3);
    sim.load_chunks();
    // Nothing is linked within 16 blocks of the Nether's 0 0: one is made there.
    let tag = "{id:\"minecraft:item\",Pos:[2.0d,1.0d,0.5d],Item:{id:\"minecraft:stone\",count:1}}";
    let item = l.level(Overworld).load_entity(&from_snbt(tag).unwrap(), None).unwrap();
    go(&mut l);
    let nether = l.level(TheNether);
    let pos = at(nether, item).expect("the item in the Nether");
    let chunk = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
    assert_eq!(nether.chunk_status(chunk.0, chunk.1), FullStatus::EntityTicking);
    assert_eq!(nether.chunk_status(8, 0), FullStatus::Inaccessible);
    for _ in 0..310 {
        l.tick();
    }
    assert_eq!(l.level(TheNether).chunk_status(chunk.0, chunk.1), FullStatus::Inaccessible);
    assert_eq!(l.level(TheNether).unloaded_entities(), 1);
}

/// `AbstractMinecart.tick` goes on with the minecart that `handlePortal` left behind: it still
/// moves, and pushes the one it runs into.
#[test]
fn a_minecart_pushes_another_as_it_goes() {
    let mut l = levels();
    let sim = l.level(Overworld);
    put(sim, (1, 3, 1), "end_portal");
    let first = sim.summon_minecart("minecraft:minecart", [0.5, 3.0, 0.9], [0.4, 0.0, 0.0]).unwrap();
    let other = sim.summon_minecart("minecraft:chest_minecart", [2.29, 3.0, 0.4], [0.0; 3]).unwrap();
    l.tick();
    let speed = |l: &mut Levels| l.level(Overworld).entities().iter().find(|e| e.uid == other).unwrap().vel[0];
    assert_eq!(speed(&mut l), 0.0);
    l.tick();
    assert!(at(l.level(TheEnd), first).is_some());
    assert!(at(l.level(Overworld), first).is_none());
    assert!(speed(&mut l) > 0.0);
}

//! Commands across the levels of one server: `/execute in`, `at` and `on`, the reach of selectors,
//! `/teleport`, `/clone` and `/data` between levels.

use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_sim::Dimension::{Overworld, TheEnd, TheNether};
use rdk_sim::{Dimension, Levels, PlayerOptions, Rules};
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

/// Three levels where nothing happens by chance.
fn quiet_levels() -> Levels {
    let mut rules = Rules::detect(&data());
    rules.random_tick_speed = 0;
    let mut levels = Levels::new(data(), rules);
    levels.seed(5);
    levels
}

const HERE: Pos = Pos::new(80, 5, -16);

/// Three levels with a scoreboard objective `n`.
fn levels() -> Levels {
    let mut l = quiet_levels();
    run(&mut l, Overworld, "scoreboard objectives add n dummy");
    l
}

fn run(l: &mut Levels, d: Dimension, command: &str) {
    let errors = l.level(d).run_command(HERE, command);
    assert!(errors.is_empty(), "{command}: {errors:?}");
}

/// The error of a command that fails.
fn error(l: &mut Levels, d: Dimension, command: &str) -> String {
    let errors = l.level(d).run_command(HERE, command);
    assert_eq!(errors.len(), 1, "{command}: {errors:?}");
    errors[0].message.clone()
}

/// The result of a command run in `d`.
fn result(l: &mut Levels, d: Dimension, command: &str) -> i32 {
    run(l, d, &format!("execute store result score #r n run {command}"));
    l.level(d).score("#r", "n").unwrap()
}

fn block(l: &mut Levels, d: Dimension, at: (i32, i32, i32)) -> String {
    let s = l.level(d);
    s.data().name(s.get(Pos::new(at.0, at.1, at.2))).to_string()
}

fn pig(l: &mut Levels, d: Dimension, at: [f64; 3]) -> u64 {
    let tag = format!("{{id:\"minecraft:pig\",NoAI:1b,Pos:[{}d,{}d,{}d]}}", at[0], at[1], at[2]);
    l.level(d).load_entity(&from_snbt(&tag).unwrap(), None).unwrap()
}

fn at(l: &mut Levels, d: Dimension, uid: u64) -> Option<[f64; 3]> {
    l.level(d).entities().iter().find(|e| e.uid == uid && e.alive).map(|e| e.pos)
}

/// `CommandSourceStack.withLevel` divides the source's place by 8 across on the way to the Nether
/// and multiplies it on the way back; the End has the overworld's scale.
#[test]
fn execute_in_scales_the_place() {
    let mut l = levels();
    run(&mut l, Overworld, "execute in the_nether run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, TheNether, (10, 5, -2)), "stone");
    run(&mut l, TheNether, "execute in overworld run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, Overworld, (644, 5, -124)), "stone");
    run(&mut l, Overworld, "execute in the_end run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, TheEnd, (80, 5, -16)), "stone");
    // The level is that of the source and not of what ran before.
    run(&mut l, Overworld, "setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, Overworld, (80, 5, -16)), "stone");
    assert_eq!(result(&mut l, Overworld, "execute if dimension overworld"), 1);
    assert_eq!(result(&mut l, Overworld, "execute in the_nether if dimension the_nether"), 1);
    assert_eq!(error(&mut l, Overworld, "execute if dimension the_nether"), "commands.execute.conditional.fail");
}

/// `EntitySelector.isWorldLimited`: only a place, a size or a distance keeps a selector to the level
/// of the source. The limit and the order are of all levels together.
#[test]
fn selectors_reach_every_level() {
    let mut l = levels();
    let near = pig(&mut l, TheNether, [80.5, 5.0, -10.5]);
    let far = pig(&mut l, Overworld, [80.5, 5.0, 10.5]);
    pig(&mut l, TheEnd, [80.5, 5.0, 30.5]);
    for (selector, count) in [
        ("@e[type=pig]", 3),
        ("@e[type=pig,limit=2]", 2),
        ("@e[type=pig,distance=..1000]", 1),
        ("@e[type=pig,x=0]", 1),
        ("@e[type=pig,dy=1000,y=0,dx=100,dz=100,x=0,z=0]", 1),
    ] {
        assert_eq!(result(&mut l, Overworld, &format!("execute if entity {selector}")), count, "{selector}");
    }
    run(&mut l, Overworld, "tag @e[type=pig,sort=nearest,limit=1] add nearest");
    run(&mut l, TheNether, "tag @e[type=pig,limit=1] add first");
    let tags = |l: &mut Levels, d, uid| l.level(d).entities().iter().find(|e| e.uid == uid).unwrap().tags.clone();
    assert_eq!(tags(&mut l, TheNether, near), ["nearest"]);
    // `getAllLevels` starts with the overworld, wherever the source is.
    assert_eq!(tags(&mut l, Overworld, far), ["first"]);
    run(&mut l, Overworld, "kill @e[type=pig]");
    assert_eq!(error(&mut l, Overworld, "kill @e[type=pig]"), "argument.entity.notfound.entity");
}

/// `at` takes the source to the entity's level; `as` leaves it where it is.
#[test]
fn execute_at_goes_to_the_level_of_the_entity() {
    let mut l = levels();
    pig(&mut l, TheNether, [3.5, 7.0, 4.5]);
    run(&mut l, Overworld, "execute as @e[type=pig] at @s run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, TheNether, (3, 7, 4)), "stone");
    run(&mut l, Overworld, "execute as @e[type=pig] run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, Overworld, (80, 5, -16)), "stone");
    run(&mut l, Overworld, "execute positioned as @e[type=pig] run setblock ~ ~ ~ stone");
    assert_eq!(block(&mut l, Overworld, (3, 7, 4)), "stone");
}

/// `TeleportCommand.teleportToPos` brings every target to the level of the source. `~` is the
/// source's place, and in another level the target's own place has no part in it.
#[test]
fn teleport_brings_entities_to_the_level_of_the_source() {
    let mut l = levels();
    let p = pig(&mut l, Overworld, [500.5, 9.0, 500.5]);
    let uuid = |l: &mut Levels, d| path(&l.level(d).entity_data(p).unwrap(), &["UUID"]).cloned();
    let before = uuid(&mut l, Overworld);
    run(&mut l, Overworld, "execute in the_nether run tp @e[type=pig] ~ ~1 ~");
    assert_eq!(at(&mut l, Overworld, p), None);
    assert_eq!(at(&mut l, TheNether, p), Some([80.5 / 8.0, 6.5, -15.5 / 8.0]));
    assert_eq!(uuid(&mut l, TheNether), before);
    // `teleportToEntity`: to where the destination is.
    let goal = pig(&mut l, TheEnd, [1.5, 60.0, 2.5]);
    run(&mut l, TheEnd, "tag @e[type=pig,distance=0..] add goal");
    run(&mut l, Overworld, "tp @e[type=pig,tag=!goal] @e[tag=goal,limit=1]");
    assert_eq!((at(&mut l, TheNether, p), at(&mut l, TheEnd, p)), (None, at(&mut l, TheEnd, goal)));
}

/// `teleportCrossDimension` keeps `getKnownMovement`, which for a minecart is at most 0.4 across.
#[test]
fn a_boosted_minecart_enters_another_level_at_its_known_movement() {
    let mut l = levels();
    let uid = l.level(Overworld).summon_minecart("minecart", [0.5, 1.0, 0.5], [1.5, 0.25, -0.9]).unwrap();
    run(&mut l, Overworld, "execute in the_nether run tp @e[type=minecart] ~ ~1 ~");
    let cart = l.level(TheNether).entities().iter().find(|e| e.uid == uid).unwrap();
    assert_eq!(cart.vel, [0.4, 0.25, -0.4]);
}

/// `performTeleport` stops the fall of the entity it found. A player is still that one in another
/// level; anything else was made anew there and keeps the movement a relative place leaves it.
#[test]
fn only_a_player_stops_falling_in_another_level() {
    let mut l = levels();
    let p = pig(&mut l, Overworld, [0.5, 100.0, 0.5]);
    run(&mut l, Overworld, "data modify entity @e[type=pig,limit=1] Motion set value [0.0d,-0.5d,0.25d]");
    let player = l.level(Overworld).add_player([2.5, 100.0, 0.5], &PlayerOptions::default());
    run(&mut l, Overworld, "execute in the_nether run tp @e ~ ~ ~");
    let nether = l.level(TheNether);
    let e = |uid| nether.entities().iter().find(|e| e.uid == uid).unwrap();
    assert_eq!((e(p).vel, e(p).on_ground), ([0.0, -0.5, 0.25], false));
    assert_eq!((e(player).vel[1], e(player).on_ground), (0.0, true));
}

/// What hears a result keeps its level: the block is looked up where `store` was, not where the
/// command ran.
#[test]
fn a_result_is_stored_in_the_level_of_store() {
    let mut l = levels();
    for d in [Overworld, TheNether] {
        run(&mut l, d, "setblock 0 5 0 command_block");
    }
    run(&mut l, Overworld, "execute store result block 0 5 0 SuccessCount int 1 in the_nether run scoreboard players set #s n 7");
    let count = |l: &mut Levels, d| result(l, d, "data get block 0 5 0 SuccessCount");
    assert_eq!((count(&mut l, Overworld), count(&mut l, TheNether)), (7, 0));
}

/// A function runs in the level of its source, line after line, and what follows it in its own.
#[test]
fn a_function_runs_in_the_level_of_its_source() {
    let mut l = levels();
    l.level(Overworld).add_function("t:in", "setblock 0 1 0 stone\nexecute in the_end run setblock 0 1 0 dirt\nsetblock 0 2 0 stone").unwrap();
    l.level(Overworld).add_function("t:out", "execute in the_nether run function t:in\nsetblock 0 3 0 stone").unwrap();
    run(&mut l, Overworld, "function t:out");
    let column = |l: &mut Levels, d| [1, 2, 3].map(|y| block(l, d, (0, y, 0)));
    assert_eq!(column(&mut l, TheNether), ["stone", "stone", "air"]);
    assert_eq!(column(&mut l, TheEnd), ["dirt", "air", "air"]);
    assert_eq!(column(&mut l, Overworld), ["air", "air", "stone"]);
}

/// `CloneCommands` between levels: the same place in another level does not overlap, `move` clears
/// the source, and block entities go along.
#[test]
fn clone_copies_between_levels() {
    let mut l = levels();
    run(&mut l, TheNether, "setblock 0 1 0 stone");
    run(&mut l, TheNether, "setblock 1 1 0 barrel{Items:[{Slot:3b,id:\"minecraft:diamond\",count:5}]}");
    assert_eq!(result(&mut l, Overworld, "clone from the_nether 0 1 0 1 1 0 0 1 0"), 2);
    assert_eq!(block(&mut l, Overworld, (0, 1, 0)), "stone");
    assert_eq!(result(&mut l, Overworld, "data get block 1 1 0 Items[0].count"), 5);
    assert_eq!(block(&mut l, TheNether, (0, 1, 0)), "stone");
    run(&mut l, Overworld, "clone 0 1 0 1 1 0 to the_end 5 6 7 replace move");
    assert_eq!((block(&mut l, Overworld, (0, 1, 0)), block(&mut l, TheEnd, (5, 6, 7))), ("air".into(), "stone".into()));
    assert_eq!(result(&mut l, TheEnd, "data get block 6 6 7 Items[0].count"), 5);
    assert_eq!(error(&mut l, TheNether, "clone 0 1 0 1 1 0 0 1 0"), "commands.clone.overlap");
}

/// Commands on entities find them wherever they are, and only `/ride` asks for one level.
#[test]
fn commands_change_entities_of_other_levels() {
    let mut l = levels();
    let p = pig(&mut l, TheNether, [0.5, 1.0, 0.5]);
    pig(&mut l, Overworld, [0.5, 1.0, 0.5]);
    run(&mut l, TheNether, "tag @e[type=pig,distance=0..] add there");
    let there = "@e[tag=there,limit=1]";
    run(&mut l, Overworld, &format!("data modify entity {there} Health set value 4.0f"));
    assert_eq!(result(&mut l, Overworld, &format!("data get entity {there} Health")), 4);
    run(&mut l, Overworld, &format!("damage {there} 1"));
    assert_eq!(result(&mut l, Overworld, &format!("data get entity {there} Health")), 3);
    run(&mut l, Overworld, &format!("effect give {there} speed"));
    assert_eq!(result(&mut l, Overworld, &format!("attribute {there} max_health get")), 10);
    run(&mut l, Overworld, &format!("item replace entity {there} weapon.mainhand with stick 3"));
    let data = l.level(TheNether).entity_data(p).unwrap();
    let held = path(&data, &["equipment", "mainhand", "count"]).cloned();
    assert_eq!(held, Some(Nbt::Int(3)));
    assert!(path(&data, &["active_effects"]).is_some());
    let ride = format!("ride {there} mount @e[type=pig,tag=!there,limit=1]");
    assert_eq!(error(&mut l, Overworld, &ride), "commands.ride.mount.failure.wrong_dimension");
}

/// `PlayerList` is the server's: names and `list` do not ask for the level.
#[test]
fn players_are_found_in_every_level() {
    let mut l = levels();
    l.level(TheNether).add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    l.level(Overworld).add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    assert_eq!(result(&mut l, TheEnd, "list"), 2);
    assert_eq!(result(&mut l, TheEnd, "execute if entity @a"), 2);
    assert_eq!(result(&mut l, Overworld, "execute if entity @a[distance=0..]"), 1);
    // In the order they joined, not that of the levels.
    run(&mut l, TheEnd, "execute as @a[limit=1] at @s run setblock 9 9 9 stone");
    assert_eq!((block(&mut l, TheNether, (9, 9, 9)), block(&mut l, Overworld, (9, 9, 9))), ("stone".into(), "air".into()));
    assert_eq!(result(&mut l, Overworld, "give @a stick 2"), 2);
    run(&mut l, TheEnd, "fill -3 0 -3 3 0 3 stone");
    run(&mut l, TheEnd, "spreadplayers 0 0 0 1 false @a");
    assert_eq!(result(&mut l, TheEnd, "execute if entity @a[distance=0..]"), 2);
}

/// `ServerPlayer.setCamera` takes a spectator to the level of what it looks through, and what only
/// clients see is kept for entities of every level.
#[test]
fn a_spectator_goes_to_the_level_of_its_camera() {
    let mut l = levels();
    run(&mut l, TheEnd, "summon pig 4.5 70 4.5 {NoAI:1b,NoGravity:1b}");
    let spectator = PlayerOptions { spectator: true, ..Default::default() };
    let p = l.level(Overworld).add_player([0.5, 1.0, 0.5], &spectator);
    run(&mut l, Overworld, "waypoint modify @e[type=pig,limit=1] color hex 00ff00");
    run(&mut l, Overworld, "spectate @e[type=pig,limit=1] @a[limit=1]");
    assert!(l.level(Overworld).living_by_id(p).is_none());
    run(&mut l, Overworld, "posteffect add @a minecraft:creeper");
    run(&mut l, Overworld, "recipe give @a *");
    run(&mut l, Overworld, "gamemode survival @a");
    run(&mut l, Overworld, "gamemode spectator @a");
    let end = l.level(TheEnd);
    assert_eq!(end.entities().iter().find(|e| e.uid == p).expect("the player").pos, [4.5, 70.0, 4.5]);
    let pig = end.entities().iter().find(|e| e.uid != p).expect("the pig").uid;
    assert_eq!(end.living_by_id(pig).unwrap().waypoint_icon.colour, Some(0xff00ff00_u32 as i32));
    let state = end.living_by_id(p).unwrap().player.as_ref().unwrap();
    // Leaving spectator mode gives up the camera.
    assert_eq!((state.camera, state.post_effects.len()), (None, 1));
}

/// `MapItem.update` and `MapItemSavedData.tickCarriedBy` ask for the map's own dimension: elsewhere
/// its carrier draws nothing and its mark stays where it left.
#[test]
fn a_map_is_of_one_level() {
    let mut l = levels();
    run(&mut l, Overworld, "fill -8 0 -8 8 0 8 white_wool");
    run(&mut l, TheNether, "fill -8 0 -8 8 0 8 stone");
    let map = l.level(Overworld).create_map(0, 0, 0, true, false);
    let opts = PlayerOptions { creative: true, main_hand: Some(map.clone()), ..Default::default() };
    l.level(Overworld).add_player([0.5, 1.0, 0.5], &opts);
    let mark = |l: &Levels| l.current().map_data(&map).unwrap().decorations().iter().map(|(_, d)| (d.x, d.y)).collect::<Vec<_>>();
    l.tick();
    assert_eq!(mark(&l), [(1, 1)]);
    run(&mut l, Overworld, "execute in the_nether run tp @a 5.5 1.0 5.5");
    let before = l.current().map_data(&map).unwrap().colors.clone();
    for _ in 0..20 {
        l.tick();
    }
    assert_eq!(mark(&l), [(1, 1)]);
    assert_eq!(l.current().map_data(&map).unwrap().colors, before);
    run(&mut l, Overworld, "tp @a 5.5 1.0 5.5");
    l.tick();
    assert_eq!(mark(&l), [(11, 11)]);
}

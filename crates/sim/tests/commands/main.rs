//! Commands run by command blocks. Expected values are worked out from the game's `Commands`,
//! `SetBlockCommand`, `FillCommand` and the argument types.

mod display;
mod entities;
mod functions;
mod items;
mod loot;
mod objectives;
mod place;
mod players;
mod team;
mod team_hooks;
mod views;
mod world;

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{BlockState, Pos};
use rdk_sim::{ErrorKind, NoteKind, PlayerOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut data = GameData::from_json(&text).expect("game data");
        let marks = serde_json::json!({"type": "minecraft:set_custom_data", "tag": "{marked:1b}"});
        data.item_modifiers.insert("t:marks".into(), marks);
        let quick = ["speed", "haste", "instant_health"].map(|e| format!("minecraft:{e}")).to_vec();
        let effects = data.registry_tags.entry("minecraft:mob_effect".into()).or_default();
        effects.extend([("t:quick".into(), quick), ("t:none".into(), Vec::new())]);
        Arc::new(data)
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

fn put(sim: &mut Sim, p: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.put(Pos::new(p.0, p.1, p.2), s);
}

fn state(sim: &Sim, p: (i32, i32, i32)) -> String {
    let s = sim.data().to_state(sim.get(Pos::new(p.0, p.1, p.2)));
    s.to_string().trim_start_matches("minecraft:").to_string()
}

/// Runs a command at (0, 1, 0): the kind and message of what went wrong, if anything did.
fn run(sim: &mut Sim, command: &str) -> Option<(ErrorKind, String)> {
    let errors = sim.run_command(Pos::new(0, 1, 0), command);
    assert!(errors.len() < 2, "{errors:?}");
    errors.into_iter().next().map(|e| (e.kind, e.message))
}

fn failed(message: &str) -> Option<(ErrorKind, String)> {
    Some((ErrorKind::Failed, message.to_string()))
}

#[test]
fn setblock_places_blocks_at_absolute_relative_and_local_places() {
    let mut s = sim();
    assert_eq!(run(&mut s, "/setblock 3 2 1 stone"), None);
    assert_eq!(state(&s, (3, 2, 1)), "stone");
    assert_eq!(run(&mut s, "setblock 3 2 1 stone"), failed("commands.setblock.failed"));
    assert_eq!(run(&mut s, "setblock ~1 ~2 ~-1.5 minecraft:oak_log[axis=x]"), None);
    // The source stands in the middle of its block: 0.5 - 1.5 is -1.
    assert_eq!(state(&s, (1, 3, -1)), "oak_log[axis=x]");
    // Without rotation it looks south: left is east and forwards is south.
    assert_eq!(run(&mut s, "setblock ^2 ^1 ^3 dirt"), None);
    assert_eq!(state(&s, (2, 2, 3)), "dirt");
    assert_eq!(run(&mut s, "setblock 3 2 1 dirt keep"), failed("commands.setblock.failed"));
    assert_eq!(run(&mut s, "setblock 0 400 0 dirt"), failed("argument.pos.outofworld"));
    assert!(s.notes().is_empty(), "a refusal of the game's own is not noted: {:?}", s.notes());
}

#[test]
fn setblock_reads_block_entity_data_and_updates_unless_strict() {
    let mut s = sim();
    let chest = r#"setblock 2 1 0 barrel{Items:[{Slot:0b,id:"minecraft:dirt",count:2}]}"#;
    assert_eq!(run(&mut s, chest), None);
    assert_eq!(run(&mut s, chest), failed("commands.setblock.failed"));
    // Lamps are lit by `neighborChanged`, which only the updates after placing reach.
    put(&mut s, (5, 1, 0), "redstone_lamp");
    put(&mut s, (5, 1, 4), "redstone_lamp");
    assert_eq!(run(&mut s, "setblock 6 1 0 redstone_block"), None);
    assert_eq!(run(&mut s, "setblock 6 1 4 redstone_block strict"), None);
    assert_eq!(state(&s, (5, 1, 0)), "redstone_lamp[lit=true]");
    assert_eq!(state(&s, (5, 1, 4)), "redstone_lamp[lit=false]");
}

#[test]
fn fill_counts_what_it_changes_in_each_mode() {
    let mut s = sim();
    assert_eq!(run(&mut s, "fill 1 1 1 3 3 3 glass hollow"), None);
    assert_eq!((state(&s, (1, 2, 2)), state(&s, (2, 2, 2))), ("glass".into(), "air".into()));
    put(&mut s, (2, 2, 2), "stone");
    assert_eq!(run(&mut s, "fill 3 3 3 1 1 1 dirt outline"), None);
    assert_eq!((state(&s, (3, 3, 3)), state(&s, (2, 2, 2))), ("dirt".into(), "stone".into()));
    assert_eq!(run(&mut s, "fill 1 1 1 3 3 3 gold_block replace #minecraft:base_stone_overworld"), None);
    assert_eq!((state(&s, (3, 3, 3)), state(&s, (2, 2, 2))), ("dirt".into(), "gold_block".into()));
    assert_eq!(run(&mut s, "fill 1 1 1 3 3 3 stone keep"), failed("commands.fill.failed"));
    assert_eq!(run(&mut s, "fill 0 0 0 31 32 31 stone"), failed("commands.fill.toobig: 32768 33792"));
}

#[test]
fn text_that_does_not_parse_and_commands_not_copied_are_noted() {
    let mut s = sim();
    for (command, message) in [
        ("nonsense", "command.unknown.command"),
        ("setblock 1 2", "argument.pos3d.incomplete"),
        ("setblock 1 2 3", "command.unknown.command"),
        ("setblock ~ ^ ~ stone", "argument.pos.mixed"),
        ("setblock 1 2 3 nothing", "argument.block.id.invalid: minecraft:nothing"),
        ("setblock 1 2 3 stone[lit=true]", "argument.block.property.unknown: minecraft:stone lit"),
        ("setblock 1 2 3 #logs", "argument.block.tag.disallowed"),
        ("setblock 1 2 3 stone sideways", "command.unknown.argument"),
        ("stop", "command.unknown.command"),
        ("effect give @a speed 0", "argument.integer.low: 1 0"),
        ("effect give @a speed 1 256", "argument.integer.big: 255 256"),
        ("effect give @a speed 1 1 yes", "parsing.bool.invalid: yes"),
        ("damage @s -1", "argument.float.low: 0 -1"),
        ("summon nothing", "argument.resource.not_found: minecraft:nothing minecraft:entity_type"),
    ] {
        let before = s.notes().len();
        assert_eq!(run(&mut s, command), Some((ErrorKind::Syntax, message.to_string())), "{command}");
        assert_eq!(s.notes().len(), before + 1, "{command}");
    }
    assert_eq!(run(&mut s, "reload hi").map(|e| e.0), Some(ErrorKind::Unsupported));
    assert!(s.notes().iter().any(|n| n.what.contains("reload hi")));
}

/// A block counts its successes and keeps them in its data.
#[test]
fn command_blocks_count_the_success_of_their_command() {
    let mut s = sim();
    let mut block = |x: i32, kind: &str, command: &str| {
        put(&mut s, (x, 1, 0), &format!("{kind}[facing=east]"));
        s.load_block_entity(Pos::new(x, 1, 0), from_snbt(&format!("{{auto:1b,Command:\"{command}\"}}")).unwrap());
    };
    block(0, "command_block", "setblock ~ ~3 ~ stone");
    block(1, "chain_command_block", "setblock ~ ~3 ~ air");
    block(2, "chain_command_block", "setblock ~ ~3 ~ stone");
    s.load_block_entity(Pos::new(0, 1, 0), from_snbt(r#"{Command:"setblock ~ ~3 ~ stone"}"#).unwrap());
    let power = s.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    s.set(Pos::new(-1, 1, 0), power);
    s.run(1);
    let count = |x: i32| path(s.block_entity(Pos::new(x, 1, 0)).unwrap().nbt.as_ref().unwrap(), &["SuccessCount"]).cloned();
    assert_eq!([0, 1, 2].map(count), [1, 0, 1].map(|n| Some(Nbt::Int(n))));
    assert_eq!(state(&s, (2, 4, 0)), "stone");
}

/// `MinecartCommandBlock.activateMinecart` on a powered activator rail; the source is the
/// minecart, so a relative place is counted from it.
#[test]
fn a_command_block_minecart_runs_its_command_where_it_stands() {
    let mut s = sim();
    put(&mut s, (0, 0, 0), "redstone_block");
    put(&mut s, (0, 1, 0), "activator_rail[powered=true]");
    let tag = r#"{id:"minecraft:command_block_minecart",Command:"setblock ~ ~3 ~ stone"}"#;
    let uid = s.load_entity(&from_snbt(tag).unwrap(), Some([0.5, 1.0625, 0.5])).unwrap();
    for _ in 0..10 {
        s.run(1);
        if state(&s, (0, 4, 0)) == "stone" {
            break;
        }
    }
    assert_eq!(state(&s, (0, 4, 0)), "stone");
    let data = s.entity_data(uid).unwrap();
    assert_eq!(path(&data, &["SuccessCount"]), Some(&Nbt::Int(1)));
    assert!(path(&data, &["LastExecution"]).is_some());
}

/// `MinecartCommandBlock.readAdditionalSaveData` sets `DATA_ID_COMMAND_NAME`, and a change of it
/// is a `setCommand`, which forgets the count.
#[test]
fn a_new_command_forgets_a_minecarts_success_count() {
    let mut s = sim();
    let command = r#"summon command_block_minecart 5 5 5 {NoGravity:1b,Command:"say a",SuccessCount:3}"#;
    assert_eq!(run(&mut s, command), None);
    let cart = "@e[type=command_block_minecart,limit=1]";
    assert_eq!(result(&mut s, &format!("data get entity {cart} SuccessCount")), 0);
    assert_eq!(run(&mut s, &format!("data merge entity {cart} {{SuccessCount:3}}")), None);
    assert_eq!(result(&mut s, &format!("data get entity {cart} SuccessCount")), 3);
}

/// The source faces as the minecart does; `OldMinecartBehavior.tick` levels it after the rail.
#[test]
fn a_command_block_minecart_runs_its_command_with_its_pitch() {
    let mut s = sim();
    put(&mut s, (0, 0, 0), "redstone_block");
    put(&mut s, (0, 1, 0), "activator_rail[powered=true]");
    assert_eq!(run(&mut s, "summon armor_stand 9 5 9 {Tags:[look],NoGravity:1b}"), None);
    let tag = r#"{id:"minecraft:command_block_minecart",Tags:["cart"],Command:"tp @e[tag=look] 9 9 9 ~ ~"}"#;
    s.load_entity(&from_snbt(tag).unwrap(), Some([0.5, 1.0625, 0.5])).unwrap();
    for _ in 0..6 {
        assert_eq!(run(&mut s, "rotate @e[tag=cart,limit=1] 0 40"), None);
        s.run(1);
    }
    assert_eq!(count(&mut s, "@e[tag=look,x_rotation=40]"), 1);
    assert_eq!(count(&mut s, "@e[tag=cart,x_rotation=0]"), 1);
}

/// `@s` is the sender itself: the second item is gone into the first by the time its turn comes,
/// and still is a target.
#[test]
fn a_removed_sender_is_still_itself() {
    let mut s = sim();
    for (at, n) in [("9 5 9", 5), ("5 5 5", 1)] {
        let item = format!(r#"summon item {at} {{NoGravity:1b,Item:{{id:"minecraft:dirt",count:{n}}}}}"#);
        assert_eq!(run(&mut s, &item), None);
    }
    assert_eq!(run(&mut s, "scoreboard objectives add gone dummy"), None);
    assert_eq!(run(&mut s, "execute as @e[type=item] store success score #last gone run tp @s 5 5 5"), None);
    assert_eq!(count(&mut s, "@e[type=item]"), 1);
    assert_eq!(s.score("#last", "gone"), Some(1));
}

/// The notes that are not about chance.
fn told(sim: &Sim) -> usize {
    sim.notes().iter().filter(|n| n.kind != NoteKind::Random).count()
}

/// Runs a command at (0, 1, 0) and gives the result `execute store` hears, 0 for a failure.
fn result(sim: &mut Sim, command: &str) -> i32 {
    sim.run_command(Pos::new(0, 1, 0), "scoreboard objectives add result dummy");
    sim.run_command(Pos::new(0, 1, 0), &format!("execute store result score #r result run {command}"));
    sim.score("#r", "result").expect("a stored result")
}

/// How many entities a selector finds.
fn count(sim: &mut Sim, selector: &str) -> i32 {
    result(sim, &format!("execute if entity {selector}"))
}

/// An armour stand that hangs where it is put.
fn stand(sim: &mut Sim, at: [f64; 3]) -> u64 {
    let tag = from_snbt(r#"{id:"minecraft:armor_stand",NoGravity:1b}"#).unwrap();
    sim.load_entity(&tag, Some(at)).expect("an armour stand")
}

fn tagged(sim: &Sim, uid: u64, tag: &str) -> bool {
    sim.entities().iter().any(|e| e.uid == uid && e.tags.iter().any(|t| t == tag))
}

fn syntax(sim: &mut Sim, command: &str) -> String {
    match run(sim, command) {
        Some((ErrorKind::Syntax, message)) => message,
        other => panic!("{command}: {other:?}"),
    }
}

#[test]
fn selectors_filter_sort_and_limit() {
    let mut s = sim();
    let a = stand(&mut s, [4.5, 1.5, 0.5]);
    let b = stand(&mut s, [1.5, 1.5, 0.5]);
    let c = stand(&mut s, [9.5, 1.5, 0.5]);
    assert_eq!(result(&mut s, "tag @e add all"), 3);
    assert_eq!(result(&mut s, "tag @e[sort=nearest,limit=2] add near"), 2);
    assert!(tagged(&s, a, "near") && tagged(&s, b, "near") && !tagged(&s, c, "near"));
    // Without an order the first that came is taken; `@n` is the nearest one.
    assert_eq!(run(&mut s, "tag @e[limit=1] add first"), None);
    assert!(tagged(&s, a, "first"));
    assert_eq!(run(&mut s, "tag @n add nearest"), None);
    assert!(tagged(&s, b, "nearest"));
    assert_eq!(run(&mut s, "tag @e[limit=1,sort=furthest] add far"), None);
    assert!(tagged(&s, c, "far"));
    // From the middle of the block they are 4, 1 and 9 away.
    assert_eq!(count(&mut s, "@e[distance=2..5]"), 1);
    assert_eq!(count(&mut s, "@e[distance=4..]"), 2);
    assert_eq!(count(&mut s, "@e[distance=5..]"), 1);
    assert_eq!(count(&mut s, "@e[distance=..0.5]"), 0);
    assert_eq!(count(&mut s, "@e[x=9,y=1,z=0,dx=0,dy=0,dz=0]"), 1);
    assert_eq!(count(&mut s, "@e[tag=near,tag=!first]"), 1);
    assert_eq!(count(&mut s, "@e[tag=]"), 0);
    assert_eq!(count(&mut s, "@e[type=armor_stand]"), 3);
    assert_eq!(count(&mut s, "@e[type=!armor_stand,type=!pig]"), 0);
    assert_eq!(count(&mut s, "@e[nbt={NoGravity:1b}]"), 3);
    assert_eq!(count(&mut s, "@e[nbt=!{NoGravity:1b}]"), 0);
    assert_eq!(count(&mut s, "@a"), 0);
    let player = PlayerOptions { creative: true, y_rot: 90.0, ..Default::default() };
    s.add_player([0.5, 1.0, 5.5], &player);
    assert_eq!(count(&mut s, "@a[gamemode=creative]"), 1);
    assert_eq!(count(&mut s, "@p[gamemode=!creative]"), 0);
    assert_eq!(count(&mut s, "@e[type=player,y_rotation=80..100]"), 1);
    assert_eq!(count(&mut s, "@e[type=player,y_rotation=100..80]"), 0);
    assert_eq!(count(&mut s, "@a[level=1..]"), 0);
    assert_eq!(count(&mut s, "Player"), 1);
    assert_eq!(told(&s), 0, "{:?}", s.notes());
}

#[test]
fn selectors_refuse_what_the_game_refuses() {
    let mut s = sim();
    for (selector, message) in [
        ("@x", "argument.entity.selector.unknown: @x"),
        ("@", "argument.entity.selector.missing"),
        ("@e[limit=0]", "argument.entity.options.limit.toosmall"),
        ("@s[limit=1]", "argument.entity.options.inapplicable: limit"),
        ("@e[limit=1,limit=2]", "argument.entity.options.inapplicable: limit"),
        ("@e[type=pig,type=!cow]", "argument.entity.options.inapplicable: type"),
        ("@e[type=nothing]", "argument.entity.options.type.invalid: minecraft:nothing"),
        ("@e[colour=red]", "argument.entity.options.unknown: colour"),
        ("@e[tag]", "argument.entity.options.valueless: tag"),
        ("@e[tag=a", "argument.entity.options.unterminated"),
        ("@e[distance=5..2]", "argument.range.swapped"),
        ("@e[distance=-1]", "argument.entity.options.distance.negative"),
        ("ANameWithTooManyLetters", "argument.entity.invalid"),
    ] {
        assert_eq!(syntax(&mut s, &format!("kill {selector}")), message, "{selector}");
    }
    assert_eq!(told(&s), 13, "each is told once");
}

#[test]
fn tag_and_kill_count_what_they_change() {
    let mut s = sim();
    stand(&mut s, [1.5, 1.0, 0.5]);
    stand(&mut s, [2.5, 1.0, 0.5]);
    assert_eq!(result(&mut s, "tag @n add x"), 1);
    assert_eq!(result(&mut s, "tag @e add x"), 1, "one had it already");
    assert_eq!(run(&mut s, "tag @e add x"), failed("commands.tag.add.failed"));
    assert_eq!(result(&mut s, "tag @n add y"), 1);
    assert_eq!(result(&mut s, "tag @e list"), 2, "the names are counted once each");
    assert_eq!(result(&mut s, "tag @e remove x"), 2);
    assert_eq!(run(&mut s, "tag @e remove x"), failed("commands.tag.remove.failed"));
    assert_eq!(run(&mut s, "kill"), failed("permissions.requires.entity"));
    assert_eq!(result(&mut s, "kill @e"), 2);
    assert_eq!(count(&mut s, "@e"), 0);
    assert_eq!(run(&mut s, "kill @e"), failed("argument.entity.notfound.entity"));
    // A chest minecart spills what it holds when it is killed.
    let cart = r#"{id:"minecraft:chest_minecart",Items:[{Slot:0b,id:"minecraft:dirt",count:2}]}"#;
    s.load_entity(&from_snbt(cart).unwrap(), Some([1.5, 1.0, 0.5])).expect("a minecart");
    assert_eq!(run(&mut s, "kill @e[type=chest_minecart]"), None);
    assert_eq!(count(&mut s, "@e[type=item,nbt={Item:{id:\"minecraft:dirt\",count:2}}]"), 1);
    assert_eq!(count(&mut s, "@e[type=item]"), 1, "the minecart itself does not drop");
}

#[test]
fn execute_moves_turns_and_forks_the_source() {
    let mut s = sim();
    stand(&mut s, [4.5, 1.0, 0.5]);
    stand(&mut s, [8.5, 1.0, 0.5]);
    assert_eq!(run(&mut s, "execute at @e run setblock ~ ~2 ~ stone"), None);
    assert_eq!((state(&s, (4, 3, 0)), state(&s, (8, 3, 0))), ("stone".into(), "stone".into()));
    // `as` alone does not move the source.
    assert_eq!(run(&mut s, "execute as @n run setblock ~ ~ ~3 stone"), None);
    assert_eq!(state(&s, (0, 1, 3)), "stone");
    // Whole x and z are centred, y is not, and offsets add up.
    assert_eq!(run(&mut s, "execute positioned 20 5 20 positioned ~0.6 ~ ~ run setblock ~ ~ ~ stone"), None);
    assert_eq!(state(&s, (21, 5, 20)), "stone");
    assert_eq!(run(&mut s, "execute positioned 20.9 5.9 20.9 align xz run setblock ~0.5 ~0.2 ~0.5 dirt"), None);
    assert_eq!(state(&s, (20, 6, 20)), "dirt");
    // A yaw of -90 looks east, and `facing` finds the same way.
    assert_eq!(run(&mut s, "execute rotated -90 0 run setblock ^ ^ ^4 dirt"), None);
    assert_eq!(state(&s, (4, 1, 0)), "dirt");
    assert_eq!(run(&mut s, "execute facing 0.5 1.5 -9.5 run setblock ^ ^ ^4 dirt"), None);
    assert_eq!(state(&s, (0, 1, -4)), "dirt");
    // The eyes of an armour stand are 1.7775 above its feet.
    let eyes = "execute as @n at @s anchored eyes run setblock ^ ^ ^2 stone";
    assert_eq!(run(&mut s, eyes), None);
    assert_eq!(state(&s, (4, 2, 2)), "stone");
    put(&mut s, (30, 7, 0), "stone");
    assert_eq!(run(&mut s, "execute positioned 30 0 0 positioned over world_surface run setblock ~ ~ ~ dirt"), None);
    assert_eq!(state(&s, (30, 8, 0)), "dirt");
    // Nobody to run for is no failure, and a forked failure is not told.
    assert_eq!(run(&mut s, "execute as @a run setblock 0 9 0 stone"), None);
    assert_eq!(state(&s, (0, 9, 0)), "air");
    assert_eq!(run(&mut s, "execute as @e run setblock 0 1 3 stone"), None);
    assert_eq!(run(&mut s, "execute positioned ~ ~ ~ run setblock 0 1 3 stone"), failed("commands.setblock.failed"));
    assert_eq!(told(&s), 0, "{:?}", s.notes());
}

#[test]
fn execute_conditions_pass_count_or_fail() {
    let mut s = sim();
    let fail = || failed("commands.execute.conditional.fail");
    put(&mut s, (2, 1, 0), "oak_log[axis=x]");
    assert_eq!(run(&mut s, "execute if block 2 1 0 oak_log"), None);
    assert_eq!(run(&mut s, "execute if block 2 1 0 oak_log[axis=y]"), fail());
    assert_eq!(run(&mut s, "execute unless block 2 1 0 #logs"), fail());
    assert_eq!(run(&mut s, "execute if block 2 1 0 stone run setblock 9 1 0 stone"), None);
    assert_eq!(state(&s, (9, 1, 0)), "air");
    put(&mut s, (3, 1, 0), "stone");
    put(&mut s, (2, 5, 0), "oak_log[axis=x]");
    put(&mut s, (3, 5, 0), "stone");
    put(&mut s, (4, 5, 0), "dirt");
    assert_eq!(result(&mut s, "execute if blocks 2 1 0 4 1 0 2 5 0 masked"), 2);
    assert_eq!(run(&mut s, "execute if blocks 2 1 0 4 1 0 2 5 0 all"), fail());
    assert_eq!(result(&mut s, "execute unless blocks 2 1 0 4 1 0 2 5 0 all"), 1);
    let two = failed("commands.execute.conditional.fail_count: 2");
    assert_eq!(run(&mut s, "execute unless blocks 2 1 0 3 1 0 2 5 0 all"), two);
    let big = failed("commands.execute.blocks.toobig: 32768 65536");
    assert_eq!(run(&mut s, "execute if blocks 0 0 0 255 0 255 0 5 0 all"), big);
    // Two chests alike but for what they hold.
    assert_eq!(run(&mut s, "setblock 2 1 6 barrel"), None);
    assert_eq!(run(&mut s, r#"setblock 4 1 6 barrel{Items:[{Slot:0b,id:"minecraft:dirt",count:2}]}"#), None);
    assert_eq!(run(&mut s, "execute if blocks 2 1 6 2 1 6 4 1 6 all"), fail());
    assert_eq!(run(&mut s, "execute if dimension overworld unless dimension the_nether if loaded 0 0 0"), None);
    assert_eq!(result(&mut s, "execute unless entity @e"), 1);
    stand(&mut s, [4.5, 1.0, 0.5]);
    stand(&mut s, [5.5, 1.0, 0.5]);
    assert_eq!(result(&mut s, "execute if entity @e"), 2);
    let (kind, _) = run(&mut s, "execute if stopwatch a:b 1..").expect("not run");
    assert_eq!(kind, ErrorKind::Unsupported);
    assert_eq!(told(&s), 1, "{:?}", s.notes());
}

#[test]
fn execute_follows_how_entities_stand_to_each_other() {
    let mut s = sim();
    let cart = r#"{id:"minecraft:minecart",NoGravity:1b,Tags:["cart"],Passengers:[{id:"minecraft:armor_stand",Tags:["rider"]}]}"#;
    s.load_entity(&from_snbt(cart).unwrap(), Some([2.5, 1.0, 0.5])).expect("a minecart");
    assert_eq!(count(&mut s, "@e"), 2);
    let on = |s: &mut Sim, from: &str, name: &str, to: &str| result(s, &format!("execute as @e[tag={from}] on {name} if entity @s[tag={to}]"));
    assert_eq!(on(&mut s, "rider", "vehicle", "cart"), 1);
    assert_eq!(on(&mut s, "cart", "passengers", "rider"), 1);
    let boat = r#"{id:"minecraft:oak_boat",NoGravity:1b,Tags:["boat"],Passengers:[{id:"minecraft:armor_stand",Tags:["mate"]}]}"#;
    s.load_entity(&from_snbt(boat).unwrap(), Some([8.5, 1.0, 0.5])).expect("a boat");
    // A minecart is steered by nobody, and a boat only by a player. Nothing runs, so what was stored before stays.
    assert_eq!(run(&mut s, "scoreboard players set #r result 7"), None);
    assert_eq!(on(&mut s, "cart", "controller", "rider"), 7);
    assert_eq!(on(&mut s, "boat", "controller", "mate"), 7);
}

#[test]
fn scoreboard_players_change_and_count_scores() {
    let mut s = sim();
    assert_eq!(result(&mut s, "scoreboard objectives add a dummy"), 2);
    assert_eq!(result(&mut s, r#"scoreboard objectives add b dummy "B""#), 3);
    let twice = failed("commands.scoreboard.objectives.add.duplicate");
    assert_eq!(run(&mut s, "scoreboard objectives add a dummy"), twice);
    assert_eq!(syntax(&mut s, "scoreboard objectives add c nothing"), "argument.criteria.invalid: nothing");
    assert_eq!(result(&mut s, "scoreboard players set x a 7"), 7);
    assert_eq!(result(&mut s, "scoreboard players add x a 5"), 12);
    assert_eq!(result(&mut s, "scoreboard players remove y a 5"), -5, "a new score starts at 0");
    assert_eq!(syntax(&mut s, "scoreboard players add x a -1"), "argument.integer.low: 0 -1");
    assert_eq!(result(&mut s, "scoreboard players get x a"), 12);
    let none = failed("commands.scoreboard.players.get.null: b x");
    assert_eq!(run(&mut s, "scoreboard players get x b"), none);
    assert_eq!(run(&mut s, "scoreboard players get x c"), failed("arguments.objective.notFound: c"));
    let mut op = |a: i32, sign: &str, b: i32| {
        run(&mut s, &format!("scoreboard players set p a {a}"));
        run(&mut s, &format!("scoreboard players set q b {b}"));
        let left = result(&mut s, &format!("scoreboard players operation p a {sign} q b"));
        (left, s.score("q", "b").unwrap())
    };
    assert_eq!(op(-7, "/=", 2), (-4, 2), "division rounds down");
    assert_eq!(op(-7, "%=", 3), (2, 3), "the remainder has the divisor's sign");
    assert_eq!(op(7, "%=", -3), (-2, -3));
    assert_eq!(op(i32::MAX, "+=", 1), (i32::MIN, 1));
    assert_eq!(op(4, "<", 3), (3, 3));
    assert_eq!(op(4, ">", 3), (4, 3));
    assert_eq!(op(4, "><", 3), (3, 4));
    assert_eq!(op(4, "=", 3), (3, 3));
    assert_eq!(run(&mut s, "scoreboard players set q b 0"), None);
    assert_eq!(run(&mut s, "scoreboard players operation p a /= q b"), failed("arguments.operation.div0"));
    // `*` is everyone with a score: #r, p, q, x and y.
    assert_eq!(result(&mut s, "scoreboard players set * b 2"), 10);
    assert_eq!(result(&mut s, "scoreboard players list"), 5);
    assert_eq!(result(&mut s, "scoreboard players list x"), 2);
    assert_eq!(result(&mut s, "scoreboard players reset x a"), 1);
    assert_eq!(s.score("x", "a"), None);
    assert_eq!(result(&mut s, "scoreboard objectives remove a"), 2);
    let slot = "scoreboard objectives setdisplay sidebar";
    assert_eq!(run(&mut s, slot), failed("commands.scoreboard.objectives.display.alreadyEmpty"));
    assert_eq!(run(&mut s, &format!("{slot} b")), None);
    let same = failed("commands.scoreboard.objectives.display.alreadySet");
    assert_eq!(run(&mut s, &format!("{slot} b")), same);
    assert_eq!(run(&mut s, "scoreboard objectives add hp health"), None);
    assert_eq!(run(&mut s, "scoreboard players set x hp 1"), failed("arguments.objective.readonly: hp"));
}

#[test]
fn execute_stores_and_compares_scores() {
    let mut s = sim();
    run(&mut s, "scoreboard objectives add o dummy");
    assert_eq!(run(&mut s, "execute store success score a o store result score b o run fill 0 5 0 3 5 0 stone"), None);
    assert_eq!((s.score("a", "o"), s.score("b", "o")), (Some(1), Some(4)));
    // A failure stores 0 in both.
    let again = "execute store success score a o store result score b o run setblock 0 5 0 stone";
    assert_eq!(run(&mut s, again), failed("commands.setblock.failed"));
    assert_eq!((s.score("a", "o"), s.score("b", "o")), (Some(0), Some(0)));
    run(&mut s, "scoreboard players set a o 3");
    run(&mut s, "scoreboard players set b o 5");
    for (test, holds) in [
        ("a o < b o", true),
        ("a o >= b o", false),
        ("a o = b o", false),
        ("a o matches 3", true),
        ("a o matches 4..", false),
        ("b o matches ..5", true),
        ("nobody o matches ..5", false),
        ("nobody o <= b o", false),
    ] {
        assert_eq!(run(&mut s, &format!("execute if score {test}")).is_none(), holds, "if {test}");
        assert_eq!(run(&mut s, &format!("execute unless score {test}")).is_some(), holds, "unless {test}");
    }
    // An entity's score goes with it.
    stand(&mut s, [4.5, 1.0, 0.5]);
    assert_eq!(run(&mut s, "execute as @e store result score @s o run scoreboard players get b o"), None);
    assert_eq!(count(&mut s, "@e[scores={o=5}]"), 1);
    assert_eq!(count(&mut s, "@e[scores={o=..4}]"), 0);
    let holders = result(&mut s, "scoreboard players list");
    assert_eq!(run(&mut s, "kill @e"), None);
    assert_eq!(result(&mut s, "scoreboard players list"), holders - 1);
}

/// What a storage holds, in the text form of `to_snbt`.
fn storage(sim: &Sim, id: &str) -> String {
    sim.command_storage(id).map_or("none".into(), rdk_core::nbt::to_snbt)
}

/// Puts a value into the storage `t:v` and gives how it reads back.
fn value(sim: &mut Sim, text: &str) -> String {
    assert_eq!(run(sim, &format!("data modify storage t:v v set value {text}")), None, "{text}");
    let held = storage(sim, "t:v");
    run(sim, "data remove storage t:v v");
    held.trim_start_matches("{v:").strip_suffix('}').unwrap().to_string()
}

#[test]
fn values_are_read_by_the_game_s_grammar() {
    let mut s = sim();
    for (text, held) in [
        ("5", "5"),
        ("-5b", "-5b"),
        ("5 b", "5b"),
        ("0xFFub", "-1b"),
        ("0b101", "5"),
        ("1_000L", "1000L"),
        ("200ub", "-56b"),
        ("5si", "5"),
        ("0xffffffff", "-1"),
        (".5", "0.5d"),
        ("1.f", "1f"),
        ("2e2", "200d"),
        ("TRUE", "1b"),
        ("bool(3)", "1b"),
        ("hello.x", "\"hello.x\""),
        (r#""a\x41\u0042\n\"'""#, "\"aAB\n\\\"'\""),
        ("'\"'", "\"\\\"\""),
        ("[1, 'a', {b:1,},]", "[1,\"a\",{b:1}]"),
        ("[B;1,2b]", "[B;1b,2b]"),
        ("[I; 1b, 2s, 3]", "[I;1,2,3]"),
        ("[L;]", "[L;]"),
        ("[B, 1]", "[\"B\",1]"),
        ("uuid('00000001-0002-0003-0004-000500000006')", "[I;1,131075,262149,6]"),
        ("{a:1,a:2,'b c':{}}", "{a:2,\"b c\":{}}"),
    ] {
        assert_eq!(value(&mut s, text), held, "{text}");
    }
    for (text, message) in [
        ("01", "snbt.parser.leading_zero_not_allowed"),
        ("300b", "snbt.parser.number_parse_failure: 300"),
        ("-0x1", "snbt.parser.expected_non_negative_number"),
        ("1__", "snbt.parser.underscore_not_allowed"),
        ("[B;1s]", "snbt.parser.invalid_array_element_type"),
        // What does not fit a double is read as a whole number, and the rest is left over.
        ("1e999", "command.expected.separator"),
        ("rand(1)", "snbt.parser.no_such_operation: rand/1"),
        ("{'':1}", "snbt.parser.empty_key"),
        (r#""\x4""#, "snbt.parser.expected_hex_escape: 2"),
    ] {
        assert_eq!(syntax(&mut s, &format!("data modify storage t:v v set value {text}")), message, "{text}");
    }
    assert_eq!(syntax(&mut s, "data merge storage t:v 5"), "argument.nbt.expected.compound");
}

#[test]
fn data_changes_storage_by_paths() {
    let mut s = sim();
    let mut data = |command: &str, expected: i32| assert_eq!(result(&mut s, &format!("data {command}")), expected, "{command}");
    data("merge storage a {l:[{n:1,k:1b},{n:2}],i:[I;1,2],s:'hello',c:{x:1,y:{z:1}}}", 1);
    data("merge storage a {c:{y:{w:2}}}", 1);
    data("get storage a c.y", 2);
    data("get storage a l", 2);
    data("get storage a s", 5);
    data("get storage a l[{n:2}].n 2.6", 5);
    data("get storage a l[-1].n", 2);
    data("get storage a i[1]", 2);
    data("modify storage a l[].n set value 2", 1);
    data("modify storage a l append value {n:3}", 1);
    data("modify storage a l prepend value 0", 1);
    data("modify storage a l insert -2 value 9", 1);
    data("modify storage a new[{q:1}].r set value 1", 1);
    data("modify storage a i append value 3.9d", 1);
    // An array takes a number by its own kind: `ByteArrayTag.addTag` reads `byteValue`.
    data("modify storage b a set value [B;1b]", 1);
    data("modify storage b a append value 300.5d", 1);
    data("modify storage b a append value 300", 1);
    data("modify storage a l[{n:2}] merge value {m:1}", 2);
    data("modify storage a c.x set from storage a s", 1);
    data("modify storage a s set string storage a s 1 -1", 1);
    data("modify storage a t append string storage a i[]", 1);
    data("remove storage a l[{n:3}]", 1);
    let held = "{c:{x:\"hello\",y:{w:2,z:1}},i:[I;1,2,3],l:[0,{k:1b,m:1,n:2},{m:1,n:2},9],new:[{q:1,r:1}],s:\"ell\",t:[\"1\",\"2\",\"3\"]}";
    assert_eq!(storage(&s, "minecraft:a"), held);
    assert_eq!(storage(&s, "minecraft:b"), "{a:[B;1b,127b,44b]}");
    for (command, message) in [
        ("merge storage a {s:'ell'}", "commands.data.merge.failed"),
        ("modify storage a l[0] set value 0", "commands.data.merge.failed"),
        ("get storage a l[].n", "commands.data.get.multiple"),
        ("get storage a c.q.r", "arguments.nbtpath.nothing_found: c.q"),
        ("get storage a s 2", "commands.data.get.invalid: s"),
        ("remove storage a q", "commands.data.merge.failed"),
        ("modify storage a l insert 9 value 1", "commands.data.modify.invalid_index: 9"),
        ("modify storage a s append value 1", "commands.data.modify.expected_list"),
        ("modify storage a s merge value {}", "commands.data.modify.expected_object: \"ell\""),
        ("modify storage a s set string storage a s 4", "commands.data.modify.invalid_substring: 4 3"),
        ("modify storage a s set string storage a c", "commands.data.modify.expected_value: {x:\"hello\",y:{w:2,z:1}}"),
        ("modify storage a l[7].a.b set value 1", "arguments.nbtpath.nothing_found: l[7]"),
        ("get block 0 5 0", "commands.data.block.invalid"),
    ] {
        assert_eq!(run(&mut s, &format!("data {command}")), failed(message), "{command}");
    }
    assert_eq!(storage(&s, "minecraft:a"), held, "a failure changes nothing");
    assert_eq!(syntax(&mut s, "data get storage a l..n"), "arguments.nbtpath.node.invalid");
    assert_eq!(result(&mut s, "data remove storage a l[]"), 4);
    for key in ["c", "i", "l", "new", "s", "t"] {
        assert_eq!(run(&mut s, &format!("data remove storage a {key}")), None);
    }
    assert_eq!(storage(&s, "minecraft:a"), "none", "nothing is kept for an empty compound");
}

#[test]
fn data_reads_and_changes_blocks_and_entities() {
    let mut s = sim();
    assert_eq!(run(&mut s, r#"setblock 2 1 0 barrel{Items:[{Slot:3b,id:"minecraft:dirt",count:2}]}"#), None);
    assert_eq!(result(&mut s, "data get block 2 1 0 Items[0].count"), 2);
    assert_eq!(result(&mut s, "data get block 2 1 0 x"), 2);
    put(&mut s, (3, 0, 0), "stone");
    assert_eq!(run(&mut s, "setblock 3 1 0 comparator[facing=west] strict"), None);
    assert_eq!(result(&mut s, "data get block 3 1 0 OutputSignal"), 0);
    assert_eq!(run(&mut s, "data modify block 2 1 0 Items[0].count set value 64"), None);
    s.run(4);
    assert_eq!(result(&mut s, "data get block 3 1 0 OutputSignal"), 1, "the comparator hears of it");
    let cart = r#"{id:"minecraft:minecart",NoGravity:1b,Motion:[0.0,0.0,0.0]}"#;
    let uid = s.load_entity(&from_snbt(cart).unwrap(), Some([2.5, 5.0, 0.5])).expect("a minecart");
    assert_eq!(run(&mut s, "data merge entity @n {Tags:[a,b],UUID:[I;1,2,3,4],Pos:[7.5d,5.0d,0.5d]}"), None);
    let e = s.entities().iter().find(|e| e.uid == uid).unwrap();
    assert_eq!((e.tags.len(), e.pos), (2, [7.5, 5.0, 0.5]));
    assert_eq!(run(&mut s, "data get entity @e[nbt={UUID:[I;1,2,3,4]},limit=1]"), failed("argument.entity.notfound.entity"));
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    assert_eq!(run(&mut s, "data merge entity @p {Tags:[a]}"), failed("commands.data.entity.invalid"));
    assert_eq!(syntax(&mut s, "data get entity @e"), "argument.entity.toomany");
}

#[test]
fn execute_stores_and_tests_data() {
    let mut s = sim();
    run(&mut s, "data merge storage a {l:[1,2,3]}");
    for (kind, scale, held) in
        [("int", 1.5, "4"), ("byte", 100.0, "44b"), ("short", 1.0, "3s"), ("float", 0.5, "1.5f"), ("double", 0.1, "0.30000000000000004d")]
    {
        let command = format!("execute store result storage b v {kind} {scale} run data get storage a l");
        assert_eq!(run(&mut s, &command), None);
        assert_eq!(storage(&s, "minecraft:b"), format!("{{v:{held}}}"));
    }
    assert_eq!(run(&mut s, "execute store success storage b v byte 1 run data get storage a q"), failed("arguments.nbtpath.nothing_found: q"));
    assert_eq!(storage(&s, "minecraft:b"), "{v:0b}");
    assert_eq!(result(&mut s, "execute if data storage a l[]"), 3);
    assert_eq!(result(&mut s, "execute if data storage a {l:[2]}"), 1);
    assert_eq!(result(&mut s, "execute if data storage a {l:[2,2,2,2]}"), 0);
    assert_eq!(result(&mut s, "execute unless data storage a q"), 1);
    assert_eq!(run(&mut s, "execute if data storage a q run setblock 0 5 0 stone"), None);
    assert_eq!(state(&s, (0, 5, 0)), "air");
}

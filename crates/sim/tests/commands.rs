//! Commands run by command blocks. Expected values are worked out from the game's `Commands`,
//! `SetBlockCommand`, `FillCommand` and the argument types.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{BlockState, Pos};
use rdk_sim::{ErrorKind, Rules, Sim};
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
    ] {
        let before = s.notes().len();
        assert_eq!(run(&mut s, command), Some((ErrorKind::Syntax, message.to_string())), "{command}");
        assert_eq!(s.notes().len(), before + 1, "{command}");
    }
    assert_eq!(run(&mut s, "say hi").map(|e| e.0), Some(ErrorKind::Unsupported));
    assert!(s.notes().iter().any(|n| n.what.contains("say hi")));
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

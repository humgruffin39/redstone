//! Sign interactions through the same use and placement paths as the bench player.

use rdk_core::data::GameData;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::{PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

const HERE: Pos = Pos::new(0, 2, 0);
const HIT: [f64; 3] = [0.5, 2.5, 0.5];
const BOTH: &str = r#"{front_text:{messages:["F","","",""],filtered_messages:["X","","",""]},
    back_text:{messages:["B","","",""],color:"orange"},keep:7}"#;

fn put(sim: &mut Sim, pos: Pos, block: &str) {
    let state = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(pos, state);
}

fn world(block: &str, tag: &str) -> Sim {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        Arc::new(GameData::from_json(&std::fs::read_to_string(file).unwrap()).unwrap())
    });
    let mut sim = Sim::new(data.clone(), Rules::detect(data));
    put(&mut sim, HERE, block);
    sim.load_block_entity(HERE, from_snbt(tag).unwrap());
    sim
}

fn tag(sim: &Sim, pos: Pos) -> &Nbt {
    sim.block_entity(pos).unwrap().nbt.as_ref().unwrap()
}

fn apply(sim: &mut Sim, item: &str, face: Dir, look: Dir) -> bool {
    let stack = sim.held(item);
    sim.use_item_on(HERE, &stack, face, HIT, look)
}

#[test]
fn the_players_position_selects_the_side_for_all_four_mounts() {
    for (block, look) in [
        ("oak_sign[rotation=2]", Dir::North),
        ("oak_wall_sign[facing=east]", Dir::West),
        ("oak_hanging_sign[rotation=10]", Dir::South),
        ("oak_wall_hanging_sign[facing=west]", Dir::East),
    ] {
        let mut sim = world(block, BOTH);
        assert!(apply(&mut sim, "light_blue_dye", Dir::Up, look));
        assert!(apply(&mut sim, "glow_ink_sac", Dir::Up, look.opposite()));
        let nbt = tag(&sim, HERE);
        assert_eq!(path(nbt, &["front_text", "color"]), Some(&Nbt::String("light_blue".into())), "{block}");
        assert_eq!(path(nbt, &["front_text", "filtered_messages"]), Some(&from_snbt(r#"["X","","",""]"#).unwrap()));
        assert_eq!(path(nbt, &["back_text", "color"]), Some(&Nbt::String("orange".into())));
        assert_eq!(path(nbt, &["back_text", "has_glowing_text"]), Some(&Nbt::Byte(1)));
        assert_eq!(path(nbt, &["keep"]), Some(&Nbt::Int(7)));
        assert!(apply(&mut sim, "ink_sac", Dir::Up, look.opposite()));
        assert_eq!(path(tag(&sim, HERE), &["back_text", "has_glowing_text"]), Some(&Nbt::Byte(0)));
    }
}

#[test]
fn vertical_aim_and_wall_board_offset_break_side_on_ties() {
    // Actor.aim sets a pitch of 89.9, leaving the player a little north of the hit.
    let mut sim = world("oak_sign[rotation=0]", BOTH);
    assert!(apply(&mut sim, "red_dye", Dir::Up, Dir::Down));
    assert_eq!(path(tag(&sim, HERE), &["back_text", "color"]), Some(&Nbt::String("red".into())));

    // North of the block centre, but south of the wall sign's board.
    let mut sim = world("oak_wall_sign[facing=south]", BOTH);
    let dye = sim.held("red_dye");
    assert!(sim.use_item_on(HERE, &dye, Dir::East, [1.0, 2.5, 0.2], Dir::West));
    assert_eq!(path(tag(&sim, HERE), &["front_text", "color"]), Some(&Nbt::String("red".into())));
}

#[test]
fn dye_uses_the_component_and_ink_needs_a_nonempty_line() {
    let mut sim = world("oak_sign[rotation=0]", BOTH);
    let mut stack = sim.held("blue_dye");
    stack.components = Some(r#"{"minecraft:dye":"lime"}"#.into());
    assert!(sim.use_item_on(HERE, &stack, Dir::South, HIT, Dir::North));
    assert_eq!(path(tag(&sim, HERE), &["front_text", "color"]), Some(&Nbt::String("lime".into())));
    stack.components = Some(r#"{"!minecraft:dye":{}}"#.into());
    assert!(sim.use_item_on(HERE, &stack, Dir::South, HIT, Dir::North));
    assert_eq!(path(tag(&sim, HERE), &["front_text", "color"]), Some(&Nbt::String("lime".into())));

    let text = r#"{front_text:{messages:[{text:"",extra:["ok"]},"","",""]},back_text:{messages:["","","",""]}}"#;
    let mut sim = world("oak_sign[rotation=0]", text);
    assert!(apply(&mut sim, "glow_ink_sac", Dir::Up, Dir::North));
    assert!(apply(&mut sim, "glow_ink_sac", Dir::Up, Dir::South));
    assert_eq!(path(tag(&sim, HERE), &["front_text", "has_glowing_text"]), Some(&Nbt::Byte(1)));
    assert_eq!(path(tag(&sim, HERE), &["back_text", "has_glowing_text"]), None);
}

#[test]
fn honeycomb_waxes_even_blank_signs_and_locks_both_sides() {
    for contents in ["{}", BOTH] {
        let mut sim = world("oak_sign[rotation=0]", contents);
        assert!(apply(&mut sim, "honeycomb", Dir::Up, Dir::North));
        let waxed = tag(&sim, HERE).clone();
        assert_eq!(path(&waxed, &["is_waxed"]), Some(&Nbt::Byte(1)));
        assert!(apply(&mut sim, "glow_ink_sac", Dir::Up, Dir::North));
        assert!(apply(&mut sim, "green_dye", Dir::Up, Dir::South));
        assert!(sim.use_block(HERE, Dir::North));
        assert_eq!(&waxed, tag(&sim, HERE));
        assert!(!sim.notes().iter().any(|n| n.what.contains("editor")));
    }
}

/// `SignBlockEntity.saveAdditional` puts a boolean, whatever number `getBooleanOr` read.
#[test]
fn a_sign_saves_its_wax_as_a_boolean() {
    for (given, saved) in [("256", 0), ("256d", 1), ("0.5d", 0), ("300.7f", 1), ("1b", 1), ("\"yes\"", 0)] {
        let sim = world("oak_sign[rotation=0]", &format!("{{is_waxed:{given}}}"));
        let data = sim.block_entity_data(HERE).unwrap();
        assert_eq!(path(&data, &["is_waxed"]), Some(&Nbt::Byte(saved)), "{given}");
    }
}

#[test]
fn only_changed_text_or_wax_wakes_a_comparator_and_emits_frequency_eleven() {
    for (item, contents, changed) in [
        ("red_dye", BOTH, true),
        ("glow_ink_sac", BOTH, true),
        ("honeycomb", "{}", true),
        ("black_dye", BOTH, false),
        ("ink_sac", BOTH, false),
        ("blue_dye", "{}", false),
        ("honeycomb", "{is_waxed:1b}", false),
        ("red_dye", r#"{is_waxed:1,front_text:{messages:["A","","",""]}}"#, false),
        ("honeycomb", "{is_waxed:256}", true),
        ("honeycomb", "{is_waxed:-0.25d}", false),
        ("honeycomb", "{is_waxed:0.75f}", true),
    ] {
        let mut sim = world("oak_sign[rotation=0]", contents);
        for x in -1..=4 {
            for z in 0..=2 {
                put(&mut sim, Pos::new(x, 1, z), "stone");
            }
        }
        // A stale comparator recomputes only on BlockEntity.setChanged.
        let stale = HERE.offset(Dir::West);
        put(&mut sim, stale, "comparator[facing=east,powered=true]");
        put(&mut sim, Pos::new(4, 2, 0), "sculk_sensor");
        put(&mut sim, Pos::new(4, 2, 1), "comparator[facing=north]");
        let wire = Pos::new(4, 2, 2);
        put(&mut sim, wire, "redstone_wire[north=side,south=side]");
        assert!(apply(&mut sim, item, Dir::Up, Dir::North));
        assert_eq!(sim.scheduled().iter().any(|t| t.pos == stale), changed, "{item}");
        sim.run(10);
        let power = sim.data().get(sim.get(wire), "power");
        assert_eq!(power, Some(if changed { "11" } else { "0" }), "{item}");
    }
}

#[test]
fn a_hanging_sign_chains_below_a_ceiling_sign_or_across_a_wall_sign_edge() {
    let mut sim = world("oak_hanging_sign[rotation=0]", BOTH);
    put(&mut sim, HERE.above(), "stone");
    assert!(apply(&mut sim, "birch_hanging_sign", Dir::North, Dir::North));
    assert_eq!(sim.data().name(sim.get(HERE.offset(Dir::North))), "air");
    assert!(apply(&mut sim, "birch_hanging_sign", Dir::Down, Dir::North));
    assert_eq!(
        sim.data().name(sim.get(HERE.below())),
        "birch_hanging_sign[attached=false,rotation=0,waterlogged=false]"
    );
    assert!(!apply(&mut sim, "oak_hanging_sign", Dir::Down, Dir::North));

    let mut sim = world("oak_wall_hanging_sign[facing=south]", BOTH);
    put(&mut sim, HERE.offset(Dir::West), "stone");
    assert!(apply(&mut sim, "birch_hanging_sign", Dir::East, Dir::North));
    let placed = sim.get(HERE.offset(Dir::East));
    assert_eq!(sim.data().name(placed), "birch_wall_hanging_sign[facing=south,waterlogged=false]");
}

#[test]
fn only_a_waxed_run_command_on_the_side_faced_blocks_chaining() {
    let text = r#"{is_waxed:true,front_text:{messages:[{text:"Go",click_event:{action:"run_command",command:"/help"}},"","",""]},
        back_text:{messages:["run_command","click_event","",""]}}"#;
    let mut sim = world("oak_hanging_sign[rotation=0]", text);
    put(&mut sim, HERE.above(), "stone");
    assert!(apply(&mut sim, "oak_hanging_sign", Dir::Down, Dir::North));
    assert_eq!(sim.data().name(sim.get(HERE.below())), "air");
    assert!(apply(&mut sim, "oak_hanging_sign", Dir::Down, Dir::South));
    assert!(sim.data().name(sim.get(HERE.below())).starts_with("oak_hanging_sign["));
}

#[test]
fn only_root_click_actions_handle_an_unwaxed_sign() {
    let text = r#"{allow_op_features:true,front_text:{messages:[
        {text:"Go",click_event:{action:"run_command",command:"/help"}},"","",""]},
        back_text:{messages:[{text:"Go",click_event:{action:"suggest_command",command:"/help"}},
        {text:"",extra:[{text:"Go",click_event:{action:"run_command",command:"/help"}}]},"",""]}}"#;
    let mut sim = world("oak_sign[rotation=0]", text);
    assert!(sim.use_block(HERE, Dir::North));
    // `/help` runs, which is not copied.
    assert!(sim.take_notes().iter().any(|n| n.what.contains("/help")));
    assert!(sim.use_block(HERE, Dir::South));
    let notes = sim.take_notes();
    assert!(notes.iter().any(|n| n.what.contains("editor")));
    assert!(!notes.iter().any(|n| n.what.contains("/help")));
    let text = r#"{front_text:{messages:[{translate:"gui.done"},"","",""]}}"#;
    let mut sim = world("oak_sign[rotation=0]", text);
    assert!(!sim.use_block(HERE, Dir::North));
}

/// `executeClickCommandsIfPresent`: every line's command, from the middle of the sign.
#[test]
fn a_click_runs_the_commands_of_the_side_faced() {
    // `getBooleanOr` takes the low byte of any number.
    for (allowed, tag) in [(true, "true"), (true, "1"), (false, "256"), (true, "256d"), (false, "false")] {
        let text = format!(
            r#"{{allow_op_features:{tag},is_waxed:true,front_text:{{messages:[
            {{text:"a",click_event:{{action:"run_command",command:"/setblock ~ ~2 ~ stone"}}}},"",
            {{text:"b",click_event:{{action:"run_command",command:"setblock ~1 ~-.5 ~ gold_block"}}}},""]}}}}"#
        );
        let mut sim = world("oak_sign[rotation=0]", &text);
        assert!(sim.use_block(HERE, Dir::North));
        let at = |x, y| sim.data().name(sim.get(Pos::new(x, y, 0)));
        let expected = if allowed { ["stone", "gold_block"] } else { ["air", "air"] };
        assert_eq!([at(0, 4), at(1, 2)], expected);
        // The other side has none.
        assert!(sim.use_block(HERE, Dir::South));
    }
}

/// `createCommandSourceStack` with the player who clicked.
#[test]
fn a_sign_s_command_runs_as_the_player() {
    let text = r#"{allow_op_features:true,is_waxed:true,front_text:{messages:[
        {text:"a",click_event:{action:"run_command",command:"tag @s add clicked"}},"","",""]}}"#;
    let mut sim = world("oak_sign[rotation=0]", text);
    let p = sim.add_player([0.5, 2.0, 2.5], &PlayerOptions { y_rot: 180.0, ..Default::default() });
    sim.player_use_item_on(p, Slot::MainHand, HERE, Dir::South, HIT);
    let player = sim.entities().iter().find(|e| e.uid == p).unwrap();
    assert_eq!(player.tags, ["clicked"]);
}

#[test]
fn placing_a_written_sign_keeps_both_sides_and_respects_wax() {
    let mut sim = world("stone", "{}");
    let mut stack = sim.held("oak_sign");
    stack.components = Some(
        r#"{"minecraft:sign_text_front":{messages:["A","","",""],color:"red"},
        "minecraft:sign_text_back":{messages:["B","","",""],has_glowing_text:true},"minecraft:waxed":{},
        "minecraft:block_entity_data":{id:"minecraft:sign",allow_op_features:true}}"#
            .into(),
    );
    assert!(sim.use_item_on(HERE, &stack, Dir::Up, [0.5, 3.0, 0.5], Dir::North));
    let nbt = tag(&sim, HERE.above());
    assert_eq!(path(nbt, &["front_text", "color"]), Some(&Nbt::String("red".into())));
    assert_eq!(path(nbt, &["back_text", "has_glowing_text"]), Some(&Nbt::Byte(1)));
    assert_eq!(path(nbt, &["is_waxed"]), Some(&Nbt::Byte(1)));
    assert_eq!(path(nbt, &["allow_op_features"]), None);
    assert!(!sim.notes().iter().any(|n| n.what.contains("editor")));
}

/// `updateSignText`: only the player with the editor open writes, once; each line keeps its style,
/// formatting codes go, and nobody else may dye or open the sign meanwhile.
#[test]
fn a_player_writes_on_a_sign_while_nobody_else_may() {
    let text = r#"{front_text:{messages:[{text:"F",color:"red",extra:["x"]},"","",""],filtered_messages:["X","","",""]}}"#;
    let mut sim = world("oak_sign[rotation=0]", text);
    // South of a sign that faces south.
    let [a, b] = [0.3, 0.7].map(|x| sim.add_player([x, 2.0, 2.5], &PlayerOptions::default()));
    let dye = sim.held("blue_dye");
    sim.set_player_inventory_slot(b, 0, Some(dye));
    assert!(!sim.player_write_sign(a, HERE, true, ["a", "b", "c", "d"]));
    sim.player_use_item_on(a, Slot::MainHand, HERE, Dir::South, HIT);
    assert_eq!(sim.sign_editor(HERE), Some(a));
    sim.player_use_item_on(b, Slot::MainHand, HERE, Dir::South, HIT);
    assert_eq!(sim.sign_editor(HERE), Some(a));
    assert_ne!(path(tag(&sim, HERE), &["front_text", "color"]), Some(&Nbt::String("blue".into())));
    assert!(!sim.player_write_sign(b, HERE, true, ["a", "b", "c", "d"]));
    sim.run(2);
    assert!(sim.player_write_sign(a, HERE, true, ["\u{a7}cone", "two\u{a7}", "", "\u{a7}zfour"]));
    let front = path(tag(&sim, HERE), &["front_text"]).unwrap();
    let lines = "[{text:\"one\",color:\"red\"},\"two\u{a7}\",\"\",\"\u{a7}zfour\"]";
    assert_eq!(path(front, &["messages"]), Some(&from_snbt(lines).unwrap()));
    assert_eq!(path(front, &["filtered_messages"]), None);
    assert!(!sim.player_write_sign(a, HERE, true, ["a", "b", "c", "d"]));
    sim.player_use_item_on(b, Slot::MainHand, HERE, Dir::South, HIT);
    assert_eq!(path(tag(&sim, HERE), &["front_text", "color"]), Some(&Nbt::String("blue".into())));
}

/// `playerIsTooFarAwayToEdit`: the editor closes beyond four blocks more than reach.
#[test]
fn walking_away_from_a_sign_closes_its_editor() {
    let mut sim = world("oak_sign[rotation=0]", BOTH);
    let p = sim.add_player([0.5, 2.0, 2.5], &PlayerOptions::default());
    sim.player_use_item_on(p, Slot::MainHand, HERE, Dir::South, HIT);
    sim.move_player(p, [0.5, 2.0, 8.5]);
    sim.run(1);
    assert_eq!(sim.sign_editor(HERE), Some(p));
    sim.move_player(p, [0.5, 2.0, 12.5]);
    sim.run(1);
    assert_eq!(sim.sign_editor(HERE), None);
}

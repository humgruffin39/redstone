//! `/compute`, `/posteffect`, `/spectate` and `/waypoint`. Expected values are worked out from
//! `ComputeCommand`, `ContextIntProvider`, `PostEffectCommand`, `ServerPlayer.setCamera` and
//! `WaypointCommand`.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// Whether the entity tagged `name` saves exactly this icon, or none.
fn icon(s: &mut Sim, name: &str, colour: Option<i32>, style: &str) -> bool {
    let has = |s: &mut Sim, path: &str| count(s, &format!("@e[tag={name}] if data entity @e[tag={name},limit=1] {path}"));
    if has(s, "locator_bar_icon") == 0 {
        return colour.is_none() && style.is_empty();
    }
    let kept = match colour {
        Some(n) => has(s, &format!("locator_bar_icon{{color:{n}}}")) == 1,
        None => has(s, "locator_bar_icon.color") == 0,
    };
    kept && has(s, &format!("locator_bar_icon{{style:'minecraft:{style}'}}")) == 1
}

#[test]
fn compute_gives_the_number_of_a_provider() {
    let mut s = sim();
    let add = "{type:'add',inputs:[3,{type:'mul',inputs:[4,5]}]}";
    assert_eq!(result(&mut s, &format!("compute default integer {add}")), 23);
    assert_eq!(result(&mut s, "compute default integer +7"), 7);
    assert_eq!(result(&mut s, "compute default integer minecraft:cooking/fast_burn_time_reduction_factor"), 2);
    // `Mth.floor(original * scale)`, towards negative infinity.
    let half = "{type:'div',left:-5.0,right:2.0}";
    assert_eq!(result(&mut s, &format!("compute default float {half}")), -3);
    assert_eq!(result(&mut s, &format!("compute default float {half} 10")), -25);
    let unnamed = |v: &str| failed(&format!("commands.compute.result.unnamed.invalid: {v}"));
    assert_eq!(run(&mut s, "compute default float {type:'div',left:1.0,right:0.0}"), unnamed("Infinity"));
    assert_eq!(
        run(&mut s, "compute default integer {type:'div',left:1,right:0}"),
        unnamed("an arithmetic exception")
    );
    // A plain number reads as an id, which comes first.
    assert_eq!(
        syntax(&mut s, "compute default integer 7"),
        "argument.resource_or_id.no_such_element: minecraft:7 context_int_provider"
    );
}

/// `/data modify … compute`: `getFloat` and `getInt`, which are 0 where `/compute` fails.
#[test]
fn data_takes_computed_numbers() {
    let mut s = sim();
    put(&mut s, (3, 1, 0), "stone");
    let a = "data modify storage t:a";
    ok(&mut s, &format!("{a} f set compute default float {{type:'div',left:5.0,right:2.0}}"));
    ok(&mut s, &format!("{a} i set compute default integer {{type:'add',inputs:[3,4]}}"));
    ok(&mut s, &format!("{a} l append compute default float {{type:'div',left:1.0,right:0.0}}"));
    ok(&mut s, &format!("{a} l append compute default float +3"));
    let block = "{type:'conditional',condition:{type:'match_block',blocks:'stone'},on_true:4,on_false:9}";
    ok(&mut s, &format!("{a} b set compute block 3 1 0 integer {block}"));
    ok(&mut s, &format!("{a} z set compute default integer {{type:'div',left:1,right:0}}"));
    ok(&mut s, "summon pig 5 1 5 {Tags:['p']}");
    ok(&mut s, "scoreboard objectives add o dummy");
    ok(&mut s, "scoreboard players set @e[tag=p] o 12");
    let score = "{type:'score',target:'target_entity',score:'o',fallback:1}";
    ok(&mut s, &format!("{a} e set compute entity @e[tag=p,limit=1] integer {score}"));
    assert_eq!(storage(&s, "t:a"), "{b:4,e:12,f:2.5f,i:7,l:[0f,3f],z:0}");
    let lacks = "argument.resource.validation_failed";
    assert_eq!(syntax(&mut s, &format!("{a} e set compute default integer {score}")), lacks);
    let not = failed("commands.data.modify.expected_object: 7");
    assert_eq!(run(&mut s, &format!("{a} c merge compute default integer +7")), not);
}

#[test]
fn compute_looks_at_a_block_or_an_entity() {
    let mut s = sim();
    put(&mut s, (3, 1, 0), "stone");
    let test = "{type:'conditional',condition:{type:'match_block',blocks:'stone'},on_true:4,on_false:9}";
    assert_eq!(result(&mut s, &format!("compute block 3 1 0 integer {test}")), 4);
    assert_eq!(result(&mut s, &format!("compute block 4 1 0 integer {test}")), 9);
    assert_eq!(result(&mut s, &format!("compute default integer {test}")), 9);
    ok(&mut s, "scoreboard objectives add o dummy");
    ok(&mut s, "summon pig 5 1 5 {Tags:['p']}");
    ok(&mut s, "scoreboard players set @e[tag=p] o 12");
    let score = "{type:'score',target:'target_entity',score:'o',fallback:1}";
    assert_eq!(result(&mut s, &format!("compute entity @e[tag=p,limit=1] integer {score}")), 12);
    // `ValidationWrapper.validateStandAlone`: only this context has a target.
    let lacks = "argument.resource.validation_failed";
    assert_eq!(syntax(&mut s, &format!("compute default integer {score}")), lacks);
    assert_eq!(syntax(&mut s, &format!("compute block 3 1 0 integer {score}")), lacks);
    assert_eq!(syntax(&mut s, "compute default float {type:'enchantment_level',amount:1.0}"), lacks);
}

#[test]
fn post_effects_are_kept_for_each_player() {
    let mut s = sim();
    s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let far = s.add_player([9.5, 1.0, 0.5], &PlayerOptions::default());
    s.set_player_name(far, "Far");
    assert_eq!(result(&mut s, "posteffect add @a creeper"), 2);
    assert_eq!(run(&mut s, "posteffect add @a minecraft:creeper"), failed("commands.posteffect.add.failed"));
    assert_eq!(result(&mut s, "posteffect add Far spider"), 1);
    assert_eq!(result(&mut s, "posteffect list Far"), 2);
    assert_eq!(result(&mut s, "posteffect remove @a spider"), 1);
    assert_eq!(run(&mut s, "posteffect remove @a spider"), failed("commands.posteffect.remove.failed"));
    assert_eq!(result(&mut s, "posteffect clear @a"), 2);
    assert_eq!(run(&mut s, "posteffect clear @a"), failed("commands.posteffect.clear.failed"));
    assert_eq!(result(&mut s, "posteffect list Far"), 0);
}

#[test]
fn a_spectator_goes_where_its_camera_goes() {
    let mut s = sim();
    let me = s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    s.set_player_name(me, "Me");
    ok(&mut s, "summon armor_stand 20.5 1 0.5 {Tags:['a'],NoGravity:1b,Rotation:[90f,0f]}");
    ok(&mut s, "summon marker 5 1 5 {Tags:['m']}");
    let go = "spectate @e[tag=a,limit=1] Me";
    assert_eq!(run(&mut s, go), failed("commands.spectate.not_spectator"));
    ok(&mut s, "gamemode spectator Me");
    assert_eq!(run(&mut s, "spectate Me Me"), failed("commands.spectate.self"));
    assert_eq!(run(&mut s, "spectate @e[tag=m,limit=1] Me"), failed("commands.spectate.cannot_spectate"));
    assert_eq!(run(&mut s, "spectate"), failed("permissions.requires.player"));
    let at = |s: &Sim| s.entities().iter().find(|e| e.uid == me).unwrap().pos;
    assert_eq!(result(&mut s, go), 1);
    assert_eq!(at(&s), [20.5, 1.0, 0.5]);
    // `ServerPlayer.tick` goes after it as it moves.
    ok(&mut s, "tp @e[tag=a] 30.5 1 0.5");
    s.tick();
    assert_eq!(at(&s), [30.5, 1.0, 0.5]);
    // Teleporting the player itself lets go of the camera, as stopping does.
    ok(&mut s, "tp Me 2.5 1 0.5");
    s.tick();
    assert_eq!(at(&s), [2.5, 1.0, 0.5]);
    ok(&mut s, go);
    ok(&mut s, "execute as Me run spectate");
    ok(&mut s, "tp @e[tag=a] 40.5 1 0.5");
    s.tick();
    assert_eq!(at(&s), [30.5, 1.0, 0.5]);
    // A camera that is gone leaves the player where it was.
    ok(&mut s, go);
    ok(&mut s, "kill @e[tag=a]");
    for _ in 0..25 {
        s.tick();
    }
    assert_eq!(at(&s), [40.5, 1.0, 0.5]);
}

#[test]
fn waypoints_are_those_that_transmit_and_keep_their_icon() {
    let mut s = sim();
    assert_eq!(result(&mut s, "waypoint list"), 0);
    s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    ok(&mut s, "summon pig 5 1 5 {Tags:['p']}");
    ok(&mut s, "summon marker 5 1 5 {Tags:['m']}");
    assert_eq!(result(&mut s, "waypoint list"), 1);
    ok(&mut s, "attribute @e[tag=p,limit=1] waypoint_transmit_range base set 10");
    assert_eq!(result(&mut s, "waypoint list"), 2);
    assert!(icon(&mut s, "p", None, ""));
    assert_eq!(result(&mut s, "waypoint modify @e[tag=p,limit=1] color red"), 0);
    assert!(icon(&mut s, "p", Some(16733525), "default"));
    // `HexColorArgument` gives an opaque colour, and doubles three digits.
    ok(&mut s, "waypoint modify @e[tag=p,limit=1] color hex 0f8");
    assert!(icon(&mut s, "p", Some(0xff00ff88u32 as i32), "default"));
    assert_eq!(syntax(&mut s, "waypoint modify @e[tag=p,limit=1] color hex 0f"), "argument.hexcolor.invalid: 0f");
    ok(&mut s, "waypoint modify @e[tag=p,limit=1] style set bowtie");
    ok(&mut s, "waypoint modify @e[tag=p,limit=1] color reset");
    assert!(icon(&mut s, "p", None, "bowtie"));
    ok(&mut s, "waypoint modify @e[tag=p,limit=1] style reset");
    assert!(icon(&mut s, "p", None, ""));
    assert_eq!(run(&mut s, "waypoint modify @e[tag=m,limit=1] color red"), failed("argument.waypoint.invalid"));
    // `trackWaypoint` does not ask whether the entity transmits.
    ok(&mut s, "summon cow 9 1 9 {Tags:['c'],locator_bar_icon:{style:'bowtie',color:5}}");
    assert!(icon(&mut s, "c", Some(5), "bowtie"));
    assert_eq!(result(&mut s, "waypoint list"), 2);
    ok(&mut s, "waypoint modify @e[tag=c,limit=1] color blue");
    assert_eq!(result(&mut s, "waypoint list"), 3);
    // `onAttributeUpdated` takes it out again once its range is nothing.
    for range in [5, 0] {
        ok(&mut s, &format!("attribute @e[tag=c,limit=1] waypoint_transmit_range base set {range}"));
        s.tick();
    }
    assert_eq!(result(&mut s, "waypoint list"), 2);
}

#[test]
fn recipes_are_given_and_taken() {
    let mut s = sim();
    for x in [0.5, 3.5] {
        s.add_player([x, 1.0, 0.5], &PlayerOptions::default());
    }
    assert_eq!(result(&mut s, "recipe give @a stick"), 2);
    assert_eq!(run(&mut s, "recipe give @a stick"), failed("commands.recipe.give.failed"));
    assert_eq!(result(&mut s, "recipe take @p stick"), 1);
    assert_eq!(result(&mut s, "recipe take @a stick"), 1);
    assert_eq!(run(&mut s, "recipe take @a *"), failed("commands.recipe.take.failed"));
    // A special recipe cannot be learnt, and is not found.
    let special = "minecraft:crafting_special_repairitem";
    let ids: Vec<_> = s.data().recipes.iter().filter(|r| matches!(&r.kind, rdk_core::recipes::RecipeKind::Special(t, _) if t == "crafting_special_repairitem")).map(|r| r.id.clone()).collect();
    assert_eq!(ids.len(), 1, "{special}");
    assert_eq!(run(&mut s, &format!("recipe give @a {}", ids[0])), failed(&format!("recipe.notFound: {}", ids[0])));
    assert_eq!(run(&mut s, "recipe give @a nothing"), failed("recipe.notFound: minecraft:nothing"));
    // A book is copied with one to eight more, which are eight displays; the rest have one.
    let all: u32 = s.data().learnable.values().sum();
    assert_eq!(result(&mut s, "recipe give @p *"), all as i32);
}

#[test]
fn a_modifier_keeps_the_types_of_its_numbers() {
    let mut s = sim();
    ok(&mut s, "summon armor_stand 5 1 5 {Tags:['a'],equipment:{mainhand:{id:'stick',count:1}}}");
    let data = "{a:5b,b:3s,c:7L,d:1.5f,e:2,f:[I;1,2],g:[1b,300s]}";
    ok(&mut s, &format!("item modify entity @e[tag=a] weapon.mainhand {{type:'set_components',components:{{custom_data:{data}}}}}"));
    let has = format!("execute if items entity @e[tag=a] weapon.mainhand stick[custom_data={data}]");
    assert_eq!(result(&mut s, &has), 1);
    let ints = "stick[custom_data={a:5,b:3,c:7,d:1.5,e:2,f:[1,2],g:[1,300]}]";
    assert_eq!(result(&mut s, &format!("execute if items entity @e[tag=a] weapon.mainhand {ints}")), 0);
}

/// `BlockEntity.setComponents`: a jukebox reads no name, so it keeps one among its components, and
/// a barrel has a field for it.
#[test]
fn a_placed_blocks_name_goes_where_the_game_keeps_it() {
    for (block, path) in [("jukebox", "components.'minecraft:custom_name'"), ("barrel", "CustomName")] {
        let mut s = sim();
        put(&mut s, (2, 0, 0), "stone");
        let named = rdk_sim::world::Stack { components: Some("{\"minecraft:custom_name\":\"N\"}".into()), ..s.held(block) };
        let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(named), ..Default::default() });
        s.player_use_item_on(p, rdk_sim::Slot::MainHand, Pos::new(2, 0, 0), rdk_core::Dir::Up, [2.5, 1.0, 0.5]);
        assert!(state(&s, (2, 1, 0)).starts_with(block));
        assert_eq!(result(&mut s, &format!("execute if data block 2 1 0 {path}")), 1, "{block}");
        let other = if block == "barrel" { "components.'minecraft:custom_name'" } else { "CustomName" };
        assert_eq!(result(&mut s, &format!("execute if data block 2 1 0 {other}")), 0, "{block}");
    }
}

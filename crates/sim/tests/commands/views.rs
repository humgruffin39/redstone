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
    let unnamed = |v: &str| failed(&format!("command.compute.result.unnamed.invalid: {v}"));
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
    assert_eq!(result(&mut s, &format!("compute default integer {score}")), 1);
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
}

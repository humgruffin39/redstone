//! Commands that only show something, by their result and errors, and small ones.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// Two players, one at the sender and one 100 blocks east.
fn two() -> (Sim, u64, u64) {
    let mut s = sim();
    let near = s.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
    let far = s.add_player([100.5, 1.0, 0.5], &PlayerOptions::default());
    s.set_player_name(near, "Near");
    s.set_player_name(far, "Far");
    (s, near, far)
}

#[test]
fn messages_and_texts_count_their_readers() {
    let (mut s, ..) = two();
    let nobody = failed("argument.entity.notfound.player");
    for (command, expected) in [
        ("say hello @a and me@example @", 1),
        ("me waves", 1),
        ("msg @a hi", 2),
        ("tell Near hi", 1),
        ("w Far hi", 1),
        ("tellraw @a {text:'a',extra:[{selector:'@e'}]}", 2),
        ("title @a clear", 2),
        ("title Near reset", 1),
        ("title @a title 'a'", 2),
        ("title @a subtitle 'a'", 2),
        ("title Near actionbar ['a','b']", 1),
        ("title @a times 1s 2 0", 2),
        ("dialog clear @a", 2),
        ("list", 2),
        ("list uuids", 2),
        ("version", 1),
        ("defaultgamemode adventure", 0),
    ] {
        assert_eq!(result(&mut s, command), expected, "{command}");
        assert_eq!(run(&mut s, command), None);
    }
    for command in ["msg @a[tag=x] hi", "tellraw @a[tag=x] 'a'", "title @a[tag=x] clear", "stopsound @a[tag=x]"] {
        assert_eq!(run(&mut s, command), nobody, "{command}");
    }
    let many = failed("argument.entity.toomany");
    ok(&mut s, "scoreboard objectives add o dummy");
    assert_eq!(run(&mut s, "tellraw Near {score:{name:'@a',objective:'o'}}"), many);
    assert_eq!(syntax(&mut s, "say @e[no=1]"), "argument.entity.options.unknown: no");
    ok(&mut s, &format!("say {}", "a".repeat(256)));
    assert_eq!(syntax(&mut s, &format!("say {}", "a".repeat(257))), "argument.message.too_long: 257 256");
    assert_eq!(syntax(&mut s, "title @a title {tex:'a'}"), "argument.component.invalid");
    assert_eq!(told(&s), 3, "{:?}", s.notes());
}

#[test]
fn a_team_message_reaches_the_team() {
    let (mut s, ..) = two();
    ok(&mut s, "summon pig 5 1 5");
    ok(&mut s, "team add a");
    assert_eq!(run(&mut s, "teammsg hi"), failed("permissions.requires.entity"));
    assert_eq!(result(&mut s, "execute as Near run teammsg hi"), 0);
    ok(&mut s, "team join a Near");
    assert_eq!(result(&mut s, "execute as Near run tm hi"), 1);
    ok(&mut s, "team join a @e");
    assert_eq!(result(&mut s, "execute as @e[type=pig] run teammsg hi"), 2);
}

#[test]
fn particles_and_sounds_reach_players_in_range() {
    let (mut s, ..) = two();
    // The nearer player is in the block at the sender: 32 blocks from its middle is too far.
    for (command, expected) in [
        ("particle flame", 1),
        ("particle flame 32.4 1 0.5", 1),
        ("particle flame 32.4 1 0.5 0 0 0 0 1 force", 2),
        ("particle flame 32.4 1 0.5 0 0 0 0 1 force Far", 1),
        ("particle block{block_state:'stone'} 0 1 0 0 0 0 0 1 normal @a", 1),
        ("playsound a:b master @a", 1),
        ("playsound a:b block @a 16.5 1 0.5", 1),
        ("playsound a:b ui @a 16.6 1 0.5 1.1", 1),
        ("playsound a:b ui @a 50 1 0.5 1 1 0.1", 2),
        ("playsound a:b record @a 50.5 1 0.5 3.125", 2),
        ("playsound a:b ui @a 15 1 0.5 0.5", 1),
        ("execute as Near at @s run playsound a:b", 1),
        ("stopsound @a", 2),
        ("stopsound @a voice", 2),
        ("stopsound @a * a:b", 2),
        ("stopsound Near weather a:b", 1),
    ] {
        assert_eq!(result(&mut s, command), expected, "{command}");
    }
    let none = failed("commands.particle.failed");
    assert_eq!(run(&mut s, "particle flame 32.5 1.5 0.5"), none);
    assert_eq!(run(&mut s, "particle flame 0 1 0 0 0 0 0 1 normal Far"), none);
    let none = failed("commands.playsound.failed");
    assert_eq!(run(&mut s, "playsound a:b"), none);
    assert_eq!(run(&mut s, "playsound a:b ui @a 16.6 1 0.5"), none);
    // Particles go by the middle of the player's block.
    ok(&mut s, "tp Near 0.9 1 0.5");
    let none = failed("commands.particle.failed");
    assert_eq!(run(&mut s, "particle flame 32.6 1.5 0.5"), none);
    // The seed of a sound is a draw of the level's.
    let drawn = |s: &mut Sim, sound: bool| {
        s.seed(1);
        if sound {
            ok(s, "playsound a:b ui Near");
        }
        result(s, "random value 1..1000000")
    };
    assert_ne!(drawn(&mut s, false), drawn(&mut s, true));
    assert!(syntax(&mut s, "playsound a:b sky @a").starts_with("command."));
    assert!(syntax(&mut s, "stopsound @a *").starts_with("command."));
    assert_eq!(syntax(&mut s, "playsound a:b ui @a 0 0 0 1 2.1"), "argument.float.big: 2 2.1");
}

/// The options of particles, as each kind's codec reads them.
#[test]
fn particles_check_their_options() {
    let (mut s, ..) = two();
    for good in [
        "dust{color:[1.0,0.0,0.0],scale:1}",
        "dust{color:255,scale:4.0}",
        "dust_color_transition{from_color:1,to_color:[1,1,1],scale:0.01}",
        "block{block_state:{Name:'minecraft:stone'}}",
        "effect",
        "instant_effect{color:3,power:2.0}",
        "dragon_breath{power:2}",
        "entity_effect{color:[1.0,0.0,0.0,1.0]}",
        "item{item:'stone'}",
        "item{item:{id:'stone'}}",
        "vibration{destination:{type:'block',pos:[1,2,3]},arrival_in_ticks:3}",
        "trail{target:[1.0,2.0,3.0],color:1,duration:1}",
        "shriek{delay:0}",
        "sculk_charge{roll:0.5}",
        "geyser{water_blocks:1}",
        "geyser_base{water_blocks:1,burst_impulse_base:1.0}",
        "flame{a:1}",
    ] {
        ok(&mut s, &format!("particle {good}"));
    }
    for bad in [
        "dust",
        "dust{color:[1.0,0.0],scale:1}",
        "dust{color:1,scale:4.1}",
        "block{block_state:'nothing'}",
        "effect{power:'a'}",
        "entity_effect{color:[1.0,0.0,0.0]}",
        "item{item:'air'}",
        "vibration{destination:{type:'entity',pos:[1,2,3]},arrival_in_ticks:3}",
        "trail{target:[1.0,2.0,3.0],color:1,duration:0}",
        "geyser_base{water_blocks:1}",
    ] {
        let id = bad.split('{').next().unwrap();
        assert_eq!(syntax(&mut s, &format!("particle {bad}")), format!("particle.invalidOptions: minecraft:{id}"));
    }
    assert_eq!(syntax(&mut s, "particle nothing"), "particle.notFound: minecraft:nothing");
}

#[test]
fn game_modes_change_what_a_player_can_do() {
    let (mut s, near, _) = two();
    assert_eq!(result(&mut s, "gamemode creative @a"), 2);
    assert_eq!(result(&mut s, "gamemode creative @a"), 0);
    assert_eq!(count(&mut s, "@a[gamemode=creative]"), 2);
    assert_eq!(result(&mut s, "execute as Near run gamemode survival"), 1);
    assert_eq!(count(&mut s, "@a[gamemode=survival]"), 1);
    assert_eq!(run(&mut s, "gamemode survival"), failed("permissions.requires.player"));
    assert_eq!(syntax(&mut s, "gamemode 1 @a"), "argument.gamemode.invalid: 1");
    assert_eq!(result(&mut s, "gamemode adventure @a"), 2);
    assert_eq!((count(&mut s, "@a[gamemode=adventure]"), count(&mut s, "@a[gamemode=survival]")), (2, 0));
    ok(&mut s, "gamemode survival Near");
    ok(&mut s, "gamemode creative @a[name=!Near]");

    // A spectator leaves what it rides, flies, and goes on flying as a creative player in the air.
    ok(&mut s, "summon minecart 0.5 1 3.5");
    ok(&mut s, "ride Near mount @e[type=minecart,limit=1]");
    assert_eq!(result(&mut s, "gamemode spectator Near"), 1);
    assert_eq!(run(&mut s, "ride Near dismount"), failed("commands.ride.not_riding"));
    let i = |s: &Sim| s.entities().iter().position(|e| e.uid == near).unwrap();
    assert!(s.is_flying(i(&s)));
    ok(&mut s, "tp Near 0.5 5 0.5");
    ok(&mut s, "gamemode creative Near");
    assert!(s.is_flying(i(&s)));
    ok(&mut s, "gamemode survival Near");
    assert!(!s.is_flying(i(&s)));
    // Less than a block above the ground it lands.
    ok(&mut s, "gamemode spectator Near");
    put(&mut s, (0, 4, 0), "stone");
    ok(&mut s, "tp Near 0.5 5.9 0.5");
    ok(&mut s, "gamemode creative Near");
    assert!(!s.is_flying(i(&s)));
    // In a block it does not.
    ok(&mut s, "gamemode spectator Near");
    ok(&mut s, "tp Near 0.5 4.5 0.5");
    ok(&mut s, "gamemode creative Near");
    assert!(s.is_flying(i(&s)));

    // It also stops using an item.
    ok(&mut s, "gamemode survival Near");
    ok(&mut s, "item replace entity Near weapon.offhand with shield");
    s.player_use_item(near, rdk_sim::Slot::OffHand);
    let using = |s: &Sim| s.living_by_id(near).unwrap().using.is_some();
    assert!(using(&s));
    ok(&mut s, "gamemode spectator Near");
    assert!(!using(&s));

    // What the ground does through an enchantment stops for a spectator and comes back.
    ok(&mut s, "gamemode survival Near");
    put(&mut s, (0, 0, 8), "soul_sand");
    s.move_player(near, [0.5, 1.0, 8.5]);
    ok(&mut s, "item replace entity Near armor.feet with diamond_boots[enchantments={soul_speed:3}]");
    s.run(5);
    let speed = |s: &mut Sim| result(s, "attribute Near movement_speed get 100000");
    assert!(speed(&mut s) > 10000);
    ok(&mut s, "gamemode spectator Near");
    assert_eq!(speed(&mut s), 10000);
    ok(&mut s, "gamemode survival Near");
    assert!(speed(&mut s) > 10000);
}

#[test]
fn spawn_points_are_kept() {
    let (mut s, near, far) = two();
    let spawn = |s: &Sim, uid: u64| {
        let i = s.entities().iter().position(|e| e.uid == uid).unwrap();
        s.player_state(i).unwrap().respawn.map(|r| (r.pos, r.y_rot, r.x_rot))
    };
    assert_eq!(run(&mut s, "spawnpoint"), failed("permissions.requires.player"));
    assert_eq!(result(&mut s, "spawnpoint @a"), 2);
    assert_eq!(spawn(&s, far), Some((Pos::new(0, 1, 0), 0.0, 0.0)));
    assert_eq!(result(&mut s, "spawnpoint Near 3 4 5 270 -100"), 1);
    assert_eq!(spawn(&s, near), Some((Pos::new(3, 4, 5), -90.0, -90.0)));
    let far = failed("argument.pos.outofbounds");
    assert_eq!(run(&mut s, "spawnpoint Near 30000000 4 5"), far);
    assert_eq!(result(&mut s, "setworldspawn"), 1);
    assert_eq!(s.rules().respawn_point, Some(Pos::new(0, 1, 0)));
    assert_eq!(result(&mut s, "setworldspawn 7 8 9 90 0"), 1);
    assert_eq!(s.rules().respawn_point, Some(Pos::new(7, 8, 9)));
    assert_eq!(run(&mut s, "setworldspawn 30000000 4 5"), far);
}

#[test]
fn swings_and_seeds() {
    let (mut s, ..) = two();
    ok(&mut s, "summon minecart 5 1 5");
    assert_eq!(result(&mut s, "swing @e"), 2);
    assert_eq!(result(&mut s, "swing Near offhand stab 5"), 1);
    assert_eq!(result(&mut s, "execute as Near run swing"), 1);
    assert_eq!(run(&mut s, "swing"), failed("permissions.requires.entity"));
    assert_eq!(run(&mut s, "swing @e[type=minecart]"), failed("commands.swing.failed.notliving"));
    assert_eq!(syntax(&mut s, "swing @a mainhand jab"), "argument.swing_animation.invalid: jab");
    assert_eq!(syntax(&mut s, "swing @a mainhand stab 0"), "argument.time.tick_count_too_low: 1 0");
    s.seed(0x1_0000_0005);
    assert_eq!(result(&mut s, "seed"), 5);
    assert_eq!(told(&s), 3);
}

/// `ClickEvent.CODEC` and `HoverEvent.CODEC`: each action with what it needs.
#[test]
fn events_in_texts_are_checked() {
    let (mut s, _, _) = two();
    let click = |e: &str| format!("tellraw @a {{text:'a',click_event:{e}}}");
    let hover = |e: &str| format!("tellraw @a {{text:'a',hover_event:{e}}}");
    for good in [
        click("{action:open_url,url:'https://a.b/c'}"),
        click("{action:run_command,command:'say a'}"),
        click("{action:change_page,page:1b}"),
        click("{action:custom,id:'a:b'}"),
        hover("{action:show_text,value:{text:b}}"),
        hover("{action:show_item,id:stone,count:3}"),
        hover("{action:show_entity,id:pig,uuid:[I;1,2,3,4]}"),
        hover("{action:show_entity,id:pig,uuid:'0-0-0-0-1',name:b}"),
    ] {
        assert_eq!(result(&mut s, &good), 2, "{good}");
    }
    for bad in [
        click("{action:open_url,url:'file:///a'}"),
        click("{action:open_file,path:a}"),
        click("{action:run_command,value:'say a'}"),
        click("{action:change_page,page:0}"),
        click("{action:nothing}"),
        hover("{action:show_text}"),
        hover("{action:show_item,id:nothing}"),
        hover("{action:show_entity,id:pig}"),
    ] {
        assert_eq!(run(&mut s, &bad).map(|e| e.0), Some(ErrorKind::Syntax), "{bad}");
    }
}

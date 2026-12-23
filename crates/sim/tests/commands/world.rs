//! `/time`, `/weather`, `/difficulty`, `/gamerule`, `/random`, `/worldborder` and `/forceload`.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

#[test]
fn time_sets_moves_and_reads_the_clocks() {
    let mut s = sim();
    assert_eq!(result(&mut s, "time set 1000"), 1000);
    assert_eq!(run(&mut s, "time set 1000"), failed("commands.time.set.already_at_time: minecraft:overworld 1000"));
    assert_eq!(result(&mut s, "time set 1.5d"), 36000);
    // A time of day is always reached onwards: noon of the second day has just gone.
    assert_eq!(result(&mut s, "time set noon"), 54000);
    let there = "commands.time.set.already_at_time_marker: minecraft:overworld minecraft:noon";
    assert_eq!(run(&mut s, "time set noon"), failed(there));
    assert_eq!(result(&mut s, "time set night"), 61000);
    let none = "commands.time.no_time_marker_found: minecraft:dusk minecraft:overworld";
    assert_eq!(run(&mut s, "time set dusk"), failed(none));
    assert_eq!(result(&mut s, "time add 2s"), 61040);
    assert_eq!(result(&mut s, "time query time"), 61040);
    assert_eq!(result(&mut s, "time query minecraft:day"), 61040 % 24000);
    assert_eq!(result(&mut s, "time query day repetition"), 2);
    assert_eq!(result(&mut s, "time query moon"), 61040);
    assert_eq!(result(&mut s, "time query early_game repetition"), 0);
    assert_eq!(result(&mut s, "time add -100d"), 0);

    // The clock of the end goes by itself.
    assert_eq!(result(&mut s, "time of the_end set 5"), 5);
    assert_eq!(s.clock(), 0);
    let wrong = "commands.time.wrong_timeline_for_clock: minecraft:day minecraft:the_end";
    assert_eq!(run(&mut s, "time of the_end query day"), failed(wrong));

    ok(&mut s, "time pause");
    assert_eq!(run(&mut s, "time pause"), failed("commands.time.pause.already_paused: minecraft:overworld"));
    s.run(4);
    assert_eq!((s.clock(), result(&mut s, "time query gametime")), (0, 4));
    assert_eq!(result(&mut s, "time of the_end query time"), 9);
    ok(&mut s, "time resume");
    assert_eq!(run(&mut s, "time resume"), failed("commands.time.pause.already_running: minecraft:overworld"));
    ok(&mut s, "time rate 2.5");
    assert_eq!(run(&mut s, "time rate 2.5"), failed("commands.time.rate.already_same: minecraft:overworld 2.5"));
    s.run(3);
    assert_eq!(s.clock(), 7);
    // Setting it drops the half tick that was left over.
    ok(&mut s, "time set 0");
    s.run(1);
    assert_eq!(s.clock(), 2);
    assert_eq!(result(&mut s, "time set 0.53s"), 11);
    // `TimeArgument.parse` reads a double and rounds to a long, halves up.
    assert_eq!(result(&mut s, "time set 16777217"), 16777217);
    assert_eq!(result(&mut s, "time add -0.5"), 16777217);
    let far = "argument.time.tick_count_too_high: 2147483647 2400000000";
    assert_eq!(syntax(&mut s, "time add 100000d"), far);
    assert_eq!(syntax(&mut s, "time add -100000d"), "argument.time.tick_count_too_low: -2147483648 -2400000000");

    assert_eq!(syntax(&mut s, "time add 5x"), "argument.time.invalid_unit");
    assert_eq!(syntax(&mut s, "time rate 1001"), "argument.float.big: 1000 1001");
    assert_eq!(syntax(&mut s, "weather rain 0"), "argument.time.tick_count_too_low: 1 0");
}

#[test]
fn weather_difficulty_and_rules_change_the_world() {
    let mut s = sim();
    assert_eq!(result(&mut s, "weather rain 10s"), 200);
    s.run(30);
    assert!(s.is_raining());
    // Without a duration the result is -1, which still is a success.
    assert_eq!(result(&mut s, "weather clear"), -1);
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("weather clear")));

    assert_eq!(result(&mut s, "difficulty hard"), 0);
    assert_eq!(result(&mut s, "difficulty"), 3);
    assert_eq!(run(&mut s, "difficulty hard"), failed("commands.difficulty.failure: hard"));
    // A monster goes as soon as it is peaceful.
    ok(&mut s, "summon zombie 5 1 5 {NoAI:1b}");
    s.run(2);
    assert_eq!(count(&mut s, "@e[type=zombie]"), 1);
    ok(&mut s, "difficulty peaceful");
    s.run(2);
    assert_eq!(run(&mut s, "execute if entity @e[type=zombie]"), failed("commands.execute.conditional.fail"));

    assert_eq!(result(&mut s, "gamerule random_tick_speed"), 0);
    assert_eq!(result(&mut s, "gamerule random_tick_speed 7"), 7);
    assert_eq!((s.rules().random_tick_speed, result(&mut s, "gamerule minecraft:random_tick_speed")), (7, 7));
    assert_eq!(result(&mut s, "gamerule tnt_explodes"), 1);
    assert_eq!(result(&mut s, "gamerule tnt_explodes false"), 0);
    put(&mut s, (8, 1, 0), "redstone_block");
    ok(&mut s, "setblock 9 1 0 tnt");
    assert_eq!(state(&s, (9, 1, 0)), "tnt[unstable=false]");
    assert_eq!(run(&mut s, "gamerule tnt_explodes false"), failed("commands.gamerule.not_set: tnt_explodes 0"));
    assert_eq!(syntax(&mut s, "gamerule max_snow_accumulation_height 9"), "argument.integer.big: 8 9");
    assert_eq!(syntax(&mut s, "gamerule nothing"), "command.unknown.argument");
    assert_eq!(told(&s), 2);
    ok(&mut s, "gamerule limited_crafting true");
    assert_eq!(told(&s), 2);
    ok(&mut s, "gamerule respawn_radius 3");
    assert_eq!(told(&s), 3);

    ok(&mut s, "gamerule advance_time false");
    let clock = s.clock();
    s.run(3);
    assert_eq!(s.clock(), clock);
}

/// `Player.isInvulnerableTo` and `ServerPlayer.canHarmPlayer`.
#[test]
fn rules_spare_players_from_damage() {
    let mut s = sim();
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    let other = s.add_player([4.5, 1.0, 5.5], &PlayerOptions::default());
    let refused = |s: &mut Sim, command: &str| match run(s, command) {
        None => false,
        Some((ErrorKind::Failed, _)) => true,
        other => panic!("{other:?}"),
    };
    let me = "@a[limit=1,sort=nearest,x=0.5,y=1,z=5.5]";
    for (kind, rule) in [
        ("drown", "drowning_damage"),
        ("fall", "fall_damage"),
        ("in_fire", "fire_damage"),
        ("freeze", "freeze_damage"),
    ] {
        ok(&mut s, &format!("gamerule {rule} false"));
        assert!(refused(&mut s, &format!("damage {me} 1 {kind}")), "{kind}");
        ok(&mut s, &format!("gamerule {rule} true"));
        assert!(!refused(&mut s, &format!("damage {me} 1 {kind}")), "{kind}");
        s.run(25);
    }
    let by = format!("damage {me} 1 player_attack by @a[limit=1,sort=furthest,x=0.5,y=1,z=5.5]");
    assert!(s.living_by_id(other).is_some());
    ok(&mut s, "gamerule pvp false");
    assert!(refused(&mut s, &by));
    ok(&mut s, "gamerule pvp true");
    assert!(!refused(&mut s, &by));
}

#[test]
fn random_draws_from_the_level_or_a_sequence() {
    let mut s = sim();
    let drawn = |s: &mut Sim| result(s, "random value 1..100 a:b");
    let first = s.with_random_sequence("a:b", |next| next(100)) + 1;
    assert_eq!(drawn(&mut s), first);
    let second = drawn(&mut s);
    ok(&mut s, "random reset a:b");
    assert_eq!((drawn(&mut s), drawn(&mut s)), (first, second));
    drawn(&mut s);
    assert_eq!(result(&mut s, "random reset *"), 1);
    assert_eq!(result(&mut s, "random reset *"), 0);
    assert_eq!(drawn(&mut s), first);

    // A salt changes what comes, and what goes in can be left out.
    let row = |s: &mut Sim, id: &str| (0..6).map(|_| result(s, &format!("random value 1..1000 {id}"))).collect::<Vec<_>>();
    ok(&mut s, "random reset * 5 true false");
    let (one, other) = (row(&mut s, "a:one"), row(&mut s, "a:other"));
    assert_eq!(one, other);
    ok(&mut s, "random reset a:one 5 false false");
    assert_ne!(row(&mut s, "a:one"), one);
    ok(&mut s, "random reset a:one 6 true false");
    assert_ne!(row(&mut s, "a:one"), one);
    ok(&mut s, "random reset a:one 5 true true");
    assert_ne!(row(&mut s, "a:one"), one);
    ok(&mut s, "random reset a:one 5 true false");
    assert_eq!(row(&mut s, "a:one"), one);

    let r = result(&mut s, "random roll 3..4");
    assert!((3..=4).contains(&r));
    assert_eq!(run(&mut s, "random value 3"), failed("commands.random.error.range_too_small"));
    assert_eq!(run(&mut s, "random value 0.."), failed("commands.random.error.range_too_large"));
    assert_eq!(told(&s), 0);
}

#[test]
fn worldborder_sets_its_size_centre_and_limits() {
    let mut s = sim();
    assert_eq!(result(&mut s, "worldborder get"), 59999968);
    assert_eq!(result(&mut s, "worldborder set 100.6"), -59999867);
    assert_eq!(result(&mut s, "worldborder get"), 101);
    assert_eq!(run(&mut s, "worldborder set 100.6"), failed("commands.worldborder.set.failed.nochange"));
    assert_eq!(run(&mut s, "worldborder add -100"), failed("commands.worldborder.set.failed.small"));
    assert_eq!(run(&mut s, "worldborder add 59999960"), failed("commands.worldborder.set.failed.big: 59999968"));
    ok(&mut s, "worldborder set 100");
    // It moves for the time given, and more time is added to what is left.
    assert_eq!(result(&mut s, "worldborder add 10 10t"), 10);
    s.run(5);
    assert_eq!(result(&mut s, "worldborder get"), 105);
    ok(&mut s, "worldborder add 10 1s");
    assert_eq!(s.world_border().lerp_time(), 25);
    s.run(25);
    assert_eq!(result(&mut s, "worldborder get"), 115);

    ok(&mut s, "worldborder center 5 ~1.5");
    assert_eq!(s.world_border().center(), (5.5, 2.0));
    assert_eq!(run(&mut s, "worldborder center 5 ~1.5"), failed("commands.worldborder.center.failed"));
    ok(&mut s, "worldborder center 5.1 2.0");
    assert_eq!(s.world_border().center(), (5.1f32 as f64, 2.0));
    let far = "commands.worldborder.set.failed.far: 29999984";
    assert_eq!(run(&mut s, "worldborder center 30000000 0"), failed(far));
    assert_eq!(syntax(&mut s, "worldborder center 5"), "argument.pos2d.incomplete");
    // `LocalCoordinates.XZ`: left and forwards, whatever the pitch.
    ok(&mut s, "execute positioned 10.0 1 20.0 rotated 0 60 run worldborder center ^1 ^2");
    assert_eq!(s.world_border().center(), (11.0, 22.0));
    assert_eq!(syntax(&mut s, "worldborder center ^1"), "argument.pos2d.incomplete");
    assert_eq!(syntax(&mut s, "worldborder center ^1 2"), "argument.pos.mixed");
    assert_eq!(syntax(&mut s, "worldborder center 1 ^2"), "argument.pos.mixed");

    assert_eq!(result(&mut s, "worldborder damage amount 1.9"), 1);
    assert_eq!(run(&mut s, "worldborder damage buffer 5"), failed("commands.worldborder.damage.buffer.failed"));
    assert_eq!(result(&mut s, "worldborder warning distance 8"), 8);
    assert_eq!(result(&mut s, "worldborder warning time 5s"), 100);
    assert_eq!(run(&mut s, "worldborder warning time 100"), failed("commands.worldborder.warning.time.failed"));
    let b = s.world_border();
    assert_eq!((b.damage_per_block, b.safe_zone, b.warning_blocks, b.warning_time), (1.9f32 as f64, 5.0, 8, 100));
}

#[test]
fn forceload_keeps_a_list_of_chunks() {
    let mut s = sim();
    assert_eq!(result(&mut s, "forceload query"), 0);
    assert_eq!(result(&mut s, "forceload add -1 0 16 15"), 3);
    assert_eq!(result(&mut s, "forceload add 0 0 32 0"), 1);
    assert_eq!(run(&mut s, "forceload add ~ ~"), failed("commands.forceload.added.failure"));
    assert_eq!(result(&mut s, "forceload query"), 4);
    assert_eq!(result(&mut s, "forceload query -16 3"), 1);
    assert_eq!(run(&mut s, "forceload query -17 3"), failed("commands.forceload.query.failure: [-2, 0]"));
    assert_eq!(result(&mut s, "forceload remove 0 0"), 1);
    assert_eq!(run(&mut s, "forceload remove 0 0"), failed("commands.forceload.removed.failure"));
    assert_eq!(run(&mut s, "forceload add 0 0 256 255"), failed("commands.forceload.toobig: 256 272"));
    assert_eq!(run(&mut s, "forceload add 30000000 0"), failed("argument.pos.outofworld"));
    assert_eq!(result(&mut s, "forceload remove all"), 0);
    assert_eq!(result(&mut s, "forceload query"), 0);
}

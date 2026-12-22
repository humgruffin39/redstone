//! `/team` and `/bossbar`, texts, and what teams change for entities.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

#[test]
fn team_makes_changes_and_ends_teams() {
    let mut s = sim();
    assert_eq!(result(&mut s, "team add red"), 1);
    assert_eq!(result(&mut s, r#"team add blue {text:"The blue"}"#), 2);
    assert_eq!(run(&mut s, "team add red"), failed("commands.team.add.duplicate"));
    assert_eq!(result(&mut s, "team list"), 2);
    assert_eq!(run(&mut s, "team list green"), failed("team.notFound: green"));

    assert_eq!(result(&mut s, "team join red a"), 1);
    assert_eq!(result(&mut s, "team join red b"), 1);
    assert_eq!(result(&mut s, "team list red"), 2);
    // Joining takes a holder off its last team, and joining again counts too.
    assert_eq!(result(&mut s, "team join blue b"), 1);
    assert_eq!(result(&mut s, "team join blue b"), 1);
    assert_eq!((result(&mut s, "team list red"), result(&mut s, "team list blue")), (1, 1));
    // Leaving no team is a success of nothing.
    assert_eq!(result(&mut s, "team leave nobody"), 0);
    assert_eq!(result(&mut s, "team leave b"), 1);
    assert_eq!(result(&mut s, "team list blue"), 0);
    assert_eq!(run(&mut s, "team empty blue"), failed("commands.team.empty.unchanged"));
    ok(&mut s, "team join red d");
    assert_eq!(result(&mut s, "team empty red"), 2);
    ok(&mut s, "team join red a");
    assert_eq!(result(&mut s, "team remove red"), 1);
    ok(&mut s, "team add red");
    assert_eq!(result(&mut s, "team list red"), 0);
    assert_eq!(run(&mut s, "team join red"), failed("permissions.requires.entity"));
}

#[test]
fn team_options_are_refused_when_nothing_changes() {
    let mut s = sim();
    ok(&mut s, "team add red");
    let mut twice = |change: &str, error: &str| {
        let command = format!("team modify red {change}");
        assert_eq!(result(&mut s, &command), 0, "{change}");
        assert_eq!(run(&mut s, &command), failed(&format!("commands.team.option.{error}")), "{change}");
    };
    twice(r#"displayName "Red""#, "name.unchanged");
    twice(r#"displayName [{translate:"a.b",with:[1,"x"]},{text:"!",bold:true}]"#, "name.unchanged");
    twice("color dark_red", "color.unchanged");
    twice("color reset", "color.unchanged");
    twice("friendlyFire false", "friendlyfire.alreadyDisabled");
    twice("friendlyFire true", "friendlyfire.alreadyEnabled");
    twice("seeFriendlyInvisibles false", "seeFriendlyInvisibles.alreadyDisabled");
    twice("nametagVisibility never", "nametagVisibility.unchanged");
    twice("deathMessageVisibility hideForOwnTeam", "deathMessageVisibility.unchanged");
    twice("collisionRule pushOwnTeam", "collisionRule.unchanged");
    assert_eq!(result(&mut s, r#"team modify red prefix "[R]""#), 1);
    // A team's first name is its id, written any way.
    ok(&mut s, "team add blue");
    let same = failed("commands.team.option.name.unchanged");
    assert_eq!(run(&mut s, r#"team modify blue displayName {text:"blue"}"#), same);
    assert_eq!(syntax(&mut s, "team modify red color pink"), "argument.color.invalid: pink");
}

/// `ComponentSerialization.CODEC` and `ComponentUtils.resolve`.
#[test]
fn texts_are_read_and_resolved() {
    let mut s = sim();
    ok(&mut s, "team add t");
    let good = [
        r##"{keybind:"key.jump",color:"#00ff7f",italic:0b}"##,
        r#"{selector:"@e[type=pig]",separator:", "}"#,
        r#"{score:{name:"*",objective:"o"}}"#,
        r#"{type:"nbt",nbt:"a.b",storage:"x:y",interpret:true}"#,
        r#"["",{text:"a",extra:["b"]}]"#,
        r#"{text:"a",click_event:{action:"run_command",command:"/say"}}"#,
        // The first contents that fit count, so a bad one beside them does not matter.
        r#"{text:"a",selector:"@x"}"#,
    ];
    for text in good {
        assert_eq!(result(&mut s, &format!("team modify t prefix {text}")), 1, "{text}");
    }
    let bad = [
        "5",
        "[]",
        "{}",
        r#"{txt:"a"}"#,
        r#"{text:"a",color:"pink"}"#,
        r#"{text:"a",extra:[]}"#,
        r#"{type:"keybind",text:"a"}"#,
        r#"{selector:"@x"}"#,
        r#"{translate:"a",with:[{}]}"#,
        r#"{nbt:"a"}"#,
        r#"{nbt:"a",storage:"x:y",interpret:true,plain:true}"#,
        r#"{text:"a",bold:"yes"}"#,
    ];
    for text in bad {
        assert_eq!(syntax(&mut s, &format!("team modify t prefix {text}")), "argument.component.invalid", "{text}");
    }
    let score = r#"team modify t prefix ["",{score:{name:"@e[type=pig]",objective:"o"}}]"#;
    ok(&mut s, "summon pig 5 1 5");
    ok(&mut s, score);
    ok(&mut s, "summon pig 6 1 5");
    assert_eq!(run(&mut s, score), failed("argument.entity.toomany"));
}

#[test]
fn bossbars_keep_numbers_and_players() {
    let mut s = sim();
    assert_eq!(result(&mut s, r#"bossbar add a "A""#), 1);
    assert_eq!(result(&mut s, r#"bossbar add x:b "B""#), 2);
    assert_eq!(run(&mut s, r#"bossbar add minecraft:a "A""#), failed("commands.bossbar.create.failed: minecraft:a"));
    assert_eq!(run(&mut s, "bossbar get c max"), failed("commands.bossbar.unknown: minecraft:c"));
    assert_eq!((result(&mut s, "bossbar get a value"), result(&mut s, "bossbar get a max")), (0, 100));
    assert_eq!(result(&mut s, "bossbar get a visible"), 1);
    let mut twice = |change: &str, value: i32, error: &str| {
        let command = format!("bossbar set a {change}");
        assert_eq!(result(&mut s, &command), value, "{change}");
        assert_eq!(run(&mut s, &command), failed(&format!("commands.bossbar.set.{error}")), "{change}");
    };
    twice("value 7", 7, "value.unchanged");
    twice("max 9", 9, "max.unchanged");
    twice("color red", 0, "color.unchanged");
    twice("style notched_6", 0, "style.unchanged");
    twice(r#"name "Z""#, 0, "name.unchanged");
    twice("visible false", 0, "visibility.unchanged.hidden");
    assert_eq!(result(&mut s, "bossbar get a visible"), 0);
    assert_eq!(run(&mut s, "bossbar set a players"), failed("commands.bossbar.set.players.unchanged"));
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    assert_eq!(result(&mut s, "bossbar set a players @a"), 1);
    assert_eq!(result(&mut s, "bossbar get a players"), 1);
    assert_eq!(result(&mut s, "bossbar set a players"), 0);

    // `store` puts in even what `set` refuses.
    ok(&mut s, "execute store result bossbar a max run time set 5");
    ok(&mut s, "execute store success bossbar a value run time set 6");
    assert_eq!((result(&mut s, "bossbar get a value"), result(&mut s, "bossbar get a max")), (1, 5));
    ok(&mut s, "execute store result bossbar a value run bossbar remove x:b");
    assert_eq!((result(&mut s, "bossbar get a value"), result(&mut s, "bossbar list")), (1, 1));
}

/// `events.create(level.getRandom(), ...)` draws two longs for the bar's id.
#[test]
fn a_new_bossbar_draws_from_the_level() {
    let draw = |first: &str| {
        let mut s = sim();
        run(&mut s, first);
        (0..3).map(|_| result(&mut s, "random value 0..1000000")).collect::<Vec<_>>()
    };
    let plain = {
        let mut s = sim();
        // A long is two draws of 32 bits.
        for _ in 0..4 {
            result(&mut s, "random value 0..1000000");
        }
        (0..3).map(|_| result(&mut s, "random value 0..1000000")).collect::<Vec<_>>()
    };
    assert_eq!(draw(r#"bossbar add a "A""#), plain);
}

/// `EntitySelector.pushableBy`.
#[test]
fn collision_rules_keep_entities_from_pushing() {
    let moved = |commands: &[&str]| {
        let mut s = sim();
        ok(&mut s, "team add a");
        ok(&mut s, "team add b");
        commands.iter().for_each(|c| ok(&mut s, c));
        ok(&mut s, "summon armor_stand 9 1 9");
        ok(&mut s, r#"summon pig 5.5 1 5.5 {Tags:["one"],NoGravity:1b,Silent:1b}"#);
        ok(&mut s, r#"summon minecart 5.9 1 5.5 {Tags:["two"]}"#);
        for (tag, team) in [("one", "a"), ("two", "b")] {
            let team = if commands.contains(&"team list") { "a" } else { team };
            ok(&mut s, &format!("team join {team} @e[tag={tag}]"));
        }
        let speed = "execute store result score speed o run data get entity @e[tag=two,limit=1] Motion[0] 1000000";
        ok(&mut s, "scoreboard objectives add o dummy");
        s.run(1);
        ok(&mut s, speed);
        s.score("speed", "o").unwrap() != 0
    };
    let same = "team list";
    assert!(moved(&[]));
    assert!(!moved(&["team modify a collisionRule never"]));
    assert!(!moved(&["team modify b collisionRule never"]));
    assert!(moved(&["team modify a collisionRule pushOwnTeam"]));
    assert!(!moved(&["team modify a collisionRule pushOwnTeam", same]));
    assert!(!moved(&["team modify b collisionRule pushOtherTeams"]));
    assert!(moved(&["team modify a collisionRule pushOtherTeams", same]));
}

/// `Entity.doTeamsAllowDamage`, by way of `ServerPlayer.canHarmPlayer` and explosions.
#[test]
fn friendly_fire_spares_the_team() {
    let mut s = sim();
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    let other = s.add_player([4.5, 1.0, 5.5], &PlayerOptions::default());
    s.set_player_name(other, "Other");
    ok(&mut s, "team add a");
    ok(&mut s, "team join a @a");
    let hit = "damage @a[limit=1,sort=nearest,x=0,y=1,z=5] 1 player_attack by @a[limit=1,sort=furthest,x=0,y=1,z=5]";
    ok(&mut s, hit);
    s.run(25);
    ok(&mut s, "team modify a friendlyFire false");
    assert_eq!(run(&mut s, hit), failed("commands.damage.invulnerable"));
    ok(&mut s, "team leave @a[limit=1]");
    ok(&mut s, hit);

    let mut hurt = |team: bool| {
        run(&mut s, "kill @e[type=!player]");
        s.run(25);
        ok(&mut s, "summon creeper 8.5 1 0.5 {ignited:1b,Fuse:1s,ExplosionRadius:1b,NoAI:1b}");
        ok(&mut s, "summon iron_golem 10.5 1 0.5 {NoAI:1b}");
        if team {
            ok(&mut s, "team join a @e[type=!player]");
        }
        s.run(5);
        assert_eq!(count(&mut s, "@e[type=iron_golem]"), 1);
        result(&mut s, "data get entity @e[type=iron_golem,limit=1] Health") < 100
    };
    assert!(hurt(false));
    assert!(!hurt(true));
}

/// `Entity.isAlliedTo`, and `TamableAnimal.getTeam` and `Shulker.ShulkerDefenseAttackGoal`.
#[test]
fn mobs_on_a_team_spare_it_and_shulkers_defend_it() {
    let mut s = sim();
    ok(&mut s, "team add a");
    // A golem goes for a zombie, unless it is one of its own.
    let hunts = |s: &mut Sim, hunter: &str, team: &str| {
        run(s, "kill @e[type=!player]");
        s.run(25);
        ok(s, &format!("summon {hunter} 5.5 1 5.5"));
        ok(s, "summon zombie 13.5 1 5.5 {NoAI:1b,IsBaby:0b}");
        if !team.is_empty() {
            ok(s, &format!("team join a {team}"));
        }
        (0..200).any(|_| {
            s.run(1);
            let hunter = hunter.split(' ').next().unwrap();
            run(s, &format!("execute as @e[type={hunter}] on target run tag @s add hunted"));
            run(s, "execute if entity @e[type=zombie,tag=hunted]").is_none()
        })
    };
    assert!(hunts(&mut s, "iron_golem", ""));
    assert!(!hunts(&mut s, "iron_golem", "@e[type=!player]"));
    assert!(!hunts(&mut s, "shulker", ""));
    assert!(hunts(&mut s, "shulker", "@e[type=shulker]"));
    assert!(!hunts(&mut s, "shulker", "@e[type=!player]"));

    // A tame animal has its owner's team, and the dead leave theirs.
    run(&mut s, "kill @e[type=!player]");
    s.run(25);
    let player = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    ok(&mut s, "summon wolf 5 1 5 {NoAI:1b}");
    ok(&mut s, "team join a @a");
    assert_eq!(count(&mut s, "@e[team=a]"), 1);
    ok(&mut s, "data modify entity @e[type=wolf,limit=1] Owner set from entity @a[limit=1] UUID");
    assert_eq!(count(&mut s, "@e[team=a]"), 2);
    assert!(s.living_by_id(player).is_some());
    ok(&mut s, "team join a @e[type=wolf]");
    let before = result(&mut s, "team list a");
    ok(&mut s, "kill @e[type=wolf]");
    s.run(25);
    assert_eq!(result(&mut s, "team list a"), before - 1);
}

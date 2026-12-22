//! `/experience`, `/enchant`, `/attribute`, `/trigger` and `/spreadplayers`.

use super::*;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

#[test]
fn experience_adds_sets_and_reads_points_and_levels() {
    let mut s = sim();
    assert_eq!(run(&mut s, "xp add @a 5"), failed("argument.entity.notfound.player"));
    let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    s.add_player([5.5, 1.0, 5.5], &PlayerOptions::default());
    let one = "@a[limit=1,x=0,y=1,z=5,sort=nearest]";
    // Level 0 takes 7 points and level 1 takes 9; the result is how many players it was.
    assert_eq!(result(&mut s, "xp add @a 10"), 2);
    let points = format!("experience query {one} points");
    let levels = format!("experience query {one} levels");
    assert_eq!((result(&mut s, &levels), result(&mut s, &points)), (1, 3));
    assert_eq!(result(&mut s, &format!("experience add {one} 2 levels")), 1);
    assert_eq!(result(&mut s, &levels), 3);
    // Level 3 takes 13.
    assert_eq!(result(&mut s, &format!("experience set {one} 12 points")), 1);
    assert_eq!(result(&mut s, &points), 12);
    let refused = failed("commands.experience.set.points.invalid");
    assert_eq!(run(&mut s, &format!("experience set {one} 13")), refused);
    // Only the players that can take it count.
    ok(&mut s, &format!("experience set {one} 30 levels"));
    assert_eq!(result(&mut s, "experience set @a 50 points"), 1);
    assert_eq!((result(&mut s, &levels), result(&mut s, &points)), (30, 50));
    ok(&mut s, &format!("experience add {one} -31 levels"));
    let x = s.player_experience(p).unwrap();
    assert_eq!((x.level, x.progress), (0, 0.0));
    assert_eq!(syntax(&mut s, "xp set @a -1"), "argument.integer.low: 0 -1");
    assert_eq!(syntax(&mut s, "xp query @a levels"), "argument.player.toomany");
}

#[test]
fn enchant_puts_one_that_fits_on_what_is_held() {
    let mut s = sim();
    ok(&mut s, r#"summon zombie 5 1 5 {Tags:[a],equipment:{mainhand:{id:"iron_sword",count:1}}}"#);
    ok(&mut s, "summon zombie 7 1 5 {Tags:[b],equipment:{mainhand:{id:\"stick\",count:1}}}");
    ok(&mut s, "summon pig 9 1 5 {Tags:[c]}");
    ok(&mut s, "summon minecart 11 1 5 {Tags:[d]}");
    let has = |s: &mut Sim, wanted: &str| {
        run(s, &format!("execute if items entity @e[tag=a,limit=1] weapon *[enchantments~[{wanted}]]")).is_none()
    };
    ok(&mut s, "enchant @e[tag=a] sharpness 3");
    assert!(has(&mut s, r#"{enchantments:"sharpness",levels:3}"#));
    // Not beside itself, nor beside one it excludes.
    let refused = failed("commands.enchant.failed.incompatible");
    assert_eq!(run(&mut s, "enchant @e[tag=a] sharpness 5"), refused);
    assert_eq!(run(&mut s, "enchant @e[tag=a] smite"), refused);
    assert_eq!(run(&mut s, "enchant @e[tag=b] unbreaking"), refused);
    ok(&mut s, "enchant @e[tag=a] unbreaking");
    assert!(has(&mut s, r#"{enchantments:"unbreaking",levels:1}"#));
    // Level 0 puts nothing on and counts all the same.
    assert_eq!(result(&mut s, "enchant @e[tag=a] looting 0"), 1);
    assert!(!has(&mut s, r#"{enchantments:"looting"}"#));
    assert_eq!(run(&mut s, "enchant @e[tag=a] looting 4"), failed("commands.enchant.failed.level: 4 3"));
    assert_eq!(run(&mut s, "enchant @e[tag=c] looting"), failed("commands.enchant.failed.itemless"));
    assert_eq!(run(&mut s, "enchant @e[tag=d] looting"), failed("commands.enchant.failed.entity"));
    // Of many, those that cannot take it are passed over.
    assert_eq!(result(&mut s, "enchant @e looting 2"), 1);
    assert_eq!(run(&mut s, "enchant @e looting 2"), failed("commands.enchant.failed"));
}

#[test]
fn attribute_reads_and_changes_values() {
    let mut s = sim();
    ok(&mut s, "summon zombie 5 1 5 {NoAI:1b}");
    ok(&mut s, "summon minecart 9 1 5");
    let one = "attribute @e[type=zombie,limit=1] minecraft:attack_damage";
    assert_eq!(result(&mut s, &format!("{one} get")), 3);
    assert_eq!(result(&mut s, &format!("{one} base set 4.5")), 1);
    assert_eq!(result(&mut s, &format!("{one} get 10")), 45);
    assert_eq!(result(&mut s, &format!("{one} modifier add a:b 0.5 add_multiplied_total")), 1);
    let there = "commands.attribute.failed.modifier_already_present: a:b minecraft:attack_damage";
    assert_eq!(run(&mut s, &format!("{one} modifier add a:b 1 add_value")), failed(there));
    ok(&mut s, &format!("{one} modifier add c 1 add_value"));
    ok(&mut s, &format!("{one} modifier add d 1 add_multiplied_base"));
    // (4.5 + 1) * 2 * 1.5
    assert_eq!(result(&mut s, &format!("{one} get 10")), 165);
    assert_eq!(result(&mut s, &format!("{one} base get 10")), 45);
    assert_eq!(result(&mut s, &format!("{one} modifier value get a:b 100")), 50);
    ok(&mut s, &format!("{one} modifier remove a:b"));
    let gone = failed("commands.attribute.failed.no_modifier: minecraft:attack_damage a:b");
    assert_eq!(run(&mut s, &format!("{one} modifier remove a:b")), gone);
    assert_eq!(run(&mut s, &format!("{one} modifier value get a:b")), gone);
    ok(&mut s, &format!("{one} base reset"));
    assert_eq!(result(&mut s, &format!("{one} base get")), 3);
    let none = failed("commands.attribute.failed.no_attribute: minecraft:block_break_speed");
    assert_eq!(run(&mut s, "attribute @e[type=zombie,limit=1] block_break_speed get"), none);
    let entity = failed("commands.attribute.failed.entity");
    assert_eq!(run(&mut s, "attribute @e[type=minecart,limit=1] armor get"), entity);
}

#[test]
fn trigger_works_once_for_each_time_it_is_enabled() {
    let mut s = sim();
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    ok(&mut s, "scoreboard objectives add t trigger");
    ok(&mut s, "scoreboard objectives add o dummy");
    // `execute as` keeps errors to itself; the success tells.
    let pull = |s: &mut Sim, command: &str| {
        ok(s, &format!("execute as @a store success score done o run {command}"));
        (s.score("done", "o").unwrap() == 1).then(|| s.score("Player", "t").unwrap())
    };
    assert_eq!(pull(&mut s, "trigger t"), None);
    ok(&mut s, "scoreboard players enable @a t");
    assert_eq!(pull(&mut s, "trigger t"), Some(1));
    assert_eq!(pull(&mut s, "trigger t"), None);
    ok(&mut s, "scoreboard players enable @a t");
    assert_eq!(pull(&mut s, "trigger t add 5"), Some(6));
    ok(&mut s, "scoreboard players enable @a t");
    assert_eq!(pull(&mut s, "trigger t set -2"), Some(-2));
    ok(&mut s, "scoreboard players set @a o 1");
    assert_eq!(pull(&mut s, "trigger o"), None);
    assert_eq!(run(&mut s, "trigger t"), failed("permissions.requires.player"));
}

#[test]
fn spreadplayers_puts_entities_apart_on_safe_ground() {
    let mut s = sim();
    ok(&mut s, "fill 0 0 0 31 0 31 stone");
    ok(&mut s, "fill 0 1 0 31 1 15 lava");
    for x in 0..4 {
        ok(&mut s, &format!("summon armor_stand {x} 1 40 {{NoGravity:1b}}"));
    }
    assert_eq!(result(&mut s, "spreadplayers 16 16 6 15 false @e[type=armor_stand]"), 4);
    let at: Vec<[f64; 3]> = s.entities().iter().map(|e| e.pos).collect();
    for (i, a) in at.iter().enumerate() {
        assert_eq!((a[0].fract(), a[1], a[2].fract()), (0.5, 1.0, 0.5));
        assert!((1.0..=31.5).contains(&a[0]) && a[2] > 16.0, "{a:?}");
        for b in &at[..i] {
            // The places are 6 apart before each goes to the middle of its block.
            assert!((a[0] - b[0]).hypot(a[2] - b[2]) > 6.0 - 1.5, "{a:?} {b:?}");
        }
    }
    assert!(s.notes().iter().any(|n| n.kind == NoteKind::Random && n.what.contains("spreadplayers")));

    // Without teams all go to one place.
    assert_eq!(result(&mut s, "spreadplayers 16 24 3 5 true @e[type=armor_stand]"), 1);
    assert!(s.entities().windows(2).all(|w| w[0].pos == w[1].pos));

    // Under a height, a roof is not stood on.
    ok(&mut s, "fill 0 9 16 31 9 31 stone");
    ok(&mut s, "spreadplayers 16 24 0 5 false @e[type=armor_stand]");
    assert!(s.entities().iter().all(|e| e.pos[1] == 10.0));
    ok(&mut s, "spreadplayers 16 24 0 5 under 7 false @e[type=armor_stand]");
    assert!(s.entities().iter().all(|e| e.pos[1] == 1.0));

    // The ground is below the limit and has two of air above it.
    let refused = |s: &mut Sim, command: &str| run(s, command).is_some_and(|(kind, _)| kind == ErrorKind::Failed);
    assert!(refused(&mut s, "spreadplayers 16 24 0 5 under 0 false @e[type=armor_stand]"));
    ok(&mut s, "spreadplayers 16 24 0 5 under 1 false @e[type=armor_stand]");
    ok(&mut s, "fill 0 2 16 31 2 31 stone");
    assert!(refused(&mut s, "spreadplayers 16 24 0 5 under 1 false @e[type=armor_stand]"));

    let (kind, message) = run(&mut s, "spreadplayers 16 16 40 5 false @e[type=armor_stand]").unwrap();
    assert_eq!(kind, ErrorKind::Failed);
    assert!(message.starts_with("commands.spreadplayers.failed.entities: 4 16.5 16.5 "), "{message}");
    let low = failed(&format!("commands.spreadplayers.failed.invalid.height: -65 {}", -64));
    assert_eq!(run(&mut s, "spreadplayers 0 0 1 5 under -65 false @e[type=armor_stand]"), low);
}

/// `ServerPlayer.giveExperiencePoints`: the total is an int that goes round before `Mth.clamp`.
#[test]
fn the_total_experience_goes_round() {
    let mut s = sim();
    let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    ok(&mut s, "xp add @a 2147483647");
    assert_eq!(s.player_experience(p).unwrap().total, i32::MAX);
    ok(&mut s, "xp add @a 1");
    assert_eq!(s.player_experience(p).unwrap().total, 0);
}

/// `SpreadPlayersCommand.spreadPlayers` adds the range to the centre as floats: 16777217 is none.
#[test]
fn spreadplayers_reckons_its_bounds_in_floats() {
    let mut s = sim();
    for x in 16777214..=16777218 {
        for z in -2..=1 {
            put(&mut s, (x, 0, z), "stone");
        }
    }
    for _ in 0..12 {
        ok(&mut s, "summon armor_stand 5 1 5");
    }
    ok(&mut s, "spreadplayers 16777216 0 0 1 false @e[type=armor_stand]");
    for e in s.entities() {
        assert_eq!(e.pos[0], 16777215.5);
    }
}

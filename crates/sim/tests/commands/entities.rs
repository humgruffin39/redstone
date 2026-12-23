//! Commands that make, move and change entities, and `/clone`.

use super::*;

/// The uid of the one entity with the tag `tag`.
fn tagged_uid(s: &Sim, tag: &str) -> u64 {
    s.entities().iter().find(|e| e.alive && e.tags.iter().any(|t| t == tag)).expect("a tagged entity").uid
}

/// The numbers of a list an entity saves.
fn saved(s: &Sim, tag: &str, key: &str) -> Vec<f64> {
    let data = s.entity_data(tagged_uid(s, tag)).unwrap();
    let Some(Nbt::List(l)) = path(&data, &[key]) else { panic!("no list {key}") };
    l.iter()
        .map(|v| match v {
            Nbt::Double(n) => *n,
            Nbt::Float(n) => *n as f64,
            v => panic!("{v:?}"),
        })
        .collect()
}

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

#[test]
fn teleport_keeps_what_is_relative() {
    let mut s = sim();
    ok(&mut s, "summon minecart 5.0 5 5.0 {Tags:[a],NoGravity:1b,Motion:[0.5,0.25,-0.5],Rotation:[30f,0f]}");
    // Only relative axes keep their movement, and upwards none is kept. What a minecart is known
    // to move by is at most 0.4 across (`OldMinecartBehavior.getKnownMovement`).
    assert_eq!(result(&mut s, "tp @e[tag=a] ~1 ~4 7.0"), 1);
    assert_eq!(saved(&s, "a", "Pos"), [1.5, 5.5, 7.0]);
    assert_eq!(saved(&s, "a", "Motion"), [0.4, 0.0, 0.0]);
    assert_eq!(saved(&s, "a", "Rotation"), [30.0, 0.0]);
    ok(&mut s, "summon marker 1.0 2 3.0 {Tags:[b],Rotation:[10f,20f]}");
    ok(&mut s, "tp @e[tag=b] 1.0 2 3.0 190 100");
    assert_eq!(saved(&s, "b", "Rotation"), [-170.0, 90.0]);
    ok(&mut s, "execute rotated 40 10 run teleport @e[tag=b] ~ ~ ~ ~5 -15.5");
    // The turn from -170 is wrapped, not where it ends.
    assert_eq!(saved(&s, "b", "Rotation"), [-315.0, -15.5]);
    // To an entity: where it is and how it is turned.
    ok(&mut s, "execute as @e[tag=a] run tp @e[tag=b,limit=1]");
    assert_eq!((saved(&s, "a", "Pos"), saved(&s, "a", "Rotation")[0]), (saved(&s, "b", "Pos"), 45.0));
    ok(&mut s, "tp @e[tag=b] 0.0 0 0.0 facing 10.0 0 0.0");
    assert_eq!(saved(&s, "b", "Rotation"), [-90.0, 0.0]);
    ok(&mut s, "tp @e[tag=b] 0.5 5 -4.5 facing entity @e[tag=a,limit=1]");
    assert_eq!(saved(&s, "b", "Rotation")[0], 0.0);
    assert_eq!(run(&mut s, "tp 1 2 3"), failed("permissions.requires.entity"));
    assert_eq!(run(&mut s, "tp @e[tag=b] 30000000 2 3"), failed("commands.teleport.invalidPosition"));
}

#[test]
fn teleport_moves_riders_along_and_takes_the_entity_off_its_vehicle() {
    let mut s = sim();
    ok(&mut s, "summon minecart 5.0 5 5.0 {Tags:[a],Passengers:[{id:marker,Tags:[b],Pos:[0d,0d,0d]}]}");
    // Riders are made where the command says too.
    let place = |s: &Sim| s.entities().iter().find(|e| e.tags.iter().any(|t| t == "b")).unwrap().pos;
    assert_eq!(place(&s), [5.0, 5.0, 5.0]);
    ok(&mut s, "data merge entity @e[tag=b,limit=1] {Pos:[5.0d,5.5d,5.25d]}");
    ok(&mut s, "tp @e[tag=a] 10.0 6 10.0");
    assert_eq!(place(&s), [10.0, 6.5, 10.25]);
    assert_eq!(count(&mut s, "@e[tag=a]"), 1);
    assert_eq!(s.passengers_of(tagged_uid(&s, "a")).len(), 1);
    ok(&mut s, "tp @e[tag=b] 0.0 0 0.0");
    assert_eq!(s.passengers_of(tagged_uid(&s, "a")).len(), 0);
    let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    ok(&mut s, "tp @p 3.0 4 5.0 20 30");
    let e = s.entities().iter().find(|e| e.uid == p).unwrap();
    assert_eq!((e.pos, e.on_ground), ([3.0, 4.0, 5.0], true));
    let l = s.living_by_id(p).unwrap();
    assert_eq!((l.y_rot, l.x_rot, l.y_head_rot), (20.0, 30.0, 20.0));
}

#[test]
fn rotate_and_ride_do_as_the_game() {
    let mut s = sim();
    ok(&mut s, "summon pig 5.0 5 5.0 {Tags:[a],NoAI:1b,Rotation:[30f,0f]}");
    ok(&mut s, "execute rotated 90 0 run rotate @e[tag=a,limit=1] ~10 95");
    let l = s.living_by_id(tagged_uid(&s, "a")).unwrap();
    assert_eq!((l.y_rot, l.x_rot, l.y_head_rot, l.y_body_rot), (100.0, 90.0, 100.0, 30.0));
    ok(&mut s, "rotate @e[tag=a,limit=1] facing 5.0 5 0.0");
    let l = s.living_by_id(tagged_uid(&s, "a")).unwrap();
    assert_eq!((l.y_rot, l.x_rot, l.y_head_rot, l.y_body_rot), (-180.0, 0.0, -180.0, -180.0));

    let ride = |s: &mut Sim, a: &str, what: &str| run(s, &format!("ride @e[tag={a},limit=1] {what}"));
    ok(&mut s, "summon minecart 9.0 5 5.0 {Tags:[b]}");
    ok(&mut s, "summon marker 9.0 5 5.0 {Tags:[c]}");
    assert_eq!(ride(&mut s, "a", "dismount"), failed("commands.ride.not_riding"));
    assert_eq!(ride(&mut s, "a", "mount @e[tag=b,limit=1]"), None);
    assert_eq!(ride(&mut s, "a", "mount @e[tag=b,limit=1]"), failed("commands.ride.already_riding"));
    assert_eq!(ride(&mut s, "b", "mount @e[tag=a,limit=1]"), failed("commands.ride.mount.failure.loop"));
    assert_eq!(ride(&mut s, "b", "mount @e[tag=c,limit=1]"), failed("commands.ride.mount.failure.generic"));
    s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
    assert_eq!(ride(&mut s, "b", "mount @p"), failed("commands.ride.mount.failure.cant_ride_players"));
    assert_eq!(ride(&mut s, "a", "dismount"), None);
    assert_eq!(s.vehicle_of(tagged_uid(&s, "a")), None);
}

#[test]
fn damage_and_effects_reach_living_entities() {
    let mut s = sim();
    ok(&mut s, "summon pig 5.0 5 5.0 {Tags:[a],NoAI:1b}");
    ok(&mut s, "summon zombie 8.0 5 5.0 {Tags:[b],NoAI:1b}");
    ok(&mut s, "damage @e[tag=a,limit=1] 3 mob_attack by @e[tag=b,limit=1]");
    let a = tagged_uid(&s, "a");
    assert_eq!(s.living_by_id(a).unwrap().health, 7.0);
    assert_eq!(result(&mut s, "execute as @e[tag=a] on attacker if entity @s[tag=b]"), 1);
    // Within the invulnerable time no more than before does nothing.
    assert_eq!(run(&mut s, "damage @e[tag=a,limit=1] 3"), failed("commands.damage.invulnerable"));
    ok(&mut s, "damage @e[tag=a,limit=1] 5");
    assert_eq!(s.living_by_id(a).unwrap().health, 5.0);

    let held = |s: &Sim| -> Vec<(&str, i32, i32, bool)> {
        s.living_by_id(a).unwrap().effects.iter().map(|e| (e.id, e.duration, e.amplifier, e.visible)).collect()
    };
    assert_eq!(result(&mut s, "effect give @e[type=!player] speed 2 3 true"), 2);
    assert_eq!(held(&s), [("minecraft:speed", 40, 3, false)]);
    assert_eq!(run(&mut s, "effect give @e[tag=a] speed 1 2 true"), failed("commands.effect.give.failed"));
    ok(&mut s, "effect clear @e[tag=a] speed");
    assert_eq!(run(&mut s, "effect clear @e[tag=a] speed"), failed("commands.effect.clear.specific.failed"));
    ok(&mut s, "effect give @e[tag=a] speed infinite");
    ok(&mut s, "effect give @e[tag=a] slowness");
    ok(&mut s, "effect give @e[tag=a] instant_damage 7");
    let mut all = held(&s);
    all.sort();
    let want = [("instant_damage", 7), ("slowness", 600), ("speed", -1)].map(|(e, d)| (format!("minecraft:{e}"), d));
    assert_eq!(all.iter().map(|e| (e.0.to_string(), e.1)).collect::<Vec<_>>(), want);
    ok(&mut s, "execute as @e[tag=a] run effect clear");
    assert_eq!(run(&mut s, "effect clear @e[tag=a]"), failed("commands.effect.clear.everything.failed"));
    ok(&mut s, "summon marker ~ ~ ~ {Tags:[c]}");
    assert_eq!(run(&mut s, "effect give @e[tag=c] speed"), failed("commands.effect.give.failed"));
    assert_eq!(run(&mut s, "damage @e[tag=c,limit=1] 5"), failed("commands.damage.invulnerable"));
}

/// `DoubleTag.shortValue` and `byteValue`, which entities read their numbers by: a number too large
/// becomes the largest there is, where a cut would keep the low bits.
#[test]
fn entities_hold_doubles_to_the_range() {
    let mut s = sim();
    for (entity, key, holds) in [
        ("furnace_minecart {Fuel:40000d}", "Fuel", 32767),
        ("creeper {Fuse:40000d}", "Fuse", 32767),
        ("creeper {ExplosionRadius:300d}", "ExplosionRadius", 127),
        ("bat {BatFlags:256d}", "BatFlags", 1),
        ("shulker {Color:300d}", "Color", 127),
        ("pig {Silent:256d}", "Silent", 1),
        ("pig {Silent:256}", "Silent", 0),
    ] {
        let kind = entity.split(' ').next().unwrap();
        let nbt = entity.split_once('{').unwrap().1;
        ok(&mut s, &format!("summon {kind} 5.5 1 5.5 {{Tags:[n],NoAI:1b,{nbt}"));
        let held = format!("data get entity @e[tag=n,limit=1] {key}");
        if holds == 0 {
            assert!(run(&mut s, &held).is_some(), "{entity}");
        } else {
            assert_eq!(result(&mut s, &held), holds, "{entity}");
        }
        ok(&mut s, "kill @e[tag=n]");
        s.run(25);
    }
}

/// `EffectCommands`: `ResourceOrTagArgument`, and the sum of the effects each entity got or lost.
#[test]
fn effects_are_given_and_cleared_by_tag() {
    let mut s = sim();
    ok(&mut s, "summon pig 5 5 5 {Tags:[a],NoAI:1b}");
    ok(&mut s, "summon pig 8 5 5 {Tags:[a,b],NoAI:1b}");
    let held = |s: &Sim, tag: &str| -> Vec<(&str, i32)> {
        let mut all: Vec<_> = s.living_by_id(tagged_uid(s, tag)).unwrap().effects.iter().map(|e| (e.id, e.duration)).collect();
        all.sort();
        all
    };
    ok(&mut s, "effect give @e[tag=b] speed 60 1");
    // The one that is already faster gets the other two only.
    assert_eq!(result(&mut s, "effect give @e[tag=a] #t:quick 3"), 5);
    let want = [("minecraft:haste", 60), ("minecraft:instant_health", 3), ("minecraft:speed", 1200)];
    assert_eq!(held(&s, "b"), want);
    ok(&mut s, "effect clear @e[tag=b] haste");
    assert_eq!(result(&mut s, "effect clear @e[tag=a] #t:quick"), 5);
    assert_eq!(held(&s, "b"), []);
    assert_eq!(run(&mut s, "effect clear @e[tag=a] #t:quick"), failed("commands.effect.clear.specific.failed"));
    ok(&mut s, "effect give @e[tag=b] #t:quick");
    assert_eq!(held(&s, "b"), [("minecraft:haste", 600), ("minecraft:instant_health", 1), ("minecraft:speed", 600)]);

    assert_eq!(run(&mut s, "effect give @e[tag=a] #t:none"), failed("commands.effect.no_effects"));
    assert_eq!(run(&mut s, "effect clear @e[tag=a] #t:none"), failed("commands.effect.no_effects"));
    let unknown = "argument.resource_tag.not_found: t:nowhere minecraft:mob_effect";
    assert_eq!(syntax(&mut s, "effect give @e[tag=a] #t:nowhere"), unknown);
}

#[test]
fn summon_makes_entities_as_the_game() {
    let mut s = sim();
    assert_eq!(result(&mut s, "summon pig 3.0 1 3.0"), 1);
    assert_eq!(result(&mut s, "summon pig 6.0 1 3.0 {Tags:[a]}"), 1);
    // Only without data does `finalizeSpawn` run, which gives the follow range bonus.
    let bonus = |s: &Sim, uid| rdk_core::nbt::to_snbt(&s.entity_data(uid).unwrap()).contains("random_spawn_bonus");
    let a = tagged_uid(&s, "a");
    let other = s.entities().iter().find(|e| e.uid != a).unwrap().uid;
    assert_eq!((bonus(&s, a), bonus(&s, other)), (false, true));
    ok(&mut s, "summon marker 1.5 2 3.5 {UUID:[I;0,0,0,7],Pos:[9.0d,9.0d,9.0d],Tags:[b]}");
    assert_eq!(saved(&s, "b", "Pos"), [1.5, 2.0, 3.5]);
    let again = "summon marker 1 2 3 {Passengers:[{id:marker,UUID:[I;0,0,0,7]}]}";
    assert_eq!(run(&mut s, again), failed("commands.summon.failed.uuid"));
    assert_eq!(run(&mut s, "summon player"), failed("entity.not_summonable"));
    assert_eq!(run(&mut s, "summon marker 0 20000000 0"), failed("commands.summon.invalidPosition"));
    let before = s.entities().len();
    ok(&mut s, "summon item");
    assert_eq!(s.entities().iter().filter(|e| e.alive).count(), before, "an item of nothing is discarded");
    ok(&mut s, "execute positioned 4.0 5 6.0 summon marker run tag @s add c");
    assert_eq!(saved(&s, "c", "Pos"), [4.0, 5.0, 6.0]);
}

#[test]
fn clone_copies_blocks_data_and_waiting_ticks() {
    let mut s = sim();
    put(&mut s, (1, 1, 0), "stone");
    ok(&mut s, r#"setblock 2 1 0 barrel{Items:[{Slot:3b,id:"minecraft:dirt",count:2}]}"#);
    // Barriers go first, so even the air counts as a change.
    assert_eq!(result(&mut s, "clone 0 1 0 2 1 0 0 1 5"), 3);
    assert_eq!((state(&s, (0, 1, 5)), state(&s, (1, 1, 5))), ("air".into(), "stone".into()));
    assert_eq!(result(&mut s, "data get block 2 1 5 Items[0].count"), 2);
    put(&mut s, (5, 1, 5), "dirt");
    assert_eq!(run(&mut s, "clone 0 5 0 2 5 0 0 1 5 masked"), failed("commands.clone.failed"));
    assert_eq!(run(&mut s, "clone 0 1 0 2 1 0 2 1 0"), failed("commands.clone.overlap"));
    assert_eq!(run(&mut s, "clone 0 0 0 31 32 31 100 0 0"), failed("commands.clone.toobig: 32768 33792"));
    // Air is left out when masked, and moving empties what was taken.
    assert_eq!(result(&mut s, "clone 0 1 0 2 1 0 5 1 5 masked move"), 2);
    let row: Vec<String> = (5..8).map(|x| state(&s, (x, 1, 5))).collect();
    assert_eq!((row[0].as_str(), row[1].as_str(), &row[2][..6]), ("dirt", "stone", "barrel"));
    assert_eq!((state(&s, (1, 1, 0)), state(&s, (2, 1, 0))), ("air".into(), "air".into()));
    assert_eq!(result(&mut s, "clone 5 1 5 7 1 5 5 1 6 filtered #dirt"), 1);
    assert_eq!((state(&s, (5, 1, 6)), state(&s, (6, 1, 6))), ("dirt".into(), "air".into()));

    // The lamp's update reaches the copy only when it is not strict.
    put(&mut s, (0, 3, 0), "redstone_block");
    put(&mut s, (3, 3, 3), "redstone_lamp");
    put(&mut s, (3, 3, 6), "redstone_lamp");
    ok(&mut s, "clone 0 3 0 0 3 0 2 3 3");
    ok(&mut s, "clone 0 3 0 0 3 0 2 3 6 strict");
    assert_eq!(state(&s, (3, 3, 3)), "redstone_lamp[lit=true]");
    assert_eq!(state(&s, (3, 3, 6)), "redstone_lamp[lit=false]");
}

/// `CommandBlockEntity.loadAdditional` calls `setAutomatic`, which starts a block that is always
/// active; one that needs power waits for it.
#[test]
fn clone_starts_command_blocks_that_are_always_active() {
    let mut s = sim();
    ok(&mut s, r#"setblock 0 1 5 command_block{auto:1b,Command:"setblock ~ ~3 ~ stone"}"#);
    ok(&mut s, r#"setblock 1 1 5 command_block{Command:"setblock ~ ~3 ~ stone"}"#);
    s.run(3);
    ok(&mut s, "clone 0 1 5 1 1 5 0 1 9");
    s.run(3);
    assert_eq!((state(&s, (0, 4, 9)), state(&s, (1, 4, 9))), ("stone".into(), "air".into()));
}

/// What is no full block is cleared first, so the sand above it is told first.
#[test]
fn clone_clears_what_is_no_full_block_first() {
    let mut s = sim();
    for (x, block) in [(0, "stone"), (1, "cobweb")] {
        put(&mut s, (x, 1, 0), block);
        put(&mut s, (x, 2, 0), "sand");
    }
    assert_eq!(result(&mut s, "clone 0 1 0 1 1 0 0 1 9 replace move"), 2);
    let ticks = s.scheduled();
    let sub = |x: i32| ticks.iter().find(|t| t.pos == Pos::new(x, 2, 0)).expect("the sand waits to fall").sub;
    assert!(sub(1) < sub(0));
}

/// `LevelTicks.copyAreaFrom` takes the waiting ticks and those run in this game tick, and puts
/// the copies after them all.
#[test]
fn clone_copies_the_tick_that_runs_it() {
    let mut s = sim();
    for (x, y) in [(0, 0), (3, 0)] {
        put(&mut s, (x, y, 0), "stone");
    }
    put(&mut s, (3, 1, 0), "repeater[facing=west,delay=4]");
    put(&mut s, (0, 1, 0), "command_block");
    s.load_block_entity(Pos::new(0, 1, 0), from_snbt(r#"{Command:"clone 0 0 0 3 1 0 0 0 9 strict"}"#).unwrap());
    for p in [(2, 1, 0), (-1, 1, 0)] {
        let power = s.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
        s.set(Pos::new(p.0, p.1, p.2), power);
    }
    s.run(1);
    let ticks = s.scheduled();
    let at = |x: i32, z: i32| ticks.iter().find(|t| t.pos == Pos::new(x, 1, z));
    let (from, to) = (at(3, 0).expect("the repeater waits"), at(3, 9).expect("its copy waits"));
    assert_eq!((from.trigger, from.priority), (to.trigger, to.priority));
    assert!(to.sub > from.sub);
    assert!(at(0, 9).is_some(), "the tick that ran the command is copied too");
}

#[test]
fn a_score_given_to_a_removed_entity_stays() {
    let mut s = sim();
    run(&mut s, "scoreboard objectives add o dummy");
    run(&mut s, "summon minecart 5 1 5 {UUID:[I;0,0,0,5]}");
    s.add_function("a:b", "scoreboard players set @s o 1\nkill @s\nscoreboard players add @s o 5").unwrap();
    // The removal takes the 1 away; the 5 comes after it.
    run(&mut s, "execute as @e[type=minecart] run function a:b");
    s.run(1);
    assert!(s.entities().is_empty());
    assert_eq!(s.score("00000000-0000-0000-0000-000000000005", "o"), Some(5));
}

/// The same for one that a command removes on its way, not `kill`.
#[test]
fn an_entity_another_command_removes_loses_its_scores_at_once() {
    let mut s = sim();
    run(&mut s, "scoreboard objectives add o dummy");
    run(&mut s, "summon minecart 5 1 5 {UUID:[I;0,0,0,5]}");
    s.add_function("a:b", "scoreboard players set @s o 1\ndamage @s 100\nscoreboard players add @s o 5").unwrap();
    run(&mut s, "execute as @e[type=minecart] run function a:b");
    assert_eq!(s.score("00000000-0000-0000-0000-000000000005", "o"), Some(5));
}

#[test]
fn names_come_from_the_items_of_the_type() {
    let mut s = sim();
    if s.data().items.iter().all(|i| i.name.is_none()) {
        return; // Game data from before the names were dumped.
    }
    for (kind, name) in [
        ("chest_minecart", "Minecart with Chest"),
        ("oak_chest_boat", "Oak Boat with Chest"),
        ("zombified_piglin", "Zombified Piglin"),
    ] {
        run(&mut s, &format!("summon {kind} 5 1 5 {{NoGravity:1b}}"));
        assert_eq!(run(&mut s, &format!("execute if entity @e[name=\"{name}\"]")), None, "{kind}");
        run(&mut s, "kill @e");
        s.run(1);
    }
    run(&mut s, r#"summon item 5 1 5 {Item:{id:"tnt",count:1}}"#);
    assert_eq!(run(&mut s, "execute if entity @e[name=TNT]"), None);
    let guessed = |s: &Sim| s.notes().iter().any(|n| n.what.contains("lacks the name"));
    assert!(!guessed(&s));
    // Only the entity's own name could tell, so it is noted.
    run(&mut s, "summon tnt 5 1 5");
    assert!(run(&mut s, "execute if entity @e[type=pig,name=\"Primed TNT\"]").is_some());
    assert!(!guessed(&s));
    assert!(run(&mut s, "execute if entity @e[name=\"Primed TNT\"]").is_some());
    assert!(guessed(&s));
}

/// `ReplaceDisk.apply`: what a mob wears freezes water only while mobs may change blocks.
#[test]
fn frost_walker_on_a_mob_needs_mob_griefing() {
    for (rule, left) in [(true, "frosted_ice[age=0]"), (false, "water[level=0]")] {
        let mut s = sim();
        if !rule {
            ok(&mut s, "gamerule mob_griefing false");
        }
        put(&mut s, (5, 0, 5), "stone");
        ok(&mut s, "fill 6 -1 4 8 0 6 stone");
        put(&mut s, (7, 0, 5), "water");
        let boots = "{id:diamond_boots,components:{enchantments:{frost_walker:1}}}";
        ok(&mut s, &format!("summon zombie 5.5 1 5.5 {{NoAI:1b,OnGround:1b,equipment:{{feet:{boots}}}}}"));
        s.run(3);
        assert_eq!(state(&s, (7, 0, 5)), left);
    }
}

/// `Mob.forceSetRotation` and `lookAt` set `overrideLookControl`: in that tick neither the look
/// control nor the move control turns the mob, and in the next they do again.
#[test]
fn a_turned_mob_does_not_turn_itself_in_that_tick() {
    for turn in ["rotate @e[tag=a,limit=1] 90 0", "rotate @e[tag=a,limit=1] facing 0.0 5 5.0", "tp @e[tag=a] 5.0 5 5.0 facing 0.0 5 5.0"] {
        let mut s = sim();
        ok(&mut s, "summon pig 5.0 5 5.0 {Tags:[a],Rotation:[0f,0f]}");
        let uid = tagged_uid(&s, "a");
        let i = s.entity_index(uid).unwrap();
        s.remove_goals(i, rdk_sim::mob::Selector::Goals, |_| true);
        ok(&mut s, turn);
        for keeps in [true, false] {
            s.mob_set_wanted_position(i, [15.0, 5.0, 5.0], 1.0);
            s.tick();
            let l = s.living_by_id(uid).unwrap();
            assert_eq!([l.y_rot == 90.0, l.y_head_rot == 90.0], [keeps; 2], "{turn}: {} {}", l.y_rot, l.y_head_rot);
        }
    }
}

/// `AbstractDragonSittingPhase.onHurt`: what is in `#cannot_hurt_perching_ender_dragon` does
/// nothing to a sitting dragon, whatever it came from, and sets that alight for a second.
#[test]
fn a_perching_dragon_takes_nothing_from_what_is_thrown() {
    for (kind, sits, hurts) in [("thrown", true, false), ("trident", true, false), ("player_attack", true, true), ("thrown", false, true)] {
        let mut s = sim();
        ok(&mut s, "summon ender_dragon 5.0 50 5.0 {Tags:[a]}");
        let d = tagged_uid(&s, "a");
        let phase = if sits { rdk_sim::mob::kinds::DragonPhase::SittingScanning } else { rdk_sim::mob::kinds::DragonPhase::HoldingPattern };
        s.dragon_set_phase(d, phase);
        let p = s.add_player([0.5, 1.0, 5.5], &PlayerOptions::default());
        run(&mut s, &format!("damage @e[tag=a,limit=1] 10 {kind} by @p"));
        assert_eq!(s.living_by_id(d).unwrap().health < 200.0, hurts, "{kind}");
        let data = s.entity_data(p).unwrap();
        let fire = match path(&data, &["Fire"]) {
            Some(Nbt::Short(n)) => *n,
            v => panic!("{v:?}"),
        };
        assert_eq!(fire > 0, !hurts, "{kind}: {fire}");
    }
}

/// `WitherBoss.hurtServer`: at half its health it shrugs off ice balls as it does arrows, but not
/// snowballs.
#[test]
fn a_powered_wither_is_immune_to_ice_balls() {
    for (health, ball, hurts) in [(100, "ice_ball", false), (100, "snowball", true), (200, "ice_ball", true)] {
        let mut s = sim();
        ok(&mut s, &format!("summon wither 5.0 50 5.0 {{Tags:[a],Health:{health}f}}"));
        ok(&mut s, &format!("summon {ball} 0.0 50 0.0 {{Tags:[b]}}"));
        run(&mut s, "damage @e[tag=a,limit=1] 10 thrown by @e[tag=b,limit=1]");
        let left = s.living_by_id(tagged_uid(&s, "a")).unwrap().health;
        assert_eq!(left < health as f32, hurts, "{ball} at {health}: {left}");
    }
}

/// `ItemBasedSteering.save` and `load`: a pig or a strider keeps its boost, and one that is not
/// boosting has no length to boost for.
#[test]
fn a_boost_is_saved_and_loaded() {
    for mob in ["pig", "strider"] {
        for (given, want) in [("1b", [1.0, 30.0, 200.0]), ("0b", [0.0, 30.0, 0.0])] {
            let mut s = sim();
            let steering = format!("{{boosting:{given},boost_time:30,boost_time_total:200}}");
            ok(&mut s, &format!("summon {mob} 5.0 5 5.0 {{Tags:[a],item_based_steering:{steering}}}"));
            let data = s.entity_data(tagged_uid(&s, "a")).unwrap();
            let read = |key| match path(&data, &["item_based_steering", key]) {
                Some(Nbt::Byte(n)) => *n as f64,
                Some(Nbt::Int(n)) => *n as f64,
                v => panic!("{key}: {v:?}"),
            };
            assert_eq!(["boosting", "boost_time", "boost_time_total"].map(read), want, "{mob}");
        }
    }
}

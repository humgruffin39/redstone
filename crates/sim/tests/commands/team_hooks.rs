//! Where the game asks entities for their teams.

use super::*;
use rdk_sim::mob::kinds::DragonPhase;

fn ok(s: &mut Sim, command: &str) {
    assert_eq!(run(s, command), None, "{command}");
}

/// A world with a floor and the team `a`, whose members do not hurt or push each other.
fn world(commands: &[&str]) -> Sim {
    let mut s = sim();
    ok(&mut s, "fill 0 0 0 47 0 47 stone");
    ok(&mut s, "team add a");
    ok(&mut s, "team modify a friendlyFire false");
    ok(&mut s, "team modify a collisionRule never");
    commands.iter().for_each(|c| ok(&mut s, c));
    s
}

/// A player with a name of its own, which its team goes by.
fn player(s: &mut Sim, at: [f64; 3]) -> u64 {
    let uid = s.add_player(at, &PlayerOptions::default());
    s.set_player_name(uid, &format!("P{uid}"));
    uid
}

fn is(s: &mut Sim, condition: &str) -> bool {
    run(s, &format!("execute if {condition}")).is_none()
}

/// The first living entity of a type.
fn uid(s: &Sim, id: &str) -> u64 {
    let id = format!("minecraft:{id}");
    s.entities().iter().map(|e| e.uid).find(|&u| s.living_by_id(u).is_some_and(|l| l.type_id() == id)).unwrap()
}

fn health(s: &Sim, uid: u64) -> f32 {
    s.living_by_id(uid).unwrap().health
}

/// The boat's `pushableBy`, and that of a minecart fast enough to pick things up. A slow one
/// pushes other minecarts without asking (`OldMinecartBehavior.pushAndPickupEntities`).
#[test]
fn vehicles_ask_whom_they_may_push() {
    for teamed in [false, true] {
        let mut s = world(&["summon oak_boat 5.5 1 5.5", "summon pig 5.5 1 5.5 {Tags:[t]}"]);
        if teamed {
            ok(&mut s, "team join a @e[type=pig]");
        }
        s.run(2);
        assert_eq!(is(&mut s, r#"entity @e[type=oak_boat,nbt={Passengers:[{id:"minecraft:pig"}]}]"#), !teamed);

        let mut s = world(&["summon minecart 5.5 1 5.5 {Motion:[0.4d,0d,0d]}", "summon pig 5.9 1 5.5 {NoAI:1b}"]);
        if teamed {
            ok(&mut s, "team join a @e[type=pig]");
        }
        s.run(2);
        assert_eq!(is(&mut s, r#"entity @e[type=minecart,nbt={Passengers:[{id:"minecraft:pig"}]}]"#), !teamed);

        let mut s = world(&["summon minecart 5.5 1 5.5", "summon minecart 6.0 1 5.5 {Tags:[t]}"]);
        if teamed {
            ok(&mut s, "team join a @e[tag=t]");
        }
        s.run(2);
        assert!(result(&mut s, "data get entity @e[tag=t,limit=1] Motion[0] 1000000") > 0, "{teamed}");
    }
}

/// `AbstractCubeMob`, `Pufferfish` and `EnderDragon` ask `doTeamsAllowDamage`.
#[test]
fn touching_mobs_spare_their_team() {
    let hurt = |mob: &str, teamed: bool| {
        let mut s = world(&[]);
        let p = player(&mut s, [5.5, 1.0, 5.5]);
        ok(&mut s, mob);
        if teamed {
            ok(&mut s, "team join a @e");
        }
        s.run(20);
        health(&s, p) < 20.0
    };
    let slime = "summon slime 5.5 1 5.5 {Size:3}";
    assert_eq!((hurt(slime, false), hurt(slime, true)), (true, false));

    for teamed in [false, true] {
        let mut s = world(&["summon pufferfish 5.5 1 5.5 {NoAI:1b}", "summon pig 5.6 1 5.5 {NoAI:1b}"]);
        let p = player(&mut s, [9.5, 1.0, 5.5]);
        // The pig is touched by the fish's own tick, which no longer hunts its allies' team.
        if teamed {
            ok(&mut s, "team join a @e");
        }
        let fish = uid(&s, "pufferfish");
        s.fish_ext_mut(fish).unwrap().puff_state = 1;
        assert_eq!(s.pufferfish_touch_player(fish, p), !teamed);
    }

    for teamed in [false, true] {
        let mut s = world(&["summon ender_dragon 5.5 1 5.5", "summon iron_golem 5.5 1 5.5 {NoAI:1b}"]);
        if teamed {
            ok(&mut s, "team join a @e");
        }
        let dragon = uid(&s, "ender_dragon");
        s.dragon_set_phase(dragon, DragonPhase::HoldingPattern);
        s.run(5);
        let golem = uid(&s, "iron_golem");
        assert_eq!(health(&s, golem) < 100.0, !teamed);
        // A bite of 10 at the head; the wings do 5.
        s.run(20);
        let before = health(&s, golem);
        let head = s.dragon_parts(dragon)[0].aabb();
        ok(&mut s, &format!("tp @e[type=iron_golem] {} {} {}", head[0], head[1], head[2]));
        s.run(1);
        assert_eq!(before - health(&s, golem), if teamed { 0.0 } else { 10.0 });
    }
}

/// `ConversionParams.team`, and `EvokerSummonSpellGoal`.
#[test]
fn mobs_that_mobs_become_or_make_join_their_team() {
    let mut s = world(&["summon slime 5.5 1 5.5 {Size:1}", "team join a @e", "kill @e"]);
    s.run(25);
    assert!(is(&mut s, "entity @e[type=slime,team=a]"));
    assert!(!is(&mut s, "entity @e[type=slime,team=]"));

    let mut s = world(&["summon hoglin 5.5 1 5.5 {TimeInOverworld:299}", "team join a @e"]);
    s.run(20);
    assert!(is(&mut s, "entity @e[type=zoglin,team=a]"));
    assert_eq!(result(&mut s, "team list a"), 1);

    let mut s = world(&["summon evoker 5.5 1 5.5", "team join a @e"]);
    ok(&mut s, "summon iron_golem 11.5 1 5.5 {NoAI:1b}");
    for _ in 0..60 {
        s.run(10);
        if is(&mut s, "entity @e[type=vex]") {
            break;
        }
    }
    assert!(is(&mut s, "entity @e[type=vex,team=a]"));
}

/// `AbstractIllager` and `TamableAnimal.considersEntityAsAlly`.
#[test]
fn allies_depend_on_teams() {
    let mut s = world(&["summon vindicator 5.5 1 5.5 {NoAI:1b}", "summon pillager 7.5 1 5.5 {NoAI:1b}"]);
    let index = |s: &Sim, id: &str| {
        s.entity_index(uid(s, id)).unwrap()
    };
    let (a, b) = (index(&s, "vindicator"), index(&s, "pillager"));
    assert!(s.is_allied_to(a, b));
    ok(&mut s, "team join a @e[type=pillager]");
    assert!(!s.is_allied_to(a, b));
    ok(&mut s, "team join a @e[type=vindicator]");
    assert!(s.is_allied_to(a, b));

    // A tame wolf takes its owner's allies for its own, whatever its team is.
    let mut s = world(&["team add b", "summon wolf 5.5 1 5.5 {NoAI:1b}", "summon pig 7.5 1 5.5 {NoAI:1b}"]);
    player(&mut s, [0.5, 1.0, 5.5]);
    ok(&mut s, "data modify entity @e[type=wolf,limit=1] Owner set from entity @a[limit=1] UUID");
    ok(&mut s, "team join b @e[type=wolf]");
    ok(&mut s, "team join a @e[type=pig]");
    let (wolf, pig) = (index(&s, "wolf"), index(&s, "pig"));
    assert!(!s.is_allied_to(wolf, pig));
    ok(&mut s, "team join a @a");
    assert!(s.is_allied_to(wolf, pig));
}

/// `TargetGoal.canContinueToUse`: a target that joins the team is let go.
#[test]
fn a_target_that_joins_the_team_is_let_go() {
    let mut s = world(&["summon iron_golem 5.5 1 5.5 {Tags:[t]}", "summon zombie 13.5 1 5.5 {NoAI:1b,IsBaby:0b}"]);
    let golem = uid(&s, "iron_golem");
    let target = |s: &Sim| s.mob_target(s.entity_index(golem).unwrap());
    assert!((0..200).any(|_| {
        s.run(1);
        target(&s).is_some()
    }));
    ok(&mut s, "team join a @e");
    s.run(3);
    assert_eq!(target(&s), None);
}

/// `ServerPlayer.canHarmPlayer` for an arrow, a spear and a wolf.
#[test]
fn players_arrows_spears_and_wolves_spare_whom_they_may_not_harm() {
    for teamed in [false, true] {
        // The arrow flies past instead of bouncing off.
        let mut s = world(&[]);
        player(&mut s, [0.5, 1.0, 9.5]);
        player(&mut s, [5.5, 1.0, 5.5]);
        if teamed {
            ok(&mut s, "team join a @a");
        }
        ok(&mut s, "summon arrow 2.5 2 5.5 {Motion:[2.0d,0d,0d]}");
        ok(&mut s, "data modify entity @e[type=arrow,limit=1] Owner set from entity @a[limit=1,x=0,y=1,z=9,sort=nearest] UUID");
        s.run(4);
        assert_eq!(is(&mut s, "entity @e[type=arrow,x=7,y=0,z=0,dx=50,dy=9,dz=9]"), teamed);

        let mut s = world(&[]);
        let p = player(&mut s, [0.5, 1.0, 5.5]);
        let other = player(&mut s, [3.5, 1.0, 5.5]);
        ok(&mut s, "item replace entity @a[limit=1,x=0,y=1,z=5,sort=nearest] weapon.mainhand with iron_spear");
        s.set_player_rotation(p, -90.0, 10.0);
        s.run(25);
        if teamed {
            ok(&mut s, "team join a @a");
        }
        s.player_stab(p);
        assert_eq!(health(&s, other) < 20.0, !teamed);

        let mut s = world(&["summon wolf 5.5 1 5.5"]);
        player(&mut s, [2.5, 1.0, 5.5]);
        player(&mut s, [9.5, 1.0, 5.5]);
        ok(&mut s, "data modify entity @e[type=wolf,limit=1] Owner set from entity @a[limit=1,x=2,y=1,z=5,sort=nearest] UUID");
        s.run(2);
        ok(&mut s, "damage @a[limit=1,x=2,y=1,z=5,sort=nearest] 1 player_attack by @a[limit=1,x=9,y=1,z=5,sort=nearest]");
        if teamed {
            ok(&mut s, "gamerule pvp false");
        }
        let wolf = uid(&s, "wolf");
        s.run(3);
        assert_eq!(s.mob_target(s.entity_index(wolf).unwrap()).is_some(), !teamed);
    }
}

/// `MobEffectUtil.addEffectToPlayersAround` leaves out the source's allies.
#[test]
fn an_elder_guardian_spares_its_team() {
    let mut s = world(&["fill 0 0 0 16 8 16 glass", "fill 1 1 1 15 7 15 water", "summon elder_guardian 8.5 2 8.5"]);
    let (ally, foe) = (player(&mut s, [30.5, 1.0, 5.5]), player(&mut s, [5.5, 1.0, 30.5]));
    ok(&mut s, "team join a @e[type=elder_guardian]");
    ok(&mut s, "team join a @a[limit=1,x=30,y=1,z=5,sort=nearest]");
    s.run(1201);
    let tired = |uid| s.living_by_id(uid).unwrap().has_effect("minecraft:mining_fatigue");
    assert_eq!((tired(ally), tired(foe)), (false, true));
}

/// `Scoreboard.entityRemoved`: what has died is off its team.
#[test]
fn the_dead_leave_their_team() {
    let mut s = world(&["summon cow 5.5 1 5.5 {NoAI:1b}", "team join a @e", "kill @e"]);
    s.run(25);
    assert_eq!(run(&mut s, "team empty a"), failed("commands.team.empty.unchanged"));
}

/// `ServerExplosion.hurtEntities`: `source.doTeamsAllowDamage(entity)`, here of primed TNT.
#[test]
fn an_explosion_spares_the_team_of_its_source() {
    for (joins, hurt) in [("@e", false), ("@e[type=cow]", true)] {
        let mut s = world(&["summon cow 8.5 1 5.5 {NoAI:1b}", "summon tnt 5.5 1 5.5 {fuse:2}"]);
        ok(&mut s, &format!("team join a {joins}"));
        let cow = uid(&s, "cow");
        s.run(4);
        let left = s.living_by_id(cow).map_or(0.0, |l| l.health);
        assert_eq!(left < 10.0, hurt, "{joins}");
    }
}

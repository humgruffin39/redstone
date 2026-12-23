//! How entities move against shapes, and what pushes them. Expected values are worked out from
//! the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn json() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"))
    })
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::from_json(json()).expect("game data"))).clone()
}

fn put(sim: &mut Sim, at: (i32, i32, i32), block: &str) {
    let s = sim.data().id_of(&BlockState::parse(block).unwrap()).unwrap();
    sim.put(Pos::new(at.0, at.1, at.2), s);
}

/// A sim with a stone floor from -8 to 8 at y 0 and no random ticks.
fn floor() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), "stone");
        }
    }
    sim
}

fn pos(sim: &Sim, uid: u64) -> [f64; 3] {
    sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
}

/// Snow of seven layers collides up to 0.75 high, which `Shapes.create` puts on a grid of
/// quarters. What is stuck in it falls to the next quarter, not through to the floor.
#[test]
fn what_is_stuck_in_a_block_rests_on_the_grid_inside_it() {
    let mut sim = floor();
    put(&mut sim, (0, 1, 0), "snow[layers=7]");
    put(&mut sim, (4, 1, 0), "snow[layers=7]");
    let m = sim.summon_living("mannequin", [4.5, 1.3, 0.5], &LivingOptions::default()).unwrap();
    sim.summon_tnt([0.5, 1.3, 0.5], [0.0; 3], 80, 5000);
    sim.run(10);
    assert_eq!(pos(&sim, 5000)[1], 1.25);
    assert_eq!(pos(&sim, m)[1], 1.25);
}

/// `Block.pushEntitiesUp` collides a block down from a block higher. A zombie with only its head
/// in the farmland that turns to dirt is below the shape already and stays where it is.
#[test]
fn a_block_growing_over_a_head_does_not_lift_its_owner() {
    let mut sim = floor();
    put(&mut sim, (0, 2, 0), "farmland[moisture=0]");
    let z = sim.summon_mob("zombie", [0.5, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
    let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
    sim.set(Pos::new(0, 3, 0), stone);
    sim.run(3);
    assert_eq!(sim.data().name(sim.get(Pos::new(0, 2, 0))), "dirt");
    assert_eq!(pos(&sim, z)[1], 1.0);
}

/// `Creaking.push` does nothing while it may not move, so the minecart it touches is pushed away
/// and does not push it.
#[test]
fn a_minecart_does_not_push_a_frozen_creaking() {
    let mut sim = floor();
    let c = sim.summon_mob("creaking", [0.5, 1.0, 6.5], &MobOptions::default()).unwrap();
    sim.add_player([0.5, 1.0, 0.5], &PlayerOptions { y_rot: 0.0, ..Default::default() });
    sim.run(25);
    assert_eq!(sim.creaking_state(c).map(|s| s.1), Some(true), "looked at, it is awake");
    let at = pos(&sim, c);
    let cart = sim.summon_minecart("minecart", [at[0] + 0.7, 1.0, at[2]], [0.0; 3]).unwrap();
    sim.run(5);
    assert!(pos(&sim, cart)[0] > at[0] + 0.7, "the minecart was not pushed");
    assert_eq!(pos(&sim, c), at);
}

// A player's own speed on the server.

fn vel(sim: &Sim, uid: u64) -> [f64; 3] {
    sim.entities().iter().find(|e| e.uid == uid).expect("the entity").vel
}

/// `Player.travel` runs on the server too and leaves its speed: held in the air by its client, a
/// player gains `(v - 0.08) * 0.98F` a tick, and one flying keeps 0.6 of what it had.
#[test]
fn the_server_moves_a_player_s_speed() {
    let mut sim = floor();
    let creative = PlayerOptions { creative: true, ..Default::default() };
    let p = sim.add_player([0.5, 30.0, 0.5], &creative);
    let flier = sim.add_player([4.5, 30.0, 0.5], &PlayerOptions { flying: true, ..creative });
    let drag = 0.98f32 as f64;
    let first = (0.0 - 0.08) * drag;
    sim.run(1);
    assert_eq!((vel(&sim, p)[1], vel(&sim, flier)[1]), (first, 0.0));
    assert_eq!(pos(&sim, p), [0.5, 30.0, 0.5], "it goes back where its client is");
    sim.run(1);
    assert_eq!(vel(&sim, p)[1], (first - 0.08) * drag);
    assert!(sim.set_player_flying(p, true));
    sim.run(1);
    assert_eq!(vel(&sim, p)[1], (first - 0.08) * drag * 0.6);
}

/// `getFluidFallingAdjustedMovement`: in water a player sinks by a sixteenth of its gravity,
/// unless it sprints. A swimmer is drawn toward where it looks (`Player.travel`), here straight
/// down: `(-1 - 0) * 0.085` before the water's 0.8.
#[test]
fn a_player_sinks_in_water_unless_it_sprints() {
    for (sprinting, swims, expected) in
        [(false, false, -0.005), (true, false, 0.0), (true, true, -0.085 * 0.8f32 as f64)]
    {
        let mut sim = floor();
        for y in 1..12 {
            for (x, z) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                put(&mut sim, (x, y, z), "water[level=0]");
            }
        }
        let p = sim.add_player([0.5, 6.0, 0.5], &PlayerOptions { sprinting, ..Default::default() });
        sim.set_player_rotation(p, 0.0, 90.0);
        sim.set_player_swimming(p, swims);
        sim.run(1);
        let y = vel(&sim, p)[1];
        assert!((y - expected).abs() < 1e-12, "{sprinting} {swims}: {y}");
    }
}

/// `CurrentAccumulator.applyTo`: a current pushes a player by the mean of the flows it stands in,
/// and anything else by their direction alone.
#[test]
fn a_current_pushes_a_player_by_its_mean() {
    let push = |player: bool| {
        let mut sim = floor();
        // Shallow water, whose flow counts for as much as it is deep under 0.4.
        put(&mut sim, (0, 1, 0), "water[level=6]");
        put(&mut sim, (1, 1, 0), "water[level=7]");
        for (x, z) in [(-1, 0), (2, 0), (0, 1), (0, -1), (1, 1), (1, -1)] {
            put(&mut sim, (x, 1, z), "stone");
        }
        let at = [0.5, 1.0, 0.5];
        let uid = match player {
            true => sim.add_player(at, &PlayerOptions::default()),
            false => sim.summon_living("mannequin", at, &LivingOptions::default()).unwrap(),
        };
        sim.run(1);
        vel(&sim, uid)[0]
    };
    let (own, other) = (push(true), push(false));
    assert!(own > 0.0 && own < 0.5 * other, "{own} {other}");
}

/// `Player.maybeBackOffFromEdge`: the server cuts the step of a sneaking player short where it
/// would drop, in steps of 0.05, so a step far past the edge is taken back.
#[test]
fn a_sneaking_player_stops_at_an_edge() {
    for (crouching, flying) in [(true, false), (false, false), (true, true)] {
        let mut sim = floor();
        for x in 1..=8 {
            for z in -8..=8 {
                put(&mut sim, (x, 0, z), "air");
            }
        }
        let opts = PlayerOptions { crouching, flying, creative: flying, ..Default::default() };
        let p = sim.add_player([0.5, 1.0, 0.5], &opts);
        assert!(sim.walk_player(p, [1.2, 1.0, 0.5], true), "still over the block");
        let past = sim.walk_player(p, [2.0, 1.0, 0.5], false);
        assert_eq!(past, !crouching || flying, "{crouching} {flying}");
        assert_eq!(pos(&sim, p)[0], if past { 2.0 } else { 1.2 });
    }
}

/// `Player.makeStuckInBlock` lets a flying player through a cobweb.
#[test]
fn a_cobweb_does_not_hold_a_flying_player() {
    for flying in [false, true] {
        let mut sim = floor();
        put(&mut sim, (0, 5, 0), "cobweb");
        let p = sim.add_player([0.5, 5.0, 0.5], &PlayerOptions { creative: true, flying, ..Default::default() });
        sim.run(1);
        let stuck = sim.entities().iter().find(|e| e.uid == p).unwrap().stuck_speed_multiplier();
        assert_eq!(stuck == [0.0; 3], flying);
    }
}

/// `ServerExplosion.hurtEntities`: no explosion pushes a flying player.
#[test]
fn an_explosion_does_not_push_a_flying_player() {
    for flying in [false, true] {
        let mut sim = floor();
        let p = sim.add_player([1.5, 1.0, 0.5], &PlayerOptions { creative: true, flying, ..Default::default() });
        sim.summon_breeze_wind_charge([0.0, 1.5, 0.5], [0.0, -1.0, 0.0]);
        sim.run(2);
        assert_eq!(vel(&sim, p)[0] == 0.0, flying, "{:?}", vel(&sim, p));
        let mut sim = floor();
        let p = sim.add_player([1.5, 1.0, 0.5], &PlayerOptions { creative: true, flying, ..Default::default() });
        sim.summon_tnt([0.0, 1.0, 0.5], [0.0; 3], 1, 5000);
        sim.run(1);
        assert_eq!(vel(&sim, p)[0] == 0.0, flying, "{:?}", vel(&sim, p));
    }
}

/// `ServerPlayer.isFallDamageResettingPortal`: a step through an end gateway forgets the fall of a
/// player.
#[test]
fn a_gateway_ends_a_player_s_fall() {
    for (block, fell) in [("air", 4.0), ("end_gateway", 2.0)] {
        let mut sim = floor();
        put(&mut sim, (0, 6, 0), block);
        let p = sim.add_player([0.5, 10.0, 0.5], &PlayerOptions::default());
        assert!(sim.walk_player(p, [0.5, 8.0, 0.5], false));
        assert!(sim.walk_player(p, [0.5, 6.0, 0.5], false));
        let e = sim.entities().iter().find(|e| e.uid == p).unwrap();
        assert_eq!(e.fall_distance, fell, "{block}");
    }
}

// Gliding.

/// A player in the air at (0.5, `y`, 0.5) looking level to the south, gliding with `item` on its
/// chest if it can.
fn glider(sim: &mut Sim, y: f64, item: Stack) -> Option<u64> {
    let p = sim.add_player([0.5, y, 0.5], &PlayerOptions::default());
    sim.living_by_id_mut(p).unwrap().equipment[Slot::Chest as usize] = Some(item);
    sim.player_start_gliding(p).then_some(p)
}

/// `updateFallFlyingMovement` from rest, looking level: gravity less its lift is `-0.08 * 0.25`,
/// a tenth of which turns into speed forward, less a tenth and the drag. `getBlockSpeedFactor`
/// leaves a glider's speed alone over soul sand.
#[test]
fn a_glider_turns_its_fall_into_speed() {
    for ground in ["stone", "soul_sand"] {
        let mut sim = floor();
        put(&mut sim, (0, 0, 0), ground);
        let elytra = sim.held("elytra");
        let p = glider(&mut sim, 1.3, elytra).expect("a glider");
        sim.run(1);
        let v = vel(&sim, p);
        assert!((v[1] + 0.018 * 0.98f32 as f64).abs() < 1e-12, "{ground} {v:?}");
        assert!((v[2] - 0.0018 * 0.99f32 as f64).abs() < 1e-9, "{ground} {v:?}");
    }
}

/// `handleFallFlyingCollisions`: a glider flung at a wall loses its speed there and is hurt by ten
/// times that less 3.
#[test]
fn a_glider_is_hurt_by_a_wall() {
    let mut sim = floor();
    for y in 1..12 {
        put(&mut sim, (0, y, 2), "stone");
    }
    let elytra = sim.held("elytra");
    let p = glider(&mut sim, 6.0, elytra).expect("a glider");
    let rocket = sim.held("firework_rocket");
    sim.set_player_inventory_slot(p, 0, Some(rocket));
    sim.player_use_item(p, Slot::MainHand);
    sim.run(3);
    assert!(sim.living_by_id(p).unwrap().health < 20.0);
}

/// `LivingEntity.canGlideUsing` asks for the `GLIDER` component on what is worn where
/// `EQUIPPABLE` says, not for an elytra.
#[test]
fn any_worn_glider_glides() {
    let with = |sim: &Sim, item: &str, c: &str| Stack { components: Some(c.into()), ..sim.held(item) };
    for (item, components, glides) in [
        ("elytra", "{}", true),
        ("elytra", "{\"!minecraft:glider\":{}}", false),
        ("diamond_chestplate", "{}", false),
        ("diamond_chestplate", "{\"minecraft:glider\":{}}", true),
        ("diamond_helmet", "{\"minecraft:glider\":{}}", false),
        ("diamond_helmet", "{\"minecraft:glider\":{},\"minecraft:equippable\":{slot:\"chest\"}}", true),
    ] {
        let mut sim = floor();
        let st = with(&sim, item, components);
        assert_eq!(glider(&mut sim, 20.0, st).is_some(), glides, "{item} {components}");
    }
    let mut sim = floor();
    let elytra = sim.held("elytra");
    let p = sim.add_player([0.5, 20.0, 0.5], &PlayerOptions { creative: true, flying: true, ..Default::default() });
    sim.living_by_id_mut(p).unwrap().equipment[Slot::Chest as usize] = Some(elytra);
    assert!(!sim.player_start_gliding(p), "it flies");
}

/// `Shapes.collide` gives nothing once less than 1e-7 is left and shapes remain, but what the
/// last one leaves however little. `Cursor3D` comes to the stone, further along z, last.
#[test]
fn blocks_are_met_along_x_first() {
    let mut sim = floor();
    put(&mut sim, (1, 4, 0), "dirt_path");
    put(&mut sim, (0, 4, 1), "stone");
    sim.summon_tnt([1.0, 5.0 + 5.0e-8, 1.0], [0.25, -0.5, 0.0], 80, 5000);
    sim.run(1);
    let at = pos(&sim, 5000);
    assert_eq!((at[0], at[1]), (1.25, 5.0));
}

/// `PistonHeadBlock.SHAPES`: a long head facing up is the one facing north turned, whose grid
/// across has planes only at the sides of its arm. What is stuck in its plate stops there.
#[test]
fn a_piston_head_facing_up_keeps_the_grid_of_one_facing_north() {
    let mut sim = floor();
    put(&mut sim, (0, 5, 0), "piston_head[facing=up,short=false]");
    let half = (0.98f32 / 2.0) as f64;
    sim.summon_tnt([0.2 - half, 5.85, 0.5], [1.0, 0.0, 0.0], 80, 5000);
    sim.run(1);
    let x = pos(&sim, 5000)[0];
    assert!((x - (0.375 - half)).abs() < 1e-9, "{x}");
}

/// `Player.onClimbable` is false for one that flies, so `isPushable` holds for it in a vine.
#[test]
fn a_flying_player_in_a_vine_is_pushed() {
    for flying in [false, true] {
        let mut sim = floor();
        put(&mut sim, (0, 1, 0), "vine[east=true]");
        let p = sim.add_player([0.6, 1.0, 0.5], &PlayerOptions { creative: true, flying, ..Default::default() });
        sim.summon_mob("cow", [1.2, 1.0, 0.5], &MobOptions { no_ai: true, ..Default::default() }).unwrap();
        sim.run(2);
        assert_eq!(vel(&sim, p)[0] < 0.0, flying, "{:?}", vel(&sim, p));
    }
}

/// Starts a piston carrying a stone block west into `at`. The block is half way after one tick,
/// all the way after two, and lands in the third.
fn carry(sim: &mut Sim, (x, y, z): (i32, i32, i32)) {
    put(sim, (x + 1, y, z), "stone");
    put(sim, (x + 2, y, z), "piston[extended=false,facing=west]");
    let power = sim.data().id_of(&BlockState::parse("redstone_block").unwrap()).unwrap();
    sim.set(Pos::new(x + 3, y, z), power);
}

/// `Entity.moveTowardsClosestSpace` asks `isCollisionShapeFullBlock(level, pos)`, and a moving
/// piston has a dynamic shape: a block that has come all the way fills its place a tick before it
/// lands. An item caught among such blocks has only up to go, at 0.1 to 0.3 with the air's drag;
/// while the one to the north is still half way, the item goes there instead.
#[test]
fn an_item_caught_by_moving_blocks_goes_where_none_has_arrived() {
    for (late, up) in [(false, true), (true, false)] {
        let mut sim = floor();
        put(&mut sim, (-1, 5, 0), "stone");
        carry(&mut sim, (0, 5, 0));
        carry(&mut sim, (0, 5, 1));
        if !late {
            carry(&mut sim, (0, 5, -1));
        }
        sim.run(1);
        if late {
            carry(&mut sim, (0, 5, -1));
        }
        sim.run(1);
        sim.summon_item([0.2, 5.3, 0.2], [0.0; 3], "minecraft:stick", 1, 5000);
        sim.run(1);
        let vel = sim.entities().iter().find(|e| e.uid == 5000).expect("the item").vel;
        let pushed = |v: f64| (0.098..0.2941).contains(&v);
        assert_eq!(pushed(vel[1]), up, "late {late}: {vel:?}");
        assert_eq!(pushed(-vel[2]), !up, "late {late}: {vel:?}");
    }
}

/// `HopperBlockEntity.suckInItems` asks the same of the block above: one that has come all the
/// way keeps the hopper from the items lying in it, and one half way does not.
#[test]
fn a_block_that_has_come_all_the_way_covers_a_hopper() {
    for (ticks, taken) in [(1, 1), (2, 0)] {
        let mut sim = floor();
        put(&mut sim, (0, 5, 0), "hopper[facing=down,enabled=true]");
        carry(&mut sim, (0, 6, 0));
        sim.run(ticks);
        sim.summon_item([0.2, 6.5, 0.5], [0.0; 3], "minecraft:stick", 1, 5000);
        sim.run(1);
        let inside: u32 = match &sim.block_entity(Pos::new(0, 5, 0)).unwrap().data {
            rdk_sim::world::Data::Container(inv) => inv.items.iter().flatten().map(|s| s.count).sum(),
            _ => panic!("no hopper"),
        };
        assert_eq!(inside, taken, "after {ticks}");
    }
}

/// `IceBall` is a `ThrowableItemProjectile` with the gravity they all have.
#[test]
fn a_loaded_ice_ball_flies_as_a_snowball_does() {
    let mut sim = floor();
    let mut flown = Vec::new();
    for (id, x) in [("snowball", 0.5), ("ice_ball", 4.5)] {
        let tag = format!(r#"{{id:"minecraft:{id}",Pos:[{x}d,5d,0.5d],Motion:[0d,0.2d,0.25d]}}"#);
        let ball = sim.load_entity(&rdk_core::nbt::from_snbt(&tag).unwrap(), None).unwrap();
        assert_eq!(sim.entity_type(ball).unwrap(), format!("minecraft:{id}"));
        flown.push(ball);
    }
    sim.run(4);
    let [snow, ice] = [pos(&sim, flown[0]), pos(&sim, flown[1])];
    assert!(ice[2] > 0.5);
    assert_eq!(snow[1..], ice[1..]);
}

/// `EntityFluidInteraction.applyCurrentsTo` judges the speed an entity would have with the push,
/// not the one it has: a slow current's push of 0.0023333333333333335 grows to
/// 0.0045000000000000005 only if both together stay under 0.003.
#[test]
fn a_weak_current_pushes_harder_what_it_nearly_stops() {
    let ground = 0.98 * 0.7;
    for (before, push) in [(-0.004, 0.0045000000000000005), (0.0025, 0.0023333333333333335)] {
        let mut sim = floor();
        put(&mut sim, (0, 1, 0), "lava[level=0]");
        put(&mut sim, (1, 1, 0), "lava[level=2]");
        for (x, z) in [(-1, 0), (2, 0), (0, 1), (0, -1), (1, 1), (1, -1)] {
            put(&mut sim, (x, 1, z), "stone");
        }
        // `PrimedTnt.tick` slows it by 0.98 and on the ground by 0.7, then feels the fluids.
        sim.summon_tnt([0.5, 1.0, 0.5], [before / ground, 0.0, 0.0], 80, 5000);
        sim.run(1);
        let x = vel(&sim, 5000)[0];
        assert!((x - (before + push)).abs() < 1.0e-9, "{before}: {x}");
    }
}

/// `LivingEntity.jumpOutOfFluid`: only what jumps, swims or is ridden hops over a wall that it
/// swims against.
#[test]
fn only_a_jumping_entity_hops_out_of_water() {
    for jumping in [false, true] {
        let mut sim = floor();
        put(&mut sim, (0, 1, 0), "water[level=0]");
        for (x, z) in [(0, 1), (0, 2), (0, -1), (1, 0), (-1, 0)] {
            put(&mut sim, (x, 1, z), "stone");
        }
        let facing = LivingOptions { y_rot: Some(0.0), ..Default::default() };
        let m = sim.summon_living("mannequin", [0.5, 1.6, 0.6], &facing).unwrap();
        for _ in 0..200 {
            let l = sim.living_by_id_mut(m).unwrap();
            (l.jumping, l.zza) = (jumping, 1.0);
            sim.run(1);
            if pos(&sim, m)[2] > 1.0 {
                break;
            }
        }
        assert_eq!(pos(&sim, m)[2] > 1.0, jumping, "{:?}", pos(&sim, m));
    }
}

/// `EntityFluidInteraction.getFluidsToJumpIn` judges each fluid by its own depth: an entity on the
/// ground in shallow lava and deep water swims up by 0.04 and does not leap.
#[test]
fn shallow_lava_does_not_hide_deep_water_from_a_jump() {
    let mut sim = floor();
    put(&mut sim, (0, 1, 0), "water[level=0]");
    put(&mut sim, (1, 1, 0), "lava[level=6]");
    let m = sim.summon_living("mannequin", [1.0, 1.0, 0.5], &LivingOptions::default()).unwrap();
    sim.run(3);
    assert!(sim.entities().iter().any(|e| e.uid == m && e.on_ground));
    sim.living_by_id_mut(m).unwrap().jumping = true;
    sim.run(1);
    let y = pos(&sim, m)[1];
    assert!(y > 1.0 && y < 1.05, "{y}");
}

/// `ServerExplosion.hurtEntities` pushes nothing that rides.
#[test]
fn an_explosion_does_not_push_a_rider() {
    for rides in [false, true] {
        let mut sim = floor();
        let at = [2.5, 1.0, 0.5];
        let m = sim.summon_living("mannequin", at, &LivingOptions::default()).unwrap();
        let cart = sim.summon_minecart("minecart", at, [0.0; 3]).unwrap();
        if rides {
            assert!(sim.start_riding(m, cart));
        }
        sim.summon_tnt([-1.5, 1.0, 0.5], [0.0; 3], 1, 5000);
        sim.run(1);
        assert!(sim.living_by_id(m).unwrap().health < 20.0);
        assert_eq!(vel(&sim, m)[0] > 0.0, !rides, "{:?}", vel(&sim, m));
    }
}

/// `IcicleBlock.fallOn`: its tip hurts as a stalagmite does.
#[test]
fn an_icicle_pointing_up_hurts_as_pointed_dripstone_does() {
    let health = |block: &str| {
        let mut sim = floor();
        put(&mut sim, (0, 1, 0), block);
        let m = sim.summon_living("mannequin", [0.5, 6.0, 0.5], &LivingOptions::default()).unwrap();
        sim.run(30);
        sim.living_by_id(m).unwrap().health
    };
    let tip = "[vertical_direction=up,thickness=tip]";
    let icicle = health(&format!("icicle{tip}"));
    assert_eq!(icicle, health(&format!("pointed_dripstone{tip}")));
    assert!(icicle < 14.0, "{icicle}");
}

/// `BrittleIceBlock.stepOn`, which `Entity.applyEffectsFromBlocks` calls for what stands on it.
#[test]
fn an_entity_standing_on_brittle_ice_cracks_it() {
    let mut sim = floor();
    put(&mut sim, (0, 1, 0), "brittle_ice");
    let whole = sim.get(Pos::new(0, 1, 0));
    sim.run(5);
    assert_eq!(sim.get(Pos::new(0, 1, 0)), whole);
    sim.summon_living("mannequin", [0.5, 2.0, 0.5], &LivingOptions::default()).unwrap();
    sim.run(5);
    assert_ne!(sim.get(Pos::new(0, 1, 0)), whole);
}

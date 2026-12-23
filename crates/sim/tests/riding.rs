//! Riding: getting into minecarts and boats, sitting on their seats, being picked up, thrown out
//! by activator rails and sunk boats, and a boat riding a minecart.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Pos};
use rdk_sim::{LivingOptions, Rules, Sim};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        T { sim }
    }

    fn s(&self, text: &str) -> StateId {
        self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn floor(&mut self, y: i32, text: &str) {
        for x in -4..24 {
            for z in -4..5 {
                self.put((x, y, z), text);
            }
        }
    }

    fn rails(&mut self, y: i32, from: i32, to: i32) {
        for x in from..to {
            self.put((x, y, 0), "rail[shape=east_west]");
        }
    }

    fn mannequin(&mut self, at: [f64; 3]) -> u64 {
        self.sim.summon_living("mannequin", at, &LivingOptions { y_rot: Some(0.0), ..Default::default() }).unwrap()
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }
}

#[test]
fn a_rider_sits_on_the_minecart_seat() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.mannequin([3.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, c));
    assert_eq!(t.sim.vehicle_of(m), Some(c));
    assert_eq!(t.sim.passengers_of(c), vec![m]);
    // Only one rider fits in a minecart.
    let n = t.mannequin([5.5, 1.0, 0.5]);
    assert!(!t.sim.start_riding(n, c));
    t.sim.run(3);
    // `positionRider`: the minecart's passenger point (0, 0.1875, 0) less the mannequin's
    // vehicle point (0, 0.6, 0).
    let (cp, mp) = (t.pos(c), t.pos(m));
    assert_eq!(mp[0], cp[0]);
    assert_eq!(mp[1], cp[1] + 0.1875 - 0.6);
    assert_eq!(mp[2], cp[2]);
}

#[test]
fn a_moving_minecart_picks_up_a_mannequin() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    let m = t.mannequin([4.5, 1.0, 0.5]);
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.4, 0.0, 0.0]).unwrap();
    t.sim.run(20);
    assert_eq!(t.sim.vehicle_of(m), Some(c));
}

/// `OldMinecartBehavior.pushAndPickupEntities`: a moving minecart never takes a player on; it
/// pushes one instead.
#[test]
fn a_moving_minecart_does_not_pick_up_a_player() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    let p = t.sim.add_player([5.5, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.4, 0.0, 0.0]).unwrap();
    t.sim.run(30);
    assert_eq!(t.sim.vehicle_of(p), None);
    assert!(t.sim.passengers_of(c).is_empty());
}

#[test]
fn a_moving_minecart_picks_up_a_boat_which_then_rides_it() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    // A boat is solid to the minecart, so the minecart has to end a tick within its 0.2 pickup
    // margin before running into it: at tick 11 it is at x = 4.1176, and a boat at 5.4 has
    // its side 0.6875 + 0.49 away from x = 4.2225. A boat at 5.5 would stop it short instead.
    let b = t.sim.summon_boat("oak_boat", [5.4, 1.0, 0.5], 0.0).unwrap();
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.4, 0.0, 0.0]).unwrap();
    t.sim.run(20);
    assert_eq!(t.sim.vehicle_of(b), Some(c));
    assert_eq!(t.sim.passengers_of(c), vec![b]);
    t.sim.run(5);
    let (cp, bp) = (t.pos(c), t.pos(b));
    assert_eq!(bp[1], cp[1] + 0.1875);
    // The minecart carries the boat along: it keeps 0.997 of its speed with a rider.
    t.sim.run(20);
    let (cp, bp) = (t.pos(c), t.pos(b));
    assert_eq!((bp[0], bp[2]), (cp[0], cp[2]));
}

#[test]
fn a_mannequin_in_a_boat_riding_a_minecart() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let b = t.sim.summon_boat("oak_boat", [0.5, 2.0, 0.5], 0.0).unwrap();
    assert!(t.sim.start_riding(b, c));
    let m = t.mannequin([0.5, 3.0, 0.5]);
    assert!(t.sim.start_riding(m, b));
    t.sim.run(3);
    let (cp, bp, mp) = (t.pos(c), t.pos(b), t.pos(m));
    assert_eq!(bp[1], cp[1] + 0.1875);
    // `Boat.rideHeight`: a third of its height, less the mannequin's vehicle point.
    assert_eq!(mp[1], bp[1] + (0.5625f32 / 3.0f32) as f64 - 0.6);
}

#[test]
fn a_boat_takes_aboard_a_mannequin_it_touches() {
    let mut t = T::new();
    t.floor(0, "stone");
    let b = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
    let m = t.mannequin([1.6, 1.0, 0.5]);
    t.sim.run(2);
    assert_eq!(t.sim.vehicle_of(m), Some(b));
    // A second fits too; it sits behind the first.
    let n = t.mannequin([-0.6, 1.0, 0.5]);
    t.sim.run(2);
    assert_eq!(t.sim.passengers_of(b), vec![m, n]);
    t.sim.run(2);
    let (bp, mp, np) = (t.pos(b), t.pos(m), t.pos(n));
    // Facing south (yaw 0), the front seat is 0.2 forward along z and the back one 0.6 behind.
    assert!((mp[2] - (bp[2] + 0.2)).abs() < 1.0e-6, "{mp:?} {bp:?}");
    assert!((np[2] - (bp[2] - 0.6)).abs() < 1.0e-6, "{np:?} {bp:?}");
}

#[test]
fn an_activator_rail_throws_the_rider_out() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    t.put((6, 1, 0), "activator_rail[shape=east_west,powered=true]");
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.mannequin([0.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, c));
    t.sim.run(1);
    t.sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == c).unwrap().vel = [0.4, 0.0, 0.0];
    t.sim.run(40);
    assert_eq!(t.sim.vehicle_of(m), None);
    assert!(t.sim.passengers_of(c).is_empty());
}

#[test]
fn a_rider_that_gets_off_cannot_board_again_for_three_seconds() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.rails(1, -4, 24);
    t.put((6, 1, 0), "activator_rail[shape=east_west,powered=true]");
    let c = t.sim.summon_minecart("minecraft:minecart", [6.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.mannequin([6.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, c));
    t.sim.run(1);
    assert_eq!(t.sim.vehicle_of(m), None);
    // `boardingCooldown` is 60.
    assert!(!t.sim.start_riding(m, c));
    t.sim.run(60);
    assert!(t.sim.start_riding(m, c));
}

#[test]
fn a_boat_held_under_water_throws_out_its_riders() {
    let mut t = T::new();
    t.floor(0, "stone");
    for y in 1..6 {
        t.floor(y, "water");
    }
    t.floor(6, "stone");
    let b = t.sim.summon_boat("oak_boat", [0.5, 3.0, 0.5], 0.0).unwrap();
    let m = t.mannequin([0.5, 3.5, 0.5]);
    assert!(t.sim.start_riding(m, b));
    t.sim.run(200);
    assert_eq!(t.sim.vehicle_of(m), None);
}

/// `LivingEntity.dismountVehicle` with the vehicle gone: the free place nearest where the rider
/// was, whose box is clear of the blocks around.
#[test]
fn a_rider_whose_vehicle_is_gone_goes_to_the_nearest_free_place() {
    let mut t = T::new();
    t.floor(0, "stone");
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.mannequin([3.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, c));
    t.sim.run(2);
    for e in t.sim.entities_mut_for_tests() {
        if e.uid == c {
            e.alive = false;
        }
    }
    t.sim.run(1);
    assert_eq!(t.sim.vehicle_of(m), None);
    // It sat 0.4125 lower than the minecart's floor, so it is lifted out of the ground; the
    // maximum of both heights already is.
    assert!((t.pos(m)[1] - 1.0).abs() < 1.0e-6, "{:?}", t.pos(m));
}

/// `AgeableMob.ageBoundaryReached`: a mob as wide as its boat or wider gets off when it grows up.
#[test]
fn a_mob_grown_too_wide_for_its_boat_gets_off() {
    // A horse is 1.3965 wide, a cow 0.9 and a boat 1.375.
    for (id, stays) in [("minecraft:cow", true), ("minecraft:horse", false)] {
        let mut t = T::new();
        t.floor(0, "stone");
        let b = t.sim.summon_boat("oak_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
        let opts = rdk_sim::MobOptions { age: Some(-3), ..Default::default() };
        let m = t.sim.summon_mob(id, [3.5, 1.0, 0.5], &opts).unwrap();
        assert!(t.sim.start_riding(m, b));
        t.sim.run(6);
        assert_eq!(t.sim.vehicle_of(m) == Some(b), stays, "{id}");
    }
}

/// `Entity.fudgePositionAfterSizeChange`: a grown mob is moved out of the wall beside it.
#[test]
fn a_mob_growing_up_beside_a_wall_is_moved_clear_of_it() {
    let mut t = T::new();
    t.floor(0, "stone");
    for z in -2..3 {
        t.put((1, 1, z), "stone");
        t.put((1, 2, z), "stone");
    }
    // A calf's half width is 0.225, a cow's 0.45.
    let opts = rdk_sim::MobOptions { age: Some(-3), ..Default::default() };
    let m = t.sim.summon_mob("minecraft:cow", [0.7, 1.0, 0.5], &opts).unwrap();
    t.sim.run(6);
    assert!(t.pos(m)[0] <= 1.0 - 0.45 + 1.0e-6, "{:?}", t.pos(m));
}

/// `AbstractMinecart.getPassengerAttachmentPoint`: villagers and wandering traders sit at the
/// minecart's floor, others 0.1875 up.
#[test]
fn a_villager_sits_lower_in_a_minecart() {
    let seat = |id: &str| {
        let mut t = T::new();
        t.floor(0, "stone");
        let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
        let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
        let m = t.sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).unwrap();
        assert!(t.sim.start_riding(m, c));
        t.sim.run(1);
        t.pos(m)[1] - t.pos(c)[1]
    };
    // Neither has a vehicle attachment, so both stand on the seat; a cow has none too.
    assert_eq!((seat("villager"), seat("wandering_trader"), seat("cow")), (0.0, 0.0, 0.1875));
}

fn pose(t: &mut T, player: u64) -> rdk_sim::PlayerPose {
    t.sim.player_by_id_mut(player).unwrap().pose
}

/// `Entity.canRide` and `Player.rideTick`: a player holding shift does not get on, and gets off;
/// `Player.removeVehicle` leaves no cooldown, so it can get on again at once.
#[test]
fn a_sneaking_player_gets_off_and_does_not_get_on() {
    let mut t = T::new();
    t.floor(0, "stone");
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let p = t.sim.add_player([2.5, 1.0, 0.5], &rdk_sim::PlayerOptions { crouching: true, ..Default::default() });
    assert!(!t.sim.start_riding(p, c));
    t.sim.player_by_id_mut(p).unwrap().crouching = false;
    assert!(t.sim.start_riding(p, c));
    assert_eq!(pose(&mut t, p), rdk_sim::PlayerPose::Standing);
    t.sim.run(1);
    assert_eq!(t.sim.vehicle_of(p), Some(c));
    t.sim.player_by_id_mut(p).unwrap().crouching = true;
    t.sim.run(1);
    assert_eq!(t.sim.vehicle_of(p), None);
    t.sim.player_by_id_mut(p).unwrap().crouching = false;
    assert!(t.sim.start_riding(p, c));
}

/// `Player.getDismountPoses`: where standing does not fit beside the minecart, a player crouches
/// or lies down, and `updatePlayerPose` keeps it so; a mob ends on top of the minecart.
#[test]
fn a_player_gets_off_a_minecart_in_the_tallest_pose_that_fits() {
    use rdk_sim::PlayerPose::{Crouching, Standing, Swimming};
    let roofs = [("air", Standing, 1.62f32), ("stone_slab[type=top]", Crouching, 1.27), ("stone", Swimming, 0.4)];
    for (roof, expected, eye) in roofs {
        let mut t = T::new();
        t.floor(0, "stone");
        t.floor(2, roof);
        let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
        let p = t.sim.add_player([0.5, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
        assert!(t.sim.start_riding(p, c));
        t.sim.stop_riding(p);
        assert_eq!(pose(&mut t, p), expected, "under {roof}");
        // The first place of `offsetsForDirection`, with the minecart's motion direction west.
        assert_eq!(t.pos(p)[1], 1.0);
        assert!(t.pos(p) != t.pos(c));
        t.sim.run(2);
        assert_eq!(pose(&mut t, p), expected, "under {roof}");
        let i = t.sim.entities().iter().position(|e| e.uid == p).unwrap();
        assert_eq!(t.sim.eye_y(i), t.pos(p)[1] + eye as f64);
    }
    let mut t = T::new();
    t.floor(0, "stone");
    t.floor(2, "stone_slab[type=top]");
    let c = t.sim.summon_minecart("minecraft:minecart", [0.5, 1.0, 0.5], [0.0; 3]).unwrap();
    let m = t.mannequin([0.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, c));
    t.sim.stop_riding(m);
    assert_eq!(t.pos(m), [0.5, 1.0 + 0.7f32 as f64, 0.5]);
}

/// `Animal.getDismountLocationForPassenger`: the middle of the block to the animal's right, else
/// to its left; `AbstractHorse`'s is just clear of it, on the side of the main hand.
#[test]
fn riders_get_off_beside_a_pig_and_a_horse() {
    let mob = |t: &mut T, id: &str| {
        let living = LivingOptions { y_rot: Some(0.0), ..Default::default() };
        let opts = rdk_sim::MobOptions { no_ai: true, living, ..Default::default() };
        t.sim.summon_mob(id, [0.5, 1.0, 0.5], &opts).unwrap()
    };
    let off = |t: &mut T, v: u64| {
        let p = t.sim.add_player([0.5, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
        assert!(t.sim.start_riding(p, v));
        t.sim.stop_riding(p);
        t.pos(p)
    };
    let mut t = T::new();
    t.floor(0, "stone");
    let pig = mob(&mut t, "pig");
    // Facing south, its right is west.
    assert_eq!(off(&mut t, pig), [-0.5, 1.0, 0.5]);
    t.put((-1, 1, 0), "stone");
    t.put((-1, 2, 0), "stone");
    assert_eq!(off(&mut t, pig), [1.5, 1.0, 0.5]);
    let mut t = T::new();
    t.floor(0, "stone");
    let horse = mob(&mut t, "horse");
    let side = (1.3964844f32 as f64 + 0.6f32 as f64 + 1.0e-5f32 as f64) / 2.0;
    let at = off(&mut t, horse);
    assert!((at[0] - (0.5 - side)).abs() < 1.0e-6 && at[1] == 1.0 && (at[2] - 0.5).abs() < 1.0e-3, "{at:?}");
    t.put((-1, 1, 0), "stone");
    let at = off(&mut t, horse);
    assert!((at[0] - (0.5 + side)).abs() < 1.0e-6 && at[1] == 1.0, "{at:?}");
}

/// `couldAcceptPassenger` and `canSerialize`: nothing rides a marker or a player.
#[test]
fn nothing_rides_a_marker_or_a_player() {
    let mut t = T::new();
    t.floor(0, "stone");
    let marker = t.sim.summon_marker([0.5, 1.0, 0.5]);
    let p = t.sim.add_player([2.5, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
    let m = t.mannequin([4.5, 1.0, 0.5]);
    assert!(!t.sim.start_riding(m, marker));
    assert!(!t.sim.start_riding(m, p));
}

/// `Avatar.POSES`: a dying mannequin has the default attachments, so it no longer sits 0.6 lower.
#[test]
fn a_mannequin_that_dies_on_a_pig_sits_on_its_feet() {
    let mut t = T::new();
    t.floor(0, "stone");
    let pig = t.sim.summon_living("pig", [0.5, 1.0, 0.5], &LivingOptions::default()).unwrap();
    let m = t.mannequin([0.5, 1.0, 0.5]);
    assert!(t.sim.start_riding(m, pig));
    t.sim.run(1);
    let y = |t: &T| t.pos(m)[1] - t.pos(pig)[1];
    let sat = y(&t);
    assert!(t.sim.damage_entity(m, "minecraft:generic_kill", 1000.0));
    t.sim.run(1);
    assert!((y(&t) - sat - 0.6).abs() < 1e-6, "{} {sat}", y(&t));
}

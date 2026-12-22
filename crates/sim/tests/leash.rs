//! Leashes against the game's `Leashable`, `LeadItem` and `LeashFenceKnotEntity`: the pull of a
//! taut lead, where it snaps, who can be leashed, what players do with leads, and what a happy
//! ghast holds and carries. The expected numbers follow the game's arithmetic.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{EntityKind, LivingOptions, MobOptions, PlayerOptions, Rules, Sim, Slot};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|_| panic!("no game data at {path}; run `cargo test -p rdk-real -- --ignored` first"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

struct T {
    sim: Sim,
}

impl T {
    /// A stone floor under y 1, and a fence at (0, 1, 0).
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        sim.seed(1);
        let mut t = T { sim };
        for x in -6..20 {
            for z in -6..7 {
                t.put((x, 0, z), "stone");
            }
        }
        t.put((0, 1, 0), "oak_fence");
        t
    }

    fn put(&mut self, at: (i32, i32, i32), text: &str) {
        let s: StateId = self.sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
        self.sim.put(Pos::new(at.0, at.1, at.2), s);
    }

    fn mob(&mut self, id: &str, at: [f64; 3], no_ai: bool) -> u64 {
        let living = LivingOptions { y_rot: Some(0.0), ..Default::default() };
        self.sim.summon_mob(id, at, &MobOptions { no_ai, persistent: true, living, ..Default::default() }).unwrap()
    }

    fn player(&mut self, at: [f64; 3], item: Option<&str>) -> u64 {
        let main_hand = item.map(|i| Stack { count: 2, ..self.sim.held(i) });
        self.sim.add_player(at, &PlayerOptions { main_hand, ..Default::default() })
    }

    fn entity(&self, uid: u64) -> Option<&rdk_sim::Entity> {
        self.sim.entities().iter().find(|e| e.uid == uid && e.alive)
    }

    fn held_count(&self, p: u64) -> u32 {
        match &self.entity(p).unwrap().kind {
            EntityKind::Living(l) => l.item(Slot::MainHand).map_or(0, |s| s.count),
            _ => 0,
        }
    }

    fn leads(&self) -> u32 {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive)
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if stack.item == "minecraft:lead" => Some(stack.count),
                _ => None,
            })
            .sum()
    }

    fn boat_yaw(&self, uid: u64) -> f32 {
        match &self.entity(uid).unwrap().kind {
            EntityKind::Boat(b) => b.y_rot,
            _ => panic!("a boat"),
        }
    }
}

/// `computeDampenedSpringInteraction` over a lead 2 blocks too long: 0.3 of the stretch, by
/// `AXIS_SPECIFIC_ELASTICITY`, then `floatBoat`'s 0.9 in the air; the torque turns the boat.
#[test]
fn a_taut_lead_pulls_and_turns_a_boat() {
    let mut t = T::new();
    let knot = t.sim.summon_leash_knot(Pos::new(0, 10, 0));
    let b = t.sim.summon_boat("oak_boat", [8.5, 10.375, 0.5], 0.0).unwrap();
    assert!(t.sim.set_leashed_to(b, knot));
    t.sim.run(1);
    // From the boat's bow (0, 0.28125, 0.6875) to a quarter above the knot.
    let d = [-8.0f64, 0.25 - 0.28125, -0.6875];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let force = d.map(|c| c / length * (length - 6.0));
    let v = t.entity(b).unwrap().vel;
    let soft = 0.3f32 as f64;
    assert!((v[0] - force[0] * soft * 0.8 * 0.9f32 as f64).abs() < 1.0e-9, "{v:?}");
    assert!((v[1] - (force[1] * soft * 0.2 - 0.04)).abs() < 1.0e-9, "{v:?}");
    assert!((v[2] - force[2] * soft * 0.8 * 0.9f32 as f64).abs() < 1.0e-9, "{v:?}");
    assert!((t.boat_yaw(b) as f64 + 10.0 * 0.6875 * force[0]).abs() < 1.0e-4, "{}", t.boat_yaw(b));
}

/// `tickLeash` leaves a slack lead alone, and drops it as an item past `leashSnapDistance`, 12
/// blocks; the knot goes with its last leash.
#[test]
fn a_lead_is_slack_when_short_and_snaps_when_too_long() {
    for (x, snaps) in [(4.5, false), (13.5, true)] {
        let mut t = T::new();
        let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
        let b = t.sim.summon_boat("oak_boat", [x, 1.0, 0.5], 0.0).unwrap();
        assert!(t.sim.set_leashed_to(b, knot));
        t.sim.run(1);
        assert_eq!(t.entity(b).unwrap().vel[0], 0.0);
        assert_eq!(t.sim.leash_holder_of(b), (!snaps).then_some(knot));
        assert_eq!((t.leads(), t.entity(knot).is_none()), (snaps as u32, snaps));
    }
}

/// `PathfinderMob.closeRangeLeashBehaviour`: a leashed cow walks up to two blocks from the knot
/// and stays there, its home the fence.
#[test]
fn a_leashed_cow_stays_close_to_its_knot() {
    let mut t = T::new();
    let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
    let cow = t.mob("cow", [5.0, 1.0, 0.5], false);
    assert!(t.sim.set_leashed_to(cow, knot));
    t.sim.run(200);
    for _ in 0..200 {
        t.sim.run(1);
        let p = t.entity(cow).unwrap().pos;
        let d = ((p[0] - 0.5).powi(2) + (p[2] - 0.5).powi(2)).sqrt();
        assert!(d < 4.5, "{d}");
    }
    assert_eq!(t.leads(), 0);
}

/// `Entity.interact` with a lead: it is used up and the mob follows the player; monsters and
/// villagers cannot be leashed. The holder's click takes it off again and the lead drops.
#[test]
fn a_player_leashes_a_cow_but_not_a_zombie() {
    let mut t = T::new();
    let p = t.player([2.5, 1.0, 0.5], Some("lead"));
    let cow = t.mob("cow", [4.5, 1.0, 0.5], true);
    for id in ["zombie", "villager", "turtle"] {
        let m = t.mob(id, [2.5, 1.0, 2.5], true);
        t.sim.player_interact(p, m, Slot::MainHand);
        assert_eq!(t.sim.leash_holder_of(m), None, "{id}");
    }
    assert!(t.sim.player_interact(p, cow, Slot::MainHand));
    assert_eq!((t.sim.leash_holder_of(cow), t.held_count(p)), (Some(p), 1));
    assert!(t.sim.player_interact(p, cow, Slot::MainHand));
    assert_eq!((t.sim.leash_holder_of(cow), t.held_count(p), t.leads()), (None, 1, 1));
}

/// `LeadItem.bindPlayerMobs` by clicking a fence ties the player's mobs to a new knot; clicking
/// the knot takes them back; shears cut all of a knot's leads.
#[test]
fn a_player_ties_mobs_to_a_fence_and_cuts_them_off() {
    let mut t = T::new();
    let p = t.player([1.5, 1.0, 1.5], None);
    let (cow, boat) = (t.mob("cow", [3.5, 1.0, 0.5], true), t.sim.summon_boat("oak_boat", [-2.0, 1.0, 0.5], 0.0).unwrap());
    let fence = Pos::new(0, 1, 0);
    let click = |t: &mut T| t.sim.player_use_item_on(p, Slot::MainHand, fence, Dir::South, [0.5, 1.5, 0.625]);
    assert!(!click(&mut t).consumes_action());
    assert!(t.sim.set_leashed_to(cow, p) && t.sim.set_leashed_to(boat, p));
    assert!(click(&mut t).consumes_action());
    let knot = t.sim.leash_holder_of(cow).unwrap();
    assert_ne!(knot, p);
    assert_eq!(t.sim.leash_holder_of(boat), Some(knot));
    assert_eq!(t.entity(knot).unwrap().pos, [0.5, 1.375, 0.5]);
    assert!(t.sim.player_interact(p, knot, Slot::MainHand));
    assert_eq!((t.sim.leash_holder_of(cow), t.sim.leash_holder_of(boat)), (Some(p), Some(p)));
    assert!(t.entity(knot).is_none());
    assert!(click(&mut t).consumes_action());
    let knot = t.sim.leash_holder_of(cow).unwrap();
    let cutter = t.player([1.5, 1.0, 1.5], Some("shears"));
    assert!(t.sim.player_interact(cutter, knot, Slot::MainHand));
    assert_eq!((t.sim.leash_holder_of(cow), t.sim.leash_holder_of(boat), t.leads()), (None, None, 2));
    assert!(t.entity(knot).is_none());
}

/// `tickLeash`: a dead mob's lead drops; `Mob.startRiding` drops it too, and `setLeashedTo` takes
/// the mob off what it rides.
#[test]
fn death_and_riding_end_a_leash() {
    let mut t = T::new();
    let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
    let cow = t.mob("cow", [2.5, 1.0, 0.5], true);
    assert!(t.sim.set_leashed_to(cow, knot));
    let cart = t.sim.summon_minecart("minecraft:minecart", [3.5, 1.0, 0.5], [0.0; 3]).unwrap();
    assert!(t.sim.start_riding(cow, cart));
    assert_eq!((t.sim.leash_holder_of(cow), t.leads()), (None, 1));
    let knot = t.sim.summon_leash_knot(Pos::new(0, 1, 0));
    assert!(t.sim.set_leashed_to(cow, knot));
    assert_eq!(t.sim.vehicle_of(cow), None);
    t.sim.damage_entity(cow, "generic", 100.0);
    t.sim.run(1);
    assert_eq!((t.sim.leash_holder_of(cow), t.leads()), (None, 2));
}

/// `supportQuadLeashAsHolder`: a happy ghast pulls a boat by four corners at once, so it does not
/// turn; a cow on the same lead by its middle front would.
#[test]
fn a_happy_ghast_pulls_a_boat_straight() {
    let mut t = T::new();
    let ghast = t.mob("happy_ghast", [0.5, 20.0, 0.5], true);
    let b = t.sim.summon_boat("oak_boat", [8.5, 14.0, 0.5], 0.0).unwrap();
    assert!(t.sim.set_leashed_to(b, ghast));
    t.sim.run(1);
    let e = t.entity(b).unwrap();
    assert!(e.vel[0] < 0.0 && e.vel[1] > -0.04 && e.vel[2].abs() < 1.0e-9, "{:?}", e.vel);
    assert!(t.boat_yaw(b).abs() < 1.0e-3, "{}", t.boat_yaw(b));
}

/// `HappyGhast.canBeCollidedWith`: solid while it holds still for a player on top, else not.
#[test]
fn a_still_happy_ghast_is_solid() {
    for on_top in [true, false] {
        let mut t = T::new();
        let ghast = t.mob("happy_ghast", [0.5, 5.0, 0.5], true);
        if on_top {
            t.player([0.5, 9.0, 0.5], None);
        }
        t.sim.run(1);
        assert_eq!(t.sim.happy_ghast_still(ghast), Some(on_top));
        t.sim.summon_item([2.3, 10.0, 2.3], [0.0; 3], "minecraft:stone", 1, 9000);
        t.sim.run(30);
        let y = t.sim.entities().iter().find(|e| matches!(&e.kind, EntityKind::Item { .. })).unwrap().pos[1];
        assert_eq!(y, if on_top { 9.0 } else { 1.0 });
    }
}

/// `Mob.interact` runs a lead before the horse's own click: the lead ties it and does not put the
/// player on its back, which an empty hand does.
#[test]
fn a_lead_on_a_horse_ties_it_instead_of_mounting() {
    let mut t = T::new();
    let horse = t.mob("horse", [3.5, 1.0, 0.5], true);
    let p = t.player([2.5, 1.0, 1.5], Some("lead"));
    assert!(t.sim.player_interact(p, horse, Slot::MainHand));
    assert_eq!((t.sim.leash_holder_of(horse), t.sim.vehicle_of(p)), (Some(p), None));
    let q = t.player([2.5, 1.0, 1.5], None);
    assert!(t.sim.player_interact(q, horse, Slot::MainHand));
    assert_eq!(t.sim.vehicle_of(q), Some(horse));
}

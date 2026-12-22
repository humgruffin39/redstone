//! Boats: floating, sliding, standing solid for other entities, breaking, chest boats with
//! hoppers, and dispensers putting them in the water.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{BoatStatus, EntityKind, Rules, Sim};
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

    fn place(&mut self, at: (i32, i32, i32), text: &str) {
        let s = self.s(text);
        self.sim.place(Pos::new(at.0, at.1, at.2), s).expect("placeable");
    }

    fn floor(&mut self, y: i32, text: &str) {
        for x in -4..12 {
            for z in -4..5 {
                self.put((x, y, z), text);
            }
        }
    }

    fn boat(&mut self, id: &str, at: [f64; 3]) -> u64 {
        self.sim.summon_boat(id, at, 0.0).expect("a boat")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").pos
    }

    fn vel(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the entity").vel
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn items(&self, id: &str) -> u32 {
        self.sim
            .entities()
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Item { stack, .. } if e.alive && stack.item == id => Some(stack.count),
                _ => None,
            })
            .sum()
    }

    fn boats(&self) -> Vec<[f64; 3]> {
        self.sim.entities().iter().filter(|e| e.alive && matches!(e.kind, EntityKind::Boat(_))).map(|e| e.pos).collect()
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }
}

fn items_tag(id: &str, count: i32) -> rdk_core::nbt::Nbt {
    use rdk_core::nbt::Nbt;
    let item = Nbt::Compound(
        [
            ("Slot".to_string(), Nbt::Byte(0)),
            ("id".to_string(), Nbt::String(id.to_string())),
            ("count".to_string(), Nbt::Int(count)),
        ]
        .into_iter()
        .collect(),
    );
    Nbt::Compound([("Items".to_string(), Nbt::List(vec![item]))].into_iter().collect())
}

#[test]
fn a_boat_dropped_into_still_water_settles_floating() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.floor(1, "water");
    let b = t.boat("oak_boat", [2.5, 3.0, 0.5]);
    t.sim.run(200);
    let [_, y, _] = t.pos(b);
    // A water source is 8/9 high, and the boat floats with its bottom a little under that.
    assert!(y > 1.5 && y < 1.89, "y = {y}");
    assert!(t.vel(b)[1].abs() < 1.0e-3, "still bobbing: {:?}", t.vel(b));
    assert_eq!(t.sim.boat_by_id(b).unwrap().status, Some(BoatStatus::InWater));
}

#[test]
fn a_boat_slides_further_on_ice_than_on_stone() {
    let mut t = T::new();
    t.floor(0, "stone");
    // The ground friction is the mean over a ring of blocks around the boat, so the ice is wide.
    for x in -4..40 {
        for z in 1..8 {
            t.put((x, 0, z), "ice");
        }
    }
    let on_stone = t.boat("oak_boat", [0.5, 1.0, -2.0]);
    let on_ice = t.boat("oak_boat", [0.5, 1.0, 4.5]);
    // Give both the same push along x.
    t.sim.run(2);
    for e in t.sim.entities_mut_for_tests() {
        if matches!(e.kind, EntityKind::Boat(_)) {
            e.vel[0] = 0.5;
        }
    }
    t.sim.run(60);
    let (s, i) = (t.pos(on_stone)[0], t.pos(on_ice)[0]);
    // Stone keeps 0.6 of the speed a tick: 0.5 * 0.6 / 0.4 in all.
    assert!((s - 1.25).abs() < 1.0e-3, "on stone it went to {s}");
    assert!(i > s + 5.0, "on ice it went to {i}");
}

#[test]
fn an_item_lands_on_top_of_a_boat() {
    let mut t = T::new();
    t.floor(0, "stone");
    let b = t.boat("oak_boat", [0.5, 1.0, 0.5]);
    t.sim.summon_item([0.5, 3.0, 0.5], [0.0; 3], "minecraft:stone", 1, 1000);
    t.sim.run(40);
    let item = t.sim.entities().iter().find(|e| matches!(e.kind, EntityKind::Item { .. })).unwrap();
    assert_eq!(item.pos[1], 1.5625, "the item rests on the boat's top");
    assert_eq!(t.pos(b)[1], 1.0);
}

#[test]
fn a_boat_on_a_cactus_breaks() {
    let mut t = T::new();
    t.floor(0, "sand");
    t.put((0, 1, 0), "cactus");
    let b = t.boat("birch_boat", [0.5, 2.0, 0.5]);
    t.sim.run(30);
    // Its own item falls onto the cactus too, and burns up there.
    assert!(!t.alive(b));
}

#[test]
fn a_boat_in_lava_breaks_on_its_first_tick_there() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, 0), "lava");
    let b = t.boat("oak_boat", [0.5, 1.0, 0.5]);
    // `applyEffectsFromBlocks` runs twice a tick, so the lava hurts it twice: 40, then 80.
    t.sim.run(1);
    assert!(!t.alive(b));
    assert_eq!(t.items("minecraft:oak_boat"), 1);
}

#[test]
fn a_boat_breaks_a_lily_pad_it_floats_into() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.floor(1, "water");
    t.put((3, 2, 0), "lily_pad");
    let b = t.boat("oak_boat", [0.5, 1.6, 0.5]);
    t.sim.run(1);
    for e in t.sim.entities_mut_for_tests() {
        if e.uid == b {
            e.vel[0] = 0.4;
        }
    }
    t.sim.run(20);
    assert_eq!(t.name((3, 2, 0)), "air");
    assert_eq!(t.items("minecraft:lily_pad"), 1);
}

#[test]
fn a_hopper_takes_from_the_chest_boat_on_it() {
    let mut t = T::new();
    t.put((0, 0, 0), "hopper[facing=down]");
    let b = t.boat("oak_chest_boat", [0.5, 1.0, 0.5]);
    {
        let boat = t.sim.boat_by_id_mut(b).unwrap();
        boat.items.as_mut().unwrap().items[3] =
            Some(Stack { item: "minecraft:stone".into(), count: 5, max: 64, components: None });
    }
    t.sim.run(1);
    let left: u32 = t.sim.boat_by_id(b).unwrap().items.as_ref().unwrap().items.iter().flatten().map(|s| s.count).sum();
    assert_eq!(left, 4);
}

#[test]
fn a_dispenser_puts_a_boat_on_the_water_and_throws_it_onto_land() {
    let mut t = T::new();
    t.floor(0, "stone");
    t.floor(1, "water");
    t.put((0, 2, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 2, 0), items_tag("minecraft:spruce_boat", 1));
    // Facing air over water, the boat goes 1.25 out at the dispenser's middle height.
    t.place((0, 2, 1), "redstone_block");
    t.sim.run(4);
    let boats = t.boats();
    assert_eq!(boats.len(), 1);
    assert!((boats[0][0] - 1.75).abs() < 1.0e-9 && boats[0][2] == 0.5, "{:?}", boats[0]);

    let mut t = T::new();
    t.floor(0, "stone");
    t.put((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items_tag("minecraft:spruce_boat", 1));
    t.place((0, 1, 1), "redstone_block");
    t.sim.run(4);
    assert!(t.boats().is_empty());
    assert_eq!(t.items("minecraft:spruce_boat"), 1);
    let _ = Dir::East;
}

/// `Entity.restituteMovementAfterCollisions` with `AbstractBoat.getAirDrag`, 1: slime gives a boat
/// back four fifths of its speed, with nothing taken off for the air.
#[test]
fn a_boat_bounces_on_slime_without_air_drag() {
    let mut t = T::new();
    t.put((0, 1, 0), "slime_block");
    let boat = t.boat("oak_boat", [0.5, 2.25, 0.5]);
    t.sim.run(1);
    // `floatBoat` leaves -0.04 a tick; it falls until it meets the slime.
    let (mut y, mut v) = (t.pos(boat)[1], t.vel(boat)[1]);
    for _ in 0..20 {
        let next = v - 0.04;
        t.sim.run(1);
        if t.vel(boat)[1] > 0.0 {
            let portion = (2.0 - y) / next;
            assert_eq!(t.vel(boat)[1], (portion * 0.04 - next) * 0.8f32 as f64);
            return;
        }
        (y, v) = (t.pos(boat)[1], t.vel(boat)[1]);
    }
    panic!("it did not bounce");
}

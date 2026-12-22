//! Minecarts against the game's code: `OldMinecartBehavior` on rails, powered, detector and
//! activator rails, container minecarts with hoppers and comparators, and how minecarts are put
//! down. The expected numbers follow the game's arithmetic, worked out with its own `Vec3`.

use rdk_core::data::{GameData, StateId};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::{Data, Stack};
use rdk_sim::{Cart, EntityKind, Rules, Sim};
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
    fn new() -> T {
        let data = data();
        let mut sim = Sim::new(data.clone(), Rules::detect(&data));
        let stone = sim.data().id_of(&BlockState::parse("stone").unwrap()).unwrap();
        for x in -3..24 {
            for z in -3..4 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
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

    fn use_at(&mut self, at: (i32, i32, i32)) {
        assert!(self.sim.use_block(Pos::new(at.0, at.1, at.2), Dir::North));
    }

    fn prop(&self, at: (i32, i32, i32), key: &str) -> String {
        self.sim.data().get(self.sim.get(Pos::new(at.0, at.1, at.2)), key).unwrap_or("-").to_string()
    }

    /// Rails running east from `x0` to `x1` at z 0 on the stone.
    fn rails(&mut self, x0: i32, x1: i32) {
        for x in x0..=x1 {
            self.put((x, 1, 0), "rail[shape=east_west]");
        }
    }

    fn summon(&mut self, id: &str, at: [f64; 3], vel: [f64; 3]) -> u64 {
        self.sim.summon_minecart(id, at, vel).expect("a minecart")
    }

    fn pos(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the minecart").pos
    }

    fn vel(&self, uid: u64) -> [f64; 3] {
        self.sim.entities().iter().find(|e| e.uid == uid).expect("the minecart").vel
    }

    fn alive(&self, uid: u64) -> bool {
        self.sim.entities().iter().any(|e| e.uid == uid && e.alive)
    }

    fn cart(&mut self, uid: u64) -> &mut Cart {
        self.sim.minecart_mut(uid).expect("the minecart")
    }

    fn carts(&self) -> Vec<(u64, [f64; 3])> {
        self.sim
            .entities()
            .iter()
            .filter(|e| e.alive && matches!(e.kind, EntityKind::Minecart(_)))
            .map(|e| (e.uid, e.pos))
            .collect()
    }

    fn count_in(&self, at: (i32, i32, i32)) -> u32 {
        match self.sim.block_entity(Pos::new(at.0, at.1, at.2)).map(|b| &b.data) {
            Some(Data::Container(inv)) => inv.items.iter().flatten().map(|s| s.count).sum(),
            _ => 0,
        }
    }

    fn cart_count(&mut self, uid: u64) -> u32 {
        self.cart(uid).items.items.iter().flatten().map(|s| s.count).sum()
    }

    fn name(&self, at: (i32, i32, i32)) -> String {
        self.sim.data().name(self.sim.get(Pos::new(at.0, at.1, at.2))).to_string()
    }

    fn noted(&self, what: &str) -> bool {
        self.sim.notes().iter().any(|n| n.what.contains(what))
    }
}

fn stone(count: u32) -> Stack {
    Stack { item: "minecraft:stone".into(), count, max: 64, components: None }
}

fn items(id: &str, count: i32) -> rdk_core::nbt::Nbt {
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
fn a_minecart_coasts_along_a_rail_losing_four_hundredths_a_tick() {
    let mut t = T::new();
    t.rails(0, 12);
    let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [0.4, 0.0, 0.0]);
    t.sim.run(1);
    assert_eq!(t.pos(cart), [0.9, 1.0625, 0.5]);
    assert_eq!(t.vel(cart)[0], 0.384);
    t.sim.run(5);
    assert_eq!(t.pos(cart), [2.6724221030399993, 1.0625, 0.5]);
    assert_eq!(t.vel(cart)[0], 0.3131031158783999);
}

#[test]
fn a_powered_rail_pushes_a_minecart_off_the_block_behind_it() {
    let mut t = T::new();
    t.put((0, 1, 0), "stone");
    t.put((1, 0, 0), "redstone_block");
    t.put((1, 1, 0), "powered_rail[shape=east_west,powered=true]");
    t.rails(2, 6);
    let cart = t.summon("minecart", [1.5, 1.0625, 0.5], [0.0; 3]);
    t.sim.run(1);
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (1.5, 0.02));
    t.sim.run(1);
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (1.52, 0.07919999999999999));
    t.sim.run(2);
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (1.7352319999999999, 0.19059072));
}

#[test]
fn an_unpowered_powered_rail_stops_a_slow_minecart_and_halves_a_fast_one() {
    let mut t = T::new();
    t.put((1, 1, 0), "powered_rail[shape=east_west,powered=false]");
    t.put((10, 1, 0), "powered_rail[shape=east_west,powered=false]");
    t.rails(11, 14);
    let slow = t.summon("minecart", [1.5, 1.0625, 0.5], [0.02, 0.0, 0.0]);
    let fast = t.summon("minecart", [10.5, 1.0625, 0.5], [0.2, 0.0, 0.0]);
    t.sim.run(1);
    assert_eq!((t.pos(slow)[0], t.vel(slow)[0]), (1.5, 0.0));
    assert_eq!(t.pos(fast)[0], 10.6);
    assert_eq!(t.vel(fast)[0], 0.1 * 0.96);
}

#[test]
fn a_furnace_minecart_pushes_itself_away_from_who_fed_it() {
    let mut t = T::new();
    t.rails(0, 6);
    let cart = t.summon("furnace_minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
    assert!(!t.sim.fuel_furnace_minecart(cart, [-0.5, 1.0, 0.5], "minecraft:stone"));
    assert!(t.sim.fuel_furnace_minecart(cart, [-0.5, 1.0, 0.5], "minecraft:coal"));
    assert_eq!(t.cart(cart).push, [1.0, 0.0, 0.0]);
    t.sim.run(1);
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (0.5, 0.96));
    t.sim.run(1);
    // At most 0.2 a tick, and the push turns to follow the speed, down slope included.
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (0.7, 1.696447750168658));
    assert_eq!(t.cart(cart).push, [0.999133073092352, -0.04163054471218133, 0.0]);
    t.sim.run(2);
    assert_eq!((t.pos(cart)[0], t.vel(cart)[0]), (1.0999999999999999, 2.495808057580807));
    assert_eq!(t.cart(cart).fuel, 3596);
}

#[test]
fn a_detector_rail_powers_while_a_minecart_passes_and_checks_again_after_20_ticks() {
    let mut t = T::new();
    t.rails(0, 12);
    t.put((4, 1, 0), "detector_rail[shape=east_west]");
    t.put((4, 1, 1), "redstone_lamp");
    let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [0.4, 0.0, 0.0]);
    t.sim.run(9);
    // Its box reaches the detector's middle once it is past x 3.71.
    assert!(t.pos(cart)[0] < 3.71);
    assert_eq!(t.prop((4, 1, 0), "powered"), "false");
    t.sim.run(1);
    assert!(t.pos(cart)[0] > 3.71);
    assert_eq!(t.prop((4, 1, 0), "powered"), "true");
    assert_eq!(t.prop((4, 1, 1), "lit"), "true");
    // Long gone by then, but the rail only looks again on its tick.
    t.sim.run(19);
    assert!(t.pos(cart)[0] > 4.8 + 0.49);
    assert_eq!(t.prop((4, 1, 0), "powered"), "true");
    t.sim.run(1);
    assert_eq!(t.prop((4, 1, 0), "powered"), "false");
}

#[test]
fn a_comparator_reads_a_chest_minecart_on_a_detector_rail() {
    let mut t = T::new();
    t.put((2, 1, 0), "detector_rail[shape=east_west]");
    t.place((2, 1, 1), "comparator[facing=north]");
    t.place((2, 1, 2), "redstone_wire");
    let cart = t.summon("chest_minecart", [2.5, 1.0625, 0.5], [0.0; 3]);
    for slot in 0..14 {
        t.cart(cart).items.items[slot] = Some(stone(64));
    }
    t.sim.run(4);
    assert_eq!(t.prop((2, 1, 0), "powered"), "true");
    // 14 full stacks of 27 slots: 1 + floor(14/27 * 14).
    assert_eq!(t.prop((2, 1, 2), "power"), "8");
    // A full chest minecart slows less than an empty one: 0.98 + 7 * 0.001 as floats.
    let empty = t.summon("chest_minecart", [8.5, 1.0625, 0.5], [0.2, 0.0, 0.0]);
    t.rails(8, 12);
    t.sim.run(1);
    assert_eq!(t.vel(empty)[0], 0.2 * (0.98f32 + 15.0 * 0.001f32) as f64);
}

#[test]
fn a_hopper_minecart_takes_from_the_chest_above_and_the_hopper_below_takes_from_it() {
    let mut t = T::new();
    t.put((0, 0, 0), "hopper[facing=east]");
    t.put((0, 1, 0), "rail[shape=north_south]");
    t.put((0, 2, 0), "chest[facing=north]");
    t.sim.load_block_entity(Pos::new(0, 2, 0), items("minecraft:stone", 3));
    let cart = t.summon("hopper_minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
    let state = |t: &mut T| (t.count_in((0, 2, 0)), t.cart_count(cart), t.count_in((0, 0, 0)));
    t.sim.run(1);
    // One item a tick into the minecart, which has no cooldown; the hopper waits 8 ticks.
    assert_eq!(state(&mut t), (2, 0, 1));
    t.sim.run(1);
    assert_eq!(state(&mut t), (1, 1, 1));
    t.sim.run(1);
    assert_eq!(state(&mut t), (0, 2, 1));
    t.sim.run(6);
    assert_eq!(state(&mut t), (0, 1, 2));
    t.sim.run(8);
    assert_eq!(state(&mut t), (0, 0, 3));
}

#[test]
fn a_hopper_minecart_picks_up_an_item_beside_it() {
    let mut t = T::new();
    t.put((0, 1, 0), "rail[shape=north_south]");
    let cart = t.summon("hopper_minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
    t.sim.summon_item([0.9, 1.1, 0.5], [0.0; 3], "minecraft:stone", 5, 100);
    t.sim.run(1);
    assert_eq!(t.cart_count(cart), 5);
    assert!(t.sim.entities().iter().all(|e| !matches!(e.kind, EntityKind::Item { .. })));
}

#[test]
fn a_powered_activator_rail_locks_a_hopper_minecart() {
    let mut t = T::new();
    t.put((0, 0, 0), "redstone_block");
    t.put((0, 1, 0), "activator_rail[shape=north_south,powered=true]");
    t.put((0, 2, 0), "chest[facing=north]");
    t.sim.load_block_entity(Pos::new(0, 2, 0), items("minecraft:stone", 3));
    let cart = t.summon("hopper_minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
    t.sim.run(5);
    assert!(!t.cart(cart).enabled);
    assert_eq!((t.count_in((0, 2, 0)), t.cart_count(cart)), (3, 0));
}

#[test]
fn a_tnt_minecart_on_a_powered_activator_rail_explodes_after_80_ticks() {
    let mut t = T::new();
    t.put((0, 0, 0), "redstone_block");
    t.put((0, 1, 0), "activator_rail[shape=north_south,powered=true]");
    t.put((2, 1, 0), "stone");
    let cart = t.summon("tnt_minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
    t.sim.run(1);
    assert_eq!(t.cart(cart).fuse, 79);
    t.sim.run(79);
    assert!(t.alive(cart));
    assert!(!t.noted("an explosion"));
    t.sim.run(1);
    assert!(!t.alive(cart));
    assert!(t.noted("an explosion"));
    // A lit TNT minecart spares rails and the blocks under them.
    assert_eq!(t.name((0, 1, 0)), "activator_rail[powered=true,shape=north_south,waterlogged=false]");
    assert_eq!(t.name((0, 0, 0)), "redstone_block");
    assert_eq!(t.name((2, 1, 0)), "air");
}

#[test]
fn a_dispenser_puts_a_minecart_on_the_rail_in_front_or_below() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:minecart", 2));
    t.put((1, 1, 0), "rail[shape=east_west]");
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(4);
    let carts = t.carts();
    assert_eq!(carts.len(), 1);
    // 1.125 from the dispenser's middle, settled onto the rail.
    assert_eq!(carts[0].1, [1.625, 1.0625, 0.5]);
    assert_eq!(t.count_in((0, 1, 0)), 1);

    // Facing an empty block over a rail, it puts the minecart 0.9 lower.
    t.place((5, 2, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(5, 2, 0), items("minecraft:hopper_minecart", 1));
    t.put((6, 1, 0), "rail[shape=east_west]");
    t.place((5, 3, 0), "redstone_block");
    t.sim.run(4);
    let below: Vec<_> = t.carts().into_iter().filter(|c| c.1[0] > 5.0).collect();
    assert_eq!(below.len(), 1);
    assert_eq!(below[0].1, [6.625, 1.0625, 0.5]);
}

#[test]
fn a_dispenser_with_no_rail_throws_the_minecart_item() {
    let mut t = T::new();
    t.place((0, 1, 0), "dispenser[facing=east]");
    t.sim.load_block_entity(Pos::new(0, 1, 0), items("minecraft:minecart", 1));
    t.place((0, 1, -1), "lever[face=floor,facing=east]");
    t.use_at((0, 1, -1));
    t.sim.run(4);
    assert!(t.carts().is_empty());
    assert!(
        t.sim
            .entities()
            .iter()
            .any(|e| matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:minecart"))
    );
}

#[test]
fn a_minecart_item_goes_on_a_rail_a_sixteenth_up_and_half_a_block_more_on_a_slope() {
    let mut t = T::new();
    t.put((0, 1, 0), "rail[shape=east_west]");
    t.put((3, 1, 0), "rail[shape=ascending_east]");
    t.put((4, 1, 0), "stone");
    assert!(!t.sim.use_minecart_item(Pos::new(1, 1, 0), "minecraft:minecart"));
    assert!(t.sim.use_minecart_item(Pos::new(0, 1, 0), "minecraft:minecart"));
    assert!(t.sim.use_minecart_item(Pos::new(3, 1, 0), "minecraft:tnt_minecart"));
    let at: Vec<[f64; 3]> = t.carts().into_iter().map(|c| c.1).collect();
    assert_eq!(at, vec![[0.5, 1.0625, 0.5], [3.5, 1.5625, 0.5]]);
}

#[test]
fn a_moving_minecart_shoves_one_standing_in_its_way() {
    let mut t = T::new();
    t.rails(0, 12);
    let a = t.summon("minecart", [0.5, 1.0625, 0.5], [0.2, 0.0, 0.0]);
    let b = t.summon("minecart", [1.6, 1.0625, 0.5], [0.0; 3]);
    t.sim.run(1);
    assert!(t.vel(b)[0] > 0.0, "the standing minecart is pushed east");
    assert!(t.vel(a)[0] < 0.2 * 0.96, "the moving one gives up speed");
}

#[test]
fn a_minecart_blocks_placing_a_block_where_it_stands() {
    let mut t = T::new();
    t.put((0, 1, 0), "rail[shape=east_west]");
    t.summon("minecart", [2.5, 1.0, 0.5], [0.0; 3]);
    let s = t.s("stone");
    assert!(t.sim.place(Pos::new(2, 1, 0), s).is_none());
}

/// `Minecart.activateMinecart`: an empty minecart is shaken as if hit for 50, once until its
/// `hurtTime` has run out, so any hit then breaks it.
#[test]
fn a_powered_activator_rail_leaves_a_minecart_ready_to_break() {
    for (powered, breaks) in [(true, true), (false, false)] {
        let mut t = T::new();
        if powered {
            t.put((0, 0, 0), "redstone_block");
        }
        t.put((0, 1, 0), &format!("activator_rail[shape=north_south,powered={powered}]"));
        let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
        t.sim.run(1);
        assert!(t.sim.damage_entity(cart, "generic", 0.1));
        assert_eq!(t.alive(cart), !breaks, "powered {powered}");
    }
}

/// `getLastClientMoveIntent`: the rider's forward key adds a thousandth to a slow minecart, and
/// lets it go on a powered rail with no power.
#[test]
fn a_player_gets_a_minecart_going_with_the_movement_keys() {
    for forward in [true, false] {
        let mut t = T::new();
        for z in -3..4 {
            t.put((0, 1, z), "powered_rail[shape=north_south]");
        }
        let cart = t.summon("minecart", [0.5, 1.0625, 0.5], [0.0; 3]);
        let p = t.sim.add_player([0.5, 1.0, 0.5], &rdk_sim::PlayerOptions::default());
        assert!(t.sim.start_riding(p, cart));
        assert!(t.sim.set_player_input(p, rdk_sim::PlayerInput { forward, ..Default::default() }));
        t.sim.run(1);
        // Facing south, and slowed by 0.997 as a ridden minecart is.
        let expected = if forward { 0.001 * 0.997f32 as f64 } else { 0.0 };
        assert!((t.vel(cart)[2].abs() - expected).abs() < 1.0e-9, "forward {forward}: {:?}", t.vel(cart));
        t.sim.run(20);
        assert_eq!(t.pos(cart)[2] > 0.5, forward);
    }
}

/// `MinecartTNT.shouldSourceDestroy`: fire and explosions light it however little they hurt;
/// any other hit has to break it.
#[test]
fn fire_lights_a_tnt_minecart_without_breaking_it() {
    for (kind, lit) in [("in_fire", true), ("explosion", true), ("generic", false)] {
        let mut t = T::new();
        let cart = t.summon("tnt_minecart", [0.5, 1.0, 0.5], [0.0; 3]);
        assert!(t.sim.damage_entity(cart, kind, 0.1));
        assert!(t.alive(cart));
        let fuse = t.cart(cart).fuse;
        assert_eq!((0..=38).contains(&fuse), lit, "{kind}: fuse {fuse}");
    }
}

/// `VehicleEntity.ignoreExplosion`: a mob's explosion leaves minecarts and boats alone when mobs
/// may not grief.
#[test]
fn a_creeper_breaks_vehicles_only_when_mobs_may_grief() {
    for griefing in [true, false] {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut d = GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        d.settings.game_rules.insert("mob_griefing".into(), griefing.to_string());
        let mut t = T::new();
        t.sim = Sim::new(Arc::new(d), Rules::detect(&data()));
        for x in -3..8 {
            for z in -3..4 {
                t.put((x, 0, z), "obsidian");
            }
        }
        let cart = t.summon("minecart", [1.6, 1.0, 0.5], [0.0; 3]);
        let boat = t.sim.summon_boat("oak_boat", [-1.0, 1.0, 0.5], 0.0).unwrap();
        let opts = rdk_sim::MobOptions { no_ai: true, ..Default::default() };
        let c = t.sim.summon_mob("creeper", [0.5, 1.0, 0.5], &opts).unwrap();
        assert!(t.sim.creeper_ignite(c));
        t.sim.run(40);
        assert!(!t.alive(c));
        assert_eq!((t.alive(cart), t.alive(boat)), (!griefing, !griefing), "griefing {griefing}");
    }
}

/// `ContainerEntity.unpackChestVehicleLootTable`: a comparator reading the slots rolls the loot,
/// and until then the minecart is slowed as if it were full.
#[test]
fn a_loot_minecart_rolls_its_loot_when_its_slots_are_read() {
    let loot = Some(("minecraft:chests/jungle_temple_dispenser".to_string(), 42));
    let mut t = T::new();
    t.put((2, 1, 0), "detector_rail[shape=east_west]");
    t.place((2, 1, 1), "comparator[facing=north]");
    t.place((2, 1, 2), "redstone_wire");
    let cart = t.summon("chest_minecart", [2.5, 1.0625, 0.5], [0.0; 3]);
    t.cart(cart).loot = loot.clone();
    t.sim.run(4);
    assert_eq!(t.cart(cart).loot, None);
    assert!(t.cart_count(cart) > 0);
    assert_eq!(t.prop((2, 1, 2), "power"), "1");
    let coasting = t.summon("chest_minecart", [8.5, 1.0625, 0.5], [0.2, 0.0, 0.0]);
    t.cart(coasting).loot = loot;
    t.rails(8, 12);
    t.sim.run(1);
    assert_eq!(t.vel(coasting)[0], 0.2 * 0.98f32 as f64);
}

/// The first half of `HopperBlockEntity.tryMoveItems` pushes into a minecart's slots, which rolls
/// the loot before the item goes in.
#[test]
fn a_hopper_fills_a_loot_minecart_after_rolling_its_loot() {
    let mut t = T::new();
    t.put((0, 2, 0), "hopper[facing=down,enabled=true]");
    t.sim.load_block_entity(Pos::new(0, 2, 0), items("minecraft:stone", 1));
    let cart = t.summon("chest_minecart", [0.5, 1.0, 0.5], [0.0; 3]);
    t.cart(cart).loot = Some(("minecraft:chests/jungle_temple_dispenser".to_string(), 42));
    t.sim.run(3);
    assert_eq!(t.cart(cart).loot, None);
    // The seven arrows the same seed gives a barrel, and the stone.
    assert_eq!(t.cart_count(cart), 8);
}

/// `ChiseledBookShelfBlockEntity.canTakeItem` looks through the slots of the hopper minecart
/// that would take the book, which rolls its loot first.
#[test]
fn a_bookshelf_rolls_the_loot_of_the_hopper_minecart_under_it() {
    let mut t = T::new();
    t.put((0, 2, 0), "chiseled_bookshelf[facing=north,slot_0_occupied=true]");
    t.sim.load_block_entity(Pos::new(0, 2, 0), items("minecraft:book", 1));
    let cart = t.summon("hopper_minecart", [0.5, 1.0, 0.5], [0.0; 3]);
    t.cart(cart).loot = Some(("minecraft:chests/jungle_temple_dispenser".to_string(), 42));
    t.sim.run(3);
    assert_eq!(t.cart(cart).loot, None);
    // The seven arrows the same seed gives a barrel fill all five slots, so the book stays.
    assert!(t.cart(cart).items.items.iter().all(Option::is_some));
    assert_eq!(t.cart_count(cart), 7);
    assert_eq!(t.prop((0, 2, 0), "slot_0_occupied"), "true");
    // It was never taken out, which `last_interacted_slot` would show.
    let shelf = rdk_core::nbt::to_snbt(&t.sim.block_entity_data(Pos::new(0, 2, 0)).unwrap());
    assert!(!shelf.contains("last_interacted_slot:0") && !shelf.contains("last_interacted_slot\":0"), "{shelf}");
}

/// `AbstractMinecartContainer.createMenu`: opening it rolls the loot, but not for a spectator.
#[test]
fn a_player_opening_a_loot_minecart_rolls_its_loot() {
    let mut t = T::new();
    let cart = t.summon("chest_minecart", [0.5, 1.0, 0.5], [0.0; 3]);
    t.cart(cart).loot = Some(("minecraft:chests/jungle_temple_dispenser".to_string(), 42));
    let ghost = rdk_sim::PlayerOptions { spectator: true, ..Default::default() };
    let ghost = t.sim.add_player([0.5, 1.0, 2.0], &ghost);
    assert!(!t.sim.player_open_vehicle(ghost, cart));
    assert_eq!(t.cart_count(cart), 0);
    let p = t.sim.add_player([0.5, 1.0, 2.0], &rdk_sim::PlayerOptions::default());
    assert!(t.sim.player_open_vehicle(p, cart));
    assert_eq!((t.cart(cart).loot.clone(), t.cart_count(cart)), (None, 7));
}

/// `Player.interactOn`: a spectator opens a chest boat's menu instead of taking the free seat, and
/// skips `interact`, which makes the `CONTAINER_OPEN` event.
#[test]
fn a_spectator_opens_a_chest_boat_unheard() {
    for spectator in [true, false] {
        let mut t = T::new();
        let boat = t.sim.summon_boat("minecraft:oak_chest_boat", [0.5, 1.0, 0.5], 0.0).unwrap();
        let sensor = Pos::new(-2, 1, 0);
        t.put((-2, 1, 0), "sculk_sensor");
        // A crouching player takes no seat either.
        let opts = rdk_sim::PlayerOptions { spectator, crouching: !spectator, ..Default::default() };
        let p = t.sim.add_player([0.5, 1.0, 2.5], &opts);
        assert!(t.sim.player_open_vehicle(p, boat), "spectator: {spectator}");
        let mut heard = false;
        for _ in 0..10 {
            t.sim.run(1);
            heard |= t.sim.data().get(t.sim.get(sensor), "sculk_sensor_phase") == Some("active");
        }
        assert_eq!(heard, !spectator);
    }
}

/// `MinecartChest.stopOpen` makes its `CONTAINER_CLOSE` event where the cart was, whether a player
/// broke it or lava did after the player's own tick.
#[test]
fn closing_a_lost_chest_minecart_is_heard() {
    for lava in [false, true] {
        let mut t = T::new();
        let opts = rdk_sim::PlayerOptions { creative: true, ..Default::default() };
        let p = t.sim.add_player([0.5, 1.0, 2.5], &opts);
        let cart = t.summon("chest_minecart", [0.5, 1.0, 0.5], [0.0; 3]);
        assert!(t.sim.player_open_vehicle(p, cart));
        // Hears only events of frequency 9, as `CONTAINER_CLOSE`.
        t.put((-2, 1, 0), "calibrated_sculk_sensor[facing=north]");
        t.put((-2, 1, 1), "target[power=9]");
        t.sim.run(5);
        if lava {
            t.put((0, 1, 0), "lava");
        } else {
            assert!(t.sim.player_attack(p, cart));
        }
        let mut heard = false;
        for _ in 0..12 {
            t.sim.run(1);
            heard |= t.prop((-2, 1, 0), "sculk_sensor_phase") == "active";
        }
        assert!(t.sim.entities().iter().all(|e| e.uid != cart));
        assert!(heard, "lava: {lava}");
    }
}

/// `Entity.restituteMovementAfterCollisions` with `AbstractMinecart.getAirDrag`, 0.95: slime gives a
/// minecart back four fifths of its speed, corrected for the part of the tick it fell.
#[test]
fn a_minecart_bounces_on_slime_with_its_own_air_drag() {
    let mut t = T::new();
    t.put((0, 1, 0), "slime_block");
    let cart = t.summon("minecart", [0.5, 2.25, 0.5], [0.0, -0.5, 0.0]);
    t.sim.run(1);
    let v = -0.5 - 0.04;
    let portion = -0.25 / v;
    let drag = 1.0 + portion * (0.95f32 as f64 - 1.0);
    assert_eq!(t.vel(cart)[1], (portion * 0.04 - v) * drag * 0.8f32 as f64);
}

/// `OldMinecartBehavior.getKnownMovement` is no more than 0.4 either way across, and it is what
/// `teleportSetPosition` adds a kept movement to and what a `movement` predicate reads.
#[test]
fn a_minecart_is_known_to_go_no_faster_than_it_moves() {
    let known = |improved: bool, vel: [f64; 3], command: &str| {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.minecart_improvements = improved;
        let mut sim = Sim::new(data, rules);
        let uid = sim.summon_minecart("minecart", [0.5, 5.0, 0.5], vel).unwrap();
        let errors = sim.run_command(Pos::new(0, 9, 0), command);
        assert!(errors.iter().all(|e| e.message == "commands.execute.conditional.fail"), "{command}: {errors:?}");
        let vel = sim.entities().iter().find(|e| e.uid == uid).unwrap().vel;
        (vel, sim.data().name(sim.get(Pos::new(0, 9, 0))) == "stone")
    };
    let run = |improved: bool, command: &str| known(improved, [1.0, 0.3, -2.0], command);
    let tp = "tp @e[type=minecart] ~ ~5 ~";
    assert_eq!(run(false, tp).0, [0.4, 0.0, -0.4]);
    assert_eq!(run(true, tp).0, [1.0, 0.0, -2.0]);
    assert_eq!(known(false, [f64::NAN, 0.3, -2.0], tp).0, [0.0; 3]);
    // Only what the place is relative in is kept.
    assert_eq!(run(false, "tp @e[type=minecart] 3 ~5 ~").0, [0.0, 0.0, -0.4]);

    // 8 blocks a second.
    let slow = "execute as @e[type=minecart] if predicate {type:\"minecraft:entity_properties\",entity:\"this\",\
                predicate:{movement:{x:{max:8.5}}}} run setblock ~ ~ ~ stone";
    assert!(run(false, slow).1);
    assert!(!run(true, slow).1);
}

/// `Leashable.checkElasticInteractions` pulls along with what its holder is known to do.
#[test]
fn a_lead_on_a_fast_minecart_pulls_by_its_known_movement() {
    let pulled = |improved: bool, speed: f64| {
        let data = data();
        let mut rules = Rules::detect(&data);
        rules.minecart_improvements = improved;
        let mut sim = Sim::new(data, rules);
        // The boat ticks first, so it sees the speed as given.
        let boat = sim.summon_boat("oak_boat", [8.5, 10.0, 0.5], 0.0).unwrap();
        let cart = sim.summon_minecart("minecart", [0.5, 10.0, 0.5], [speed, 0.0, 0.0]).unwrap();
        assert!(sim.set_leashed_to(boat, cart));
        sim.run(1);
        sim.entities().iter().find(|e| e.uid == boat).unwrap().vel
    };
    assert_eq!(pulled(false, -1.5), pulled(false, -0.4));
    assert_ne!(pulled(false, -0.4), pulled(false, -0.2));
    assert_ne!(pulled(true, -1.5), pulled(true, -0.4));
}

/// `EndGatewayBlock.getPortalDestination` keeps the movement, of which `teleportSetPosition` takes
/// the known one: a minecart boosted past 0.4 comes out at 0.4, then slows on the rail there.
#[test]
fn a_boosted_minecart_leaves_an_end_gateway_at_its_known_movement() {
    let mut t = T::new();
    t.put((3, 1, 0), "end_gateway");
    let exit = rdk_core::nbt::from_snbt("{exit_portal:[I;10,1,0],ExactTeleport:1b}").unwrap();
    t.sim.load_block_entity(Pos::new(3, 1, 0), exit);
    t.rails(8, 16);
    let cart = t.summon("minecart", [2.7, 1.0, 0.5], [0.0; 3]);
    // It touches the gateway, which takes it at its next tick.
    t.sim.run(1);
    assert!(t.pos(cart)[0] < 3.0);
    t.sim.entities_mut_for_tests().iter_mut().find(|e| e.uid == cart).unwrap().vel = [1.0, 0.0, 0.0];
    t.sim.run(1);
    assert!((t.pos(cart)[0] - 10.9).abs() < 1.0e-9, "{:?}", t.pos(cart));
    assert!((t.vel(cart)[0] - 0.4 * 0.96).abs() < 1.0e-12, "{:?}", t.vel(cart));
}

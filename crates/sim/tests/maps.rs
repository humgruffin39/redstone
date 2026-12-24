use rdk_core::data::GameData;
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::world::Stack;
use rdk_sim::{Dimension, PlayerOptions, Rules, Sim, Slot};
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

fn put(sim: &mut Sim, at: (i32, i32, i32), text: &str) {
    let s = sim.data().id_of(&BlockState::parse(text).unwrap()).unwrap();
    sim.set(Pos::new(at.0, at.1, at.2), s);
}

fn sim() -> Sim {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    let mut sim = Sim::new(data, rules);
    sim.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut sim, (x, 0, z), "white_wool");
        }
    }
    sim
}

fn holder(sim: &mut Sim, map: Stack) -> u64 {
    let opts = PlayerOptions { creative: true, main_hand: Some(map), ..Default::default() };
    sim.add_player([0.5, 1.0, 0.5], &opts)
}

fn ticks(sim: &mut Sim, n: usize) {
    (0..n).for_each(|_| sim.tick());
}

/// The packed colour is the colour id times 4 plus the brightness.
fn pixel(sim: &Sim, map: &Stack, x: usize, y: usize) -> (u8, u8) {
    let c = sim.map_data(map).unwrap().colors[x + y * 128];
    (c >> 2, c & 3)
}

fn marks(sim: &Sim, map: &Stack) -> Vec<(String, i8, i8, i8)> {
    let d = sim.map_data(map).unwrap().decorations();
    d.iter().map(|(_, d)| (d.kind.trim_start_matches("minecraft:").to_string(), d.x, d.y, d.rot)).collect()
}

#[test]
fn a_held_map_draws_the_ground_around_its_holder() {
    let mut s = sim();
    // The water in the wool is one, six and ten blocks deep.
    for (x, depth) in [(-4, 1), (-2, 6), (2, 10)] {
        for z in [0, 1] {
            for y in 0..depth {
                put(&mut s, (x, -y, z), "water[level=0]");
            }
            put(&mut s, (x, -depth, z), "stone");
        }
    }
    let map = s.create_map(0, 0, 0, true, false);
    let m = s.map_data(&map).unwrap();
    assert_eq!((m.center_x, m.center_z), (0, 0));
    holder(&mut s, map.clone());
    ticks(&mut s, 16);
    // White wool is `MapColor.SNOW` (8), bedrock below everything is `STONE` (11) and water is
    // `WATER` (12). Level ground has normal brightness, a step up from the north is lighter and a
    // step down is darker.
    assert_eq!(pixel(&s, &map, 64 - 6, 64), (8, 1));
    assert_eq!(pixel(&s, &map, 64 - 6, 64 - 8), (8, 2));
    assert_eq!(pixel(&s, &map, 64 - 6, 64 + 9), (11, 0));
    assert_eq!(pixel(&s, &map, 64 - 6, 64 + 20), (11, 1));
    assert_eq!([60, 62, 66].map(|x| pixel(&s, &map, x, 64)), [(12, 2), (12, 1), (12, 0)]);
    // Only pixels outside the drawing circle stay blank.
    assert!(s.map_data(&map).unwrap().colors.iter().filter(|c| **c == 0).count() < 128 * 16);
    // A column updates only when its turn comes, once in 16 ticks.
    put(&mut s, (3, 0, 3), "gold_block");
    ticks(&mut s, 16);
    assert_eq!(pixel(&s, &map, 67, 67).0, 30);
}

#[test]
fn a_map_not_in_hand_marks_its_carrier_but_draws_nothing() {
    let mut s = sim();
    let map = s.create_map(0, 0, 0, true, false);
    let p = s.add_player([0.5, 1.0, 0.5], &PlayerOptions { y_rot: 90.0, ..Default::default() });
    s.set_player_inventory_slot(p, 20, Some(map.clone()));
    ticks(&mut s, 2);
    // The position is (byte)(0.5 * 2 + 0.5), and a quarter turn is (90 + 8) * 16 / 360.
    assert_eq!(marks(&s, &map), [("player".to_string(), 1, 1, 4)]);
    assert!(s.map_data(&map).unwrap().colors.iter().all(|c| *c == 0));
    s.set_player_inventory_slot(p, 20, None);
    s.set_player_inventory_slot(p, 40, Some(map.clone()));
    ticks(&mut s, 16);
    assert_eq!(pixel(&s, &map, 58, 64), (8, 1), "the off hand holds it too");
    // Beyond the edge the mark changes to off map, and beyond 320 pixels it disappears.
    s.move_player(p, [100.0, 1.0, 0.5]);
    ticks(&mut s, 1);
    assert_eq!(marks(&s, &map), [("player_off_map".to_string(), 127, 1, 4)]);
    s.move_player(p, [400.0, 1.0, 0.5]);
    ticks(&mut s, 1);
    assert!(marks(&s, &map).is_empty());
}

#[test]
fn copies_of_a_map_are_locked_or_wider() {
    let mut s = sim();
    let map = s.create_map(0, 0, 0, true, false);
    let p = holder(&mut s, map.clone());
    ticks(&mut s, 16);
    let mut locked = map.clone();
    s.lock_map(&mut locked);
    assert_ne!(locked, map);
    s.set_player_inventory_slot(p, 0, Some(locked.clone()));
    put(&mut s, (3, 0, 3), "gold_block");
    ticks(&mut s, 16);
    assert_eq!(pixel(&s, &locked, 67, 67).0, 8);
    let mut wide = map.clone();
    s.scale_map(&mut wide);
    let d = s.map_data(&wide).unwrap();
    // The map covers 256 blocks a side, from -64 to 192.
    assert_eq!((d.scale, d.center_x, d.center_z), (1, 64, 64));
    s.set_player_inventory_slot(p, 0, Some(wide.clone()));
    ticks(&mut s, 16);
    // Each pixel covers four blocks, most of them wool.
    assert_eq!(pixel(&s, &wide, 32, 32).0, 8);
}

#[test]
fn a_banner_is_marked_until_it_is_gone() {
    let mut s = sim();
    put(&mut s, (4, 1, -4), "red_banner[rotation=0]");
    let map = s.create_map(0, 0, 0, true, false);
    let p = holder(&mut s, map.clone());
    let click = |s: &mut Sim| {
        s.player_use_item_on(p, Slot::MainHand, Pos::new(4, 1, -4), Dir::South, [4.5, 1.5, -3.5]).consumes_action()
    };
    s.move_player(p, [3.5, 1.0, -1.5]);
    let banners = |s: &Sim| marks(s, &map).into_iter().filter(|m| m.0 != "player").collect::<Vec<_>>();
    assert!(click(&mut s));
    // (4.5, -3.5) is doubled and rounded, and the rotation is (180 + 8) * 16 / 360.
    let mark = ("banner_red".to_string(), 9, -6, 8);
    assert_eq!(banners(&s), [mark.clone()]);
    assert!(click(&mut s));
    assert!(banners(&s).is_empty(), "a second click takes it off");
    assert!(click(&mut s));
    ticks(&mut s, 16);
    assert_eq!(banners(&s), [mark]);
    put(&mut s, (4, 1, -4), "blue_banner[rotation=0]");
    ticks(&mut s, 16);
    assert!(banners(&s).is_empty(), "another banner stands there");
}

#[test]
fn an_item_frame_is_marked_on_the_map_it_holds() {
    let mut s = sim();
    put(&mut s, (0, 1, -3), "stone");
    let map = s.create_map(0, 0, 0, true, false);
    let frame = s.summon_item_frame(false, Pos::new(0, 1, -2), Dir::South, Some(map.clone()), 0);
    ticks(&mut s, 1);
    assert!(marks(&s, &map).is_empty(), "no player to show it to");
    let p = s.add_player([1.5, 1.0, 0.5], &PlayerOptions::default());
    ticks(&mut s, 9);
    assert!(marks(&s, &map).is_empty());
    ticks(&mut s, 1);
    // The rotation is (0 + 8) * 16 / 360, and the position -2 doubled plus a half is -3.5.
    assert_eq!(marks(&s, &map), [("frame".to_string(), 0, -3, 0)]);
    assert!(s.player_attack(p, frame));
    assert!(marks(&s, &map).is_empty());
}

#[test]
fn an_empty_map_becomes_a_map_of_where_it_is_used() {
    let mut s = sim();
    let mut empty = s.held("minecraft:map");
    empty.count = 2;
    let p = s.add_player([200.5, 1.0, 0.5], &PlayerOptions { main_hand: Some(empty), ..Default::default() });
    assert!(s.use_empty_map(p, Slot::MainHand));
    let map = s.player_inventory(p).into_iter().flatten().find(|x| x.item == "minecraft:filled_map").expect("a map");
    let d = s.map_data(&map).unwrap();
    // (200 + 64) / 128 is area 2, whose centre is 2 * 128 + 64 - 64.
    assert_eq!((d.scale, d.center_x, d.center_z), (0, 256, 0));
    assert!(s.use_empty_map(p, Slot::MainHand), "the last one turns into the map in the hand");
    let held = s.player_inventory(p)[0].clone().unwrap();
    assert_eq!(held.item, "minecraft:filled_map");
    assert_ne!(held, map, "each map has its own id");
}

/// `MapItem.update` with `hasCeiling`: noise of dirt and stone in half the radius.
/// `calculateRotation` turns the marks with the game time.
#[test]
fn a_map_of_the_nether_shows_noise_and_spinning_marks() {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    rules.set_dimension(&data, Dimension::TheNether);
    let mut s = Sim::new(data, rules);
    s.start_at(480, 0);
    put(&mut s, (0, 0, 0), "white_wool");
    let map = s.create_map(0, 0, 0, true, false);
    holder(&mut s, map.clone());
    ticks(&mut s, 5);
    assert_eq!(marks(&s, &map)[0].3, 6);
    ticks(&mut s, 11);
    assert_eq!(marks(&s, &map)[0].3, 7);
    // Dirt (10) appears where bit 20 of the noise is clear, and stone (11) where it is set.
    assert_eq!([64, 65].map(|x| pixel(&s, &map, x, 64)), [(10, 1), (11, 1)]);
    // 54 pixels away on both axes is beyond the radius of 64.
    assert_eq!(pixel(&s, &map, 10, 10), (0, 0));
}

#[test]
fn a_map_of_the_end_sees_the_void_at_its_floor() {
    let data = data();
    let mut rules = Rules::detect(&data);
    rules.random_tick_speed = 0;
    rules.set_dimension(&data, Dimension::TheEnd);
    let mut s = Sim::new(data, rules);
    for x in -8..=8 {
        put(&mut s, (x, 0, 0), "white_wool");
    }
    let map = s.create_map(0, 0, 0, true, false);
    holder(&mut s, map.clone());
    ticks(&mut s, 16);
    // `getHeight + 1` is 0 over the void, level with the wool, so the brightness is normal.
    assert_eq!(pixel(&s, &map, 60, 65), (11, 1));
}

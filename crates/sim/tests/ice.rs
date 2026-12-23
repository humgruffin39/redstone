//! Water beside blue ice, brittle and frosted ice, icicles and ice crystals. Expected values are
//! worked out from the game's Java, not recorded from a running game.

use rdk_core::data::GameData;
use rdk_core::{BlockState, Pos};
use rdk_sim::{Rules, Sim};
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

/// A sim with a stone floor at y 0, where nothing ticks at random.
fn sim() -> Sim {
    let mut s = Sim::new(data(), Rules { random_tick_speed: 0, ..Rules::detect(&data()) });
    s.seed(1);
    for x in -8..=8 {
        for z in -8..=8 {
            put(&mut s, (x, 0, z), "stone");
        }
    }
    s
}

fn id(s: &Sim, text: &str) -> rdk_core::data::StateId {
    s.data().id_of(&BlockState::parse(text).unwrap()).unwrap()
}

fn put(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.put(Pos::new(at.0, at.1, at.2), b);
}

/// Sets a block as the game would, with its `onPlace` and updates.
fn set(s: &mut Sim, at: (i32, i32, i32), text: &str) {
    let b = id(s, text);
    s.set(Pos::new(at.0, at.1, at.2), b);
}

fn name(s: &Sim, at: (i32, i32, i32)) -> String {
    s.data().name(s.get(Pos::new(at.0, at.1, at.2))).to_string()
}

/// `LiquidBlock.shouldSpreadLiquid`: water put beside blue ice freezes at once and never flows,
/// in the four horizontal directions only.
#[test]
fn water_put_beside_blue_ice_freezes() {
    for at in [(1, 1, 0), (-1, 1, 0), (0, 1, 1), (0, 1, -1)] {
        let mut s = sim();
        put(&mut s, at, "blue_ice");
        set(&mut s, (0, 1, 0), "water[level=0]");
        assert_eq!(name(&s, (0, 1, 0)), "brittle_ice[age=0]", "{at:?}");
        s.run(20);
        assert_eq!(name(&s, (0, 1, 0)), "brittle_ice[age=0]", "{at:?}");
        assert_eq!(name(&s, (-at.0, 1, -at.2)), "air", "{at:?}");
    }
    for at in [(0, 0, 0), (0, 2, 0), (1, 1, 1)] {
        let mut s = sim();
        put(&mut s, at, "blue_ice");
        set(&mut s, (0, 1, 0), "water[level=0]");
        assert_eq!(name(&s, (0, 1, 0)), "water[level=0]", "{at:?}");
    }
}

/// The same for water that flows there, and (`neighborChanged`) for water that blue ice is put
/// beside. Lava stays as it is without soul soil.
#[test]
fn flowing_and_standing_water_freeze_beside_blue_ice() {
    let mut s = sim();
    put(&mut s, (3, 1, 1), "blue_ice");
    set(&mut s, (1, 1, 0), "water[level=0]");
    s.run(5);
    assert_eq!(name(&s, (2, 1, 0)), "water[level=1]");
    s.run(5);
    assert_eq!(name(&s, (3, 1, 0)), "brittle_ice[age=0]");
    set(&mut s, (1, 1, 1), "blue_ice");
    assert_eq!(name(&s, (1, 1, 0)), "brittle_ice[age=0]");

    let mut s = sim();
    put(&mut s, (1, 1, 0), "blue_ice");
    set(&mut s, (0, 1, 0), "lava[level=0]");
    assert_eq!(name(&s, (0, 1, 0)), "lava[level=0]");
}

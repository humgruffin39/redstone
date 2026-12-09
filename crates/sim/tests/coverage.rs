//! The list of what the simulator copies of the game, checked against the game data.

use rdk_core::data::GameData;

fn data() -> GameData {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
    GameData::from_json(&text).expect("game data")
}

#[test]
fn every_copied_entry_names_a_method_the_game_has() {
    let stale = rdk_sim::coverage::stale_entries(&data());
    assert!(stale.is_empty(), "{stale:?}");
}

/// Prints the list: `cargo test -p rdk-sim --test coverage -- --ignored --nocapture`.
#[test]
#[ignore]
fn print_the_list() {
    eprintln!("{}", rdk_sim::coverage::report(&data()));
}

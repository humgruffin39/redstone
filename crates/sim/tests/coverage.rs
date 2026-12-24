
#[test]
fn every_copied_entry_names_a_method_the_game_has() {
    let stale = rdk_sim::coverage::stale_entries(&rdk_core::standard::fresh());
    assert!(stale.is_empty(), "{stale:?}");
}

/// Run with `cargo test -p rdk-sim --test coverage -- --ignored --nocapture`.
#[test]
#[ignore]
fn print_the_list() {
    eprintln!("{}", rdk_sim::coverage::report(&rdk_core::standard::fresh()));
}

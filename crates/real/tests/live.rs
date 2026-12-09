//! Tests that start a real server. Slow and need Java, so they run only when asked:
//! `cargo test -p rdk-real -- --ignored`.

use rdk_real::{Instance, Profile, home};

#[test]
#[ignore]
fn dumps_game_data() {
    let home = home();
    let profile = Profile::load(&home, "josanism").expect("profile");
    let inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    let text = inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    assert!(text.contains("\"minecraft:redstone_wire\""));
    assert!(text.contains("minecraft:walls"));
}

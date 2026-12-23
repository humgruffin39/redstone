//! The bench servers the live tests run on.

use rdk_real::{Instance, Profile, Server, home};

pub const PROFILE: &str = "josanism";

pub fn server() -> Server {
    server_with(&[])
}

/// A server whose world has the game's experiments of these data packs. Its game data stays that
/// of the plain server, which a case adds its experiments to.
pub fn server_with(experiments: &[String]) -> Server {
    server_of(PROFILE, experiments)
}

/// The same with the mods of another profile.
pub fn server_of(profile: &str, experiments: &[String]) -> Server {
    let home = home();
    let profile = Profile::load(&home, profile).expect("profile");
    let mut inst = Instance::prepare(&home, &profile, &mut |m| eprintln!("{m}")).expect("instance");
    inst.game_data(&mut |m| eprintln!("{m}")).expect("game data");
    if !experiments.is_empty() {
        let packs = format!("vanilla,{}", experiments.join(","));
        inst.profile.properties.insert("initial-enabled-packs".into(), packs);
    }
    let mut server = Server::launch(&inst, &mut |m| eprintln!("{m}")).expect("server");
    if !experiments.is_empty() {
        let data = server.call("registry", serde_json::Value::Null).expect("game data");
        for e in experiments {
            assert_eq!(data[e], true, "the world does not have {e}");
        }
    }
    server
}

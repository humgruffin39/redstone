use rdk_real::{Instance, Profile, Server, home};

pub const PROFILE: &str = rdk_core::standard::NAME;

pub fn server() -> Server {
    server_with(&[])
}

/// The game data stays that of the plain server: a case adds its experiments to it itself.
pub fn server_with(experiments: &[String]) -> Server {
    server_of(PROFILE, experiments)
}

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

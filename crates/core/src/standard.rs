//! Where the game data of the profiles is, and that of the profile in the repository for tests.

use crate::data::GameData;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// The profile that comes with the repository.
pub const NAME: &str = "vanilla";

/// The folder with `profiles` and `.rdk`: `RDK_HOME`, else the repository RDK was built from.
pub fn home() -> PathBuf {
    match std::env::var_os("RDK_HOME") {
        Some(h) => PathBuf::from(h),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap_or(Path::new("")).to_path_buf(),
    }
}

/// The folder of a profile's server.
pub fn instance(home: &Path, profile: &str) -> PathBuf {
    home.join(".rdk").join("instances").join(profile)
}

pub fn read(profile: &str) -> Result<String> {
    let path = instance(&home(), profile).join("game.json");
    std::fs::read_to_string(&path).with_context(|| {
        let which = if profile == NAME { String::new() } else { format!("--profile {profile} ") };
        format!(
            "no game data at {}: run `rdk {which}setup`, or `cargo run -p rdk -- {which}setup` in the repository",
            path.display()
        )
    })
}

/// Panics without the game data, for tests.
pub fn data() -> Arc<GameData> {
    static DATA: LazyLock<Arc<GameData>> = LazyLock::new(|| Arc::new(fresh()));
    DATA.clone()
}

/// [`data`] to change.
pub fn fresh() -> GameData {
    static TEXT: LazyLock<Result<String>> = LazyLock::new(|| read(NAME));
    let text = TEXT.as_ref().unwrap_or_else(|e| panic!("{e:#}"));
    GameData::from_json(text).expect("game data")
}

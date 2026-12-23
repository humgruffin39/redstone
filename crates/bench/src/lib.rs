//! One way to work a world on the simulator and on the real game, and what is built on it.
//!
//! [`World`] is the backend: both sides answer the same calls. [`Op`] is one thing done to a world,
//! written down, so that the same list of them runs on either side. Analysis takes a `&mut World`
//! or a list of [`Op`]s and lives in a module of its own beside these.

pub mod build;
pub mod cost;
pub mod causes;
pub mod diff;
mod expect;
pub mod format;
pub mod lint;
pub mod library;
mod ops;
mod replay;
pub mod robust;
mod trace;
mod upgrade;
mod world;

pub use expect::{Expect, Stand, Vigil};
pub use ops::{Check, Done, Op, Slot, Watch, bounds, container_size, kinds_of, other_half, slots_of};
pub use replay::{Disagreement, Replay, replay};
pub use trace::{Event, Mismatch, compare, event_of, events_of};
pub use upgrade::upgrade;
pub use world::*;

use anyhow::{Result, bail};
use rdk_core::Pos;
use rdk_core::data::GameData;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Where cases run in the game's world: well above the bench world's flat ground.
pub const ORIGIN: Pos = Pos { x: 0, y: 100, z: 0 };

/// How much further out the bench is cleared before a case runs: water and lava a case left
/// outside its area would flow into the next, and water flows 7 blocks.
pub const FLOW_MARGIN: i32 = 8;

/// When a case starts. Creaking hearts and daylight detectors read the clock, and some block
/// entities act on every so many ticks of game time, so both sides must start alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    /// `Level.getGameTime`.
    pub game_time: u64,
    /// The overworld clock's total ticks.
    pub clock: i64,
    /// Whether the End ticks before the Nether, where there are both: see [`Setup::end_first`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub end_first: bool,
}

/// The clock a case starts at on the game unless it says otherwise: noon, far from every change
/// the time of day makes.
pub const NOON: i64 = 6000;

/// Cases start on the game at a multiple of this many ticks of game time, which the periods the
/// game's block entities use (20, 40 and 80 ticks) all divide.
pub const TIME_PERIOD: u64 = 240;

/// A name with `minecraft:` left out.
pub fn short(name: &str) -> String {
    name.strip_prefix("minecraft:").unwrap_or(name).to_string()
}

/// NBT as the bench protocol carries it: base64 of uncompressed binary NBT.
pub fn encode_nbt(tag: &rdk_core::nbt::Nbt) -> Result<String> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(fastnbt::to_bytes(tag)?))
}

pub fn decode_nbt(b64: &str) -> Result<rdk_core::nbt::Nbt> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
    Ok(fastnbt::from_bytes(&bytes)?)
}

/// The game data a profile's bench server dumped, as `rdk-real` caches it.
pub fn game_data(profile: &str) -> Result<Arc<GameData>> {
    let path = rdk_real::home().join(".rdk").join("instances").join(profile).join("game.json");
    if !path.exists() {
        bail!("no game data for profile `{profile}` at {}; run the profile's server once", path.display());
    }
    let text = std::fs::read_to_string(&path)?;
    Ok(Arc::new(GameData::from_json(&text)?))
}

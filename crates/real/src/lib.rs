//! The real game: profiles, bench server folders, and the connection to the bench mod.

mod causes;
mod instance;
mod load;
mod profile;
mod server;
pub mod timing;

pub use causes::{CauseRecord, Ended, read_causes};
pub use instance::Instance;
pub use profile::{ModSource, Profile, expand};
pub use server::{Server, tail};

use std::path::PathBuf;

/// Where profiles live and where `.rdk` keeps instances and caches: `RDK_HOME`, else this repository.
pub fn home() -> PathBuf {
    match std::env::var_os("RDK_HOME") {
        Some(h) => PathBuf::from(h),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap_or_default(),
    }
}

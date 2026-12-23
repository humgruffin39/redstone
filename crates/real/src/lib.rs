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

/// The computer's own TLS and the certificates it trusts. `ureq` is built with nothing else, and
/// panics at an https URL unless it is told so.
pub fn tls() -> ureq::tls::TlsConfig {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()
}

/// Asks the web for things.
pub(crate) fn web() -> ureq::Agent {
    ureq::Agent::config_builder().tls_config(tls()).build().new_agent()
}

/// Where profiles live and where `.rdk` keeps instances and caches: `RDK_HOME`, else this repository.
pub fn home() -> PathBuf {
    match std::env::var_os("RDK_HOME") {
        Some(h) => PathBuf::from(h),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    /// Whoever answers hangs up, so it fails, but only once the TLS of the program was asked for.
    #[test]
    fn an_https_url_can_be_asked_for() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || drop(server.accept()));
        assert!(crate::web().get(url).call().is_err());
    }
}

mod causes;
mod instance;
mod load;
mod profile;
mod server;
pub mod timing;

pub use causes::{CauseRecord, Ended, read_causes};
pub use instance::{Instance, accept_eula};
pub use profile::{ModSource, Profile, expand};
pub use rdk_core::standard::home;
pub use server::{Server, tail};

/// `ureq` is built with the system's TLS only, and panics at an https URL unless it is told so.
pub fn tls() -> ureq::tls::TlsConfig {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build()
}

pub(crate) fn web() -> ureq::Agent {
    ureq::Agent::config_builder().tls_config(tls()).build().new_agent()
}

#[cfg(test)]
mod tests {
    /// The server hangs up, so the call fails, but a missing TLS setup would panic.
    #[test]
    fn an_https_url_can_be_asked_for() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || drop(server.accept()));
        assert!(crate::web().get(url).call().is_err());
    }
}

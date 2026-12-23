//! Taking a schematic from the web into the library.

use super::{Entry, Library, Origin, entry};
use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use std::io::Read;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// The most bytes a file has, and the most it unpacks to.
const MOST: u64 = 16 << 20;
const MOST_UNPACKED: u64 = 256 << 20;
/// The folder in the library that downloads go to.
const FOLDER: &str = "downloads";

/// Resolves names to places on the public internet only, also those a redirect names.
#[derive(Debug, Default)]
struct Public(DefaultResolver);

impl Resolver for Public {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        match all.iter().all(|a| is_public(a.ip())) {
            true => Ok(all),
            false => Err(ureq::Error::Other("it is an address inside this computer or its network".into())),
        }
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            let shared = x == 100 && (64..128).contains(&y);
            !(a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_multicast()
                || a.is_documentation()
                || shared
                || x == 0
                || x >= 240)
        }
        IpAddr::V6(a) => {
            let first = a.segments()[0];
            !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80)
        }
    }
}

/// Downloads a schematic from its direct URL, looks at it as the index does, and adds it. A file the
/// library has already is only named.
pub fn fetch(data: &Arc<GameData>, library: &mut Library, url: &str, title: Option<&str>, run: Duration) -> Result<Entry> {
    if !["http://", "https://"].iter().any(|s| url.starts_with(s)) {
        bail!("`{url}`: give an http or https URL");
    }
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .max_redirects(5)
        .tls_config(tls)
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Public::default());
    let bytes = download(&agent, url)?;
    keep(data, library, &bytes, url, title, run)
}

fn download(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let mut reply = agent.get(url).call().with_context(|| format!("cannot download {url}"))?;
    match reply.body_mut().with_config().limit(MOST).read_to_vec() {
        Err(ureq::Error::BodyExceedsLimit(_)) => bail!("{url} is larger than {} MB, the most that is taken", MOST >> 20),
        done => done.with_context(|| format!("cannot download {url}")),
    }
}

/// Puts a downloaded file into the library, if it is a schematic.
fn keep(
    data: &Arc<GameData>,
    library: &mut Library,
    bytes: &[u8],
    url: &str,
    title: Option<&str>,
    run: Duration,
) -> Result<Entry> {
    let id = super::id_of(bytes);
    if let Ok(e) = library.get(&id) {
        return Ok(e.clone());
    }
    if bytes.trim_ascii_start().starts_with(b"<") {
        bail!("{url} is a web page, not a schematic; give the direct URL of the file");
    }
    if bytes.starts_with(b"PK\x03\x04") {
        bail!("{url} is a zip archive; only a schematic file itself is taken");
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let unpacked = std::io::copy(
            &mut flate2::read::GzDecoder::new(bytes).take(MOST_UNPACKED + 1),
            &mut std::io::sink(),
        );
        if unpacked.with_context(|| format!("{url} is damaged"))? > MOST_UNPACKED {
            bail!("{url} unpacks to more than {} MB, the most that is taken", MOST_UNPACKED >> 20);
        }
    }
    let format = rdk_schematic::format_of(bytes)
        .with_context(|| format!("{url} is no schematic; .litematic, .schem, .schematic and .nbt files are taken"))?;
    let place = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    let last = place.rsplit('/').next().unwrap_or_default();
    let stem = last.rsplit_once('.').map_or(last, |(s, _)| s);
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(60).collect();
    // The id comes first, so no name of the web's can stand for anything else.
    let path = format!("{FOLDER}/{id}-{clean}.{}", format.extension());
    let to = library.folder.join(&path);
    std::fs::create_dir_all(library.folder.join(FOLDER)).with_context(|| format!("cannot make {}", to.display()))?;
    std::fs::write(&to, bytes).with_context(|| format!("cannot write {}", to.display()))?;
    let title = title.map_or_else(|| clean.replace('_', " "), str::to_string);
    let from = Origin { title, page: url.to_string(), ..Origin::default() };
    let e = entry(data, &library.folder, &path, &id, from, run);
    if let Some(why) = &e.broken
        && e.blocks == 0
    {
        std::fs::remove_file(&to).ok();
        bail!("{url} cannot be read: {why}");
    }
    library.add(e.clone())?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::{Area, BlockState, Pos, Volume};
    use std::io::Write;

    #[test]
    fn only_the_public_internet_is_asked() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "169.254.169.254", "100.100.1.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        let data = crate::game_data("josanism").unwrap();
        let mut l = Library { folder: std::env::temp_dir().join("rdk no such library"), entries: Vec::new() };
        let mut why = |url: &str| format!("{:#}", fetch(&data, &mut l, url, None, Duration::ZERO).unwrap_err());
        assert!(why("http://localhost:9/a.schem").contains("inside this computer"), "{}", why("http://localhost:9/a.schem"));
        assert!(why("file:///etc/passwd").contains("http or https"));
        assert!(!l.folder.exists());
    }

    /// Answers one request with `body`.
    fn serve(body: Vec<u8>) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/some/My%20Door.schem?x=1", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut asked = [0; 2048];
            _ = s.read(&mut asked);
            _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            _ = s.write_all(&body);
        });
        url
    }

    #[test]
    fn a_schematic_is_kept_and_anything_else_is_not() {
        let data = crate::game_data("josanism").unwrap();
        let folder = std::env::temp_dir().join(format!("rdk-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut l = Library::open(&folder).unwrap();
        let agent = ureq::Agent::new_with_defaults();
        for (body, says) in [
            (b"<!DOCTYPE html>".to_vec(), "web page"),
            (b"PK\x03\x04....".to_vec(), "zip archive"),
            (b"nothing".to_vec(), "is no schematic"),
            (vec![0; (MOST + 1) as usize], "larger than 16 MB"),
        ] {
            let url = serve(body);
            let done = download(&agent, &url).and_then(|b| keep(&data, &mut l, &b, &url, None, Duration::ZERO));
            let e = format!("{:#}", done.unwrap_err());
            assert!(e.contains(says), "{e}");
        }
        assert!(!folder.join(FOLDER).exists());

        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(1, 1, 0)));
        v.set(Pos::ZERO, BlockState::parse("stone").unwrap());
        v.set(Pos::new(1, 0, 0), BlockState::parse("redstone_lamp").unwrap());
        v.set(Pos::new(0, 1, 0), BlockState::parse("lever[face=floor]").unwrap());
        let made = folder.join("made.litematic");
        let s = rdk_schematic::Schematic { volume: v, name: "x".into(), author: "y".into(), data_version: rdk_schematic::DATA_VERSION };
        rdk_schematic::write(&made, &s).unwrap();
        let url = serve(std::fs::read(&made).unwrap());
        let bytes = download(&agent, &url).unwrap();
        let e = keep(&data, &mut l, &bytes, &url, None, Duration::from_secs(20)).unwrap();
        // It is named by what it holds, not by what the URL says.
        assert_eq!(e.path, format!("downloads/{}-My_20Door.litematic", e.id));
        let used = &e.run.as_ref().unwrap().inputs[0];
        assert_eq!((used.at, &used.moves[..], used.returns), (Pos::new(0, 1, 0), &[("redstone_lamp".to_string(), 1)][..], true));
        let again = Library::open(&folder).unwrap();
        assert_eq!(again.load(&data, &format!("lib:{}", e.id)).unwrap().volume.count_solid(), 3);
        assert_eq!(keep(&data, &mut l, &bytes, &url, None, Duration::ZERO).unwrap().path, e.path);
        assert_eq!(l.entries.len(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

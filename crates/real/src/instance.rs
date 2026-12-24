use crate::profile::{ModSource, Profile, expand};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

include!(concat!(env!("OUT_DIR"), "/mod_files.rs"));

/// What every Fabric server provides itself.
const BUILT_IN: &[&str] = &["minecraft", "java", "fabricloader", "fabric-loader", "mixinextras"];

const EULA: &str = "https://aka.ms/MinecraftEULA";

pub struct Instance {
    pub profile: Profile,
    pub dir: PathBuf,
    pub game: String,
    pub java: PathBuf,
    /// The file of each mod by its id.
    pub mods: BTreeMap<String, String>,
}

impl Instance {
    pub fn prepare(home: &Path, profile: &Profile, log: &mut dyn FnMut(&str)) -> Result<Instance> {
        let dir = folder(home, profile)?;
        let live = profile.mirror_dir();
        if let Some(live) = &live {
            apart(live, &dir)?;
        }
        if !agreed(&dir) {
            if !live.as_deref().is_some_and(agreed) {
                bail!(
                    "running the game needs your agreement to the Minecraft EULA, {EULA}\n\
                     If you agree, run `rdk --profile {} setup --accept-eula`",
                    profile.name
                );
            }
            agree(&dir)?;
        }
        let java = java(profile);
        match live {
            Some(src) => mirror(&src, &dir, log)?,
            None => download(profile, &dir, &java, log)?,
        }
        let game = game_version(&dir)?;
        let mods = select_mods(profile, &dir, log)?;
        let inst = Instance { profile: profile.clone(), dir, game, java, mods };
        inst.build_mod(log)?;
        Ok(inst)
    }

    fn build_mod(&self, log: &mut dyn FnMut(&str)) -> Result<()> {
        let build = self.dir.join(".build");
        let jar = self.dir.join("mods").join("rdk.jar");
        let mut hash = sha1_smol::Sha1::new();
        hash.update(self.game.as_bytes());
        for (name, bytes) in MOD_FILES {
            hash.update(name.as_bytes());
            hash.update(bytes);
        }
        let stamp = hash.digest().to_string();
        let stamp_file = build.join("stamp");
        if jar.exists() && std::fs::read_to_string(&stamp_file).ok().as_deref() == Some(stamp.as_str()) {
            return Ok(());
        }
        log("building the bench mod");
        let _ = std::fs::remove_dir_all(&build);
        let classes = build.join("classes");
        let mut sources = Vec::new();
        for (name, bytes) in MOD_FILES {
            let p = build.join(name);
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(&p, bytes)?;
            if name.ends_with(".java") {
                sources.push(p);
            }
        }
        let mut cp: Vec<PathBuf> = Vec::new();
        jars_in(&self.dir.join("libraries"), &mut cp);
        cp.push(self.dir.join("versions").join(&self.game).join(format!("server-{}.jar", self.game)));
        let sep = if cfg!(windows) { ";" } else { ":" };
        let cp = cp.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(sep);
        let javac = sibling(&self.java, "javac");
        let out = Command::new(&javac)
            .args(["--release", "21", "-nowarn", "-encoding", "UTF-8", "-cp", &cp, "-d"])
            .arg(&classes)
            .args(&sources)
            .output()
            .with_context(|| format!("cannot run {}", javac.display()))?;
        if !out.status.success() {
            bail!("the bench mod does not compile against {}:\n{}", self.game, String::from_utf8_lossy(&out.stderr));
        }
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar)?);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("META-INF/MANIFEST.MF", opts)?;
        zip.write_all(b"Manifest-Version: 1.0\r\nFabric-Mapping-Namespace: official\r\n\r\n")?;
        add_tree(&mut zip, &classes, &classes, opts)?;
        add_tree(&mut zip, &build.join("resources"), &build.join("resources"), opts)?;
        zip.finish()?;
        std::fs::write(stamp_file, stamp)?;
        Ok(())
    }

    /// Cached until the game, the mods or the bench mod change; otherwise this starts the server
    /// once.
    pub fn game_data(&self, log: &mut dyn FnMut(&str)) -> Result<String> {
        let stamp = std::fs::read_to_string(self.dir.join(".build").join("stamp")).unwrap_or_default();
        let key = format!("{}\n{}\n{:?}", self.game, stamp, self.mods);
        let (cache, key_file) = (self.dir.join("game.json"), self.dir.join("game.key"));
        if std::fs::read_to_string(&key_file).ok().as_deref() == Some(key.as_str())
            && let Ok(text) = std::fs::read_to_string(&cache)
        {
            return Ok(text);
        }
        log("dumping the game data");
        let mut server = crate::Server::launch(self, log)?;
        let data = server.call("registry", Value::Null);
        server.stop();
        let text = serde_json::to_string(&data?)?;
        std::fs::write(&cache, &text)?;
        std::fs::write(&key_file, key)?;
        Ok(text)
    }
}

/// Made if it is not there.
fn folder(home: &Path, profile: &Profile) -> Result<PathBuf> {
    // The name becomes a folder whose mods and world are deleted, so it must not lead elsewhere.
    if profile.name.is_empty() || !profile.name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) {
        bail!("`{}` is no profile name: use letters, digits, `_` and `-`", profile.name);
    }
    let dir = rdk_core::standard::instance(home, &profile.name);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Only for a user who said so: the agreement is theirs to give.
pub fn accept_eula(home: &Path, profile: &Profile) -> Result<()> {
    agree(&folder(home, profile)?)
}

fn agree(dir: &Path) -> Result<()> {
    Ok(std::fs::write(dir.join("eula.txt"), "eula=true\n")?)
}

fn agreed(dir: &Path) -> bool {
    let text = std::fs::read_to_string(dir.join("eula.txt")).unwrap_or_default();
    text.lines().any(|l| l.trim().eq_ignore_ascii_case("eula=true"))
}

/// Refuses a mirrored server that shares a folder with the instance, whose mods and world are
/// deleted. The mirrored server is only ever read.
fn apart(live: &Path, dir: &Path) -> Result<()> {
    let live = live.canonicalize().with_context(|| format!("there is no server folder {}", live.display()))?;
    for part in ["", "mods", "world", "libraries", "versions", "logs", ".build"] {
        let Ok(ours) = dir.join(part).canonicalize() else { continue };
        if ours.starts_with(&live) || live.starts_with(&ours) {
            bail!(
                "{} and the mirrored server {} share a folder; RDK would write to it",
                ours.display(),
                live.display()
            );
        }
    }
    Ok(())
}

fn add_tree(
    zip: &mut zip::ZipWriter<std::fs::File>,
    root: &Path,
    dir: &Path,
    opts: zip::write::SimpleFileOptions,
) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            add_tree(zip, root, &p, opts)?;
        } else {
            let name = p.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            zip.start_file(name, opts)?;
            zip.write_all(&std::fs::read(&p)?)?;
        }
    }
    Ok(())
}

fn java(profile: &Profile) -> PathBuf {
    if let Some(j) = &profile.java {
        return expand(j);
    }
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let p = PathBuf::from(home).join("bin").join(if cfg!(windows) { "java.exe" } else { "java" });
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("java")
}

fn sibling(java: &Path, tool: &str) -> PathBuf {
    match java.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.join(if cfg!(windows) { format!("{tool}.exe") } else { tool.to_string() }),
        None => PathBuf::from(tool),
    }
}

fn jars_in(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            jars_in(&p, out);
        } else if p.extension().is_some_and(|x| x == "jar") {
            out.push(p);
        }
    }
}

fn copy_if_changed(from: &Path, to: &Path) -> Result<bool> {
    let src = std::fs::metadata(from)?;
    if let Ok(dst) = std::fs::metadata(to)
        && dst.len() == src.len()
        && dst.modified()? >= src.modified()?
    {
        return Ok(false);
    }
    std::fs::create_dir_all(to.parent().unwrap())?;
    std::fs::copy(from, to)?;
    Ok(true)
}

fn copy_tree(from: &Path, to: &Path) -> Result<usize> {
    let mut n = 0;
    for e in std::fs::read_dir(from).with_context(|| format!("cannot read {}", from.display()))? {
        let p = e?.path();
        let dest = to.join(p.file_name().unwrap());
        if p.is_dir() {
            n += copy_tree(&p, &dest)?;
        } else if copy_if_changed(&p, &dest)? {
            n += 1;
        }
    }
    Ok(n)
}

fn mirror(src: &Path, dir: &Path, log: &mut dyn FnMut(&str)) -> Result<()> {
    if !src.join("fabric-server-launch.jar").exists() {
        bail!("{} is not a Fabric server folder: it has no fabric-server-launch.jar", src.display());
    }
    let mut n = 0;
    for f in ["fabric-server-launch.jar", "fabric-server-launcher.properties"] {
        if src.join(f).exists() && copy_if_changed(&src.join(f), &dir.join(f))? {
            n += 1;
        }
    }
    n += copy_tree(&src.join("libraries"), &dir.join("libraries"))?;
    n += copy_tree(&src.join("versions"), &dir.join("versions"))?;
    if n > 0 {
        log(&format!("copied {n} game files from {}", src.display()));
    }
    Ok(())
}

fn download(profile: &Profile, dir: &Path, java: &Path, log: &mut dyn FnMut(&str)) -> Result<()> {
    let (mc, loader) = (profile.minecraft.as_deref().unwrap(), profile.loader.as_deref().unwrap());
    let launcher = dir.join("fabric-server-launch.jar");
    if !launcher.exists() {
        let installers: Value =
            crate::web().get("https://meta.fabricmc.net/v2/versions/installer").call()?.body_mut().read_json()?;
        let installer = installers
            .as_array()
            .and_then(|a| a.iter().find(|i| i["stable"].as_bool() == Some(true)))
            .and_then(|i| i["version"].as_str())
            .ok_or_else(|| anyhow!("no stable Fabric installer listed"))?;
        let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{loader}/{installer}/server/jar");
        log(&format!("downloading {url}"));
        let bytes = crate::web().get(&url).call()?.body_mut().with_config().limit(64 << 20).read_to_vec()?;
        std::fs::write(&launcher, bytes)?;
    }
    if !dir.join("versions").join(mc).exists() {
        // The launcher fetches the game and libraries, then stops where the EULA is not agreed to.
        log("downloading the game and its libraries");
        let _ = std::fs::remove_file(dir.join("eula.txt"));
        let out = Command::new(java).current_dir(dir).args(["-jar", "fabric-server-launch.jar", "nogui"]).output();
        agree(dir)?;
        let out = out.with_context(|| format!("cannot run {}: is a JDK installed?", java.display()))?;
        if !dir.join("versions").join(mc).exists() {
            bail!("the Fabric launcher did not fetch the game:\n{}", String::from_utf8_lossy(&out.stdout));
        }
    }
    Ok(())
}

fn game_version(dir: &Path) -> Result<String> {
    let mut versions: Vec<String> = std::fs::read_dir(dir.join("versions"))
        .context("the server folder has no versions folder")?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    versions.sort_by_cached_key(|v| version_key(v));
    versions.pop().ok_or_else(|| anyhow!("the server folder has no game version"))
}

/// Sorts `26.10` after `26.4.1`, and a release after its snapshots, pre-releases and candidates.
fn version_key(version: &str) -> (Vec<u32>, usize, Vec<u32>) {
    let numbers = |s: &str| s.split(['.', '-']).filter_map(|n| n.parse().ok()).collect();
    let (release, early) = version.split_once('-').unwrap_or((version, ""));
    let stage = ["snapshot", "pre", "rc", ""].iter().position(|s| early.starts_with(s)).unwrap_or(0);
    (numbers(release), stage, numbers(early))
}

struct ModJar {
    path: PathBuf,
    id: String,
    provides: BTreeSet<String>,
    depends: Vec<String>,
}

fn read_mod_json(bytes: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str(&text).ok().or_else(|| serde_json::from_str(&text.replace(['\n', '\r', '\t'], " ")).ok())
}

fn read_jar(path: &Path) -> Result<Option<ModJar>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let Some(json) = entry(&mut zip, "fabric.mod.json").and_then(|b| read_mod_json(&b)) else { return Ok(None) };
    let mut provides: BTreeSet<String> = json["provides"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let nested: Vec<String> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().and_then(|f| f.name().ok().map(|n| n.to_string())))
        .filter(|n| n.starts_with("META-INF/jars/") && n.ends_with(".jar"))
        .collect();
    for n in nested {
        let Some(bytes) = entry(&mut zip, &n) else { continue };
        let Ok(mut inner) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { continue };
        if let Some(j) = entry(&mut inner, "fabric.mod.json").and_then(|b| read_mod_json(&b)) {
            provides.extend(j["id"].as_str().map(String::from));
            if let Some(a) = j["provides"].as_array() {
                provides.extend(a.iter().filter_map(|v| v.as_str().map(String::from)));
            }
        }
    }
    let id = json["id"].as_str().unwrap_or_default().to_string();
    provides.insert(id.clone());
    let depends = json["depends"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    Ok(Some(ModJar { path: path.to_path_buf(), id, provides, depends }))
}

fn entry<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut out = Vec::new();
    f.read_to_end(&mut out).ok()?;
    Some(out)
}

/// An excluded mod stays if a kept one needs it.
fn select_mods(profile: &Profile, dir: &Path, log: &mut dyn FnMut(&str)) -> Result<BTreeMap<String, String>> {
    let mut all = Vec::new();
    if let Some(src) = profile.mirror_dir() {
        for e in std::fs::read_dir(src.join("mods")).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "jar")
                && let Some(m) = read_jar(&e.path())?
            {
                all.push(m);
            }
        }
    }
    let cache = dir.join(".mods");
    for m in &profile.mods {
        let path = match m {
            ModSource::Path { path } => expand(path),
            ModSource::Url { url, sha1 } => fetch(url, sha1.as_deref(), &cache, log)?,
        };
        all.push(read_jar(&path)?.ok_or_else(|| anyhow!("{} is not a Fabric mod", path.display()))?);
    }
    let mut keep: Vec<bool> = all.iter().map(|m| !profile.exclude.contains(&m.id)).collect();
    loop {
        let provided: BTreeSet<&str> = all
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .flat_map(|(m, _)| m.provides.iter().map(String::as_str))
            .collect();
        let missing: BTreeSet<String> = all
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .flat_map(|(m, _)| m.depends.iter())
            .filter(|d| !BUILT_IN.contains(&d.as_str()) && !provided.contains(d.as_str()))
            .cloned()
            .collect();
        let mut added = false;
        for d in &missing {
            if let Some(i) = (0..all.len()).find(|&i| !keep[i] && all[i].provides.contains(d)) {
                log(&format!("keeping {} because another mod needs {d}", all[i].id));
                keep[i] = true;
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    let mods_dir = dir.join("mods");
    let _ = std::fs::remove_dir_all(&mods_dir);
    std::fs::create_dir_all(&mods_dir)?;
    let mut out = BTreeMap::new();
    for (m, k) in all.iter().zip(&keep) {
        if *k {
            let mut name = m.path.file_name().unwrap().to_string_lossy().into_owned();
            if mods_dir.join(&name).exists() {
                name = format!("{}-{name}", m.id);
            }
            std::fs::copy(&m.path, mods_dir.join(&name))?;
            out.insert(m.id.clone(), name);
        }
    }
    Ok(out)
}

fn fetch(url: &str, sha1: Option<&str>, cache: &Path, log: &mut dyn FnMut(&str)) -> Result<PathBuf> {
    let digest = |bytes: &[u8]| sha1_smol::Sha1::from(bytes).digest().to_string();
    let wrong = |bytes: &[u8]| sha1.is_some_and(|want| digest(bytes) != want.to_lowercase());
    let path = cached(url, cache);
    if !std::fs::read(&path).is_ok_and(|b| !wrong(&b)) {
        log(&format!("downloading {url}"));
        let bytes = crate::web().get(url).call()?.body_mut().with_config().limit(256 << 20).read_to_vec()?;
        if wrong(&bytes) {
            bail!("{url} has sha1 {}, not {}", digest(&bytes), sha1.unwrap_or_default());
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, bytes)?;
    }
    Ok(path)
}

/// Two addresses may end in the same file name.
fn cached(url: &str, cache: &Path) -> PathBuf {
    cache.join(sha1_smol::Sha1::from(url).digest().to_string()).join(url.rsplit('/').next().unwrap_or("mod.jar"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, mirror: &Path) -> Profile {
        let text = format!("mirror = {:?}", mirror.to_str().unwrap());
        Profile { name: name.into(), ..toml::from_str(&text).unwrap() }
    }

    #[test]
    fn versions_sort_by_number() {
        let mut v =
            ["26.4.1", "26.10", "1.21.4", "26.4", "26.4-rc-1", "26.4-snapshot-12", "26.4-snapshot-3", "26.4-pre-2"];
        v.sort_by_cached_key(|v| version_key(v));
        let want =
            ["1.21.4", "26.4-snapshot-3", "26.4-snapshot-12", "26.4-pre-2", "26.4-rc-1", "26.4", "26.4.1", "26.10"];
        assert_eq!(v, want);
    }

    #[test]
    fn a_cached_mod_is_used_only_with_the_right_sha1() {
        let cache = std::env::temp_dir().join(format!("rdk-fetch-{}", std::process::id()));
        // Nothing listens on port 9.
        let (url, other) = ("http://127.0.0.1:9/a/mod.jar", "http://127.0.0.1:9/b/mod.jar");
        let path = cached(url, &cache);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "abc").unwrap();
        let get = |url: &str, sha1: Option<&str>| fetch(url, sha1, &cache, &mut |_| {}).ok();
        assert_eq!(get(url, None), Some(path.clone()));
        assert_eq!(get(url, Some("A9993E364706816ABA3E25717850C26C9CD0D89D")), Some(path));
        assert_eq!(get(url, Some("da39a3ee5e6b4b0d3255bfef95601890afd80709")), None);
        assert_eq!(get(other, None), None);
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn the_game_is_not_fetched_before_the_eula_is_agreed_to() {
        let home = std::env::temp_dir().join(format!("rdk-eula-{}", std::process::id()));
        // It then fails for want of a Fabric server in the folder.
        let (new, live) = (home.join("new"), home.join("live"));
        for (dir, text) in [(&new, "eula=false\n"), (&live, "#By changing...\neula=true\n")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("eula.txt"), text).unwrap();
        }
        let refusal = |p: &Profile| Instance::prepare(&home, p, &mut |_| {}).err().expect("refused").to_string();
        let ours = home.join(".rdk/instances/p");
        let e = refusal(&profile("p", &new));
        assert!(e.contains(EULA) && e.contains("--profile p setup --accept-eula") && !agreed(&ours), "{e}");
        accept_eula(&home, &profile("p", &new)).unwrap();
        assert!(refusal(&profile("p", &new)).contains("no fabric-server-launch.jar"));
        assert!(refusal(&profile("q", &live)).contains("no fabric-server-launch.jar"), "its owner agreed");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_mirrored_server_is_never_the_instance() {
        let home = std::env::temp_dir().join(format!("rdk-apart-{}", std::process::id()));
        let inst = home.join(".rdk/instances/p");
        for live in [home.clone(), inst.clone(), inst.join("mods")] {
            std::fs::create_dir_all(live.join("mods")).unwrap();
            std::fs::write(live.join("mods/keep.jar"), "x").unwrap();
            let e = Instance::prepare(&home, &profile("p", &live), &mut |_| {}).err().expect("refused").to_string();
            assert!(e.contains("share a folder"), "{e}");
            assert!(live.join("mods/keep.jar").exists(), "nothing was deleted in {}", live.display());
        }
        #[cfg(unix)]
        {
            let live = home.join("live");
            std::fs::create_dir_all(live.join("mods")).unwrap();
            std::fs::create_dir_all(home.join(".rdk/instances/q")).unwrap();
            std::os::unix::fs::symlink(live.join("mods"), home.join(".rdk/instances/q/mods")).unwrap();
            let e = Instance::prepare(&home, &profile("q", &live), &mut |_| {}).err().expect("refused").to_string();
            assert!(e.contains("share a folder"), "{e}");
        }
        for name in ["../p", "", "a/b"] {
            let e = Instance::prepare(&home, &profile(name, &home), &mut |_| {}).err().expect("refused").to_string();
            assert!(e.contains("no profile name"), "{e}");
        }
        std::fs::remove_dir_all(&home).ok();
    }
}

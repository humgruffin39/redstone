use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Which game a real server runs: its version, loader and mods, and how the bench world is set up.
///
/// A profile either mirrors an existing Fabric server folder, taking its game, loader and mods, or
/// names a game and loader version to download.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(skip)]
    pub name: String,
    /// A Fabric server folder whose game, loader and mods to copy.
    pub mirror: Option<String>,
    /// The game version to download when not mirroring.
    pub minecraft: Option<String>,
    /// The Fabric loader version to download when not mirroring.
    pub loader: Option<String>,
    /// Mod ids of the mirrored server to leave out. Mods a kept mod depends on stay.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// More mods: `{ path = "..." }` or `{ url = "...", sha1 = "..." }`.
    #[serde(default)]
    pub mods: Vec<ModSource>,
    /// Commands run once the server is up, such as game rules.
    #[serde(default)]
    pub setup: Vec<String>,
    /// `server.properties` entries that replace the bench defaults.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    #[serde(default)]
    pub jvm: Vec<String>,
    /// The folder of designs `blueprint` finds things in; `RDK_LIBRARY` comes before it.
    pub library: Option<String>,
    /// The `java` to run; `JAVA_HOME` or the one on the path by default.
    pub java: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ModSource {
    Path { path: String },
    Url { url: String, sha1: Option<String> },
}

impl Profile {
    pub fn load(home: &Path, name: &str) -> Result<Profile> {
        let path = home.join("profiles").join(format!("{name}.toml"));
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("no profile `{name}` (looked for {})", path.display()))?;
        let mut p: Profile = toml::from_str(&text).with_context(|| format!("bad profile {}", path.display()))?;
        p.name = name.to_string();
        if p.mirror.is_none() && (p.minecraft.is_none() || p.loader.is_none()) {
            bail!("profile `{name}` needs either `mirror` or both `minecraft` and `loader`");
        }
        Ok(p)
    }

    /// Every profile in the home's `profiles` folder.
    pub fn list(home: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(home.join("profiles"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        out.sort();
        out
    }

    pub fn mirror_dir(&self) -> Option<PathBuf> {
        self.mirror.as_deref().map(expand)
    }
}

/// Expands a leading `~` to the home folder.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~") {
        Some(rest) => {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default();
            PathBuf::from(home).join(rest.trim_start_matches(['/', '\\']))
        }
        None => PathBuf::from(path),
    }
}

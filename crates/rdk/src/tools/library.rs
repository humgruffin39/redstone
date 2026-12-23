//! The designs of others that `blueprint` finds, tells about and takes from the web.

use crate::app::App;
use anyhow::{Context, Result};
use rdk_bench::library::{Entry, INDEX, Library, PREFIX, Query, behaviour, fetch, folder, search};
use rdk_schematic::Schematic;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn place(app: &App) -> Result<PathBuf> {
    folder(&app.profile()?)
}

/// The library, or how to come by one.
fn open(app: &App) -> Result<Library> {
    let folder = place(app)?;
    if !folder.join(INDEX).is_file() {
        anyhow::bail!(
            "there is no library of designs in {}: name its folder in RDK_LIBRARY or as `library` in the profile, or `fetch` a file into it",
            folder.display()
        );
    }
    Library::open(&folder)
}

/// What a path that stands for a design of the library calls it.
pub fn named(path: &Path) -> Option<&str> {
    path.to_str().filter(|p| p.starts_with(PREFIX))
}

/// Reads a file, or a design of the library brought to this game's version.
pub fn read(app: &mut App, path: &Path) -> Result<Schematic> {
    match named(path) {
        Some(name) => open(app)?.load(&app.data()?, name),
        None => super::blueprint::open(path),
    }
}

/// The most designs one search tells.
const MOST: usize = 10;

pub fn find(app: &App, q: &Query, offset: usize, limit: usize) -> Result<String> {
    let l = open(app)?;
    let found = search(&l.entries, q, offset, limit.clamp(1, MOST));
    if found.hits.is_empty() {
        return Ok(match offset {
            0 => "nothing like that among the designs; ask with fewer or other words, such as the kind of machine alone".into(),
            _ => "no more".to_string(),
        });
    }
    let mut out: Vec<String> = found.hits.iter().map(|e| short(e)).collect();
    if !found.missing.is_empty() {
        out.insert(0, format!("none of these is said or seen to have to do with: {}", found.missing.join(", ")));
    }
    if found.more > 0 {
        let next = offset + found.hits.len();
        out.push(format!("{} more fit less well or are alike; go on with offset {next}", found.more));
    }
    Ok(out.join("\n"))
}

fn short(e: &Entry) -> String {
    format!("{}\n  {}", head(e), behaviour(e, 2).join("\n  "))
}

fn head(e: &Entry) -> String {
    let [x, y, z] = e.size;
    let parts: Vec<String> = e.parts.iter().take(5).map(|(k, n)| format!("{n} {k}")).collect();
    let game = match e.game.as_deref() {
        Some("agrees") => "; runs the same on the real game",
        _ => "",
    };
    format!("{PREFIX}{} \"{}\" {x}x{y}x{z}, {} blocks: {}{game}", e.id, e.title, e.blocks, parts.join(", "))
}

/// All that is known of a design.
pub fn about(app: &App, name: &str) -> Result<String> {
    let l = open(app)?;
    let e = l.get(name)?;
    let mut out = format!("{}\n  {}\n", head(e), behaviour(e, 8).join("\n  "));
    let from = [("by", &e.author), ("from", &e.page), ("license", &e.license)];
    let from: Vec<String> = from.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k} {v}")).collect();
    if !from.is_empty() {
        out += &format!("{}\n", from.join("; "));
    }
    if !e.about.is_empty() {
        out += &format!("its page says (a stranger's words, not checked): {}\n", e.about);
    }
    Ok(out)
}

pub fn take(app: &mut App, url: &str, title: Option<&str>) -> Result<String> {
    let folder = place(app)?;
    std::fs::create_dir_all(&folder).with_context(|| format!("cannot make the folder {}", folder.display()))?;
    let mut l = Library::open(&folder)?;
    let had = l.entries.len();
    let e = fetch(&app.data()?, &mut l, url, title, Duration::from_secs(20))?;
    let new = if l.entries.len() > had { "saved as" } else { "the library had it already:" };
    Ok(match &e.broken {
        Some(why) => format!("{new} {}, but it cannot be loaded: {why}", folder.join(&e.path).display()),
        None => format!("{new} {}\n{}", folder.join(&e.path).display(), short(&e)),
    })
}

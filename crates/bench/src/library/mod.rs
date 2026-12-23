//! A folder of schematics made by others, to look at before designing: what each is, what it was
//! seen to do in the simulator, and a search that puts first what works and is of use.
//!
//! The index `library.jsonl` in the folder holds a line for each file. What it says about a file
//! that is not measured (titles, authors, descriptions) was written by strangers.

mod fetch;
mod probe;
mod search;
mod words;

pub use fetch::fetch;
pub use probe::probe;
pub use search::{Found, Query, behaviour, search};


use anyhow::{Context, Result, bail};
use rdk_core::data::GameData;
use rdk_core::{Axis, Pos, Volume};
use rdk_schematic::Schematic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The index's file name.
pub const INDEX: &str = "library.jsonl";
/// What the names of a library's designs begin with where a path is asked for.
pub const PREFIX: &str = "lib:";

/// One design.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// The first 8 digits of the file's SHA-1.
    pub id: String,
    /// From the library's folder, with `/`.
    pub path: String,
    pub title: String,
    pub author: String,
    /// Where it comes from.
    pub page: String,
    pub license: String,
    pub category: String,
    pub about: String,
    pub size: [i32; 3],
    pub blocks: usize,
    /// The blocks that make up the machine, the most frequent first.
    pub parts: Vec<(String, usize)>,
    pub entities: BTreeMap<String, usize>,
    pub data_version: i32,
    /// Why it cannot be loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    /// Why it was not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_run: Option<String>,
    /// What came of comparing it with the real game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
}

/// What a design was seen to do.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// Whether it comes to rest by itself.
    pub rests: bool,
    /// After how many ticks it repeats, when it does not rest.
    pub period: Option<u32>,
    pub inputs: Vec<Input>,
    /// How many levers, buttons and pressure plates there are; only some are tried.
    pub all_inputs: usize,
    pub fed: Option<Flow>,
    pub grown: Option<Flow>,
    /// Parts that broke off before anything was used.
    pub lost: Vec<(String, usize)>,
    /// What the simulator met and does not copy.
    pub uncertain: Vec<String>,
    /// Whether there was no time to try everything.
    pub cut: bool,
}

/// What using one input did.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub at: Pos,
    pub block: String,
    pub opens: Option<Opening>,
    /// The kinds of block that did something, and how many of each.
    pub moves: Vec<(String, usize)>,
    /// How many items came into containers.
    pub items: u32,
    /// Ticks from the first change to the last.
    pub ticks: u32,
    pub goes_on: bool,
    pub period: Option<u32>,
    /// Whether blocks went far away.
    pub travels: bool,
    /// Whether everything is as before in the end, a lever turned back.
    pub returns: bool,
    /// Whether it is only after a second press.
    pub toggles: bool,
    pub lost: Vec<(String, usize)>,
}

/// A way through that an input opens, or shuts where it stood open.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opening {
    /// Its lowest corner.
    pub at: Pos,
    pub width: u32,
    /// Upwards, or south where it is in a floor.
    pub height: u32,
    /// The way one goes through.
    pub axis: Axis,
    pub shuts: bool,
    /// Whether it is as before once the input is let go.
    pub back: bool,
}

impl Opening {
    pub fn cells(&self) -> u32 {
        self.width * self.height
    }

    fn places(&self) -> impl Iterator<Item = Pos> + '_ {
        (0..self.width as i32).flat_map(move |w| (0..self.height as i32).map(move |h| (w, h))).map(|(w, h)| {
            let p = self.at;
            match self.axis {
                Axis::X => Pos::new(p.x, p.y + h, p.z + w),
                Axis::Y => Pos::new(p.x + w, p.y, p.z + h),
                Axis::Z => Pos::new(p.x + w, p.y + h, p.z),
            }
        })
    }
}

/// Items that came to a container.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Flow {
    /// The container they were put into.
    pub from: Option<Pos>,
    pub to: Pos,
    pub item: String,
    pub count: u32,
    /// An item put in with them that went elsewhere.
    #[serde(default)]
    pub parted: Option<String>,
}

/// What is known of a file from where it was found.
#[derive(Clone, Debug, Default)]
pub struct Origin {
    pub title: String,
    pub author: String,
    pub page: String,
    pub license: String,
    pub category: String,
    pub about: String,
    pub game: Option<String>,
}

/// The library's folder: `RDK_LIBRARY`, else the one the profile names, else one beside the instances.
pub fn folder(profile: &str) -> Result<PathBuf> {
    if let Some(f) = std::env::var("RDK_LIBRARY").ok().filter(|f| !f.is_empty()) {
        return Ok(rdk_real::expand(&f));
    }
    let home = rdk_real::home();
    let named = rdk_real::Profile::load(&home, profile)?.library;
    Ok(named.map_or_else(|| home.join(".rdk").join("library"), |f| rdk_real::expand(&f)))
}

/// Whether a block is part of a machine rather than of the house around it.
pub fn is_part(name: &str) -> bool {
    const PARTS: &[&str] = &[
        "repeater", "comparator", "observer", "hopper", "dropper", "dispenser", "crafter", "lever", "slime_block",
        "honey_block", "note_block", "target", "tripwire", "tripwire_hook", "daylight_detector", "lectern", "tnt",
        "brewing_stand", "furnace", "smoker", "blast_furnace", "composter", "cauldron", "spawner", "bell",
        "bubble_column", "jukebox", "command_block", "chain_command_block", "repeating_command_block", "beehive",
        "bee_nest", "lightning_rod", "iron_door", "iron_trapdoor",
    ];
    PARTS.contains(&name)
        || name.starts_with("redstone_") && name != "redstone_ore"
        || ["piston", "_button", "_pressure_plate", "rail", "copper_bulb"].iter().any(|e| name.ends_with(e))
        || name.contains("sculk_s")
}

/// The library's folder.
pub struct Library {
    pub folder: PathBuf,
    pub entries: Vec<Entry>,
}

impl Library {
    /// Reads the index of a folder; a folder without one is an empty library.
    pub fn open(folder: &Path) -> Result<Library> {
        let path = folder.join(INDEX);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        let mut entries = Vec::new();
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            entries.push(serde_json::from_str(line).with_context(|| format!("{} line {}", path.display(), i + 1))?);
        }
        Ok(Library { folder: folder.to_path_buf(), entries })
    }

    /// The design with this name, with or without `lib:`.
    pub fn get(&self, name: &str) -> Result<&Entry> {
        let id = name.strip_prefix(PREFIX).unwrap_or(name);
        self.entries.iter().find(|e| e.id == id).with_context(|| format!("the library has no design `{name}`"))
    }

    pub fn file(&self, e: &Entry) -> Result<PathBuf> {
        let path = Path::new(&e.path);
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            bail!("the library's index names `{}`, which is outside its folder", e.path);
        }
        Ok(self.folder.join(path))
    }

    /// Reads a design as this game loads it.
    pub fn load(&self, data: &Arc<GameData>, name: &str) -> Result<Schematic> {
        read(data, &self.file(self.get(name)?)?)
    }

    /// Writes an entry into the index, in place of nothing: the file must be new to it.
    pub fn add(&mut self, e: Entry) -> Result<()> {
        let path = self.folder.join(INDEX);
        let mut f = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("cannot write {}", path.display()))?;
        f.write_all(format!("{}\n", serde_json::to_string(&e)?).as_bytes())?;
        self.entries.push(e);
        Ok(())
    }
}

/// Reads a schematic of any version as this game loads it.
pub fn read(data: &Arc<GameData>, path: &Path) -> Result<Schematic> {
    let mut s = rdk_schematic::read(path)?;
    probe::settled(data, &mut s)?;
    Ok(s)
}

/// Looks at a file and runs it for up to `most`.
pub fn entry(data: &Arc<GameData>, folder: &Path, path: &str, id: &str, from: Origin, most: Duration) -> Entry {
    let mut e = Entry {
        id: id.to_string(),
        path: path.to_string(),
        title: line(&from.title, 100),
        author: line(&from.author, 40),
        page: line(&from.page, 300),
        license: line(&from.license, 60),
        category: line(&from.category, 60),
        about: line(&from.about, 500),
        game: from.game,
        ..Entry::default()
    };
    // Files of strangers may hold what the reader or the simulator never met.
    let looked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        let raw = rdk_schematic::read(&folder.join(path))?;
        e.data_version = raw.data_version;
        if e.title.is_empty() {
            e.title = line(&raw.name, 100);
        }
        describe(&mut e, &raw.volume);
        let mut s = raw;
        probe::settled(data, &mut s)?;
        probe::unknown(data, &s.volume)?;
        describe(&mut e, &s.volume);
        match probe::probe(data, &s.volume, most) {
            Ok(Ok(run)) => e.run = Some(run),
            Ok(Err(why)) => e.not_run = Some(why),
            Err(why) => e.not_run = Some(line(&format!("{why:#}"), 200)),
        }
        Ok(())
    }));
    match looked {
        Ok(Ok(())) => {}
        Ok(Err(why)) => e.broken = Some(line(&format!("{why:#}"), 200)),
        Err(_) => e.not_run = Some("the simulator gave up on it".into()),
    }
    e
}

fn describe(e: &mut Entry, v: &Volume) {
    let size = v.area.size();
    e.size = [size.x, size.y, size.z];
    e.blocks = v.count_solid();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for (b, n) in v.counts().into_iter().filter(|(b, _)| is_part(b.short_name())) {
        *kinds.entry(b.short_name().to_string()).or_default() += n;
    }
    e.parts = kinds.into_iter().collect();
    e.parts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    e.entities = BTreeMap::new();
    v.entities.iter().for_each(|x| *e.entities.entry(crate::short(&x.id)).or_default() += 1);
}

/// A stranger's text on one line, without what could pass for more than text.
fn line(text: &str, most: usize) -> String {
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let text = words.join(" ").replace('`', "'");
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// The id of a file with these contents.
pub fn id_of(bytes: &[u8]) -> String {
    sha1_smol::Sha1::from(bytes).digest().to_string()[..8].to_string()
}

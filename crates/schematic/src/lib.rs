//! Schematic files: Litematica `.litematic`, Sponge `.schem` (WorldEdit; versions 2 and 3) and the
//! game's structure `.nbt`; the numeric `.schematic` of before 1.13 can only be read. Reading gives
//! a [`Volume`] whose lowest corner is at `0 0 0`.
//!
//! Reading keeps the names the file was saved with. Files from older game versions may name blocks
//! the current game no longer has; [`upgrade`] converts them as the game's data fixers do.

pub mod compare;
pub mod image;
mod legacy;
mod litematic;
pub mod materials;
mod sponge;
mod structure;
mod upgrade;
pub mod view;

use anyhow::{Context, Result, bail};
use rdk_core::nbt::{self, Nbt};
use rdk_core::{Area, BlockState, Entity, Pos, Volume};
use std::collections::HashMap;
use std::path::Path;

pub use upgrade::{Upgraded, name_block_entities, upgrade};

/// The file formats this crate reads and writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Litematic,
    Sponge,
    Structure,
    /// `.schematic`, with numeric block ids. It cannot be written.
    Legacy,
}

impl Format {
    /// The format a file name's extension names.
    pub fn from_path(path: &Path) -> Option<Format> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "litematic" => Some(Format::Litematic),
            "schem" => Some(Format::Sponge),
            "nbt" => Some(Format::Structure),
            "schematic" => Some(Format::Legacy),
            _ => None,
        }
    }

    /// The extension its files have.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Litematic => "litematic",
            Format::Sponge => "schem",
            Format::Structure => "nbt",
            Format::Legacy => "schematic",
        }
    }
}

/// A schematic: its blocks, and what the file says about itself.
#[derive(Clone, Debug)]
pub struct Schematic {
    pub volume: Volume,
    pub name: String,
    pub author: String,
    /// The game data version the file was saved by; 0 when it does not say.
    pub data_version: i32,
}

/// Reads a schematic file, choosing the format from the contents, else from the extension.
pub fn read(path: &Path) -> Result<Schematic> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    if bytes.starts_with(b"PK\x03\x04") {
        bail!("{} is a zip archive, as a saved world is, not a schematic; save the build as one first", path.display());
    }
    let root = nbt::read(&bytes).with_context(|| format!("{} is not an NBT file", path.display()))?;
    // Files are often renamed, and `.schematic` is also what early Sponge files and some mods call theirs.
    let format = detect(&root).or_else(|| Format::from_path(path).filter(|f| *f != Format::Legacy));
    let mut s = match format {
        Some(Format::Litematic) => litematic::read(&root),
        Some(Format::Sponge) => sponge::read(&root),
        Some(Format::Structure) => structure::read(&root),
        Some(Format::Legacy) => legacy::read(&root),
        None => bail!("{} is not a schematic format RDK knows", path.display()),
    }
    .with_context(|| format!("cannot read {}", path.display()))?;
    if s.name.is_empty() {
        s.name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(s)
}

/// The most blocks, air too, a file may span. A damaged one would ask for more memory than there is.
const MOST_BLOCKS: usize = 200_000_000;

/// Refuses a span no build comes near, before memory is taken for it.
pub(crate) fn fits(area: Area) -> Result<()> {
    let sides = [(area.min.x, area.max.x), (area.min.y, area.max.y), (area.min.z, area.max.z)];
    let all = sides.iter().try_fold(1usize, |n, (a, b)| {
        n.checked_mul(usize::try_from(i64::from(*b) - i64::from(*a) + 1).ok()?).filter(|n| *n <= MOST_BLOCKS)
    });
    if all.is_none() {
        bail!("it spans more than {MOST_BLOCKS} blocks");
    }
    Ok(())
}

/// The format of a file's contents, whatever its name says.
pub fn format_of(bytes: &[u8]) -> Option<Format> {
    detect(&nbt::read(bytes).ok()?)
}

fn detect(root: &Nbt) -> Option<Format> {
    if nbt::path(root, &["Regions"]).is_some() {
        Some(Format::Litematic)
    } else if nbt::path(root, &["Schematic"]).is_some() || nbt::path(root, &["Palette"]).is_some() {
        Some(Format::Sponge)
    } else if nbt::path(root, &["palette"]).is_some() || nbt::path(root, &["palettes"]).is_some() {
        Some(Format::Structure)
    } else if nbt::path(root, &["Blocks"]).is_some() && nbt::path(root, &["Data"]).is_some() {
        Some(Format::Legacy)
    } else {
        None
    }
}

/// Writes a schematic in the format the path's extension names.
pub fn write(path: &Path, s: &Schematic) -> Result<()> {
    let root = match Format::from_path(path) {
        Some(Format::Litematic) => litematic::write(s),
        Some(Format::Sponge) => sponge::write(s),
        Some(Format::Structure) => structure::write(s),
        Some(Format::Legacy) | None => bail!("{}: use .litematic, .schem or .nbt", path.display()),
    };
    // Written beside it first, so that a write that breaks off spoils no file that was there.
    let bytes = nbt::write_gzip(&root)?;
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut part = path.clone().into_os_string();
    part.push(format!(".{}.part", std::process::id()));
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &path)).with_context(|| {
        _ = std::fs::remove_file(&part);
        format!("cannot write {}", path.display())
    })
}

/// The schematic as a structure file's NBT, the form the game's data fixers upgrade.
pub fn to_structure(s: &Schematic) -> Nbt {
    structure::write(s)
}

/// A schematic from a structure file's NBT.
pub fn from_structure(root: &Nbt) -> Result<Schematic> {
    structure::read(root)
}

// Small readers over loosely typed NBT: files disagree on number widths.

pub(crate) fn get<'a>(v: &'a Nbt, key: &str) -> Option<&'a Nbt> {
    match v {
        Nbt::Compound(m) => m.get(key),
        _ => None,
    }
}

pub(crate) fn int(v: Option<&Nbt>) -> Option<i64> {
    match v? {
        Nbt::Byte(n) => Some(*n as i64),
        Nbt::Short(n) => Some(*n as i64),
        Nbt::Int(n) => Some(*n as i64),
        Nbt::Long(n) => Some(*n),
        _ => None,
    }
}

pub(crate) fn float(v: Option<&Nbt>) -> Option<f64> {
    match v? {
        Nbt::Float(n) => Some(*n as f64),
        Nbt::Double(n) => Some(*n),
        other => int(Some(other)).map(|n| n as f64),
    }
}

pub(crate) fn text(v: Option<&Nbt>) -> Option<&str> {
    match v? {
        Nbt::String(s) => Some(s),
        _ => None,
    }
}

pub(crate) fn list(v: Option<&Nbt>) -> &[Nbt] {
    match v {
        Some(Nbt::List(l)) => l,
        _ => &[],
    }
}

/// Three numbers from an int array, a list, or an `{x, y, z}` compound.
pub(crate) fn triple(v: Option<&Nbt>) -> Option<[i64; 3]> {
    match v? {
        Nbt::IntArray(a) if a.len() == 3 => Some([a[0] as i64, a[1] as i64, a[2] as i64]),
        Nbt::List(l) if l.len() == 3 => Some([int(Some(&l[0]))?, int(Some(&l[1]))?, int(Some(&l[2]))?]),
        c @ Nbt::Compound(_) => Some([int(get(c, "x"))?, int(get(c, "y"))?, int(get(c, "z"))?]),
        _ => None,
    }
}

pub(crate) fn compound(pairs: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<HashMap<_, _>>())
}

/// An entity's saved fields with its full id, and its place in the volume whose lowest corner is `min`.
pub(crate) fn entity_parts(e: &Entity, min: Pos) -> (String, Nbt, HashMap<String, Nbt>) {
    let id = if e.id.contains(':') { e.id.clone() } else { format!("minecraft:{}", e.id) };
    let at = [e.pos[0] - min.x as f64, e.pos[1] - min.y as f64, e.pos[2] - min.z as f64];
    let tag = match &e.nbt {
        Some(Nbt::Compound(m)) => m.clone(),
        _ => HashMap::new(),
    };
    (id, Nbt::List(at.into_iter().map(Nbt::Double).collect()), tag)
}

/// The data version from which the game writes block states as `{id, properties}` instead of
/// `{Name, Properties}` (`BlockStateFieldNamesFix`).
pub const LOWERCASE_STATE_KEYS: i32 = 5006;

/// A palette entry, `{Name, Properties}` or, from 26.3 on, `{id, properties}`. One without an id is
/// air, as in `NbtUtils.readBlockState`; some tools leave such entries in and use them nowhere.
pub(crate) fn state_from_compound(v: &Nbt) -> Result<BlockState> {
    let Some(name) = text(get(v, "Name")).or(text(get(v, "id"))) else { return Ok(BlockState::air()) };
    let mut s = BlockState::new(name);
    if let Some(Nbt::Compound(props)) = get(v, "Properties").or(get(v, "properties")) {
        for (k, val) in props {
            if let Nbt::String(val) = val {
                s = s.with(k, val);
            }
        }
    }
    Ok(s)
}

/// A palette entry with the game's keys (`lowercase` from [`LOWERCASE_STATE_KEYS`] on), or
/// Litematica's, which keeps `Name` and `Properties`.
pub(crate) fn state_to_compound(s: &BlockState, lowercase: bool) -> Nbt {
    let (name, props) = if lowercase { ("id", "properties") } else { ("Name", "Properties") };
    let mut pairs = vec![(name, Nbt::String(s.name.clone()))];
    if !s.props.is_empty() {
        let p = s.props.iter().map(|(k, v)| (k.clone(), Nbt::String(v.clone()))).collect();
        pairs.push((props, Nbt::Compound(p)));
    }
    compound(pairs)
}

/// The data version of 26.4.1 (`world_version` in the game's `version.json`), written into files
/// saved without one.
pub const DATA_VERSION: i32 = 5141;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Schematic {
        let mut v = Volume::new(Area::new(Pos::new(0, 0, 0), Pos::new(4, 2, 3)));
        v.set(Pos::new(0, 0, 0), BlockState::parse("stone").unwrap());
        v.set(Pos::new(1, 0, 0), BlockState::parse("repeater[delay=3,facing=east]").unwrap());
        v.set(Pos::new(4, 2, 3), BlockState::parse("redstone_wire[power=7]").unwrap());
        for i in 0..20 {
            v.set(Pos::new(i % 5, 1, i / 5 % 4), BlockState::parse(&format!("note_block[note={i}]")).unwrap());
        }
        v.block_entities.insert(Pos::new(2, 0, 0), compound(vec![("id", Nbt::String("minecraft:chest".into()))]));
        v.entities.push(Entity {
            id: "armor_stand".into(),
            pos: [3.5, 1.0, 2.25],
            uuid: None,
            nbt: Some(compound(vec![
                ("id", Nbt::String("minecraft:armor_stand".into())),
                ("Pos", Nbt::List(vec![Nbt::Double(103.5), Nbt::Double(65.0), Nbt::Double(-7.75)])),
                ("Small", Nbt::Byte(1)),
            ])),
        });
        Schematic { volume: v, name: "sample".into(), author: "rdk".into(), data_version: DATA_VERSION }
    }

    #[test]
    fn every_format_reads_back_what_it_wrote() {
        let dir = std::env::temp_dir().join(format!("rdk-schematic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = sample();
        for ext in ["litematic", "schem", "nbt"] {
            let path = dir.join(format!("sample.{ext}"));
            write(&path, &s).unwrap();
            let back = read(&path).unwrap();
            assert_eq!(back.volume.area, s.volume.area, "{ext}");
            for p in s.volume.area.iter() {
                assert_eq!(back.volume.get(p), s.volume.get(p), "{ext} at {p:?}");
            }
            assert!(back.volume.block_entities.contains_key(&Pos::new(2, 0, 0)), "{ext}");
            let [e] = &back.volume.entities[..] else { panic!("{ext}: {:?}", back.volume.entities) };
            assert_eq!((e.id.as_str(), e.pos), ("armor_stand", [3.5, 1.0, 2.25]), "{ext}");
            assert_eq!(e.nbt.as_ref().and_then(|n| int(get(n, "Small"))), Some(1), "{ext}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_palette_entry_without_an_id_is_air() {
        assert!(state_from_compound(&compound(vec![])).unwrap().is_air());
        assert_eq!(
            state_from_compound(&compound(vec![("id", Nbt::String("stone".into()))])).unwrap().short_name(),
            "stone"
        );
    }

    #[test]
    fn a_renamed_file_is_read_by_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("rdk-renamed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = sample();
        for (from, to) in [("litematic", "schem"), ("schem", "litematic"), ("nbt", "schem")] {
            let (made, named) = (dir.join(format!("a.{from}")), dir.join(format!("{from}.{to}")));
            write(&made, &s).unwrap();
            std::fs::rename(&made, &named).unwrap();
            assert_eq!(read(&named).unwrap().volume.count_solid(), s.volume.count_solid(), "{from} as {to}");
        }
        let world = dir.join("world.litematic");
        std::fs::write(&world, b"PK\x03\x04 and the rest of a saved world").unwrap();
        assert!(read(&world).unwrap_err().to_string().contains("is a zip archive"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Taking the memory first would end the whole program.
    #[test]
    fn a_file_that_claims_to_be_huge_is_refused() {
        let ints = |v: [i32; 3]| Nbt::List(v.map(Nbt::Int).to_vec());
        let air = || compound(vec![("Name", Nbt::String("minecraft:air".into()))]);
        let side = 2_000_000;
        let structure = compound(vec![("size", ints([side; 3])), ("palette", Nbt::List(vec![air()]))]);
        let sponge = compound(vec![
            ("Width", Nbt::Short(-1)),
            ("Height", Nbt::Short(-1)),
            ("Length", Nbt::Short(-1)),
            ("Palette", compound(vec![("minecraft:air", Nbt::Int(0))])),
            ("BlockData", Nbt::ByteArray(fastnbt::ByteArray::new(vec![0]))),
        ]);
        let corner = |v: [i32; 3]| compound(vec![("x", Nbt::Int(v[0])), ("y", Nbt::Int(v[1])), ("z", Nbt::Int(v[2]))]);
        let region = |at: i32, size: i32| {
            compound(vec![
                ("Position", corner([at, 0, at])),
                ("Size", corner([size; 3])),
                ("BlockStatePalette", Nbt::List(vec![air()])),
                ("BlockStates", Nbt::LongArray(fastnbt::LongArray::new(vec![0]))),
            ])
        };
        let far = compound(vec![("a", region(0, 1)), ("b", region(100_000, 1))]);
        let large = compound(vec![("a", region(0, side))]);
        for (what, e) in [
            ("structure", structure::read(&structure).unwrap_err()),
            ("sponge", sponge::read(&sponge).unwrap_err()),
            ("regions far apart", litematic::read(&compound(vec![("Regions", far)])).unwrap_err()),
            ("one large region", litematic::read(&compound(vec![("Regions", large)])).unwrap_err()),
        ] {
            assert!(format!("{e:#}").contains("it spans more than"), "{what}: {e:#}");
        }
    }
}

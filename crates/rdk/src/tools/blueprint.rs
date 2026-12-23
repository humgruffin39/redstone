use super::{Tool, area, axis, boolean, integer, library, object, parse, pos, seconds, string};
use crate::app::App;
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::library::Query;
use rdk_bench::{Op, build, format, lint};
use rdk_core::data::GameData;
use rdk_core::transform::{Mirror, Placement, Rotation, Style, Turn};
use rdk_core::{Area, Axis, BlockState, Pos, StatePattern, Volume};
use rdk_schematic::materials::materials;
use rdk_schematic::{Format, Schematic, compare, image};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub const TOOL: Tool = Tool {
    name: "blueprint",
    title: "Blueprint files",
    description: "Reads and writes Litematica .litematic, WorldEdit .schem and structure .nbt files. `info` tells what a file \
        holds and, when asked, its `layers` as a drawing or the `materials` to build it; of a folder, which files are in it. `load` pastes one into a world with its lowest corner at `at`, with items and entities and without any update, so \
        nothing runs until something acts on it. `save` writes an area of a world, making the folder if there is none. `compare` tells how an \
        area of a world, or the file `with`, differs from the file, however it is moved or turned. `draw` makes a PNG picture `to` \
        of a file or an area of a world, from a corner or, with `axis`, slice by slice. `build` finds the \
        order in which a player can put the blocks of a file, or of an area of a world, one by one from places to stand at, so that nothing \
        starts, breaks or ends up otherwise on the way; then it builds that in a new world and tells how the outcome and each lever and button \
        differ from the design. With `order` it tries another way in place of finding one: `layers`, from the ground up, or `paste`, all at once \
        with no update, and tells what goes wrong. `lint` points at places of a file, or of an area of a world, that are likely \
        to fail, each with the reason and a way to make sure: ground that sticks, chunk borders, rails, people and carts in the way and a \
        few more. Finding none proves nothing. `format` writes a tidied copy of a file: parts that do nothing go, dear supports become cheap \
        ones, and the space around it is cut. It is run before and after in many ways, and only what makes no difference is changed. Files of older game versions may name blocks \
        this game does not know: `real` with `upgrade` converts them whole, `replace` only renames blocks. \
        `find` looks for machines others made, by `query`, and tells what each was seen to do when it ran; look at one or two \
        before designing a kind of machine that is well known. Its names, `lib:...`, go wherever a `path` does, and `info` tells more. `fetch` adds the schematic at a direct `url`.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["action"],
        json!({
            "seconds": seconds(),
            "action": { "type": "string", "enum": ["info", "load", "save", "compare", "draw", "build", "lint", "format", "find", "fetch"] },
            "path": string("the file, best as an absolute path, or the name `lib:...` that `find` tells; for info also a folder"),
            "world": string("the world's name; for compare, draw, build and lint, in place of a file"),
            "query": string("for find: the kind of machine and what matters, such as `2x2 hidden piston door`"),
            "blocks": { "type": "array", "items": { "type": "string" }, "description": "for find: blocks or entities it must have" },
            "max_size": pos("for find: the most it may measure, turned either way"),
            "url": string("for fetch: the direct URL of a .litematic, .schem, .schematic or .nbt file"),
            "at": pos("for load: where the lowest north-west corner goes; [0,64,0] by default"),
            "rotate": { "type": "string", "enum": ["none", "cw90", "cw180", "ccw90"], "description": "for load, seen from above" },
            "mirror": { "type": "string", "enum": ["none", "x", "z"], "description": "for load, before turning: the axis that is flipped" },
            "style": { "type": "string", "enum": ["exact", "game"], "description": "for load: turn and mirror exactly (default), or as a structure block does, which spoils some mirrored blocks" },
            "entities": boolean("for load and save: with entities; true by default"),
            "replace": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "description": "for load: blocks to exchange, {\"chain\": \"iron_chain\"}; properties both have are kept, `air` leaves them out"
            },
            "in": area("for save, compare, draw, build and lint: the area of the world; for load: the part of the file to paste, whose lowest corner is [0,0,0]"),
            "order": { "type": "string", "enum": ["find", "layers", "paste"], "description": "for build: how; find by default" },
            "offset": integer("for build: how many lines of the steps to leave out; for find: how many designs"),
            "layers": area("for info: what to draw as text; the file's lowest corner is [0,0,0]"),
            "axis": axis(),
            "cells": integer("for info: the most blocks to draw; 6000 by default, 60000 at most"),
            "materials": boolean("for info: list the items that build it, and what its containers hold"),
            "with": string("for compare: the other file"),
            "to": string("the file to write: for draw a .png; for format by default the same name with `-formatted`"),
            "name": string("for save: the name in the file; for fetch: what to call it"),
            "overwrite": boolean("replace a file that is there"),
            "limit": integer("for info: how many kinds of block to list, 25 by default; for compare: how many places, 10 by default; for build: how many lines of the steps, 100 by default; for find: how many designs, 5 by default, 10 at most")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    path: Option<String>,
    query: Option<String>,
    #[serde(default)]
    blocks: Vec<String>,
    max_size: Option<Pos>,
    url: Option<String>,
    world: Option<String>,
    at: Option<Pos>,
    rotate: Option<String>,
    mirror: Option<String>,
    #[serde(default = "exact")]
    style: Style,
    entities: Option<bool>,
    #[serde(default)]
    replace: BTreeMap<String, String>,
    #[serde(rename = "in")]
    area: Option<Area>,
    name: Option<String>,
    layers: Option<Area>,
    axis: Option<Axis>,
    cells: Option<usize>,
    #[serde(default)]
    materials: bool,
    with: Option<String>,
    to: Option<String>,
    #[serde(default)]
    overwrite: bool,
    limit: Option<usize>,
    offset: Option<usize>,
    #[serde(default)]
    order: Order,
}

/// How `build` puts the blocks.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Find,
    Layers,
    Paste,
}

fn exact() -> Style {
    Style::Exact
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Info,
    Load,
    Save,
    Compare,
    Draw,
    Build,
    Lint,
    Format,
    Find,
    Fetch,
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let path = a.path.as_deref().map(rdk_real::expand).context("`path` names the file");
    let world = || a.world.as_deref().context("`world` names the world");
    match a.action {
        Action::Info => {
            let path = path?;
            if path.is_dir() {
                return Ok(listing(&path, a.limit.unwrap_or(25)));
            }
            let s = library::read(app, &path)?;
            let mut out = library::named(&path).map_or(Ok(String::new()), |n| library::about(app, n))?;
            out += &info(app, &s, a.limit.unwrap_or(25))?;
            if let Some(area) = a.layers {
                let part = s.volume.crop(overlap(area, s.volume.area)?);
                let (axis, cells) = (a.axis.unwrap_or(Axis::Y), a.cells.unwrap_or(6000).clamp(1, 60_000));
                let (text, next) = show::layers(&part, axis, false, cells);
                out += &format!("\n{text}");
                if let Some(n) = next {
                    out += &format!("\n{}", show::go_on(area, axis, n));
                }
            }
            if a.materials {
                out += &format!("\n{}", materials(&s.volume, &*app.data()?).text().trim_end());
            }
            Ok(out)
        }
        Action::Load => {
            let world = world()?;
            app.bench(world)?;
            let file = library::read(app, &path?)?;
            let (mut v, version) = (file.volume, file.data_version);
            if let Some(part) = a.area {
                v = v.crop(overlap(part, v.area)?);
            }
            let rotate = a.rotate.as_deref().map(Rotation::parse).transpose()?.unwrap_or_default();
            let mirror = a.mirror.as_deref().map(Mirror::parse).transpose()?.unwrap_or_default();
            if a.entities == Some(false) {
                v.entities.clear();
            }
            let data = app.data()?;
            for (from, to) in &a.replace {
                exchange(&data, &mut v, from, to)?;
            }
            let (turn, at) = (Turn::new(mirror, rotate), a.at.unwrap_or(Pos::new(0, 64, 0)));
            let v = match turn {
                Turn::NONE => v.moved_to(at),
                _ => Placement::new(v.area, turn, at).volume(&data, &v, a.style)?,
            };
            let b = app.bench(world)?;
            let (low, high) = (b.sim().min_y(), b.sim().max_y());
            if v.area.min.y < low || v.area.max.y > high {
                bail!(
                    "it would reach from y {} to {}, and the world goes from {low} to {high}: choose another `at`",
                    v.area.min.y,
                    v.area.max.y
                );
            }
            let mut said = format!(
                "pasted {} blocks, {} block entities and {} entities into {}",
                v.count_solid(),
                v.block_entities.len(),
                v.entities.len(),
                show::area(v.area)
            );
            if version < rdk_schematic::DATA_VERSION {
                said += &format!(
                    "\nthe file is of data version {version}, older than this game's {}: items and entities are taken as the \
                     old game wrote them, and some may be lost; `real` `upgrade` converts them",
                    rdk_schematic::DATA_VERSION
                );
            }
            let done = b
                .run(&Op::Paste(Arc::new(v)))
                .context("nothing was pasted; for a file of an older version, convert it with `real` `upgrade` first, or name new blocks in `replace`")?;
            Ok(match done.said {
                Some(but) => format!("{said}\nbut {but}"),
                None => said,
            })
        }
        Action::Compare => {
            let expected = library::read(app, &path?)?.volume;
            let (actual, opts) = match (&a.with, a.area) {
                (Some(with), None) => {
                    (library::read(app, &rdk_real::expand(with))?.volume, compare::Options::default())
                }
                (None, Some(area)) => (world_volume(app, world()?, area)?, compare::Options::in_world()),
                _ => bail!("compare the file with another file, `with`, or with an area of a world, `world` and `in`"),
            };
            Ok(compare::compare(&expected, &actual, &opts).text(a.limit.unwrap_or(10)).trim_end().to_string())
        }
        Action::Build => {
            let design = match a.area {
                Some(area) => world_volume(app, world()?, area)?,
                None => library::read(app, &path?)?.volume,
            };
            let blocks = design.count_solid();
            if blocks > MOST_BUILT {
                bail!("that has {blocks} blocks, and {MOST_BUILT} is the most that is tried: build it part by part");
            }
            build(&app.data()?, &design, a.order, a.offset.unwrap_or(0), a.limit.unwrap_or(100), app.stop.clone())
        }
        Action::Lint => {
            let (design, placed) = match a.area {
                Some(area) => (world_volume(app, world()?, area)?, true),
                None => (library::read(app, &path?)?.volume, false),
            };
            if design.area.volume() > MOST_LINTED {
                bail!("that area has {} blocks; {MOST_LINTED} is the most: take part of it", design.area.volume());
            }
            let opts = lint::Options { stop: Some(app.stop.clone()), placed, ..lint::Options::default() };
            let report = lint::lint(&app.data()?, &design, &opts)?;
            Ok(told(&report, !placed))
        }
        Action::Find => {
            let size = a.max_size.map(|p| [p.x, p.y, p.z]);
            let q = Query { text: a.query.unwrap_or_default(), blocks: a.blocks, size };
            if q.text.trim().is_empty() && q.blocks.is_empty() {
                bail!("`query` tells what to find, such as `2x2 hidden piston door`");
            }
            library::find(app, &q, a.offset.unwrap_or(0), a.limit.unwrap_or(5))
        }
        Action::Fetch => {
            library::take(app, a.url.as_deref().context("`url` names the file to fetch")?, a.name.as_deref())
        }
        Action::Format => {
            let path = path?;
            let to = match a.to.as_deref() {
                Some(to) => rdk_real::expand(to),
                None if library::named(&path).is_some() => bail!("`to` names the file to write"),
                None => {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let kind = path.extension().map(|e| e.to_string_lossy().into_owned());
                    let kind = kind.filter(|_| Format::from_path(&path).is_some()).unwrap_or("litematic".into());
                    path.with_file_name(format!("{stem}-formatted.{kind}"))
                }
            };
            if Format::from_path(&to).is_none() {
                bail!("{}: the name must end in .litematic, .schem or .nbt", to.display());
            }
            let same = |p: &Path| p.canonicalize().unwrap_or_else(|_| whole(p));
            if same(&to) == same(&path) {
                bail!("the design itself is never replaced: give `to` another name");
            }
            may_write(&to, a.overwrite)?;
            let mut s = library::read(app, &path)?;
            let notes = rdk_schematic::upgrade(&mut s)?.notes;
            if s.volume.area.volume() > MOST_LINTED {
                bail!("the file has {} blocks; {MOST_LINTED} is the most", s.volume.area.volume());
            }
            let data = app.data()?;
            let opts = format::Options { stop: Some(app.stop.clone()), ..format::Options::default() };
            let done = format::format(&data, &s.volume, &opts)?;
            let v = done.apply(&data, &s.volume);
            let told = tidied(&s.volume, &v, &done);
            s.volume = v.moved_to(Pos::ZERO);
            make_folder(&to)?;
            rdk_schematic::write(&to, &s)?;
            let notes: String = notes.iter().map(|n| format!("\n{n}")).collect();
            Ok(format!("wrote {}\n{told}{notes}", whole(&to).display()))
        }
        Action::Draw => {
            let to = rdk_real::expand(a.to.as_deref().context("`to` names the picture to write")?);
            if to.extension().is_none_or(|e| e != "png") {
                bail!("{}: the name must end in .png", to.display());
            }
            may_write(&to, a.overwrite)?;
            let v = match a.area {
                Some(area) => world_volume(app, world()?, area)?,
                None => library::read(app, &path?)?.volume,
            };
            let picture = match a.axis {
                Some(axis) => image::sections(&v, axis, None),
                None => image::oblique(&v, a.rotate.as_deref().map(Rotation::parse).transpose()?.unwrap_or_default()),
            };
            make_folder(&to)?;
            std::fs::write(&to, picture.png()).with_context(|| format!("cannot write {}", to.display()))?;
            Ok(format!("drew {} ({} x {} pixels)", whole(&to).display(), picture.width, picture.height))
        }
        Action::Save => {
            let path = path?;
            let area = a.area.context("`in` tells which area to write")?;
            if Format::from_path(&path).is_none() {
                bail!("{}: the name must end in .litematic, .schem or .nbt", path.display());
            }
            may_write(&path, a.overwrite)?;
            let mut v = world_volume(app, world()?, area)?;
            if a.entities == Some(false) {
                v.entities.clear();
            }
            if v.count_solid() == 0 && v.entities.is_empty() {
                bail!("there is nothing in {}, so no file was written", show::area(area));
            }
            let around = area.grow(1);
            let sim = app.bench(world()?)?.sim();
            let beside = sim.blocks().filter(|(p, _)| around.contains(*p) && !area.contains(*p)).count();
            let beside = match beside {
                0 => String::new(),
                n => format!("\n{n} blocks right beside that area are not in the file"),
            };
            let name = a
                .name
                .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            let s = Schematic {
                volume: v.moved_to(Pos::ZERO),
                name,
                author: "rdk".into(),
                data_version: rdk_schematic::DATA_VERSION,
            };
            make_folder(&path)?;
            rdk_schematic::write(&path, &s)?;
            Ok(format!(
                "wrote {} blocks, {} block entities and {} entities to {}{beside}",
                s.volume.count_solid(),
                s.volume.block_entities.len(),
                s.volume.entities.len(),
                whole(&path).display()
            ))
        }
    }
}

/// What the formatter did to a design, and what it left.
fn tidied(before: &Volume, after: &Volume, done: &format::Formatted) -> String {
    let (gone, swapped) = done.counts(before);
    let size = |v: &Volume| {
        let s = v.area.size();
        format!("{} x {} x {}", s.x, s.y, s.z)
    };
    let mut lines: Vec<String> = gone.iter().map(|(name, n)| format!("removed {n} {name} with no use")).collect();
    lines.extend(swapped.iter().map(|((old, new), n)| format!("{n} {old} became {new}")));
    if after.area != before.area {
        let corner = after.area.min - before.area.min;
        lines.push(format!(
            "cut from {} to {}; what was at [{},{},{}] is now at [0,0,0]",
            size(before),
            size(after),
            corner.x,
            corner.y,
            corner.z
        ));
    }
    if lines.is_empty() {
        lines.push("nothing to tidy: it has the same blocks".into());
    }
    if !done.changed.is_empty() {
        lines.push(format!("run in {} ways before and after, it did the same in each tick", done.tried));
    }
    lines.extend(done.refused.iter().map(|r| format!("left as it was: {r}")));
    lines.extend(done.skipped.iter().cloned());
    lines.join("\n")
}

fn world_volume(app: &mut App, world: &str, area: Area) -> Result<Volume> {
    if area.volume() > 100_000_000 {
        bail!("that area has {} blocks; 100000000 is the most", area.volume());
    }
    app.bench(world)?.world.volume(area)
}

/// The most blocks, air too, of a design that is linted.
const MOST_LINTED: usize = 4_000_000;

fn told(report: &lint::Report, file: bool) -> String {
    let mut out = match report.findings.len() {
        0 => "nothing found; this looks for a few kinds of fault only, so test it all the same".to_string(),
        1 => "1 weak point".to_string(),
        n => format!("{n} weak points"),
    };
    if file && !report.findings.is_empty() {
        out += "; the file's lowest corner is [0,0,0]";
    }
    for f in &report.findings {
        out += &format!("\n{f}");
    }
    for s in &report.skipped {
        out += &format!("\nnot looked at: {s}");
    }
    out
}

/// The most blocks of a design that is built by hand.
const MOST_BUILT: usize = 5000;

/// Builds a design by hand in a new world and tells the steps and what became of it.
fn build(
    data: &Arc<GameData>,
    design: &Volume,
    order: Order,
    offset: usize,
    most: usize,
    stop: Arc<AtomicBool>,
) -> Result<String> {
    let opts = build::Options { stop: Some(stop), ..build::Options::default() };
    let (steps, done) = match order {
        Order::Find => {
            let plan = build::plan(data, design, &opts)?;
            (Some(plan.text()), build::replay(data, design, &plan.steps, &opts)?)
        }
        Order::Layers => (None, build::rehearse(data, design, &build::by_layer(design), &opts)?),
        Order::Paste => (None, build::paste(data, design, &opts)?),
    };
    let mut out =
        String::from(if done.is_same() { "FINE: it ends up and works as designed" } else { "NOT as designed" });
    out += &format!("\n{}", done.text().trim_end());
    if let Some(steps) = steps {
        let lines: Vec<&str> = steps.trim_end().lines().collect();
        let shown: Vec<&str> = lines.iter().skip(offset).take(most).copied().collect();
        out += &format!("\n{}{}", shown.join("\n"), super::more(shown.len(), offset, lines.len()));
    }
    Ok(out)
}

/// The part of `a` inside `whole`.
fn overlap(a: Area, whole: Area) -> Result<Area> {
    let (p, q) = (a.min, a.max);
    let min = Pos::new(p.x.max(whole.min.x), p.y.max(whole.min.y), p.z.max(whole.min.z));
    let max = Pos::new(q.x.min(whole.max.x), q.y.min(whole.max.y), q.z.min(whole.max.z));
    if min.x > max.x || min.y > max.y || min.z > max.z {
        bail!("the file fills {}, and nothing of it is in {}", show::area(whole), show::area(a));
    }
    Ok(Area::new(min, max))
}

fn info(app: &mut App, s: &Schematic, most: usize) -> Result<String> {
    let data = app.data()?;
    let size = s.volume.area.size();
    let counts = s.volume.counts();
    let all: usize = counts.iter().map(|(_, n)| n).sum();
    let mut out = format!(
        "`{}` by {}, data version {} (this game: {})\nsize {} x {} x {} (x y z), {all} blocks",
        s.name,
        if s.author.is_empty() { "nobody" } else { &s.author },
        s.data_version,
        rdk_schematic::DATA_VERSION,
        size.x,
        size.y,
        size.z
    );
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    counts.iter().for_each(|(b, n)| *kinds.entry(b.short_name()).or_default() += n);
    let mut kinds: Vec<(usize, &str)> = kinds.into_iter().map(|(k, n)| (n, k)).collect();
    kinds.sort_by(|a, b| b.cmp(a));
    let names: Vec<String> = kinds.iter().take(most).map(|(n, k)| format!("{n} {k}")).collect();
    out += &format!("\n{}", names.join(", "));
    if kinds.len() > most {
        out += &format!(" and {} more kinds", kinds.len() - most);
    }
    let mut entities: BTreeMap<&str, usize> = BTreeMap::new();
    s.volume.entities.iter().for_each(|e| *entities.entry(&e.id).or_default() += 1);
    let entities: Vec<String> = entities.into_iter().map(|(k, n)| format!("{n} {k}")).collect();
    out += &format!(
        "\n{} block entities; entities: {}",
        s.volume.block_entities.len(),
        if entities.is_empty() { "none".into() } else { entities.join(", ") }
    );
    let strange = strange(&data, &s.volume);
    if !strange.is_empty() {
        out += &format!(
            "\n{} block states are not known to this game, so `load` will refuse it: {}\nconvert it with `real`: {{\"action\":\"upgrade\",\"path\":...,\"to\":...}}, or give new names to `load` in `replace`",
            strange.len(),
            strange[..strange.len().min(10)].join(", ")
        );
    }
    Ok(out)
}

/// Puts the block `to` where `from` is, with the properties that both have.
fn exchange(data: &GameData, v: &mut Volume, from: &str, to: &str) -> Result<()> {
    let (from, new) = (StatePattern::parse(from)?, BlockState::parse(to)?);
    let usual = data.to_state(data.id_of(&new).with_context(|| format!("replace: `{to}`"))?);
    let mut found = false;
    let palette = v.palette.iter().map(|old| {
        if !from.matches(old) {
            return old.clone();
        }
        found = true;
        let mut out = new.clone();
        for (k, value) in &old.props {
            let kept = out.clone().with(k, value);
            if new.get(k).is_none() && usual.get(k).is_some() && data.id_of(&kept).is_ok() {
                out = kept;
            }
        }
        out
    });
    let palette = palette.collect();
    if !found {
        bail!("replace: the file has no `{}`", from.0.short_name());
    }
    let mut out = Volume::from_parts(v.area, palette, std::mem::take(&mut v.blocks));
    out.block_entities = std::mem::take(&mut v.block_entities);
    out.entities = std::mem::take(&mut v.entities);
    *v = out;
    Ok(())
}

fn strange(data: &GameData, v: &Volume) -> Vec<String> {
    v.counts().iter().filter(|(b, _)| data.id_of(b).is_err()).map(|(b, _)| b.to_string()).collect()
}

/// The path from the root, for the reader to find a relative one by.
pub fn whole(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Reads a blueprint, or tells what there is in its place.
pub fn open(path: &Path) -> Result<Schematic> {
    if path.is_dir() {
        bail!("{} is a folder; name a file.\n{}", path.display(), listing(path, 25));
    }
    if !path.exists() {
        let full = whole(path);
        let near = full.ancestors().skip(1).find(|p| p.is_dir());
        bail!("there is no file {}\n{}", full.display(), near.map_or(String::new(), |p| listing(p, 25)));
    }
    rdk_schematic::read(path)
}

/// The folders and blueprints in a folder.
fn listing(folder: &Path, most: usize) -> String {
    let there = match std::fs::read_dir(folder) {
        Ok(d) => d.flatten().map(|e| e.path()),
        Err(e) => return format!("cannot read the folder {}: {e}", folder.display()),
    };
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (folders, files): (Vec<_>, Vec<_>) = there.partition(|p| p.is_dir());
    let mut all: Vec<String> = files.iter().filter(|p| Format::from_path(p).is_some()).map(|p| name(p)).collect();
    let mut folders: Vec<String> = folders.iter().map(|p| name(p) + "/").collect();
    all.sort();
    folders.sort();
    all.extend(folders);
    let left = all.len().saturating_sub(most);
    let more = if left > 0 { format!("\nand {left} more") } else { String::new() };
    match all.len() {
        0 => format!("{} holds no blueprints", folder.display()),
        n => format!("{} holds:\n{}{more}", folder.display(), all[..n.min(most)].join("\n")),
    }
}

/// Makes the folder a file goes into. [`may_write`] comes first.
pub fn make_folder(path: &Path) -> Result<()> {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            std::fs::create_dir_all(p).with_context(|| format!("cannot make the folder {}", p.display()))
        }
        _ => Ok(()),
    }
}

/// Refuses to write over a file unasked, or anywhere in a server folder a profile copies from.
pub fn may_write(path: &Path, overwrite: bool) -> Result<()> {
    let full = whole(path);
    // A link anywhere on the way would be written through, so the part that is there is followed.
    let there = full
        .ancestors()
        .find(|p| p.symlink_metadata().is_ok())
        .with_context(|| format!("no part of {} is there", full.display()))?;
    let rest = full.strip_prefix(there).expect("it is an ancestor");
    if rest.components().any(|c| c == std::path::Component::ParentDir) {
        bail!("{}: name the folder without `..`", path.display());
    }
    let place = there.canonicalize().with_context(|| format!("cannot read {}", there.display()))?.join(rest);
    let home = rdk_real::home();
    for name in rdk_real::Profile::list(&home) {
        let mirror = rdk_real::Profile::load(&home, &name).ok().and_then(|p| p.mirror_dir());
        if let Some(live) = mirror.and_then(|d| d.canonicalize().ok())
            && place.starts_with(&live)
        {
            bail!("{} is in the live server that profile `{name}` copies from, which RDK only reads", path.display());
        }
    }
    if path.exists() && !overwrite {
        bail!("{} is there already; pass \"overwrite\": true to replace it", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folders are only named: nothing is made, and nothing is written.
    #[test]
    fn nothing_is_written_into_the_live_server() {
        let home = rdk_real::home();
        let live = rdk_real::Profile::load(&home, "josanism").unwrap().mirror_dir().unwrap();
        if !live.is_dir() {
            return;
        }
        for name in ["new.litematic", "new/deeper/new.litematic"] {
            let e = may_write(&live.join(name), true).unwrap_err().to_string();
            assert!(e.contains("only reads"), "{e}");
        }
        let e = may_write(&live.join("no such/../../new.litematic"), true);
        assert!(e.is_err() || !whole(&live.join("no such/../../new.litematic")).starts_with(&live));
        may_write(&std::env::temp_dir().join("rdk no such folder/new.litematic"), false).unwrap();
    }

    #[test]
    fn exchanged_blocks_keep_the_properties_both_have() {
        let data = rdk_bench::game_data("josanism").unwrap();
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::new(2, 0, 0)));
        let old = ["minecraft:chain[axis=x,waterlogged=false]", "creaking_heart[active=true,axis=z]", "stone"];
        for (x, s) in old.iter().enumerate() {
            v.set(Pos::new(x as i32, 0, 0), BlockState::parse(s).unwrap());
        }
        exchange(&data, &mut v, "chain", "iron_chain").unwrap();
        exchange(&data, &mut v, "creaking_heart[active=true]", "creaking_heart[creaking_heart_state=awake]").unwrap();
        let now: Vec<String> = v.area.iter().map(|p| v.get(p).to_string()).collect();
        assert_eq!(
            now,
            ["iron_chain[axis=x,waterlogged=false]", "creaking_heart[axis=z,creaking_heart_state=awake]", "stone"]
        );
        assert!(exchange(&data, &mut v, "chain", "stone").is_err(), "a name that is not there is a mistake");
    }
}

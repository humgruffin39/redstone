use super::{Tool, area, axis, boolean, integer, object, parse, pos, string};
use crate::app::App;
use crate::show;
use anyhow::{Context, Result, bail};
use rdk_bench::Op;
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

pub const TOOL: Tool = Tool {
    name: "blueprint",
    title: "Blueprint files",
    description: "Reads and writes Litematica .litematic, WorldEdit .schem and structure .nbt files. `info` tells what a file \
        holds and, when asked, its `layers` as a drawing or the `materials` to build it. `load` pastes one into a world with its lowest corner at `at`, with items and entities and without any update, so \
        nothing runs until something acts on it. `save` writes an area of a world. `compare` tells how an \
        area of a world, or the file `with`, differs from the file, however it is moved or turned. `draw` makes a PNG picture `to` \
        of a file or an area of a world, from a corner or, with `axis`, slice by slice. Files of older game versions may name blocks \
        this game does not know: `real` with `upgrade` converts them whole, `replace` only renames blocks.",
    schema,
    reads: false,
    run,
};

fn schema() -> Value {
    object(
        &["action"],
        json!({
            "action": { "type": "string", "enum": ["info", "load", "save", "compare", "draw"] },
            "path": string("the file, best as an absolute path"),
            "world": string("the world's name; for compare and draw, in place of a file"),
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
            "in": area("for save, compare and draw: the area of the world"),
            "layers": area("for info: what to draw as text; the file's lowest corner is [0,0,0]"),
            "axis": axis(),
            "cells": integer("for info: the most blocks to draw; 6000 by default, 60000 at most"),
            "materials": boolean("for info: list the items that build it, and what its containers hold"),
            "with": string("for compare: the other file"),
            "to": string("for draw: the .png to write"),
            "name": string("for save: the name in the file"),
            "overwrite": boolean("replace a file that is there"),
            "limit": integer("for info: how many kinds of block to list, 25 by default; for compare: how many places, 10 by default")
        }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    action: Action,
    path: Option<String>,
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
}

fn run(app: &mut App, args: Value) -> Result<String> {
    let a: Args = parse(args)?;
    let path = a.path.as_deref().map(rdk_real::expand).context("`path` names the file");
    let world = || a.world.as_deref().context("`world` names the world");
    match a.action {
        Action::Info => {
            let s = rdk_schematic::read(&path?)?;
            let mut out = info(app, &s, a.limit.unwrap_or(25))?;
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
            let file = rdk_schematic::read(&path?)?;
            let (mut v, version) = (file.volume, file.data_version);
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
            let expected = rdk_schematic::read(&path?)?.volume;
            let (actual, opts) = match (&a.with, a.area) {
                (Some(with), None) => {
                    (rdk_schematic::read(&rdk_real::expand(with))?.volume, compare::Options::default())
                }
                (None, Some(area)) => (world_volume(app, world()?, area)?, compare::Options::in_world()),
                _ => bail!("compare the file with another file, `with`, or with an area of a world, `world` and `in`"),
            };
            Ok(compare::compare(&expected, &actual, &opts).text(a.limit.unwrap_or(10)).trim_end().to_string())
        }
        Action::Draw => {
            let to = rdk_real::expand(a.to.as_deref().context("`to` names the picture to write")?);
            if to.extension().is_none_or(|e| e != "png") {
                bail!("{}: the name must end in .png", to.display());
            }
            may_write(&to, a.overwrite)?;
            let v = match a.area {
                Some(area) => world_volume(app, world()?, area)?,
                None => rdk_schematic::read(&path?)?.volume,
            };
            let picture = match a.axis {
                Some(axis) => image::sections(&v, axis, None),
                None => image::oblique(&v, a.rotate.as_deref().map(Rotation::parse).transpose()?.unwrap_or_default()),
            };
            std::fs::write(&to, picture.png()).with_context(|| format!("cannot write {}", to.display()))?;
            Ok(format!("drew {} ({} x {} pixels)", to.display(), picture.width, picture.height))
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
            let name = a
                .name
                .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            let s = Schematic {
                volume: v.moved_to(Pos::ZERO),
                name,
                author: "rdk".into(),
                data_version: rdk_schematic::DATA_VERSION,
            };
            rdk_schematic::write(&path, &s)?;
            Ok(format!(
                "wrote {} blocks, {} block entities and {} entities to {}",
                s.volume.count_solid(),
                s.volume.block_entities.len(),
                s.volume.entities.len(),
                path.display()
            ))
        }
    }
}

fn world_volume(app: &mut App, world: &str, area: Area) -> Result<Volume> {
    if area.volume() > 100_000_000 {
        bail!("that area has {} blocks; 100000000 is the most", area.volume());
    }
    app.bench(world)?.world.volume(area)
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

/// Refuses to write over a file unasked, or anywhere in a server folder a profile copies from.
pub fn may_write(path: &Path, overwrite: bool) -> Result<()> {
    let folder = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let folder = folder.canonicalize().with_context(|| format!("there is no folder {}", folder.display()))?;
    // A link at the path itself would be written through.
    let place = path.canonicalize().unwrap_or_else(|_| folder.join(path.file_name().unwrap_or_default()));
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

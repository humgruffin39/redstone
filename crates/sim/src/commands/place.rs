//! `/place` and `/locate`.

use super::args::ArgType;
use super::blocks::loaded_pos;
use super::items::element;
use super::reader::{CommandError, Parsed};
use super::tree::{Context, Tree};
use crate::Sim;
use crate::poi::{Occupancy, PoiType};
use rdk_core::Pos;
use rdk_core::transform::{Mirror, Rotation};
use serde_json::Value;

const ROTATIONS: &[&str] = &["none", "clockwise_90", "180", "counterclockwise_90"];
const MIRRORS: &[&str] = &["none", "left_right", "front_back"];

pub(super) fn register(t: &mut Tree) {
    let place = t.command("place", 2);
    let feature = t.literal(place, "feature");
    let feature = t.argument(feature, "feature", ArgType::Feature);
    t.runs(feature, place_feature);
    let pos = t.argument(feature, "pos", ArgType::BlockPos);
    t.runs(pos, place_feature);
    for name in ["jigsaw", "structure"] {
        t.unsupported(place, name);
    }

    let mut node = t.literal(place, "template");
    let word = "argument.enum.invalid";
    for (name, kind) in [
        ("template", ArgType::Id),
        ("pos", ArgType::BlockPos),
        ("rotation", ArgType::OneOf(word, ROTATIONS)),
        ("mirror", ArgType::OneOf(word, MIRRORS)),
        ("integrity", ArgType::Float { min: 0.0, max: 1.0 }),
        ("seed", ArgType::Int { min: i32::MIN, max: i32::MAX }),
    ] {
        node = t.argument(node, name, kind);
        t.runs(node, |sim, c| place_template(sim, c, false));
    }
    let strict = t.literal(node, "strict");
    t.runs(strict, |sim, c| place_template(sim, c, true));

    let locate = t.command("locate", 2);
    for name in ["structure", "biome"] {
        t.unsupported(locate, name);
    }
    let poi = t.literal(locate, "poi");
    let poi = t.argument(poi, "poi", ArgType::PoiType);
    t.runs(poi, locate_poi);
}

/// `BlockPos.containing` of the source, or the position that was written.
fn place_at(sim: &Sim, c: &Context) -> Parsed<Pos> {
    if c.arg("pos").is_some() {
        return loaded_pos(sim, c, "pos");
    }
    let [x, y, z] = c.source.pos.map(|v| v.floor() as i32);
    Ok(Pos::new(x, y, z))
}

/// `PlaceCommand.placeFeature`.
fn place_feature(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let at = place_at(sim, c)?;
    let mut feature = element(c, "feature").unwrap_or(Value::Null);
    full_types(&mut feature);
    if sim.place_feature(&feature, at) { Ok(1) } else { Err(CommandError::failed("commands.place.feature.failed")) }
}

/// Gives the types and names in a written feature their namespace, as the game's data has them.
fn full_types(v: &mut Value) {
    match v {
        Value::Array(all) => all.iter_mut().for_each(full_types),
        Value::Object(m) => {
            for (key, v) in m.iter_mut() {
                match v {
                    Value::String(id) if matches!(key.as_str(), "type" | "Name" | "feature") && !id.contains(':') => {
                        *id = format!("minecraft:{id}");
                    }
                    v => full_types(v),
                }
            }
        }
        _ => {}
    }
}

/// `PlaceCommand.placeTemplate`.
fn place_template(sim: &mut Sim, c: &Context, strict: bool) -> Parsed<i32> {
    let at = place_at(sim, c)?;
    let id = c.text("template");
    let rotation = match c.text("rotation") {
        "clockwise_90" => Rotation::Cw90,
        "180" => Rotation::Cw180,
        "counterclockwise_90" => Rotation::Ccw90,
        _ => Rotation::None,
    };
    let mirror = match c.text("mirror") {
        "left_right" => Mirror::Z,
        "front_back" => Mirror::X,
        _ => Mirror::None,
    };
    let integrity = if c.arg("integrity").is_some() { c.double("integrity") as f32 } else { 1.0 };
    match sim.place_named_template(id, at, (rotation, mirror), (integrity, c.int("seed")), strict) {
        Some(true) => Ok(1),
        Some(false) => Err(CommandError::failed("commands.place.template.failed")),
        None => Err(CommandError::unsupported(format!("this world has not saved the structure {id}; the game may have it"))),
    }
}

/// The tags of points of interest, in which `PoiType` sorts them itself.
pub(super) const POI_TAGS: &[(&str, fn(PoiType) -> bool)] = &[
    ("minecraft:acquirable_job_site", PoiType::is_acquirable_job_site),
    ("minecraft:village", PoiType::is_village),
    ("minecraft:bee_home", PoiType::is_bee_home),
];

/// `LocateCommand.locatePoi`.
fn locate_poi(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let [x, y, z] = c.source.pos.map(|v| v.floor() as i32);
    let name = c.text("poi");
    let tag = name.strip_prefix('#').and_then(|t| POI_TAGS.iter().find(|p| p.0 == t));
    let wanted = |kind: PoiType| tag.map_or(kind.key() == name, |t| t.1(kind));
    let Some((_, at)) = sim.poi_find_closest_with_type(wanted, Pos::new(x, y, z), 256, Occupancy::Any) else {
        return Err(CommandError::failed(format!("commands.locate.poi.not_found: {name}")));
    };
    let (dx, dz) = (at.x.wrapping_sub(x), at.z.wrapping_sub(z));
    Ok(((dx * dx + dz * dz) as f32).sqrt().floor() as i32)
}

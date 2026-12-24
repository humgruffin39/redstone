use crate::World;
use anyhow::Result;
use rdk_core::{Area, Volume};
use rdk_schematic::compare::{Comparison, Options, compare};

/// How far around the design a moved or turned build is searched for.
const SEARCH: i32 = 8;

/// Compares `design` with the world where it belongs or, with `within`, with the build in that
/// area, however it is moved and turned.
pub fn diff(world: &mut World, design: &Volume, within: Option<Area>, opts: &Options) -> Result<Comparison> {
    let area = within.unwrap_or(design.area);
    let there = world.volume(area)?;
    let opts = Options { align: opts.align && within.is_some(), ..*opts };
    Ok(compare(design, &there, &opts))
}

/// The area to search for a build placed near where it belongs, with room for any rotation.
pub fn around(design: &Volume) -> Area {
    let turned = (design.area.max - design.area.min).x.max((design.area.max - design.area.min).z);
    let a = design.area.grow(SEARCH);
    let far = rdk_core::Pos::new(turned, 0, turned);
    Area::new(a.min, a.min + (a.max - a.min) + far)
}

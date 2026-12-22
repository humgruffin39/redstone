//! Comparing a design with what stands in a world.

use crate::World;
use anyhow::Result;
use rdk_core::{Area, Volume};
use rdk_schematic::compare::{Comparison, Options, compare};

/// How far around the design a build that is to be found moved or turned may reach.
const SEARCH: i32 = 8;

/// Compares `design` with the world where it is to stand, or, when `within` is given, with the
/// build standing somewhere in that area, however it is moved and turned.
pub fn diff(world: &mut World, design: &Volume, within: Option<Area>, opts: &Options) -> Result<Comparison> {
    let area = within.unwrap_or(design.area);
    let there = world.volume(area)?;
    let opts = Options { align: opts.align && within.is_some(), ..*opts };
    Ok(compare(design, &there, &opts))
}

/// The area to look in for a build that was put down near where it belongs.
pub fn around(design: &Volume) -> Area {
    let turned = (design.area.max - design.area.min).x.max((design.area.max - design.area.min).z);
    let a = design.area.grow(SEARCH);
    let far = rdk_core::Pos::new(turned, 0, turned);
    Area::new(a.min, a.min + (a.max - a.min) + far)
}

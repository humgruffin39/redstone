//! Lava by dimension, the top and the bottom of the world, and what falls into an end portal.

use super::within;
use crate::ORIGIN;
use crate::bench::{Setup, World, at};
use crate::report::Report;
use anyhow::Result;
use rdk_core::Area;
use rdk_sim::Dimension;

/// How fast and how far lava runs in the nether and in the overworld.
pub fn lava(w: &mut World, r: &mut Report) -> Result<()> {
    for dimension in [Dimension::TheNether, Dimension::Overworld] {
        let setup = Setup { dimension, ..Setup::new((-10, -4, -10), (10, 4, 26)) };
        w.reset(&setup)?;
        // A channel, and a source over a floor with a step down at its edge.
        w.fill(at(-2, 0, -10), at(10, 1, -8), "stone")?;
        w.fill(at(-1, 1, -9), at(10, 1, -9), "air")?;
        w.fill(at(-9, 0, 4), at(9, 0, 22), "stone")?;
        w.fill(at(3, 0, 10), at(9, 0, 22), "air")?;
        w.fill(at(3, -3, 10), at(9, -3, 22), "stone")?;
        w.set(at(-1, 1, -9), "lava[level=0]")?;
        w.set(at(0, 1, 13), "lava[level=0]")?;
        w.tick(400)?;
        let events = w.changes()?;
        r.events(
            format!("a channel of lava in {}", dimension.id()),
            within(&events, Area::new(at(-3, 0, -10), at(10, 3, -8))),
        );
        // Spread on open ground slows by chance where it rises, so only where it ends is compared.
        let mut reached = Vec::new();
        for x in -9..=9 {
            reached.push(w.block(at(x, 1, 13))?);
        }
        for z in 4..=22 {
            reached.push(w.block(at(0, 1, z))?);
        }
        r.exact(format!("where open lava ends in {}", dimension.id()), reached);
    }
    Ok(())
}

/// Pistons and sand in the highest and the lowest layers.
pub fn build_limits(w: &mut World, r: &mut Report) -> Result<()> {
    for dimension in [Dimension::Overworld, Dimension::TheNether] {
        let kind = dimension.kind();
        let (low, high) = (kind.min_y - ORIGIN.y, kind.max_y() - ORIGIN.y);
        for (end, top) in [("top", true), ("bottom", false)] {
            let (a, b) = if top { (high - 8, high) } else { (low, low + 8) };
            w.reset(&Setup { dimension, ..Setup::new((-2, a, -2), (28, b, 2)) })?;
            // The piston `gap` blocks from the end, a block before it, power behind it.
            for gap in 0..4 {
                let x = 4 * gap;
                for (z, piston) in [(0, "piston"), (2, "sticky_piston")] {
                    let (y, facing, into) = if top { (high - gap, "up", 1) } else { (low + gap, "down", -1) };
                    w.put(&[(at(x, y, z), &format!("{piston}[facing={facing},extended=false]"), "")])?;
                    if gap > 0 {
                        w.put(&[(at(x, y + into, z), "white_wool", "")])?;
                    }
                    w.set(at(x + 1, y, z), "redstone_block")?;
                    w.tick(6)?;
                    w.set(at(x + 1, y, z), "air")?;
                }
            }
            // Sand let go in the last layers.
            for gap in 0..3 {
                let x = 18 + 4 * gap;
                if top {
                    w.put(&[(at(x, high - 6, 0), "stone", "")])?;
                    w.set(at(x, high - gap, 0), "sand")?;
                } else {
                    w.set(at(x, low + gap, 0), "sand")?;
                }
            }
            w.tick(140)?;
            let events = w.changes()?;
            r.events(format!("the {end} of {}", dimension.id()), events);
        }
    }
    Ok(())
}

/// Sand dropped into end portals from many heights: what lands in the tick it leaves is there
/// twice.
pub fn end_portal_sand(w: &mut World, r: &mut Report) -> Result<()> {
    let columns = 48;
    let setup = Setup::new((-2, 0, -2), (3 * columns, 54, 2));
    w.reset(&setup)?;
    for c in 0..columns {
        w.put(&[(at(3 * c, 0, 0), "stone", ""), (at(3 * c, 1, 0), "end_portal", "")])?;
        w.set(at(3 * c, 3 + c, 0), "sand")?;
    }
    let samples = w.sample(100, 1, setup.area, false)?;
    for c in 0..columns {
        let there = |id: &str| -> Vec<usize> {
            let here = |s: &Vec<crate::bench::Seen>| {
                s.iter().any(|e| e.id == id && (e.pos[0] - 3.0 * c as f64 - 0.5).abs() < 1.5)
            };
            samples.iter().enumerate().filter(|(_, s)| here(s)).map(|(t, _)| t + 1).collect()
        };
        let (sand, item) = (there("falling_block"), there("item"));
        // A dropped item is thrown by chance, so only when it comes is compared.
        let row = (sand.first().copied(), sand.last().copied(), item.first().copied());
        r.exact(format!("sand from {} up: first and last seen, and an item first seen", 2 + c), row);
    }
    let events = w.changes()?;
    r.events("the blocks about the portals", events);
    Ok(())
}

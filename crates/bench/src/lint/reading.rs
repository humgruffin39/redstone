//! A comparator reads a container through a solid block only while that block has power below 15.

use super::{Finding, Machine, Rule, place};
use anyhow::Result;
use rdk_core::data::flags;
use rdk_core::{BlockState, Dir, Pos};

/// Whether the block at `from` can by itself keep the block at `to` at full strength for long.
/// Observers, buttons and levers are left out, since they are used to override a reading on
/// purpose.
fn powers(s: &BlockState, from: Pos, to: Pos) -> bool {
    match s.short_name() {
        // `facing` points at the repeater's input.
        "repeater" => s.get("facing").and_then(Dir::parse).is_some_and(|d| from.offset(d.opposite()) == to),
        "redstone_torch" | "redstone_wall_torch" => from.above() == to,
        _ => false,
    }
}

pub fn look(m: &Machine) -> Result<Vec<Finding>> {
    let has = |p: Pos, flag: u32| {
        m.design.try_get(p).and_then(|s| m.data.id_of(s).ok()).is_some_and(|id| m.data.state(id).has(flag))
    };
    let mut all: Vec<[Pos; 4]> = Vec::new();
    for (p, s) in m.design.solid().filter(|(_, s)| s.short_name() == "comparator") {
        let Some(back) = s.get("facing").and_then(Dir::parse) else { continue };
        let (cover, holds) = (p.offset(back), p.offset_n(back, 2));
        if has(cover, flags::ANALOG) || !has(cover, flags::CONDUCTOR) || !has(holds, flags::ANALOG) {
            continue;
        }
        let around = Dir::ALL.iter().map(|d| cover.offset(*d)).filter(|q| *q != p && *q != holds);
        let mut by = around.filter(|q| m.design.try_get(*q).is_some_and(|s| powers(s, *q, cover)));
        all.extend(by.next().map(|by| [p, cover, holds, by]));
    }
    let Some(&[p, cover, holds, by]) = all.first() else { return Ok(Vec::new()) };
    let name = |p: Pos| m.design.get(p).short_name();
    let (what, power) = (name(holds), name(by));
    Ok(vec![Finding {
        rule: Rule::CoveredReading,
        sure: false,
        says: format!(
            "the comparator at {} reads the {what} at {} through the block at {}; while the {power} at {} is on, that \
             block has 15 and the comparator gives 15 whatever the {what} holds{}",
            place(p),
            place(holds),
            place(cover),
            place(by),
            if all.len() > 1 { "; the others alike" } else { "" }
        ),
        check: format!(
            "unless that is meant, `test` with the {what} empty and the {power} on: the comparator must stay off"
        ),
        at: all.iter().map(|a| a[0]).collect(),
    }])
}

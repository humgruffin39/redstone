//! The steps of a plan as operations that run on either side, so the real game can try them.

use super::site::PACE;
use super::{Act, Step};
use crate::{Op, slots_of};
use rdk_core::Volume;
use rdk_core::nbt::to_snbt;
use rdk_schematic::materials::in_flight;

/// The operations that carry out `steps` on `design`, resting `pause` ticks between parts.
///
/// The bench picks its own click for each block, so this tries the order and its updates and not
/// the places to stand. Buckets are written as the block they leave, and items go in without their
/// components.
pub fn ops(design: &Volume, steps: &[Step], pause: u32) -> Vec<Op> {
    let mut out = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let at = s.at;
        match (&s.act, &s.hand) {
            // More of the same item goes onto the block that is there.
            (Act::Place { item }, Some(h)) if h.block == at => {
                out.push(Op::Use { at, face: Some(h.face), item: Some(item.clone()), sneak: h.sneak });
            }
            (Act::Place { .. }, _) => out.push(Op::Place { at, state: s.makes.clone() }),
            (Act::Use { item, times }, h) => {
                let (at, face, sneak) = h.as_ref().map_or((at, None, false), |h| (h.block, Some(h.face), h.sneak));
                for n in 0..*times {
                    if n > 0 {
                        out.push(Op::Tick { n: PACE as u32 });
                    }
                    out.push(Op::Use { at, face, item: item.clone(), sneak });
                }
            }
            (Act::Pour { .. }, _) => out.push(Op::Set { at, state: s.makes.clone(), strict: false }),
            // A composter holds no items, only how full it is.
            (Act::Fill { .. }, _) if s.makes.contains("composter") => {
                out.push(Op::Set { at, state: s.makes.clone(), strict: false });
            }
            (Act::Fill { .. }, _) => {
                for slot in design.block_entities.get(&at).map(slots_of).unwrap_or_default() {
                    out.push(Op::Insert { at, item: slot.item, count: Some(slot.count), slot: Some(slot.slot) });
                }
            }
            (Act::Remove, _) => out.push(Op::Mine { at, tool: None }),
            (Act::Entity { .. }, _) => {}
        }
        let same = steps.get(i + 1).is_some_and(|n| n.at == at);
        out.push(Op::Tick { n: if same { PACE as u32 } else { pause } });
    }
    for e in design.entities.iter().filter(|e| !in_flight(&e.id)) {
        out.push(Op::Summon { entity: e.id.clone(), pos: e.pos, nbt: e.nbt.as_ref().map(to_snbt) });
    }
    out
}

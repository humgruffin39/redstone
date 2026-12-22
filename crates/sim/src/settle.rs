//! What loading a world from before 1.13 does to the states the flattening could not know from the
//! block alone: how fences, panes, stairs, wire and chests join their neighbours (`UpgradeData`).

use crate::Sim;
use crate::blocks::P;
use crate::level::{UPDATE_LIMIT, flag};
use crate::world::Data;
use rdk_core::data::StateId;
use rdk_core::{Axis, Dir, Pos};

/// `UpgradeData.BlockFixers.BLACKLIST` without the signs, which it holds by their classes.
const UNTOUCHED: [&str; 9] = [
    "observer",
    "nether_portal",
    "anvil",
    "chipped_anvil",
    "damaged_anvil",
    "dragon_egg",
    "gravel",
    "sand",
    "red_sand",
];

impl Sim {
    /// Mirrors `UpgradeData.upgradeInside` for the blocks at these positions, in their order. The
    /// leaves' distances are the schematic's to know.
    pub fn settle_flattened(&mut self, at: &[Pos]) {
        for &pos in at {
            let old = self.get(pos);
            let mut state = old;
            for dir in Dir::ALL {
                state = self.settled_shape(state, pos, dir);
            }
            self.update_or_destroy(old, state, pos, flag::CLIENTS | flag::KNOWN_SHAPE, UPDATE_LIMIT);
        }
    }

    fn settled_shape(&mut self, s: StateId, pos: Pos, dir: Dir) -> StateId {
        let npos = pos.offset(dir);
        let ns = self.get(npos);
        let block = self.p.data.to_state(s);
        let name = block.short_name();
        if UNTOUCHED.contains(&name) || name.ends_with("_concrete_powder") || name.ends_with("_sign") {
            return s;
        }
        match name {
            "chest" | "trapped_chest" => self.settled_chest(s, pos, dir, npos, ns),
            "pumpkin_stem" | "melon_stem" => {
                let fruit = name.trim_end_matches("_stem");
                if self.age(s) != 7 || !self.p.data.to_state(ns).is(fruit) {
                    return s;
                }
                // A fruit above or below has no facing to give; the game fails to load such a chunk.
                let attached = rdk_core::BlockState::new(&format!("attached_{name}")).with("facing", dir.name());
                self.p.data.id_of(&attached).unwrap_or(s)
            }
            _ => self.update_shape(s, pos, dir, npos, ns),
        }
    }

    /// `UpgradeData.BlockFixers.CHEST`: two single chests side by side become one.
    fn settled_chest(&mut self, s: StateId, pos: Pos, dir: Dir, npos: Pos, ns: StateId) -> StateId {
        let single = |sim: &Sim, s: StateId| sim.p.text(s, P::Type) == "single";
        if self.p.block(ns) != self.p.block(s) || dir.axis() == Axis::Y || !single(self, s) || !single(self, ns) {
            return s;
        }
        let facing = self.p.dir(s, P::Facing);
        if dir.axis() == facing.axis() || facing != self.p.dir(ns, P::Facing) {
            return s;
        }
        let (own, other) = if dir == facing.clockwise() { ("left", "right") } else { ("right", "left") };
        let joined = self.p.with_text(ns, P::Type, other);
        self.set_block_limit(npos, joined, flag::CLIENTS | flag::KNOWN_SHAPE, UPDATE_LIMIT);
        // `ChestBlockEntity.swapContents`: the halves of a double chest changed sides in 1.13.
        let items =
            |sim: &Sim, p: Pos| sim.bes.get(p).map(|b| b.data.clone()).filter(|d| matches!(d, Data::Container(_)));
        if matches!(facing, Dir::North | Dir::East)
            && let (Some(mine), Some(theirs)) = (items(self, pos), items(self, npos))
        {
            for (p, data) in [(npos, mine), (pos, theirs)] {
                if let Some(be) = self.bes.get_mut(p) {
                    be.data = data;
                }
            }
        }
        self.p.with_text(s, P::Type, own)
    }
}

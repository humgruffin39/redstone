use crate::Sim;
use crate::blocks::Kind;
use crate::fluids::FluidKind;
use crate::level::flag;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use std::collections::{HashSet, VecDeque};

const MAX_DEPTH: i32 = 6;
const MAX_COUNT: i32 = 65;

#[derive(PartialEq, Eq)]
enum Node {
    Accept,
    Skip,
}

impl Sim {
    pub(crate) fn sponge_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        if self.block(old) != self.block(s) {
            self.sponge_try_absorb(pos);
        }
    }

    pub(crate) fn wet_sponge_on_place(&mut self, pos: Pos) {
        if self.dimension_type().water_evaporates {
            let Some(b) = self.p.data.block_index("minecraft:sponge") else { return };
            self.set_block(pos, self.p.default_of(b), flag::ALL);
            // The sound's pitch.
            self.random.next_float();
        }
    }

    pub(crate) fn sponge_try_absorb(&mut self, pos: Pos) {
        if self.sponge_remove_water(pos) {
            let Some(b) = self.p.data.block_index("minecraft:wet_sponge") else { return };
            self.set_block(pos, self.p.default_of(b), flag::CLIENTS);
        }
    }

    fn sponge_remove_water(&mut self, start: Pos) -> bool {
        let mut nodes = VecDeque::from([(start, 0)]);
        let mut visited = HashSet::new();
        let mut count = 0;
        while let Some((at, depth)) = nodes.pop_front() {
            if !visited.insert(at) {
                continue;
            }
            if self.sponge_node(start, at) == Node::Skip {
                continue;
            }
            count += 1;
            if count >= MAX_COUNT {
                return count > 1;
            }
            if depth < MAX_DEPTH {
                for d in Dir::ALL {
                    nodes.push_back((at.offset(d), depth + 1));
                }
            }
        }
        count > 1
    }

    fn sponge_node(&mut self, start: Pos, at: Pos) -> Node {
        if at == start {
            return Node::Accept;
        }
        let s = self.get(at);
        if !self.fluid_at(at).is_some_and(|f| f.kind == FluidKind::Water) {
            return Node::Skip;
        }
        let p = self.p.clone();
        let info = p.info(s);
        // `BucketPickup.pickupBlock` without a user gives nothing for a barrier.
        if info.is_a("BucketPickup") && !info.is_a("BarrierBlock") && self.pickup(at).is_some() {
            return Node::Accept;
        }
        if self.p.kind(s) == Kind::Liquid {
            self.set_block(at, self.air(), flag::ALL);
        } else {
            let id = info.id.as_str();
            if !["minecraft:kelp", "minecraft:kelp_plant", "minecraft:seagrass", "minecraft:tall_seagrass"]
                .contains(&id)
            {
                return Node::Skip;
            }
            self.drop_at(at, s);
            self.set_block(at, self.air(), flag::ALL);
        }
        Node::Accept
    }
}

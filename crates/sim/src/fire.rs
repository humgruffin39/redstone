//! Fire, as `BaseFireBlock`, `FireBlock` and `SoulFireBlock`: the state fire takes where it is
//! lit, whether it can stay, a nether portal lit inside an empty frame, and a dispenser's flint
//! and steel. How fire spreads and burns out is drawn from the game's randomness each tick and is
//! noted, not copied.

use crate::Sim;
use crate::level::flag;
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use rdk_core::{Axis, Dir, Pos};

impl Sim {
    /// `FireBlock.canBurn`: waterlogged blocks never take fire.
    pub(crate) fn can_burn(&self, s: StateId) -> bool {
        self.p.data.get(s, "waterlogged") != Some("true") && self.p.info(s).ignite > 0
    }

    fn soul_fire_base(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:soul_fire_base_blocks")
    }

    /// `BaseFireBlock.getState`: soul fire on soul blocks, else fire facing what it can burn.
    pub(crate) fn fire_state(&self, pos: Pos) -> Option<StateId> {
        let below = self.get(pos.below());
        if self.soul_fire_base(below) {
            let b = self.p.data.block_index("minecraft:soul_fire")?;
            return Some(self.p.default_of(b));
        }
        let b = self.p.data.block_index("minecraft:fire")?;
        Some(self.fire_block_state(self.p.default_of(b), pos))
    }

    /// `FireBlock.getStateForPlacement(level, pos)`: with nothing below to burn on, it clings to
    /// the sides it can burn.
    pub(crate) fn fire_block_state(&self, fire: StateId, pos: Pos) -> StateId {
        let below = self.get(pos.below());
        let mut s = fire;
        if !self.can_burn(below) && !self.sturdy_at(pos.below(), Dir::Up) {
            for (d, name) in [(Dir::North, "north"), (Dir::East, "east"), (Dir::South, "south"), (Dir::West, "west"), (Dir::Up, "up")] {
                let v = if self.can_burn(self.get(pos.offset(d))) { "true" } else { "false" };
                s = self.p.data.with(s, name, v);
            }
        }
        s
    }

    /// `FireBlock.canSurvive` and `SoulFireBlock.canSurvive`.
    pub(crate) fn fire_can_survive(&self, s: StateId, pos: Pos) -> bool {
        if self.p.info(s).id == "minecraft:soul_fire" {
            return self.soul_fire_base(self.get(pos.below()));
        }
        self.sturdy_at(pos.below(), Dir::Up) || Dir::ALL.iter().any(|&d| self.can_burn(self.get(pos.offset(d))))
    }

    /// `BaseFireBlock.canBePlacedAt`: open air where fire could stay or that a portal frame holds.
    fn fire_can_be_placed(&self, pos: Pos) -> bool {
        if !self.is_air(self.get(pos)) {
            return false;
        }
        if self.fire_state(pos).is_some_and(|s| self.fire_can_survive(s, pos)) {
            return true;
        }
        // `isPortal`: next to a frame block, and an empty frame around; which way it looks
        // first does not change whether one is found.
        Dir::ALL.iter().any(|&d| self.p.info(self.get(pos.offset(d))).has_tag("minecraft:nether_portal_frame"))
            && self.find_empty_portal(pos, Axis::X).is_some()
    }

    /// `BaseFireBlock.onPlace`, then `FireBlock.onPlace`'s tick of random delay.
    pub(crate) fn fire_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        let fire = self.p.info(s).id == "minecraft:fire";
        if self.block(old) != self.block(s) {
            if let Some(shape) = self.find_empty_portal(pos, Axis::X) {
                self.create_portal_blocks(&shape);
            } else if !self.fire_can_survive(s, pos) {
                self.remove_block(pos, false);
            } else if fire {
                self.note(pos, "burns; how fire spreads and goes out is drawn from the game's randomness and not simulated");
            }
        }
        if fire {
            // RANDOM: `FireBlock.getFireTickDelay(level.getRandom())`: `30 + random.nextInt(10)`,
            // the delay of the fire's tick, which is not simulated.
            self.random.next_int(10);
        }
    }

    /// `FireBlock.updateShape` and `SoulFireBlock.updateShape`.
    pub(crate) fn fire_update_shape(&self, s: StateId, pos: Pos) -> StateId {
        if !self.fire_can_survive(s, pos) {
            return self.air();
        }
        if self.p.info(s).id == "minecraft:soul_fire" {
            return self.p.default_of(self.block(s));
        }
        // `getStateWithAge`: the state fire would take here now, keeping its age.
        match self.fire_state(pos) {
            Some(n) if self.p.info(n).id == "minecraft:fire" => {
                self.p.data.with(n, "age", self.p.data.get(s, "age").unwrap_or("0"))
            }
            Some(n) => n,
            None => s,
        }
    }

    /// The flint and steel `OptionalDispenseItemBehavior`: lights fire, a campfire or candle, or
    /// TNT in front, and wears the flint and steel by one when it does.
    pub(crate) fn dispense_flint(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let front = pos.offset(facing);
        let s = self.get(front);
        let info = self.p.info(s);
        let unlit = |k: &str| self.p.data.get(s, k) == Some("false");
        let lights = (info.has_tag("minecraft:campfires") || info.has_tag("minecraft:candles"))
            && unlit("lit")
            && unlit("waterlogged")
            || info.has_tag("minecraft:candle_cakes") && unlit("lit");
        let done = if self.fire_can_be_placed(front) {
            match self.fire_state(front) {
                Some(f) => self.set_block(front, f, flag::ALL),
                None => false,
            };
            true
        } else if lights {
            self.set_block(front, self.p.data.with(s, "lit", "true"), flag::ALL);
            true
        } else if self.p.kind(s) == crate::blocks::Kind::Tnt {
            if self.prime_tnt(front, false) {
                self.remove_block(front, false);
                true
            } else {
                false
            }
        } else {
            false
        };
        if done { self.wear(pos, st) } else { Some(st) }
    }

    /// `ItemStack.hurtAndBreak` by one: the damage goes up, and the item breaks at its most.
    fn wear(&mut self, pos: Pos, st: Stack) -> Option<Stack> {
        let max = self.p.data.item(&st.item).map_or(0, |i| i.max_damage);
        if max <= 0 {
            return Some(st);
        }
        let mut comps = match st.components.as_deref().map(from_snbt) {
            Some(Ok(Nbt::Compound(m))) => m,
            _ => Default::default(),
        };
        if comps.contains_key("minecraft:enchantments") {
            self.note(pos, "wears an enchanted item; whether unbreaking spares it is random");
        }
        let damage = match comps.get("minecraft:damage") {
            Some(Nbt::Int(n)) => *n,
            _ => 0,
        } + 1;
        if damage >= max {
            return (st.count > 1).then(|| Stack { count: st.count - 1, ..st });
        }
        comps.insert("minecraft:damage".to_string(), Nbt::Int(damage));
        Some(Stack { components: Some(to_snbt(&Nbt::Compound(comps))), ..st })
    }
}

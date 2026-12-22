//! Fire, as `BaseFireBlock`, `FireBlock` and `SoulFireBlock`: the state fire takes where it is
//! lit, whether it can stay, a nether portal lit inside an empty frame, and a dispenser's flint
//! and steel. Fire's tick, which ages it, burns its neighbours away and spreads it, draws from the
//! level's generator as the game does; rain puts it out and keeps it from spreading.

use crate::Sim;
use crate::dimension::Dimension;
use crate::level::flag;
use crate::vibration::{Context, GameEvent};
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

    /// `BaseFireBlock.inPortalDimension`.
    fn in_portal_dimension(&self) -> bool {
        self.rules.dimension != Dimension::TheEnd
    }

    /// `BaseFireBlock.canBePlacedAt`: open air where fire could stay or that a portal frame holds.
    /// `level_facing` is whether `forwardDirection` is horizontal.
    pub(crate) fn fire_can_be_placed(&mut self, pos: Pos, level_facing: bool) -> bool {
        if !self.is_air(self.get(pos)) {
            return false;
        }
        if self.fire_state(pos).is_some_and(|s| self.fire_can_survive(s, pos)) {
            return true;
        }
        // `isPortal`: next to a frame block, and an empty frame around.
        let framed = |d: &Dir| self.p.info(self.get(pos.offset(*d))).has_tag("minecraft:nether_portal_frame");
        if !self.in_portal_dimension() || !Dir::ALL.iter().any(framed) {
            return false;
        }
        if !level_facing {
            // RANDOM: `Direction.Plane.HORIZONTAL.getRandomAxis`. Which way it looks first does not
            // change whether a frame is found.
            self.random.next_int(2);
        }
        self.find_empty_portal(pos, Axis::X).is_some()
    }

    /// `BaseFireBlock.onPlace`, then `FireBlock.onPlace`'s tick of random delay.
    pub(crate) fn fire_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        let fire = self.p.info(s).id == "minecraft:fire";
        if self.block(old) != self.block(s) {
            let shape = if self.in_portal_dimension() { self.find_empty_portal(pos, Axis::X) } else { None };
            if let Some(shape) = shape {
                self.create_portal_blocks(&shape);
            } else if !self.fire_can_survive(s, pos) {
                self.remove_block(pos, false);
            }
        }
        if fire {
            let delay = self.fire_tick_delay();
            self.schedule(pos, self.block(s), delay, crate::ticks::priority::NORMAL);
        }
    }

    /// `FireBlock.getFireTickDelay(level.getRandom())`.
    fn fire_tick_delay(&mut self) -> i32 {
        30 + self.random.next_int(10)
    }

    /// `Difficulty.getId` of the world's difficulty.
    pub(crate) fn difficulty_id(&self) -> i32 {
        match self.p.data.settings.difficulty.as_str() {
            "easy" => 1,
            "normal" => 2,
            "hard" => 3,
            _ => 0,
        }
    }

    /// `ServerLevel.canSpreadFireAround`: a player within the game rule's radius, or any
    /// distance at -1. Random and fire ticks only run near a player, so one is taken to be close.
    pub(crate) fn can_spread_fire_around(&self) -> bool {
        let radius = self.p.data.settings.game_rule("fire_spread_radius_around_player").and_then(|v| v.parse::<i32>().ok());
        radius != Some(0)
    }

    /// `FireBlock.getBurnOdds` and `getIgniteOdds(state)`: nothing waterlogged burns.
    fn fire_odds(&self, s: StateId, burn: bool) -> i32 {
        if self.p.data.get(s, "waterlogged") == Some("true") {
            return 0;
        }
        let info = self.p.info(s);
        if burn { info.burn } else { info.ignite }
    }

    /// `FireBlock.getStateWithAge`.
    fn fire_with_age(&self, pos: Pos, age: i32) -> Option<StateId> {
        let st = self.fire_state(pos)?;
        Some(if self.p.info(st).id == "minecraft:fire" { self.p.data.with(st, "age", &age.to_string()) } else { st })
    }

    /// `FireBlock.tick`. Fire in or beside the rain may go out; else it ages, dies without fuel,
    /// burns its neighbours away and spreads to the air around (not into the rain), every draw from
    /// the level's generator.
    pub(crate) fn fire_tick(&mut self, s: StateId, pos: Pos) {
        let delay = self.fire_tick_delay();
        self.schedule(pos, self.block(s), delay, crate::ticks::priority::NORMAL);
        if !self.can_spread_fire_around() {
            return;
        }
        if !self.fire_can_survive(s, pos) {
            // The game goes on with the state it had.
            self.remove_block(pos, false);
        }
        self.chance(pos, "fire ages, burns and spreads by chance");
        let infiniburn = self.p.info(self.get(pos.below())).has_tag("minecraft:infiniburn_overworld");
        let age = self.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        // RANDOM: `random.nextFloat() < 0.2F + age * 0.03F`, only in the rain.
        if !infiniburn
            && self.is_raining()
            && self.is_near_rain(pos)
            && self.random.next_float() < 0.2 + age as f32 * 0.03
        {
            self.chance(pos, "the rain put fire out");
            self.remove_block(pos, false);
            return;
        }
        let new_age = (age + self.random.next_int(3) / 2).min(15);
        if age != new_age {
            self.set_block(pos, self.p.data.with(s, "age", &new_age.to_string()), flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
        }
        if !infiniburn {
            // `isValidFireLocation`.
            if !Dir::ALL.iter().any(|&d| self.can_burn(self.get(pos.offset(d)))) {
                if !self.sturdy_at(pos.below(), Dir::Up) || age > 3 {
                    self.remove_block(pos, false);
                }
                return;
            }
            if age == 15 && self.random.next_int(4) == 0 && !self.can_burn(self.get(pos.below())) {
                self.remove_block(pos, false);
                return;
            }
        }
        // `INCREASED_FIRE_BURNOUT`, set by the biome.
        let burnout = self.rules.increased_fire_burnout;
        let extra = if burnout { -50 } else { 0 };
        for (d, chance) in [(Dir::East, 300), (Dir::West, 300), (Dir::Down, 250), (Dir::Up, 250), (Dir::North, 300), (Dir::South, 300)] {
            self.fire_burn_out(pos.offset(d), chance + extra, age);
        }
        let difficulty = self.difficulty_id();
        for xx in -1..=1 {
            for zz in -1..=1 {
                for yy in -1..=4 {
                    if xx == 0 && yy == 0 && zz == 0 {
                        continue;
                    }
                    let rate = if yy > 1 { 100 + (yy - 1) * 100 } else { 100 };
                    let test = Pos::new(pos.x + xx, pos.y + yy, pos.z + zz);
                    // `getIgniteOdds(level, pos)`: air beside something that catches.
                    if !self.is_air(self.get(test)) {
                        continue;
                    }
                    let ignite = Dir::ALL.iter().map(|&d| self.fire_odds(self.get(test.offset(d)), false)).max().unwrap_or(0);
                    if ignite <= 0 {
                        continue;
                    }
                    let mut odds = (ignite + 40 + difficulty * 7) / (age + 30);
                    if burnout {
                        odds /= 2;
                    }
                    if odds > 0 && self.random.next_int(rate) <= odds && (!self.is_raining() || !self.is_near_rain(test)) {
                        let spread_age = (age + self.random.next_int(5) / 4).min(15);
                        if let Some(st) = self.fire_with_age(test, spread_age) {
                            self.set_block(test, st, flag::ALL);
                        }
                    }
                }
            }
        }
    }

    /// `FireBlock.checkBurnOut`: the block burns away, to fire or to nothing; TNT is lit.
    fn fire_burn_out(&mut self, pos: Pos, chance: i32, age: i32) {
        let old = self.get(pos);
        let odds = self.fire_odds(old, true);
        if self.random.next_int(chance) >= odds {
            return;
        }
        if self.random.next_int(age + 10) < 5 && !self.is_raining_at(pos) {
            let new_age = (age + self.random.next_int(5) / 4).min(15);
            if let Some(st) = self.fire_with_age(pos, new_age) {
                self.set_block(pos, st, flag::ALL);
            }
        } else {
            self.remove_block(pos, false);
        }
        if self.p.info(old).is_a("TntBlock") {
            self.prime_tnt(pos, None);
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
        // `FlintAndSteelDispenseItemBehavior.tryIgniteExplosiveEntities`: a sulfur cube with an
        // explosive block comes first.
        let done = if self.light_sulfur_cube_in(front) {
            true
        } else if self.fire_can_be_placed(front, facing.is_horizontal()) {
            match self.fire_state(front) {
                Some(f) => self.set_block(front, f, flag::ALL),
                None => false,
            };
            self.game_event_at(GameEvent::BlockPlace, front, Context::default());
            true
        } else if self.can_light(s) {
            self.set_block(front, self.p.data.with(s, "lit", "true"), flag::ALL);
            self.game_event_at(GameEvent::BlockChange, front, Context::default());
            true
        } else if self.p.kind(s) == crate::blocks::Kind::Tnt {
            if self.prime_tnt(front, None) {
                self.remove_block(front, false);
                true
            } else {
                false
            }
        } else {
            // `setSuccess(true)` stands where there is nothing to light: the item wears all the same.
            true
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
        if !crate::mob::equipment::damageable(self, &st) {
            return Some(st);
        }
        // `processDurabilityChange`: unbreaking may spare it, on the level's generator.
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let change = self.ench_durability_change(&st, 1, c);
        if change == 0 {
            return Some(st);
        }
        let damage = (match comps.get("minecraft:damage") {
            Some(Nbt::Int(n)) => *n,
            _ => 0,
        } + change)
            .min(max);
        if damage >= max {
            return (st.count > 1).then(|| Stack { count: st.count - 1, ..st });
        }
        comps.insert("minecraft:damage".to_string(), Nbt::Int(damage));
        Some(Stack { components: Some(to_snbt(&Nbt::Compound(comps))), ..st })
    }
}

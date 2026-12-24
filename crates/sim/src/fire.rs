use crate::Sim;
use crate::dimension::Dimension;
use crate::level::flag;
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::{Axis, Dir, Pos};

impl Sim {
    pub(crate) fn can_burn(&self, s: StateId) -> bool {
        self.p.data.get(s, "waterlogged") != Some("true") && self.p.info(s).ignite > 0
    }

    fn soul_fire_base(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:soul_fire_base_blocks")
    }

    pub(crate) fn fire_state(&self, pos: Pos) -> Option<StateId> {
        let below = self.get(pos.below());
        if self.soul_fire_base(below) {
            let b = self.p.data.block_index("minecraft:soul_fire")?;
            return Some(self.p.default_of(b));
        }
        let b = self.p.data.block_index("minecraft:fire")?;
        Some(self.fire_block_state(self.p.default_of(b), pos))
    }

    /// `FireBlock.getStateForPlacement`.
    pub(crate) fn fire_block_state(&self, fire: StateId, pos: Pos) -> StateId {
        let below = self.get(pos.below());
        let mut s = fire;
        if !self.can_burn(below) && !self.sturdy_at(pos.below(), Dir::Up) {
            for (d, name) in [
                (Dir::North, "north"),
                (Dir::East, "east"),
                (Dir::South, "south"),
                (Dir::West, "west"),
                (Dir::Up, "up"),
            ] {
                let v = if self.can_burn(self.get(pos.offset(d))) { "true" } else { "false" };
                s = self.p.data.with(s, name, v);
            }
        }
        s
    }

    pub(crate) fn fire_can_survive(&self, s: StateId, pos: Pos) -> bool {
        if self.p.info(s).id == "minecraft:soul_fire" {
            return self.soul_fire_base(self.get(pos.below()));
        }
        self.sturdy_at(pos.below(), Dir::Up) || Dir::ALL.iter().any(|&d| self.can_burn(self.get(pos.offset(d))))
    }

    fn in_portal_dimension(&self) -> bool {
        self.rules.dimension != Dimension::TheEnd
    }

    /// `level_facing` is whether `forwardDirection` is horizontal.
    pub(crate) fn fire_can_be_placed(&mut self, pos: Pos, level_facing: bool) -> bool {
        if !self.is_air(self.get(pos)) {
            return false;
        }
        if self.in_bounds(pos) && self.fire_state(pos).is_some_and(|s| self.fire_can_survive(s, pos)) {
            return true;
        }
        let framed = |d: &Dir| self.p.info(self.get(pos.offset(*d))).has_tag("minecraft:nether_portal_frame");
        if !self.in_portal_dimension() || !Dir::ALL.iter().any(framed) {
            return false;
        }
        if !level_facing {
            // `getRandomAxis`. Which way the game looks first does not change whether a
            // frame is found.
            self.random.next_int(2);
        }
        self.find_empty_portal(pos, Axis::X).is_some()
    }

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

    fn fire_tick_delay(&mut self) -> i32 {
        30 + self.random.next_int(10)
    }

    pub(crate) fn difficulty_id(&self) -> i32 {
        match self.difficulty() {
            "easy" => 1,
            "normal" => 2,
            "hard" => 3,
            _ => 0,
        }
    }

    /// Random and fire ticks only run near a player, so one is taken to be within any radius but 0.
    pub(crate) fn can_spread_fire_around(&self) -> bool {
        let radius = self.game_rule("fire_spread_radius_around_player").and_then(|v| v.parse::<i32>().ok());
        radius != Some(0)
    }

    fn fire_odds(&self, s: StateId, burn: bool) -> i32 {
        if self.p.data.get(s, "waterlogged") == Some("true") {
            return 0;
        }
        let info = self.p.info(s);
        if burn { info.burn } else { info.ignite }
    }

    fn fire_with_age(&self, pos: Pos, age: i32) -> Option<StateId> {
        let st = self.fire_state(pos)?;
        Some(if self.p.info(st).id == "minecraft:fire" { self.p.data.with(st, "age", &age.to_string()) } else { st })
    }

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
        let infiniburn = self.p.info(self.get(pos.below())).has_tag(self.dimension_type().infiniburn);
        let age = self.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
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
            self.set_block(
                pos,
                self.p.data.with(s, "age", &new_age.to_string()),
                flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS,
            );
        }
        if !infiniburn {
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
        let burnout = self.rules.increased_fire_burnout;
        let extra = if burnout { -50 } else { 0 };
        for (d, chance) in
            [(Dir::East, 300), (Dir::West, 300), (Dir::Down, 250), (Dir::Up, 250), (Dir::North, 300), (Dir::South, 300)]
        {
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
                    if !self.is_air(self.get(test)) {
                        continue;
                    }
                    let ignite =
                        Dir::ALL.iter().map(|&d| self.fire_odds(self.get(test.offset(d)), false)).max().unwrap_or(0);
                    if ignite <= 0 {
                        continue;
                    }
                    let mut odds = (ignite + 40 + difficulty * 7) / (age + 30);
                    if burnout {
                        odds /= 2;
                    }
                    if odds > 0
                        && self.random.next_int(rate) <= odds
                        && (!self.is_raining() || !self.is_near_rain(test))
                    {
                        let spread_age = (age + self.random.next_int(5) / 4).min(15);
                        if let Some(st) = self.fire_with_age(test, spread_age) {
                            self.set_block(test, st, flag::ALL);
                        }
                    }
                }
            }
        }
    }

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

    pub(crate) fn fire_update_shape(&self, s: StateId, pos: Pos) -> StateId {
        if !self.fire_can_survive(s, pos) {
            return self.air();
        }
        if self.p.info(s).id == "minecraft:soul_fire" {
            return self.p.default_of(self.block(s));
        }
        match self.fire_state(pos) {
            Some(n) if self.p.info(n).id == "minecraft:fire" => {
                self.p.data.with(n, "age", self.p.data.get(s, "age").unwrap_or("0"))
            }
            Some(n) => n,
            None => s,
        }
    }

    /// Returns whether it lit something, which wears the item by one.
    pub(crate) fn dispense_flint(&mut self, pos: Pos, facing: Dir, st: &mut Stack) -> bool {
        let front = pos.offset(facing);
        let s = self.get(front);
        let done = if self.light_sulfur_cube_in(front) {
            true
        } else if self.fire_can_be_placed(front, facing.is_horizontal()) {
            if let Some(f) = self.fire_state(front) {
                self.set_block(front, f, flag::ALL);
            }
            self.game_event_at(GameEvent::BlockPlace, front, Context::default());
            true
        } else if self.can_light(s) {
            self.set_block(front, self.p.data.with(s, "lit", "true"), flag::ALL);
            self.game_event_at(GameEvent::BlockChange, front, Context::default());
            true
        } else if self.p.kind(s) == crate::blocks::Kind::Tnt && self.prime_tnt(front, None) {
            self.remove_block(front, false);
            true
        } else {
            false
        };
        if done {
            self.hurt_and_break_unowned(st, 1, pos);
        }
        done
    }
}

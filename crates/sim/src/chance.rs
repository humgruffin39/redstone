//! Random ticks, as `ServerLevel.tickChunk` gives them, and what blocks do with one
//! (`randomTick`). Every draw comes from the level's generator in the game's order; see
//! [`random`](crate::random) for why the results still only match the game in their odds.
//!
//! Chunks are taken in order of their coordinates: the game walks its ticking chunks in the order
//! of its chunk map, which the simulator cannot know. The weather is clear and the biome
//! temperate, so `tickPrecipitation` freezes, snows and fills nothing; it still takes its draws.

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// `ChangeOverTimeBlock.SCAN_DISTANCE`.
const SCAN: i32 = 4;

impl Sim {
    /// `ServerChunkCache.tickChunks` and `ServerLevel.tickChunk` for every chunk the simulator
    /// holds blocks in.
    pub(crate) fn random_ticks(&mut self) {
        let speed = self.rules.random_tick_speed;
        let sections = self.world.ticking_sections();
        for (cx, cz) in self.world.chunks() {
            let (min_x, min_z) = (cx * 16, cz * 16);
            for _ in 0..speed {
                if self.random.next_int(48) == 0 {
                    // `tickPrecipitation`: nothing happens in clear weather in a temperate biome.
                    self.tick_positions.next(min_x, 0, min_z, 15);
                }
            }
            if speed <= 0 {
                continue;
            }
            for &(sx, sy, sz) in sections.iter().filter(|s| s.0 == cx && s.2 == cz) {
                let min_y = sy * 16;
                for _ in 0..speed {
                    let (x, y, z) = self.tick_positions.next(min_x, min_y, min_z, 15);
                    let pos = Pos::new(x, y, z);
                    debug_assert_eq!((x >> 4, y >> 4, z >> 4), (sx, sy, sz));
                    let s = self.get(pos);
                    if self.p.has_flag(s, rdk_core::data::flags::RANDOM_TICKS) {
                        self.random_tick(s, pos);
                    }
                    // Then the fluid of the state found: only lava ticks at random.
                    if self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava) {
                        self.fluid_random_tick(s, pos);
                    }
                }
            }
        }
    }

    /// `BlockState.randomTick`, by the class that declares it.
    fn random_tick(&mut self, s: StateId, pos: Pos) {
        let p = self.p.clone();
        let info = p.info(s);
        let Some(class) = info.declarer("randomTick") else { return };
        match class {
            // Only a door's lower half weathers, taking the upper with it by its shape update.
            "WeatheringCopperDoorBlock" if self.p.data.get(s, "half") != Some("lower") => {}
            // A chest weathers from its left or single half, when nobody has it open; nobody does
            // in the simulator.
            "WeatheringCopperChestBlock" if self.p.data.get(s, "type") == Some("right") => {}
            c if c.starts_with("Weathering") => self.change_over_time(s, pos),
            "RedStoneOreBlock" => {
                if self.p.flag(s, P::Lit) {
                    self.chance(pos, "redstone ore went dark at a random tick");
                    self.set_block(pos, self.p.with_flag(s, P::Lit, false), flag::ALL);
                }
            }
            "CactusBlock" => self.cactus_grow(s, pos),
            "SugarCaneBlock" => self.cane_grow(s, pos),
            "LeavesBlock" => {
                // `decaying`: no draw, but only a random tick finds it.
                if self.p.data.get(s, "persistent") == Some("false") && self.p.data.get(s, "distance") == Some("7") {
                    self.chance(pos, "leaves decayed at a random tick");
                    self.drop_at(pos, s);
                    self.remove_block(pos, false);
                }
            }
            "FarmlandBlock" => self.farmland_moisture(s, pos),
            "BuddingAmethystBlock" => self.amethyst_grow(pos),
            "NetherWartBlock" => {
                let age = self.age(s);
                if age < 3 && self.random.next_int(10) == 0 {
                    self.chance(pos, "nether wart grew at a random tick");
                    self.set_block(pos, self.with_age(s, age + 1), flag::CLIENTS);
                }
            }
            "CocoaBlock" => {
                if self.random.next_int(5) == 0 {
                    let age = self.age(s);
                    if age < 2 {
                        self.chance(pos, "cocoa grew at a random tick");
                        self.set_block(pos, self.with_age(s, age + 1), flag::CLIENTS);
                    }
                }
            }
            "GrowingPlantHeadBlock" => self.plant_head_grow(s, pos),
            // `LiquidBlock.randomTick`: the fluid's random tick.
            "LiquidBlock" => self.fluid_random_tick(s, pos),
            _ => self.note(pos, "ticks at random in a way the simulator does not copy yet"),
        }
    }

    fn age(&self, s: StateId) -> i32 {
        self.p.data.get(s, "age").and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    fn with_age(&self, s: StateId, age: i32) -> StateId {
        self.p.data.with(s, "age", &age.to_string())
    }

    /// `ChangeOverTimeBlock.changeOverTime` for copper.
    fn change_over_time(&mut self, s: StateId, pos: Pos) {
        if self.random.next_float() >= 0.05688889f32 {
            return;
        }
        let Some(own) = weather_age(self.p.info(s)) else { return };
        let Some(next) = self.next_weathered(s) else { return };
        // `findBlocksInManhattan(pos, 4)`: whether any is younger decides alone, so the order of
        // the walk does not matter.
        let (mut same, mut older) = (0, 0);
        for dx in -SCAN..=SCAN {
            for dy in -SCAN..=SCAN {
                for dz in -SCAN..=SCAN {
                    if dx.abs() + dy.abs() + dz.abs() > SCAN || (dx, dy, dz) == (0, 0, 0) {
                        continue;
                    }
                    let n = self.get(Pos::new(pos.x + dx, pos.y + dy, pos.z + dz));
                    let info = self.p.info(n);
                    if !info.is_a("ChangeOverTimeBlock") {
                        continue;
                    }
                    let Some(age) = weather_age(info) else { continue };
                    if age < own {
                        return;
                    }
                    if age > own { older += 1 } else { same += 1 }
                }
            }
        }
        let chance = (older + 1) as f32 / (older + same + 1) as f32;
        let modifier = if own == 0 { 0.75f32 } else { 1.0 };
        if self.random.next_float() < chance * chance * modifier {
            self.chance(pos, "copper weathered at a random tick");
            self.set_block(pos, next, flag::ALL);
        }
    }

    /// `WeatheringCopper.getNext`: the next block of the line, with the same property values.
    fn next_weathered(&self, s: StateId) -> Option<StateId> {
        let id = &self.p.info(s).id;
        let name = id.trim_start_matches("minecraft:");
        let next = if let Some(rest) = name.strip_prefix("exposed_") {
            format!("weathered_{rest}")
        } else if let Some(rest) = name.strip_prefix("weathered_") {
            format!("oxidized_{rest}")
        } else if name.starts_with("oxidized_") || name.starts_with("waxed_") {
            return None;
        } else if name == "copper_block" {
            "exposed_copper".to_string()
        } else {
            format!("exposed_{name}")
        };
        let b = self.p.data.block_index(&format!("minecraft:{next}"))?;
        // `withPropertiesOf`.
        let mut out = self.p.default_of(b);
        for (k, _) in &self.p.info(s).props {
            if let Some(v) = self.p.data.get(s, k) {
                out = self.p.data.with(out, k, v);
            }
        }
        Some(out)
    }

    /// `CactusBlock.randomTick`.
    fn cactus_grow(&mut self, s: StateId, pos: Pos) {
        let above = pos.above();
        if !self.is_air(self.get(above)) {
            return;
        }
        let this = self.block(s);
        let age = self.age(s);
        let mut height = 1;
        while self.is(self.get(pos.offset_n(Dir::Down, height)), this) {
            height += 1;
            if height == 3 && age == 15 {
                return;
            }
        }
        let default = self.p.default_of(this);
        if age == 8 && self.class_can_survive(default, above) != Some(false) {
            let chance = if height >= 3 { 0.25 } else { 0.1 };
            if self.random.next_double() <= chance
                && let Some(flower) = self.p.data.block_index("minecraft:cactus_flower")
            {
                self.chance(above, "a cactus flower grew at a random tick");
                self.set_block(above, self.p.default_of(flower), flag::ALL);
            }
        } else if age == 15 && height < 3 {
            self.chance(above, "cactus grew at a random tick");
            self.set_block(above, default, flag::ALL);
            let reset = self.with_age(s, 0);
            self.set_block(pos, reset, flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::INVISIBLE);
            // `level.neighborChanged(aboveBlock, above, ...)` runs the cactus's own
            // `neighborChanged`, which does nothing.
        }
        if age < 15 {
            self.set_block(pos, self.with_age(s, age + 1), flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::INVISIBLE);
        }
    }

    /// `SugarCaneBlock.randomTick`.
    fn cane_grow(&mut self, s: StateId, pos: Pos) {
        if !self.is_air(self.get(pos.above())) {
            return;
        }
        let this = self.block(s);
        let mut height = 1;
        while self.is(self.get(pos.offset_n(Dir::Down, height)), this) {
            height += 1;
        }
        if height < 3 {
            let age = self.age(s);
            if age == 15 {
                self.chance(pos.above(), "sugar cane grew at a random tick");
                self.set_block(pos.above(), self.p.default_of(this), flag::ALL);
                self.set_block(pos, self.with_age(s, 0), flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::INVISIBLE);
            } else {
                self.set_block(pos, self.with_age(s, age + 1), flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::INVISIBLE);
            }
        }
    }

    /// `FarmlandBlock.randomTick`. It never rains in the simulator.
    fn farmland_moisture(&mut self, s: StateId, pos: Pos) {
        let moisture = self.p.data.get(s, "moisture").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        let mut near_water = false;
        'scan: for dx in -4..=4 {
            for dy in 0..=1 {
                for dz in -4..=4 {
                    let at = Pos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                    if self.fluid_at(at).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water) {
                        near_water = true;
                        break 'scan;
                    }
                }
            }
        }
        if !near_water {
            if moisture > 0 {
                self.chance(pos, "farmland dried at a random tick");
                self.set_block(pos, self.p.data.with(s, "moisture", &(moisture - 1).to_string()), flag::CLIENTS);
            } else if !self.p.info(self.get(pos.above())).has_tag("minecraft:maintains_farmland") {
                self.chance(pos, "dry farmland turned to dirt at a random tick");
                self.farmland_to_dirt(s, pos);
            }
        } else if moisture < 7 {
            self.chance(pos, "farmland was watered at a random tick");
            self.set_block(pos, self.p.data.with(s, "moisture", "7"), flag::CLIENTS);
        }
    }

    /// `BuddingAmethystBlock.randomTick`.
    fn amethyst_grow(&mut self, pos: Pos) {
        if self.random.next_int(5) != 0 {
            return;
        }
        let dir = Dir::ALL[self.random.next_int(6) as usize];
        let at = pos.offset(dir);
        let n = self.get(at);
        let id = self.p.info(n).id.as_str();
        let faces = self.p.data.get(n, "facing") == Some(dir.name());
        // `canClusterGrowAtState`: air, or a water source block.
        let empty = self.is_air(n) || id == "minecraft:water" && self.fluid(n).is_some_and(|f| f.amount == 8);
        let next = if empty {
            "minecraft:small_amethyst_bud"
        } else if id == "minecraft:small_amethyst_bud" && faces {
            "minecraft:medium_amethyst_bud"
        } else if id == "minecraft:medium_amethyst_bud" && faces {
            "minecraft:large_amethyst_bud"
        } else if id == "minecraft:large_amethyst_bud" && faces {
            "minecraft:amethyst_cluster"
        } else {
            return;
        };
        let Some(b) = self.p.data.block_index(next) else { return };
        let water = self.fluid(n).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        let st = self.p.data.with(self.p.default_of(b), "facing", dir.name());
        let st = self.p.data.with(st, "waterlogged", if water { "true" } else { "false" });
        self.chance(at, "amethyst grew at a random tick");
        self.set_block(at, st, flag::ALL);
    }

    /// `GrowingPlantHeadBlock.randomTick`.
    fn plant_head_grow(&mut self, s: StateId, pos: Pos) {
        let info = self.p.info(s);
        let p = info.fields.get("growPerTickProbability").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let age = self.age(s);
        if age >= 25 || self.random.next_double() >= p {
            return;
        }
        let Some(grow) = (match info.fields.get("growthDirection").and_then(|v| v.as_str()) {
            Some("up") => Some(Dir::Up),
            Some("down") => Some(Dir::Down),
            _ => None,
        }) else {
            return;
        };
        let at = pos.offset(grow);
        let n = self.get(at);
        let kelp = info.is_a("KelpBlock");
        let can = if kelp { self.p.info(n).id == "minecraft:water" } else { self.is_air(n) };
        if !can {
            return;
        }
        // `getGrowIntoState`: the age goes up by one; cave vines draw their berries.
        let mut new = self.with_age(s, (age + 1) % 26);
        if info.is_a("CaveVinesBlock") {
            let berries = self.random.next_float() < 0.11f32;
            new = self.p.data.with(new, "berries", if berries { "true" } else { "false" });
        }
        self.chance(at, "a plant grew at a random tick");
        self.set_block(at, new, flag::ALL);
    }

    /// `FluidState.randomTick`: lava may set fire around it.
    fn fluid_random_tick(&mut self, _s: StateId, pos: Pos) {
        self.note(pos, "lava can set fire near it at random ticks, which the simulator does not copy yet");
    }
}

/// `WeatheringCopper.getAge`, as the ordinal of the weather state.
fn weather_age(info: &rdk_core::data::BlockInfo) -> Option<u8> {
    let v = info.fields.get("weatherState").or_else(|| info.fields.get("weatheringState"))?.as_str()?;
    Some(match v {
        "unaffected" => 0,
        "exposed" => 1,
        "weathered" => 2,
        "oxidized" => 3,
        _ => return None,
    })
}

//! Random ticks, as `ServerLevel.tickChunk` gives them, and what blocks do with one
//! (`randomTick`). Every draw comes from the level's generator in the game's order; see
//! [`random`](crate::random) for why the results still only match the game in their odds.
//!
//! Chunks are taken in order of their coordinates: the game walks its ticking chunks in the order
//! of its chunk map, which the simulator knows only with [`Rules::chunks`](crate::Rules::chunks),
//! and then follows. Before them, `tickThunder` runs for every
//! chunk, and each chunk's ticks start with `tickPrecipitation`'s; see [`weather`](crate::weather).

use crate::Sim;
use crate::blocks::P;
use crate::causes::{Via, What};
use crate::level::flag;
use crate::vibration::{Context, GameEvent};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// `ChangeOverTimeBlock.SCAN_DISTANCE`.
const SCAN: i32 = 4;

impl Sim {
    /// `ServerChunkCache.tickChunks` for every chunk the simulator holds blocks in: each
    /// chunk's `ServerLevel.tickThunder` (as a spawning chunk), then each chunk's `tickChunk`.
    /// With [`Rules::natural_spawning`](crate::Rules::natural_spawning) and a player to spawn
    /// for, the spawning chunks are the game's, shuffled and spawned in, and the custom spawners
    /// tick last.
    pub(crate) fn random_ticks(&mut self) {
        let speed = self.rules.random_tick_speed;
        let spawning = self.rules.natural_spawning;
        let ticking = self.chunks.on;
        let held = self.world.chunks();
        if (spawning || ticking) && self.player_indices().into_iter().any(|p| !self.is_spectator(p)) {
            self.as_work("spawning around players", Sim::tick_spawning_chunks);
        } else {
            if spawning {
                self.note(Pos::default(), "natural spawning is on, but there is no player to spawn mobs around");
            }
            if !ticking {
                self.count_inhabited_time();
                for &(cx, cz) in &held {
                    self.as_work("thunder", |s| s.tick_thunder(cx, cz));
                }
            }
        }
        let chunks = if ticking { self.chunks.block_ticking() } else { held };
        self.tick_chunks(chunks, speed);
        if spawning {
            self.as_work("the spawners of patrols, phantoms, cats, sieges and traders", Sim::tick_custom_spawners);
        }
    }

    /// `ServerLevel.tickChunk` for each chunk: the weather, then the random ticks.
    fn tick_chunks(&mut self, chunks: Vec<(i32, i32)>, speed: i32) {
        for (cx, cz) in chunks {
            let (min_x, min_z) = (cx * 16, cz * 16);
            for _ in 0..speed {
                // RANDOM: `this.random.nextInt(48) == 0`.
                if self.random.next_int(48) == 0 {
                    // RANDOM: `this.getBlockRandomPos(minX, 0, minZ, 15)` (`randValue`).
                    let (x, y, z) = self.tick_positions.next(min_x, 0, min_z, 15);
                    let pos = Pos::new(x, y, z);
                    self.as_start(Via::Weather, pos, What::Weather, |sim| sim.tick_precipitation(pos));
                }
            }
            if speed <= 0 {
                continue;
            }
            for sy in self.min_y() >> 4..=self.max_y() >> 4 {
                // `section.isRandomlyTicking()`, as the section is now: snow or ice the weather
                // just made, or a block an earlier section's tick put here, counts.
                if !self.world.section_ticking((cx, sy, cz)) {
                    continue;
                }
                let (sx, sz) = (cx, cz);
                let min_y = sy * 16;
                for _ in 0..speed {
                    let (x, y, z) = self.tick_positions.next(min_x, min_y, min_z, 15);
                    let pos = Pos::new(x, y, z);
                    debug_assert_eq!((x >> 4, y >> 4, z >> 4), (sx, sy, sz));
                    let s = self.world.get(pos);
                    if self.p.has_flag(s, rdk_core::data::flags::RANDOM_TICKS) {
                        self.count_ticker(crate::meter::Work::RandomTick, pos, s);
                        let what = What::RandomTicked { block: self.block(s) };
                        self.as_start(Via::Random, pos, what, |sim| sim.random_tick(s, pos));
                    }
                    // Then the fluid of the state found: only lava ticks at random.
                    if self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava) {
                        self.count_ticker(crate::meter::Work::RandomTick, pos, s);
                        let what = What::RandomTicked { block: self.block(s) };
                        self.as_start(Via::Random, pos, what, |sim| sim.fluid_random_tick(s, pos));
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
            // A chest weathers from its left or single half, when nobody has it open.
            "WeatheringCopperChestBlock"
                if self.p.data.get(s, "type") == Some("right")
                    || self.bes.get(pos).is_none()
                    || !self.chest_users(pos).is_empty() => {}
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
            // `BeetrootBlock` and `TorchflowerCropBlock` skip a third of their ticks.
            "BeetrootBlock" | "TorchflowerCropBlock" => {
                if self.random.next_int(3) != 0 {
                    self.crop_grow(s, pos);
                }
            }
            "CropBlock" => self.crop_grow(s, pos),
            "PitcherCropBlock" => {
                let speed = self.growth_speed(self.block(s), pos);
                if self.random.next_int((25.0f32 / speed) as i32 + 1) == 0 && self.pitcher_grow(s, pos, 1) {
                    self.chance(pos, "a pitcher crop grew at a random tick");
                }
            }
            "StemBlock" => self.stem_grow(s, pos),
            "SweetBerryBushBlock" => {
                let age = self.age(s);
                if age < 3 && self.random.next_int(5) == 0 && self.raw_brightness(pos.above(), 0) >= 9 {
                    self.chance(pos, "a sweet berry bush grew at a random tick");
                    let grown = self.with_age(s, age + 1);
                    self.set_block(pos, grown, flag::CLIENTS);
                    self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(grown));
                }
            }
            "SaplingBlock" => {
                if self.max_local_raw_brightness(pos.above()) >= 9 && self.random.next_int(7) == 0 {
                    self.chance(pos, "a sapling grew at a random tick");
                    self.advance_tree(s, pos);
                }
            }
            "MangrovePropaguleBlock" => {
                if self.p.data.get(s, "hanging") != Some("true") {
                    if self.random.next_int(7) == 0 {
                        self.chance(pos, "a mangrove propagule grew at a random tick");
                        self.advance_tree(s, pos);
                    }
                } else if self.age(s) != 4 {
                    // Ripening on its own, every random tick.
                    self.set_block(pos, self.with_age(s, self.age(s) + 1), flag::CLIENTS);
                }
            }
            "BambooSaplingBlock" => {
                if self.random.next_int(3) == 0
                    && self.is_air(self.get(pos.above()))
                    && self.raw_brightness(pos.above(), 0) >= 9
                    && let Some(bamboo) = self.p.data.block_index("minecraft:bamboo")
                {
                    self.chance(pos.above(), "bamboo grew from its shoot at a random tick");
                    let st = self.p.data.with(self.p.default_of(bamboo), "leaves", "small");
                    self.set_block(pos.above(), st, flag::ALL);
                }
            }
            "BambooStalkBlock" => {
                if self.p.data.get(s, "stage") == Some("0")
                    && self.random.next_int(3) == 0
                    && self.is_air(self.get(pos.above()))
                    && self.raw_brightness(pos.above(), 0) >= 9
                {
                    let height = self.bamboo_height_below(pos) + 1;
                    if height < 16 {
                        self.chance(pos.above(), "bamboo grew at a random tick");
                        self.bamboo_grow(s, pos, height);
                    }
                }
            }
            "IceBlock" => {
                let dampening = self.p.data.state(s).dampening as i32;
                if self.block_light(pos) > 11 - dampening {
                    self.chance(pos, "ice melted at a random tick");
                    self.ice_melt(s, pos);
                }
            }
            "SnowLayerBlock" => {
                if self.block_light(pos) > 11 {
                    self.chance(pos, "snow melted at a random tick");
                    self.drop_at(pos, s);
                    self.remove_block(pos, false);
                    self.game_event_at(crate::vibration::GameEvent::BlockDestroy, pos, crate::vibration::Context::state(s));
                }
            }
            "MushroomBlock" => self.mushroom_spread(s, pos),
            "ChorusFlowerBlock" => self.chorus_grow(s, pos),
            "SpreadingSnowyBlock" => self.grass_spread(s, pos),
            "EyeblossomBlock" => {
                self.eyeblossom_change(s, pos);
            }
            "FlowerPotBlock" => self.potted_eyeblossom(s, pos),
            "TurtleEggBlock" => self.turtle_egg_tick(s, pos),
            "DriedGhastBlock" => {
                let wet = self.p.data.get(s, "waterlogged") == Some("true");
                let hydration = self.p.data.get(s, "hydration").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                if (wet || hydration > 0) && !self.ticks.has(pos, self.block(s)) {
                    self.schedule(pos, self.block(s), 5000, crate::ticks::priority::NORMAL);
                }
            }
            "NetherPortalBlock" => self.portal_tick(pos),
            "PointedDripstoneBlock" => {
                let r = self.random.next_float();
                self.dripstone_transfer(s, pos, r);
                self.speleothem_random_tick(s, pos);
            }
            "SpeleothemBlock" => self.speleothem_random_tick(s, pos),
            "IcicleBlock" => self.icicle_random_tick(s, pos),
            "VineBlock" => {
                if self.rules.spread_vines && self.random.next_int(4) == 0 {
                    self.vine_grow(s, pos);
                }
            }
            "NyliumBlock" => {
                let above = self.get(pos.above());
                if self.light_dampening_into(s, above, Dir::Up) >= 15
                    && let Some(rack) = self.p.data.block_index("minecraft:netherrack")
                {
                    self.chance(pos, "nylium under a cover turned to netherrack at a random tick");
                    self.set_block(pos, self.p.default_of(rack), flag::ALL);
                }
            }
            // `LiquidBlock.randomTick`: the fluid's random tick.
            "LiquidBlock" => self.fluid_random_tick(s, pos),
            _ => self.note(pos, "ticks at random in a way the simulator does not copy yet"),
        }
    }

    pub(crate) fn age(&self, s: StateId) -> i32 {
        self.p.data.get(s, "age").and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub(crate) fn with_age(&self, s: StateId, age: i32) -> StateId {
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

    /// `FarmlandBlock.randomTick`: water near, or rain on it, keeps it wet.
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
        if !near_water && !self.is_raining_at(pos.above()) {
            if moisture > 0 {
                self.chance(pos, "farmland dried at a random tick");
                self.set_block(pos, self.p.data.with(s, "moisture", &(moisture - 1).to_string()), flag::CLIENTS);
            } else if !self.p.info(self.get(pos.above())).has_tag("minecraft:maintains_farmland") {
                self.chance(pos, "dry farmland turned to dirt at a random tick");
                self.farmland_to_dirt(s, pos, None);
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

    /// `CropBlock.randomTick`.
    fn crop_grow(&mut self, s: StateId, pos: Pos) {
        if self.raw_brightness(pos, 0) < 9 {
            return;
        }
        let age = self.age(s);
        let torchflower = self.p.info(s).is_a("TorchflowerCropBlock");
        // `getMaxAge`: the age property's top, except a torchflower crop's 2, which is the flower.
        let max = if torchflower { 2 } else { self.max_age(s) };
        if age >= max {
            return;
        }
        let speed = self.growth_speed(self.block(s), pos);
        if self.random.next_int((25.0f32 / speed) as i32 + 1) == 0 {
            // `getStateForAge`: the default state at that age.
            let new = if torchflower && age + 1 == 2 {
                self.p.data.block_index("minecraft:torchflower").map(|b| self.p.default_of(b))
            } else {
                Some(self.with_age(self.p.default_of(self.block(s)), age + 1))
            };
            if let Some(new) = new {
                self.chance(pos, "a crop grew at a random tick");
                self.set_block(pos, new, flag::CLIENTS);
            }
        }
    }

    /// The top value of the state's `age` property.
    pub(crate) fn max_age(&self, s: StateId) -> i32 {
        let info = self.p.info(s);
        info.props.iter().find(|(k, _)| k == "age").and_then(|(_, vs)| vs.iter().filter_map(|v| v.parse().ok()).max()).unwrap_or(0)
    }

    /// `CropBlock.getGrowthSpeed`.
    pub(crate) fn growth_speed(&self, this: u32, pos: Pos) -> f32 {
        let mut speed = 1.0f32;
        let below = pos.below();
        for xx in -1..=1 {
            for zz in -1..=1 {
                let st = self.get(Pos::new(below.x + xx, below.y, below.z + zz));
                let mut block_speed = 0.0f32;
                if self.p.info(st).has_tag("minecraft:grows_crops") {
                    block_speed = 1.0;
                    if self.p.data.get(st, "moisture").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) > 0 {
                        block_speed = 3.0;
                    }
                }
                if xx != 0 || zz != 0 {
                    block_speed /= 4.0;
                }
                speed += block_speed;
            }
        }
        let is = |p: Pos| self.is(self.get(p), this);
        let (n, s, w, e) = (pos.offset(Dir::North), pos.offset(Dir::South), pos.offset(Dir::West), pos.offset(Dir::East));
        let horizontal = is(w) || is(e);
        let vertical = is(n) || is(s);
        // Rows both ways, or else any diagonal neighbour, halve the speed.
        let diagonal = || is(w.offset(Dir::North)) || is(e.offset(Dir::North)) || is(e.offset(Dir::South)) || is(w.offset(Dir::South));
        if horizontal && vertical || diagonal() {
            speed /= 2.0;
        }
        speed
    }

    /// `PitcherCropBlock.grow` of the lower half by `increase`; whether it grew.
    pub(crate) fn pitcher_grow(&mut self, s: StateId, pos: Pos, increase: i32) -> bool {
        let age = (self.age(s) + increase).min(4);
        let can = self.pitcher_can_grow(pos, s, age);
        if !can {
            return false;
        }
        let new = self.with_age(s, age);
        self.set_block(pos, new, flag::CLIENTS);
        if age >= 3 {
            self.set_block(pos.above(), self.p.data.with(new, "half", "upper"), flag::ALL);
        }
        true
    }

    /// `StemBlock.randomTick`.
    pub(crate) fn stem_grow(&mut self, s: StateId, pos: Pos) {
        if self.raw_brightness(pos, 0) < 9 {
            return;
        }
        let speed = self.growth_speed(self.block(s), pos);
        if self.random.next_int((25.0f32 / speed) as i32 + 1) != 0 {
            return;
        }
        let age = self.age(s);
        if age < 7 {
            self.chance(pos, "a stem grew at a random tick");
            self.set_block(pos, self.with_age(s, age + 1), flag::CLIENTS);
            return;
        }
        // `Direction.Plane.HORIZONTAL.getRandomDirection`: north, east, south, west.
        let dir = Dir::HORIZONTAL[self.random.next_int(4) as usize];
        let at = pos.offset(dir);
        let info = self.p.info(s);
        let field = |k: &str| info.fields.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let (Some(fruit), Some(stem), Some(support)) = (field("fruit"), field("attachedStem"), field("fruitSupportBlocks")) else {
            return;
        };
        let below = self.get(at.below());
        if self.is_air(self.get(at)) && self.p.info(below).has_tag(support.trim_start_matches('#')) {
            let (Some(fruit), Some(stem)) = (self.p.data.block_index(&fruit), self.p.data.block_index(&stem)) else { return };
            self.chance(at, "a stem grew its fruit at a random tick");
            self.set_block(at, self.p.default_of(fruit), flag::ALL);
            let attached = self.p.data.with(self.p.default_of(stem), "facing", dir.name());
            self.set_block(pos, attached, flag::ALL);
        }
    }

    /// `BambooStalkBlock.getHeightBelowUpToMax`.
    pub(crate) fn bamboo_height_below(&self, pos: Pos) -> i32 {
        let this = self.p.data.block_index("minecraft:bamboo");
        let mut h = 0;
        while h < 16 && this.is_some_and(|b| self.is(self.get(pos.offset_n(Dir::Down, h + 1)), b)) {
            h += 1;
        }
        h
    }

    /// `BambooStalkBlock.growBamboo`.
    pub(crate) fn bamboo_grow(&mut self, s: StateId, pos: Pos, height: i32) {
        let this = self.block(s);
        let below = self.get(pos.below());
        let two_below_pos = pos.offset_n(Dir::Down, 2);
        let two_below = self.get(two_below_pos);
        let leaves_of = |st: StateId| self.p.data.get(st, "leaves").unwrap_or("none").to_string();
        let mut leaves = "none";
        if height >= 1 {
            if !self.is(below, this) || leaves_of(below) == "none" {
                leaves = "small";
            } else {
                leaves = "large";
                if self.is(two_below, this) {
                    self.set_block(pos.below(), self.p.data.with(below, "leaves", "small"), flag::ALL);
                    self.set_block(two_below_pos, self.p.data.with(two_below, "leaves", "none"), flag::ALL);
                }
            }
        }
        let age = if self.p.data.get(s, "age") != Some("1") && !self.is(two_below, this) { 0 } else { 1 };
        // The draw is made only from a height of 11.
        let stage = if (height < 11 || self.random.next_float() >= 0.25f32) && height != 15 { 0 } else { 1 };
        let st = self.p.data.with(self.p.default_of(this), "age", &age.to_string());
        let st = self.p.data.with(st, "leaves", leaves);
        let st = self.p.data.with(st, "stage", &stage.to_string());
        self.set_block(pos.above(), st, flag::ALL);
    }

    /// `IceBlock.melt`: into water, or into nothing where water evaporates.
    pub(crate) fn ice_melt(&mut self, s: StateId, pos: Pos) {
        self.game_event_at(crate::vibration::GameEvent::BlockDestroy, pos, crate::vibration::Context::state(s));
        if self.dimension_type().water_evaporates {
            self.remove_block(pos, false);
            return;
        }
        let water = self.p.t.water;
        self.set_block(pos, self.p.default_of(water), flag::ALL);
        self.neighbor_changed(pos, water, None);
    }

    /// `MushroomBlock.canSpreadTo`: an empty place on a sturdy centre and in light below 13, or on
    /// mycelium and the like in any light, sturdy or not.
    fn mushroom_can_spread_to(&self, pos: Pos) -> bool {
        self.is_air(self.get(pos))
            && (self.p.info(self.get(pos.below())).has_tag("minecraft:overrides_mushroom_light_requirement")
                || self.raw_brightness(pos, 0) < 13
                    && self.sturdy_pos(pos.below(), Dir::Up, rdk_core::data::Support::Center))
    }

    /// `MushroomBlock.randomTick`.
    fn mushroom_spread(&mut self, s: StateId, mut pos: Pos) {
        if self.random.next_int(25) != 0 {
            return;
        }
        // `canSpread`: fewer than five of it in the box around.
        let this = self.block(s);
        let mut max = 5;
        for dx in -4..=4 {
            for dy in -1..=1 {
                for dz in -4..=4 {
                    if self.is(self.get(Pos::new(pos.x + dx, pos.y + dy, pos.z + dz)), this) {
                        max -= 1;
                        if max <= 0 {
                            return;
                        }
                    }
                }
            }
        }
        let step = |sim: &mut Sim, from: Pos| {
            let dx = sim.random.next_int(3) - 1;
            let dy = sim.random.next_int(2) - sim.random.next_int(2);
            let dz = sim.random.next_int(3) - 1;
            Pos::new(from.x + dx, from.y + dy, from.z + dz)
        };
        let mut offset = step(self, pos);
        for _ in 0..4 {
            if self.mushroom_can_spread_to(offset) {
                pos = offset;
            }
            offset = step(self, pos);
        }
        if self.mushroom_can_spread_to(offset) {
            self.chance(offset, "a mushroom spread at a random tick");
            self.set_block(offset, s, flag::CLIENTS);
        }
    }

    /// `ChorusPlantBlock.getStateWithConnections`.
    fn chorus_connections(&self, pos: Pos, plant: u32) -> StateId {
        let flower = self.p.data.block_index("minecraft:chorus_flower");
        let part = |st: StateId| self.is(st, plant) || flower.is_some_and(|f| self.is(st, f));
        let mut st = self.p.default_of(plant);
        for d in Dir::ALL {
            let n = self.get(pos.offset(d));
            let on = part(n) || d == Dir::Down && self.p.info(n).has_tag("minecraft:supports_chorus_plant");
            st = self.p.data.with(st, d.name(), if on { "true" } else { "false" });
        }
        st
    }

    /// `ChorusFlowerBlock.randomTick`.
    fn chorus_grow(&mut self, s: StateId, pos: Pos) {
        let above = pos.above();
        let age = self.age(s);
        if !self.is_air(self.get(above)) || above.y > self.max_y() || age >= 5 {
            return;
        }
        let Some(plant) = self.field_block(s, "plant") else { return };
        let this = self.block(s);
        let empty = |sim: &Self, p: Pos| sim.is_air(sim.get(p));
        // `allNeighborsEmpty`.
        let around = |sim: &Self, p: Pos, ignore: Option<Dir>| {
            Dir::HORIZONTAL.iter().all(|&d| Some(d) == ignore || empty(sim, p.offset(d)))
        };
        let mut up = false;
        let mut on_support = false;
        let below = self.get(pos.below());
        if self.p.info(below).has_tag("minecraft:supports_chorus_flower") {
            up = true;
        } else if self.is(below, plant) {
            let mut height = 1;
            for _ in 0..4 {
                let t = self.get(pos.offset_n(Dir::Down, height + 1));
                if !self.is(t, plant) {
                    on_support = self.p.info(t).has_tag("minecraft:supports_chorus_flower");
                    break;
                }
                height += 1;
            }
            if height < 2 || height <= self.random.next_int(if on_support { 5 } else { 4 }) {
                up = true;
            }
        } else if self.is_air(below) {
            up = true;
        }
        let flower = |sim: &Self, age: i32| sim.with_age(sim.p.default_of(this), age);
        if up && around(self, above, None) && empty(self, pos.offset_n(Dir::Up, 2)) {
            self.chance(above, "a chorus flower grew up at a random tick");
            self.set_block(pos, self.chorus_connections(pos, plant), flag::CLIENTS);
            self.set_block(above, flower(self, age), flag::CLIENTS);
        } else if age < 4 {
            let tries = self.random.next_int(4) + on_support as i32;
            let mut branched = false;
            for _ in 0..tries {
                let d = Dir::HORIZONTAL[self.random.next_int(4) as usize];
                let target = pos.offset(d);
                if empty(self, target) && empty(self, target.below()) && around(self, target, Some(d.opposite())) {
                    self.chance(target, "a chorus flower branched at a random tick");
                    self.set_block(target, flower(self, age + 1), flag::CLIENTS);
                    branched = true;
                }
            }
            if branched {
                self.set_block(pos, self.chorus_connections(pos, plant), flag::CLIENTS);
            } else {
                self.chance(pos, "a chorus flower died at a random tick");
                self.set_block(pos, flower(self, 5), flag::CLIENTS);
            }
        } else {
            self.chance(pos, "a chorus flower died at a random tick");
            self.set_block(pos, flower(self, 5), flag::CLIENTS);
        }
    }

    /// `BlockScanUtils.findBlocks`: the blocks in the box that match, section by section (x,
    /// then z, then y), and in each section by y, then z, then x.
    pub(crate) fn find_blocks_in(&self, lo: Pos, hi: Pos, pred: impl Fn(StateId) -> bool) -> Vec<Pos> {
        let sec = |v: i32| v >> 4;
        let (min_sy, max_sy) = (sec(lo.y).max(sec(self.min_y())), sec(hi.y).min(sec(self.max_y())));
        let mut out = Vec::new();
        for sx in sec(lo.x)..=sec(hi.x) {
            for sz in sec(lo.z)..=sec(hi.z) {
                for sy in min_sy..=max_sy {
                    let (ox, oy, oz) = (sx << 4, sy << 4, sz << 4);
                    for y in lo.y.max(oy)..=hi.y.min(oy + 15) {
                        for z in lo.z.max(oz)..=hi.z.min(oz + 15) {
                            for x in lo.x.max(ox)..=hi.x.min(ox + 15) {
                                let p = Pos::new(x, y, z);
                                if pred(self.get(p)) {
                                    out.push(p);
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// `EyeblossomBlock.Type.spawnTransformParticle`: four draws for the particle's flight.
    fn eyeblossom_particle(&mut self) {
        for _ in 0..4 {
            self.random.next_double();
        }
    }

    /// `EyeblossomBlock.tryChangingState`: open at night, shut by day; each like blossom near
    /// it follows after a delay drawn by its distance.
    pub(crate) fn eyeblossom_change(&mut self, s: StateId, pos: Pos) -> bool {
        let open = self.p.info(s).fields.get("type").and_then(|v| v.as_str()) == Some("open");
        if self.eyeblossom_open(pos).to_boolean(open) == open {
            return false;
        }
        let other = if open { "minecraft:closed_eyeblossom" } else { "minecraft:open_eyeblossom" };
        let Some(other) = self.p.data.block_index(other) else { return false };
        self.chance(pos, "an eyeblossom turned with the time of day; its neighbours follow after delays drawn by chance");
        self.set_block(pos, self.p.default_of(other), flag::ALL);
        self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(s));
        self.eyeblossom_particle();
        let near = self.find_blocks_in(Pos::new(pos.x - 3, pos.y - 2, pos.z - 3), Pos::new(pos.x + 3, pos.y + 2, pos.z + 3), |st| st == s);
        let block = self.block(s);
        for n in near {
            let (dx, dy, dz) = ((n.x - pos.x) as f64, (n.y - pos.y) as f64, (n.z - pos.z) as f64);
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            let delay = self.random.next_int_between((d * 5.0) as i32, (d * 10.0) as i32);
            self.schedule(n, block, delay, crate::ticks::priority::NORMAL);
        }
        true
    }

    /// `FlowerPotBlock.randomTick`: a potted eyeblossom turns alone.
    fn potted_eyeblossom(&mut self, s: StateId, pos: Pos) {
        let id = self.p.info(s).id.as_str();
        let open = id == "minecraft:potted_open_eyeblossom";
        if !open && id != "minecraft:potted_closed_eyeblossom" {
            return;
        }
        if self.eyeblossom_open(pos).to_boolean(open) == open {
            return;
        }
        let other = if open { "minecraft:potted_closed_eyeblossom" } else { "minecraft:potted_open_eyeblossom" };
        let Some(other) = self.p.data.block_index(other) else { return };
        self.chance(pos, "a potted eyeblossom turned with the time of day at a random tick");
        self.set_block(pos, self.p.default_of(other), flag::ALL);
        self.eyeblossom_particle();
    }

    /// `TurtleEggBlock.randomTick`: on sand, eggs crack by the day's hatch chance, then hatch.
    fn turtle_egg_tick(&mut self, s: StateId, pos: Pos) {
        // `shouldUpdateHatchLevel`.
        let odds = self.turtle_egg_hatch_chance(pos);
        if odds <= 0.0 || self.random.next_float() >= odds {
            return;
        }
        if !self.p.info(self.get(pos.below())).has_tag("minecraft:sand") {
            return;
        }
        let hatch = self.p.data.get(s, "hatch").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        // The sound's pitch.
        self.random.next_float();
        if hatch < 2 {
            self.chance(pos, "a turtle egg cracked at a random tick");
            self.set_block(pos, self.p.data.with(s, "hatch", &(hatch + 1).to_string()), flag::CLIENTS);
            self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(s));
        } else {
            self.chance(pos, "turtle eggs hatched at a random tick");
            self.remove_block(pos, false);
            self.game_event_at(crate::vibration::GameEvent::BlockDestroy, pos, crate::vibration::Context::state(s));
            let eggs = self.p.data.get(s, "eggs").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
            for i in 0..eggs {
                // `EntityTypes.TURTLE.create`, with no `finalizeSpawn`; its home is the nest.
                let at = [pos.x as f64 + 0.3 + i as f64 * 0.2, pos.y as f64, pos.z as f64 + 0.3];
                let living = crate::LivingOptions { y_rot: Some(0.0), ..Default::default() };
                let opts = crate::MobOptions { reason: None, age: Some(-24000), living, ..Default::default() };
                if let Some(uid) = self.summon_mob("minecraft:turtle", at, &opts) {
                    self.set_turtle_home(uid, pos, false);
                }
            }
        }
    }

    /// `NetherPortalBlock.randomTick`: where portals may let piglins through (the overworld), the
    /// draw is made only while monsters spawn and the world is not peaceful.
    fn portal_tick(&mut self, pos: Pos) {
        let rule_on = |k: &str| self.game_rule(k) != Some("false");
        let difficulty = self.difficulty_id();
        if !rule_on("spawn_mobs") || !rule_on("spawn_monsters") || difficulty == 0 || !self.dimension_type().nether_portal_spawns_piglins {
            return;
        }
        if self.random.next_int(2000) < difficulty {
            self.chance(pos, "a zombified piglin comes through the portal here, drawn by chance");
            if !self.any_player_close_enough_for_spawning(pos) {
                return;
            }
            let block = self.block(self.get(pos));
            let mut floor = pos;
            while self.block(self.get(floor)) == block {
                floor = floor.below();
            }
            if !self.is_valid_spawn(self.get(floor), "minecraft:zombified_piglin") {
                return;
            }
            let from = crate::mob::item_spawn::FromItem::Nothing;
            let reason = crate::SpawnReason::Structure;
            let spawned = self.spawn_mob_from_item("minecraft:zombified_piglin", floor.above(), reason, false, false, from);
            if let Some(i) = spawned {
                self.entities[i].portal_cooldown = self.dimension_changing_delay(i);
                if let Some(v) = self.entities[i].vehicle.and_then(|v| self.index_of(v)) {
                    self.entities[v].portal_cooldown = self.dimension_changing_delay(v);
                }
            }
        }
    }

    /// `ServerLevel.anyPlayerCloseEnoughForSpawning`: a player within 5 chunks (spectators
    /// count when they load chunks), or one, not a spectator, within 128 blocks of the middle of
    /// the chunk.
    fn any_player_close_enough_for_spawning(&self, pos: Pos) -> bool {
        let (cx, cz) = (pos.x >> 4, pos.z >> 4);
        let spectators_load = self.game_rule("spectators_generate_chunks") != Some("false");
        self.player_indices().into_iter().any(|p| {
            let at = self.entities[p].block_pos();
            let chunks = ((at.x >> 4) - cx).abs().max(((at.z >> 4) - cz).abs());
            let spectator = self.is_spectator(p);
            if chunks <= 5 && (!spectator || spectators_load) {
                return true;
            }
            let (x, z) = ((cx * 16 + 8) as f64 - self.entities[p].pos[0], (cz * 16 + 8) as f64 - self.entities[p].pos[2]);
            !spectator && x * x + z * z < 16384.0
        })
    }

    /// `SpreadingSnowyBlock.canStayAlive`: thin snow on top, or something light passes through.
    fn grass_alive(&self, s: StateId, pos: Pos) -> bool {
        let above = self.get(pos.above());
        if self.p.info(above).id == "minecraft:snow" && self.p.data.get(above, "layers") == Some("1") {
            return true;
        }
        if self.fluid(above).is_some_and(|f| f.amount == 8) {
            return false;
        }
        self.light_dampening_into(s, above, Dir::Up) < 15
    }

    /// `SpreadingSnowyBlock.randomTick`: grass and mycelium die under a cover, and in light
    /// spread to the dirt around.
    fn grass_spread(&mut self, s: StateId, pos: Pos) {
        let Some(base) = self.field_block(s, "baseBlock") else { return };
        if !self.grass_alive(s, pos) {
            self.chance(pos, "grass under a cover died at a random tick");
            self.set_block(pos, self.p.default_of(base), flag::ALL);
            return;
        }
        if self.max_local_raw_brightness(pos.above()) < 9 {
            return;
        }
        let grass = self.p.default_of(self.block(s));
        for _ in 0..4 {
            let dx = self.random.next_int(3) - 1;
            let dy = self.random.next_int(5) - 3;
            let dz = self.random.next_int(3) - 1;
            let test = Pos::new(pos.x + dx, pos.y + dy, pos.z + dz);
            // `canPropagate`: alive there, and no water on top.
            let water_on_top = self.fluid_at(test.above()).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
            if self.is(self.get(test), base) && self.grass_alive(grass, test) && !water_on_top {
                let snowy = self.p.info(self.get(test.above())).has_tag("minecraft:snow");
                self.chance(test, "grass spread at a random tick");
                self.set_block(test, self.p.data.with(grass, "snowy", if snowy { "true" } else { "false" }), flag::ALL);
            }
        }
    }

    // Speleothems: pointed dripstone, sulfur spikes and icicles.

    /// `SpeleothemBlock.isTip`.
    pub(crate) fn speleothem_tip(&self, s: StateId, merged: bool) -> bool {
        let t = self.p.data.get(s, "thickness");
        self.p.info(s).has_tag("minecraft:speleothems") && (t == Some("tip") || merged && t == Some("tip_merge"))
    }

    /// `SpeleothemBlock.isFreeHangingStalactite`.
    fn free_hanging(&self, s: StateId) -> bool {
        self.speleothem_toward(s, Dir::Down)
            && self.p.data.get(s, "thickness") == Some("tip")
            && self.p.data.get(s, "waterlogged") != Some("true")
    }

    /// `SpeleothemBlock.findBlockVertical`: up to `max - 1` steps from `pos` toward `dir`.
    fn find_vertical(
        &self,
        pos: Pos,
        dir: Dir,
        path: impl Fn(&Self, Pos, StateId) -> bool,
        target: impl Fn(&Self, StateId) -> bool,
        max: i32,
    ) -> Option<Pos> {
        let mut p = pos;
        for _ in 1..max {
            p = p.offset(dir);
            let st = self.get(p);
            if target(self, st) {
                return Some(p);
            }
            if !(self.min_y()..=self.max_y()).contains(&p.y) || !path(self, p, st) {
                return None;
            }
        }
        None
    }

    /// `SpeleothemBlock.findTip`.
    fn speleothem_find_tip(&self, s: StateId, pos: Pos, max: i32, merged: bool) -> Option<Pos> {
        if self.speleothem_tip(s, merged) {
            return Some(pos);
        }
        let dir = self.tip_dir(s)?;
        let block = self.block(s);
        self.find_vertical(
            pos,
            dir,
            |sim, _, st| sim.is(st, block) && sim.tip_dir(st) == Some(dir),
            |sim, st| sim.speleothem_tip(st, merged),
            max,
        )
    }

    /// `PointedDripstoneBlock.canDripThrough`: air, or a block that is not solid, holds no fluid
    /// and whose collision shape at `pos` leaves the middle column (4 to 12 pixels) free.
    fn can_drip_through(&self, pos: Pos, st: StateId) -> bool {
        if self.is_air(st) {
            return true;
        }
        if self.p.has_flag(st, rdk_core::data::flags::SOLID_RENDER) || self.fluid(st).is_some() {
            return false;
        }
        let (lo, hi) = (4.0 / 16.0, 12.0 / 16.0);
        let boxes = self.offset_boxes(st, pos, self.p.data.boxes(st).to_vec());
        !boxes.iter().any(|b| b[0] < hi && b[3] > lo && b[1] < 1.0 && b[4] > 0.0 && b[2] < hi && b[5] > lo)
    }

    /// `PointedDripstoneBlock.getFluidAboveStalactite`: the block above the root of the
    /// stalactite, and the fluid it gives (mud gives water, unless water evaporates here).
    fn fluid_above_stalactite(&self, s: StateId, pos: Pos) -> Option<(Pos, Option<crate::fluids::FluidKind>, StateId)> {
        if !self.speleothem_toward(s, Dir::Down) {
            return None;
        }
        let block = self.block(s);
        let root = self.find_vertical(
            pos,
            Dir::Up,
            |sim, _, st| sim.is(st, block) && sim.tip_dir(st) == Some(Dir::Down),
            |sim, st| !sim.is(st, block),
            11,
        )?;
        let above = root.above();
        let st = self.get(above);
        // `FluidState.getType`: only a source is `Fluids.WATER` or `Fluids.LAVA`.
        let fluid = if self.p.info(st).id == "minecraft:mud" && !self.dimension_type().water_evaporates {
            Some(crate::fluids::FluidKind::Water)
        } else {
            self.fluid(st).filter(|f| f.source).map(|f| f.kind)
        };
        Some((above, fluid, st))
    }

    /// `AbstractCauldronBlock.canReceiveStalactiteDrip`.
    fn cauldron_takes(&self, st: StateId, fluid: crate::fluids::FluidKind) -> bool {
        let info = self.p.info(st);
        if info.is_a("CauldronBlock") {
            return true;
        }
        info.is_a("LayeredCauldronBlock")
            && fluid == crate::fluids::FluidKind::Water
            && info.fields.get("precipitationType").and_then(|v| v.as_str()) == Some("rain")
    }

    /// `PointedDripstoneBlock.maybeTransferFluid`: water turns mud above to clay, or a drop is
    /// on its way to a cauldron below.
    fn dripstone_transfer(&mut self, s: StateId, pos: Pos, r: f32) {
        use crate::fluids::FluidKind;
        if r > 0.17578125 || !self.speleothem_toward(s, Dir::Down) || self.is(self.get(pos.above()), self.block(s)) {
            return;
        }
        let Some((at, Some(fluid), source)) = self.fluid_above_stalactite(s, pos) else { return };
        let odds = if fluid == FluidKind::Water { 0.17578125 } else { 0.05859375 };
        if r >= odds {
            return;
        }
        let Some(tip) = self.speleothem_find_tip(s, pos, 11, false) else { return };
        if self.p.info(source).id == "minecraft:mud" && fluid == FluidKind::Water {
            let Some(clay) = self.p.data.block_index("minecraft:clay") else { return };
            let clay = self.p.default_of(clay);
            self.chance(at, "dripstone dried mud into clay at a random tick");
            self.set_block(at, clay, flag::ALL);
            self.push_entities_up(source, clay, at);
            self.game_event_at(GameEvent::BlockChange, at, Context::state(clay));
            return;
        }
        let cauldron = self.find_vertical(
            tip,
            Dir::Down,
            |sim, p, st| sim.can_drip_through(p, st),
            |sim, st| sim.cauldron_takes(st, fluid),
            11,
        );
        if let Some(c) = cauldron {
            self.chance(c, "a drop fell from dripstone toward a cauldron at a random tick");
            let block = self.block(self.get(c));
            self.schedule(c, block, 50 + tip.y - c.y, 0);
        }
    }

    /// `AbstractCauldronBlock.tick`: the drop lands, if a stalactite still drips that fluid here.
    pub(crate) fn cauldron_drip(&mut self, s: StateId, pos: Pos) {
        use crate::fluids::FluidKind;
        let Some(tip) =
            self.find_vertical(pos, Dir::Up, |sim, p, st| sim.can_drip_through(p, st), |sim, st| sim.free_hanging(st), 11)
        else {
            return;
        };
        let Some((_, Some(fluid), _)) = self.fluid_above_stalactite(self.get(tip), tip) else { return };
        if !self.cauldron_takes(s, fluid) {
            return;
        }
        let info = self.p.info(s);
        let new = if info.is_a("CauldronBlock") {
            let id = if fluid == FluidKind::Water { "minecraft:water_cauldron" } else { "minecraft:lava_cauldron" };
            let Some(b) = self.p.data.block_index(id) else { return };
            self.p.default_of(b)
        } else {
            let level = self.p.data.get(s, "level").and_then(|v| v.parse::<i32>().ok()).unwrap_or(3);
            if level >= 3 {
                return;
            }
            self.p.data.with(s, "level", &(level + 1).to_string())
        };
        self.set_block(pos, new, flag::ALL);
        self.game_event_at(GameEvent::BlockChange, pos, Context::state(new));
    }

    /// `SpeleothemBlock.randomTick`.
    fn speleothem_random_tick(&mut self, s: StateId, pos: Pos) {
        if self.random.next_float() >= 0.011377778f32
            || !self.speleothem_toward(s, Dir::Down)
            || self.is(self.get(pos.above()), self.block(s))
        {
            return;
        }
        // `canGrow`: on its own block, dripstone also under a water source, and an icicle only
        // where it does not melt.
        let Some(ground) = self.field_block(s, "blockToGrowOn") else { return };
        if !self.is(self.get(pos.above()), ground) {
            return;
        }
        if self.p.info(s).is_a("PointedDripstoneBlock")
            && !self.fluid_at(pos.offset_n(Dir::Up, 2)).is_some_and(|f| f.source && f.kind == crate::fluids::FluidKind::Water)
        {
            return;
        }
        let icicle = self.p.info(s).is_a("IcicleBlock");
        if icicle && self.icicle_melts(pos) {
            return;
        }
        // `getMaxGrowthLength`.
        let max = match icicle {
            true => 4,
            false if self.p.info(s).is_a("SulfurSpikeBlock") => 2,
            false => 7,
        };
        let Some(tip) = self.speleothem_find_tip(s, pos, max, false) else { return };
        let ts = self.get(tip);
        if self.free_hanging(ts) && self.speleothem_can_tip_grow(s, ts, tip) {
            // `getNaturalGrowthDirections`: up and down by `nextInt(2)`, or an icicle's one way,
            // down, by `nextInt(1)`, which draws as well.
            if self.random.next_int(if icicle { 1 } else { 2 }) == 1 || icicle {
                self.speleothem_grow(s, tip, Dir::Down);
            } else {
                self.stalagmite_grow_below(s, tip);
            }
        }
    }

    /// `IcicleBlock.wouldMelt`: where water evaporates, in block light above 4, or with a block in
    /// `melts_icicle_above` one or two below.
    fn icicle_melts(&self, pos: Pos) -> bool {
        self.dimension_type().water_evaporates
            || self.block_light(pos) > 4
            || (1..=2).any(|n| {
                self.p.info(self.get(pos.offset_n(Dir::Down, n))).has_tag("minecraft:melts_icicle_above")
            })
    }

    /// `IcicleBlock.isStartPos`: hanging from, or standing on, another block than its own.
    pub(crate) fn icicle_starts(&self, s: StateId, pos: Pos) -> bool {
        self.tip_dir(s).is_some_and(|tip| !self.is(self.get(pos.offset(tip.opposite())), self.block(s)))
    }

    /// `IcicleBlock.randomTick`: all but the block it starts from falls or breaks where it melts.
    fn icicle_random_tick(&mut self, s: StateId, pos: Pos) {
        if self.icicle_starts(s, pos) || !self.icicle_melts(pos) {
            self.speleothem_random_tick(s, pos);
            return;
        }
        self.chance(pos, "an icicle melted off at a random tick");
        let falls = !self.speleothem_toward(s, Dir::Up)
            && (!self.speleothem_tip(s, true) || self.is_air(self.get(pos.below())));
        if falls {
            self.spawn_falling_stalactite(s, pos);
        } else {
            self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
        }
    }

    /// `SpeleothemBlock.isUnmergedTipWithDirection`, for the block of `this`.
    fn unmerged_tip(&self, this: StateId, st: StateId, dir: Dir) -> bool {
        self.speleothem_tip(st, false) && self.tip_dir(st) == Some(dir) && self.is(st, self.block(this))
    }

    /// `SpeleothemBlock.canTipGrow`.
    fn speleothem_can_tip_grow(&self, this: StateId, tip_state: StateId, tip: Pos) -> bool {
        let Some(dir) = self.tip_dir(tip_state) else { return false };
        let st = self.get(tip.offset(dir));
        if self.fluid(st).is_some() {
            return false;
        }
        self.is_air(st) || self.unmerged_tip(this, st, dir.opposite())
    }

    /// `SpeleothemBlock.grow`.
    fn speleothem_grow(&mut self, this: StateId, from: Pos, to: Dir) {
        let target = from.offset(to);
        let st = self.get(target);
        // `shouldMergeTips`: icicles that meet stay as they are.
        if self.unmerged_tip(this, st, to.opposite()) && !self.p.info(this).is_a("IcicleBlock") {
            // `createMergedTips`.
            let (down, up) = if self.tip_dir(st) == Some(Dir::Up) { (target.above(), target) } else { (target, target.below()) };
            self.chance(target, "speleothems met at a random tick");
            self.speleothem_create(this, down, Dir::Down, "tip_merge");
            self.speleothem_create(this, up, Dir::Up, "tip_merge");
        } else if self.is_air(st) || self.is(st, self.p.t.water) {
            self.chance(target, "a speleothem grew at a random tick");
            self.speleothem_create(this, target, to, "tip");
        }
    }

    /// `SpeleothemBlock.createSpeleothem`.
    fn speleothem_create(&mut self, this: StateId, pos: Pos, dir: Dir, thickness: &str) {
        let wet = self.fluid_at(pos).is_some_and(|f| f.source && f.kind == crate::fluids::FluidKind::Water);
        let st = self.p.default_of(self.block(this));
        let st = self.p.data.with(st, "vertical_direction", dir.name());
        let st = self.p.data.with(st, "thickness", thickness);
        let st = self.p.data.with(st, "waterlogged", if wet { "true" } else { "false" });
        self.set_block(pos, st, flag::ALL);
    }

    /// `SpeleothemBlock.growStalagmiteBelow`.
    fn stalagmite_grow_below(&mut self, this: StateId, from: Pos) {
        let mut p = from;
        for _ in 0..10 {
            p = p.below();
            let st = self.get(p);
            if self.fluid(st).is_some() {
                return;
            }
            if self.unmerged_tip(this, st, Dir::Up) && self.speleothem_can_tip_grow(this, st, p) {
                self.speleothem_grow(this, p, Dir::Up);
                return;
            }
            // `isWaterAt`: any water.
            let water_below = self.fluid_at(p.below()).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
            if self.speleothem_valid(this, p, Dir::Up) && !water_below {
                self.speleothem_grow(this, p.below(), Dir::Up);
                return;
            }
            // `blocksStalagmiteScan`: dripstone stops where a drop could not pass.
            if self.p.info(this).is_a("PointedDripstoneBlock") && !self.can_drip_through(p, st) {
                return;
            }
        }
    }

    /// `VineBlock.canSpread`: at most four vines in the box around, itself counted.
    fn vine_can_spread(&self, s: StateId, pos: Pos) -> bool {
        let this = self.block(s);
        let mut left = 5;
        for dx in -4..=4 {
            for dy in -1..=1 {
                for dz in -4..=4 {
                    if self.is(self.get(Pos::new(pos.x + dx, pos.y + dy, pos.z + dz)), this) {
                        left -= 1;
                        if left <= 0 {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// The rest of `VineBlock.randomTick`, after its one-in-four draw.
    fn vine_grow(&mut self, s: StateId, pos: Pos) {
        let this = self.block(s);
        let on = |sim: &Self, st: StateId, d: Dir| sim.p.data.get(st, d.name()) == Some("true");
        let face = |sim: &Self, d: Dir| sim.p.data.with(sim.p.default_of(this), d.name(), "true");
        let ok = |sim: &Self, at: Pos, d: Dir| sim.multiface_can_attach(d, at);
        // `Direction.getRandom`: the six in the game's order.
        let dir = Dir::ALL[self.random.next_int(6) as usize];
        let above = pos.above();
        if dir.axis() != rdk_core::Axis::Y && !on(self, s, dir) {
            if !self.vine_can_spread(s, pos) {
                return;
            }
            let test = pos.offset(dir);
            if self.is_air(self.get(test)) {
                let (cw, ccw) = (dir.clockwise(), dir.counter_clockwise());
                let (cw_on, ccw_on) = (on(self, s, cw), on(self, s, ccw));
                let (cw_test, ccw_test) = (test.offset(cw), test.offset(ccw));
                let (at, st) = if cw_on && ok(self, cw_test, cw) {
                    (test, face(self, cw))
                } else if ccw_on && ok(self, ccw_test, ccw) {
                    (test, face(self, ccw))
                } else if cw_on && self.is_air(self.get(cw_test)) && ok(self, pos.offset(cw), dir.opposite()) {
                    (cw_test, face(self, dir.opposite()))
                } else if ccw_on && self.is_air(self.get(ccw_test)) && ok(self, pos.offset(ccw), dir.opposite()) {
                    (ccw_test, face(self, dir.opposite()))
                } else if self.random.next_float() < 0.05 && ok(self, test.above(), Dir::Up) {
                    (test, face(self, Dir::Up))
                } else {
                    return;
                };
                self.chance(at, "a vine spread at a random tick");
                self.set_block(at, st, flag::CLIENTS);
            } else if ok(self, test, dir) {
                self.chance(pos, "a vine took a face at a random tick");
                self.set_block(pos, self.p.data.with(s, dir.name(), "true"), flag::CLIENTS);
            }
            return;
        }
        if dir == Dir::Up && pos.y < self.max_y() {
            if self.vine_supports_at(this, pos, Dir::Up) {
                self.chance(pos, "a vine took its top at a random tick");
                self.set_block(pos, self.p.data.with(s, "up", "true"), flag::CLIENTS);
                return;
            }
            if self.is_air(self.get(above)) {
                if !self.vine_can_spread(s, pos) {
                    return;
                }
                let mut st = s;
                for d in Dir::HORIZONTAL {
                    if self.random.next_bool() || !ok(self, above.offset(d), d) {
                        st = self.p.data.with(st, d.name(), "false");
                    }
                }
                if Dir::HORIZONTAL.iter().any(|&d| on(self, st, d)) {
                    self.chance(above, "a vine grew up at a random tick");
                    self.set_block(above, st, flag::CLIENTS);
                }
                return;
            }
        }
        if pos.y > self.min_y() {
            let below = pos.below();
            let bs = self.get(below);
            if self.is_air(bs) || self.is(bs, this) {
                let before = if self.is_air(bs) { self.p.default_of(this) } else { bs };
                // `copyRandomFaces`.
                let mut after = before;
                for d in Dir::HORIZONTAL {
                    if self.random.next_bool() && on(self, s, d) {
                        after = self.p.data.with(after, d.name(), "true");
                    }
                }
                if before != after && Dir::HORIZONTAL.iter().any(|&d| on(self, after, d)) {
                    self.chance(below, "a vine grew down at a random tick");
                    self.set_block(below, after, flag::CLIENTS);
                }
            }
        }
    }

    /// `FluidState.randomTick`: lava may set fire around it.
    fn fluid_random_tick(&mut self, s: StateId, pos: Pos) {
        if self.fluid(s).is_none_or(|f| f.kind != crate::fluids::FluidKind::Lava) {
            return;
        }
        if !self.can_spread_fire_around() {
            return;
        }
        let lava_lights = |sim: &Self, p: Pos| {
            (sim.min_y()..=sim.max_y()).contains(&p.y)
                && sim.has_chunk_at(p)
                && sim.p.has_flag(sim.get(p), rdk_core::data::flags::IGNITED_BY_LAVA)
        };
        let passes = self.random.next_int(3);
        if passes > 0 {
            let mut test = pos;
            for _ in 0..passes {
                let dx = self.random.next_int(3) - 1;
                let dz = self.random.next_int(3) - 1;
                test = Pos::new(test.x + dx, test.y + 1, test.z + dz);
                if !self.has_chunk_at(test) {
                    return;
                }
                let st = self.get(test);
                if self.is_air(st) {
                    if Dir::ALL.iter().any(|&d| lava_lights(self, test.offset(d))) {
                        if let Some(fire) = self.fire_state(test) {
                            self.chance(test, "lava set fire above it at a random tick");
                            self.set_block(test, fire, flag::ALL);
                        }
                        return;
                    }
                } else if self.p.info(st).has_tag("minecraft:blocks_lava_fire_spread") {
                    return;
                }
            }
        } else {
            for _ in 0..3 {
                let dx = self.random.next_int(3) - 1;
                let dz = self.random.next_int(3) - 1;
                let test = Pos::new(pos.x + dx, pos.y, pos.z + dz);
                if !self.has_chunk_at(test) {
                    return;
                }
                if self.is_air(self.get(test.above())) && lava_lights(self, test) {
                    // `BaseFireBlock.getState(level, testPos)`: worked out for the block it burns.
                    if let Some(fire) = self.fire_state(test) {
                        self.chance(test.above(), "lava set fire beside it at a random tick");
                        self.set_block(test.above(), fire, flag::ALL);
                    }
                }
            }
        }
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

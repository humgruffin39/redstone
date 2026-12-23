//! Shape updates of blocks that have no behaviour of their own in the simulator, chosen by the
//! class whose `updateShape` the block runs: many only wake their water, which the fluid code
//! already does; others drop off when what holds them goes (signs, ladders, lanterns, cake, snow,
//! plants), check again a tick later (cactus, farmland), or count their distance to a log (leaves).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::ticks::priority;
use rdk_core::data::{StateId, Support, flags};
use rdk_core::{Axis, Dir, Pos};

/// Classes whose `updateShape` only schedules a water tick when waterlogged.
pub(crate) const WATER_ONLY: &[&str] = &[
    "BarrierBlock",
    "BaseRailBlock",
    "CandleBlock",
    "ChainBlock",
    "ConduitBlock",
    "CopperGolemStatueBlock",
    "DecoratedPotBlock",
    "DriedGhastBlock",
    "EnderChestBlock",
    "HeavyCoreBlock",
    "LightBlock",
    "LightningRodBlock",
    "MangroveRootsBlock",
    "SculkSensorBlock",
    "SculkShriekerBlock",
    "ShelfBlock",
    "SignBlock",
    "SlabBlock",
    "TrapDoorBlock",
    "WaterloggedTransparentBlock",
];

impl Sim {
    pub(crate) fn solid(&self, pos: Pos) -> bool {
        self.p.has_flag(self.get(pos), flags::SOLID)
    }

    /// `canSurvive`, by the class whose version runs; `None` when the simulator does not know it.
    pub(crate) fn class_can_survive(&self, s: StateId, pos: Pos) -> Option<bool> {
        let info = self.p.info(s);
        let facing = || self.p.dir(s, P::Facing);
        // `Block.canSurvive` is true for blocks that do not override it.
        let Some(class) = info.declarer("canSurvive") else { return Some(true) };
        if let Some(v) = self.nature_can_survive(s, pos) {
            return Some(v);
        }
        Some(match class {
            "WallSignBlock" => self.solid(pos.offset(facing().opposite())),
            "SugarCaneBlock" => {
                let below = self.get(pos.below());
                if self.is(below, self.block(s)) {
                    true
                } else {
                    // The fluid tag `supports_sugar_cane_adjacently` holds water.
                    self.p.info(below).has_tag("minecraft:supports_sugar_cane")
                        && Dir::HORIZONTAL.iter().any(|&d| {
                            let n = pos.below().offset(d);
                            self.fluid_at(n).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
                                || self.p.info(self.get(n)).has_tag("minecraft:supports_sugar_cane_adjacently")
                        })
                }
            }
            "DoublePlantBlock" | "SmallDripleafBlock" if self.p.data.get(s, "half") == Some("upper") => {
                let below = self.get(pos.below());
                self.is(below, self.block(s)) && self.p.data.get(below, "half") == Some("lower")
            }
            "DoublePlantBlock" => self.may_place_on(s, pos.below())?,
            "SmallDripleafBlock" => {
                // `mayPlaceOn`: its own tag, or water source where it stands on a plant's ground.
                let below = self.p.info(self.get(pos.below()));
                below.has_tag("minecraft:supports_small_dripleaf")
                    || self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water && f.source)
                        && below.has_tag("minecraft:supports_vegetation")
            }
            "CandleCakeBlock" | "BannerBlock" => self.solid(pos.below()),
            "WallBannerBlock" => self.solid(pos.offset(facing().opposite())),
            "CeilingHangingSignBlock" => self.sturdy_pos(pos.above(), Dir::Down, Support::Center),
            "BellBlock" => {
                let to = self.bell_connected(s).opposite();
                if to == Dir::Up {
                    self.sturdy_pos(pos.above(), Dir::Down, Support::Center)
                } else {
                    self.sturdy_at(pos.offset(to), to.opposite())
                }
            }
            "StandingSignBlock" | "CakeBlock" => self.solid(pos.below()),
            "LadderBlock" | "BaseCoralWallFanBlock" => self.sturdy_at(pos.offset(facing().opposite()), facing()),
            "TripWireHookBlock" => {
                facing().axis() != Axis::Y && self.sturdy_at(pos.offset(facing().opposite()), facing())
            }
            "LanternBlock" => {
                // `getConnectedDirection(state).getOpposite()`: up for a hanging lantern.
                let d = if self.p.flag(s, P::Hanging) { Dir::Up } else { Dir::Down };
                self.sturdy_pos(pos.offset(d), d.opposite(), Support::Center)
            }
            "BaseCoralPlantTypeBlock" => self.sturdy_at(pos.below(), Dir::Up),
            "BambooStalkBlock" | "BambooSaplingBlock" => {
                self.p.info(self.get(pos.below())).has_tag("minecraft:supports_bamboo")
            }
            "VineBlock" => self.vine_has_faces(self.vine_updated(s, pos)),
            "FarmlandBlock" => {
                let above = self.get(pos.above());
                !self.p.has_flag(above, flags::SOLID) || self.p.info(above).has_tag("minecraft:maintains_farmland")
            }
            "PathBlock" => {
                let above = self.get(pos.above());
                !self.p.has_flag(above, flags::SOLID) || self.p.info(above).is_a("FenceGateBlock")
            }
            "SoulFireBlock" | "FireBlock" => self.fire_can_survive(s, pos),
            "CactusBlock" => {
                for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
                    let np = pos.offset(d);
                    let lava = self.fluid_at(np).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava);
                    if self.solid(np) || lava {
                        return Some(false);
                    }
                }
                let below = self.get(pos.below());
                (self.is(below, self.block(s)) || self.p.info(below).has_tag("minecraft:supports_cactus"))
                    && self.p.kind(self.get(pos.above())) != Kind::Liquid
            }
            "SnowLayerBlock" => {
                let below = self.get(pos.below());
                let info = self.p.info(below);
                if info.has_tag("minecraft:cannot_support_snow_layer") {
                    false
                } else if info.has_tag("minecraft:support_override_snow_layer") {
                    true
                } else {
                    self.collision_face_full(pos.below(), Dir::Up)
                        || self.is(below, self.block(s)) && self.p.int(below, P::Layers) == 8
                }
            }
            "VegetationBlock" => self.may_place_on(s, pos.below())?,
            // `CropBlock.hasSufficientLight`: light 8.
            "CropBlock" => self.raw_brightness(pos, 0) >= 8 && self.may_place_on(s, pos.below())?,
            "PitcherCropBlock" if self.p.data.get(s, "half") == Some("upper") => {
                let below = self.get(pos.below());
                self.is(below, self.block(s)) && self.p.data.get(below, "half") == Some("lower")
            }
            "PitcherCropBlock" => self.raw_brightness(pos, 0) >= 8 && self.may_place_on(s, pos.below())?,
            "TallSeagrassBlock" if self.p.data.get(s, "half") == Some("upper") => {
                let below = self.get(pos.below());
                self.is(below, self.block(s)) && self.p.data.get(below, "half") == Some("lower")
            }
            "TallSeagrassBlock" => {
                self.may_place_on(s, pos.below())?
                    && self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water && f.amount == 8)
            }
            "MangrovePropaguleBlock" if self.p.data.get(s, "hanging") == Some("true") => {
                self.p.info(self.get(pos.above())).has_tag("minecraft:supports_hanging_mangrove_propagule")
            }
            "MangrovePropaguleBlock" | "SeaPickleBlock" | "FrogspawnBlock" => self.may_place_on(s, pos.below())?,
            "MushroomBlock" => {
                let below = self.get(pos.below());
                // `mayPlaceOn`: a solid render shape.
                self.p.info(below).has_tag("minecraft:overrides_mushroom_light_requirement")
                    || self.raw_brightness(pos, 0) < 13 && self.p.has_flag(below, rdk_core::data::flags::SOLID_RENDER)
            }
            "AbstractCrystalClusterBlock" | "ShelfMushroomBlock" => {
                self.sturdy_at(pos.offset(facing().opposite()), facing())
            }
            "CocoaBlock" => self.p.info(self.get(pos.offset(facing()))).has_tag("minecraft:supports_cocoa"),
            "SporeBlossomBlock" => {
                self.sturdy_pos(pos.above(), Dir::Down, Support::Center)
                    && !self.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water)
            }
            "HangingRootsBlock" => self.sturdy_at(pos.above(), Dir::Down),
            "LeafLitterBlock" => self.sturdy_at(pos.below(), Dir::Up),
            "GrindstoneBlock" => true,
            "CandleBlock" => self.sturdy_pos(pos.below(), Dir::Up, Support::Center),
            "GrowingPlantBlock" => {
                let grow = self.growth_dir(s)?;
                let at = pos.offset(grow.opposite());
                let st = self.get(at);
                let attach = match info.declarer("canAttachTo") {
                    None | Some("GrowingPlantBlock") => true,
                    Some("KelpBlock" | "KelpPlantBlock") => {
                        !self.p.info(st).has_tag("minecraft:cannot_support_kelp")
                    }
                    Some(_) => return None,
                };
                let (head, body) = self.plant_parts(s)?;
                attach && (self.is(st, head) || self.is(st, body) || self.sturdy_at(at, grow))
            }
            _ => return None,
        })
    }

    /// `GrowingPlantBlock.growthDirection`.
    fn growth_dir(&self, s: StateId) -> Option<Dir> {
        match self.p.info(s).fields.get("growthDirection")?.as_str()? {
            "up" => Some(Dir::Up),
            "down" => Some(Dir::Down),
            _ => None,
        }
    }

    /// The head and body blocks of a growing plant: `kelp` and `kelp_plant`, and so on.
    fn plant_parts(&self, s: StateId) -> Option<(u32, u32)> {
        let id = self.p.info(s).id.as_str();
        let head = id.strip_suffix("_plant").unwrap_or(id);
        Some((self.p.data.block_index(head)?, self.p.data.block_index(&format!("{head}_plant"))?))
    }

    /// Whether the collision shape of `s` covers its whole face toward `d` (`Block.isFaceFull`).
    /// `Block.isFaceFull(getCollisionShape(..), d)`; a moving piston's shape is its block
    /// entity's.
    /// Whether the collision shape at `pos` touches its face `d` at all.
    fn collision_face_any(&self, pos: Pos, d: Dir) -> bool {
        let s = self.get(pos);
        if self.p.kind(s) == crate::blocks::Kind::MovingPiston {
            return self.sturdy_pos(pos, d, Support::Full);
        }
        match self.p.data.state(s).collision {
            rdk_core::data::Collision::Block => true,
            rdk_core::data::Collision::Empty => false,
            rdk_core::data::Collision::Shape { .. } => self.face(s, d).iter().any(|&row| row != 0),
        }
    }

    pub(crate) fn collision_face_full(&self, pos: Pos, d: Dir) -> bool {
        let s = self.get(pos);
        if self.p.kind(s) == crate::blocks::Kind::MovingPiston {
            return self.sturdy_pos(pos, d, Support::Full);
        }
        match self.p.data.state(s).collision {
            rdk_core::data::Collision::Block => true,
            rdk_core::data::Collision::Empty => false,
            rdk_core::data::Collision::Shape { .. } => self.face(s, d).iter().all(|&row| row == u16::MAX),
        }
    }

    /// `updateShape` for a block the simulator has no kind for, chosen by its class; `None` when
    /// it does not know that class's behaviour.
    pub(crate) fn class_update_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> Option<StateId> {
        if let Some(n) = self.nature_update_shape(s, pos, dir, ns) {
            return Some(n);
        }
        let class = self.p.info(s).declarer("updateShape")?;
        if WATER_ONLY.contains(&class) {
            return Some(s);
        }
        let air = self.air();
        let facing = || self.p.dir(s, P::Facing);
        let survives = |sim: &Self| sim.class_can_survive(s, pos);
        Some(match class {
            "WallSignBlock" | "LadderBlock" | "TripWireHookBlock" | "BaseCoralWallFanBlock" => {
                if dir.opposite() == facing() && !survives(self)? { air } else { s }
            }
            "StandingSignBlock" | "CakeBlock" | "CandleCakeBlock" | "BannerBlock" | "BaseCoralPlantTypeBlock" => {
                if dir == Dir::Down && !survives(self)? { air } else { s }
            }
            // Grindstones, which survive anywhere; levers and buttons have their kinds.
            "FaceAttachedHorizontalDirectionalBlock" => {
                if dir == self.attached_dir(s).opposite() && !survives(self)? { air } else { s }
            }
            "WallBannerBlock" => {
                if dir == facing().opposite() && !survives(self)? { air } else { s }
            }
            "CeilingHangingSignBlock" => {
                if dir == Dir::Up && !survives(self)? { air } else { s }
            }
            "WallHangingSignBlock" => {
                if dir.axis() == facing().clockwise().axis() && !survives(self)? { air } else { s }
            }
            "CreakingHeartBlock" | "BrushableBlock" | "BeehiveBlock" | "JukeboxBlock" => self.be_class_update_shape(s, pos, dir, ns)?,
            "SugarCaneBlock" => {
                if !survives(self)? {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                s
            }
            "DoublePlantBlock" | "SmallDripleafBlock" => self.double_plant_shape(s, pos, dir, ns)?,
            "TripWireBlock" => {
                if dir.axis() == Axis::Y {
                    s
                } else {
                    let v = if self.tripwire_connects(ns, dir) { "true" } else { "false" };
                    self.p.data.with(s, dir.name(), v)
                }
            }
            "CampfireBlock" => {
                if dir == Dir::Down {
                    let hay = self.p.info(ns).id == "minecraft:hay_block";
                    self.p.data.with(s, "signal_fire", if hay { "true" } else { "false" })
                } else {
                    s
                }
            }
            "BellBlock" => self.bell_update_shape(s, pos, dir, pos.offset(dir))?,
            "AbstractBedBlock" => {
                let foot = self.p.data.get(s, "part") == Some("foot");
                let toward = if foot { facing() } else { facing().opposite() };
                if dir != toward {
                    s
                } else if self.is(ns, self.block(s)) && self.p.data.get(ns, "part") != self.p.data.get(s, "part") {
                    self.p.data.with(s, "occupied", self.p.data.get(ns, "occupied").unwrap_or("false"))
                } else {
                    air
                }
            }
            "BambooStalkBlock" => {
                if !survives(self)? {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                let age = |st: StateId| self.p.data.get(st, "age").and_then(|a| a.parse::<i32>().ok()).unwrap_or(0);
                if dir == Dir::Up && self.p.info(ns).id == "minecraft:bamboo" && age(ns) > age(s) {
                    // `cycle(AGE)`: the age runs 0 and 1, so the next is 1.
                    self.p.data.with(s, "age", "1")
                } else {
                    s
                }
            }
            "VineBlock" => {
                if dir == Dir::Down {
                    s
                } else {
                    let n = self.vine_updated(s, pos);
                    if self.vine_has_faces(n) { n } else { air }
                }
            }
            "BambooSaplingBlock" => {
                if !survives(self)? {
                    air
                } else if dir == Dir::Up && self.p.info(ns).id == "minecraft:bamboo" {
                    self.p.default_of(self.block(ns))
                } else {
                    s
                }
            }
            "LanternBlock" => {
                let toward = if self.p.flag(s, P::Hanging) { Dir::Up } else { Dir::Down };
                if dir == toward && !survives(self)? { air } else { s }
            }
            "SnowLayerBlock" | "VegetationBlock" | "SeaPickleBlock" | "FrogspawnBlock" | "SeagrassBlock" => {
                if !survives(self)? { air } else { s }
            }
            "MangrovePropaguleBlock" => {
                // Its own check on what it hangs from, then the sapling's on everything.
                if !survives(self)? { air } else { s }
            }
            "AbstractCrystalClusterBlock" | "ShelfMushroomBlock" => {
                if dir == facing().opposite() && !survives(self)? { air } else { s }
            }
            "CocoaBlock" => {
                if dir == facing() && !survives(self)? { air } else { s }
            }
            "SporeBlossomBlock" | "HangingRootsBlock" => {
                if dir == Dir::Up && !survives(self)? { air } else { s }
            }
            "FlowerPotBlock" => {
                if dir == Dir::Down && !survives(self)? { air } else { s }
            }
            "PitcherCropBlock" => {
                if self.p.data.get(s, "age").and_then(|a| a.parse::<u8>().ok())? >= 3 {
                    self.double_plant_shape(s, pos, dir, ns)?
                } else if survives(self)? {
                    s
                } else {
                    air
                }
            }
            "HugeMushroomBlock" => {
                if self.is(ns, self.block(s)) { self.p.data.with(s, dir.name(), "false") } else { s }
            }
            "AttachedStemBlock" => {
                let info = self.p.info(s);
                let fruit = info.fields.get("fruit").and_then(|v| v.as_str())?;
                if self.p.info(ns).id != fruit && dir == facing() {
                    let stem = info.fields.get("stem").and_then(|v| v.as_str())?;
                    let b = self.p.data.block_index(stem)?;
                    let d = self.p.data.blocks[b as usize].default_state;
                    self.p.data.with(d, "age", "7")
                } else if !survives(self)? {
                    air
                } else {
                    s
                }
            }
            "SoulFireBlock" | "FireBlock" => self.fire_update_shape(s, pos),
            "FarmlandBlock" => {
                if dir == Dir::Up && !survives(self)? {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                s
            }
            "CactusBlock" => {
                if !survives(self)? {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                s
            }
            "GrowingPlantHeadBlock" => {
                let grow = self.growth_dir(s)?;
                let (head, body) = self.plant_parts(s)?;
                let to_body = |sim: &Self| {
                    let b = sim.p.default_of(body);
                    // `CaveVinesBlock.updateBodyAfterConvertedFromHead` keeps the berries.
                    match sim.p.data.get(s, "berries") {
                        Some(v) => sim.p.data.with(b, "berries", v),
                        None => b,
                    }
                };
                if dir == grow.opposite() {
                    if !survives(self)? {
                        self.schedule(pos, head, 1, priority::NORMAL);
                    } else {
                        let n = self.get(pos.offset(grow));
                        if self.is(n, head) || self.is(n, body) {
                            return Some(to_body(self));
                        }
                    }
                }
                if dir == grow && (self.is(ns, head) || self.is(ns, body)) { to_body(self) } else { s }
            }
            "GrowingPlantBodyBlock" => {
                let grow = self.growth_dir(s)?;
                let (head, body) = self.plant_parts(s)?;
                if dir == grow.opposite() && !survives(self)? {
                    self.schedule(pos, body, 1, priority::NORMAL);
                }
                if dir == grow && !self.is(ns, body) && !self.is(ns, head) {
                    // `GrowingPlantHeadBlock.getStateForPlacement(random)`: a random age below 25.
                    let age = self.random.next_int(25);
                    self.chance(pos, "becomes a plant tip of an age drawn by chance");
                    let h = self.p.data.with(self.p.default_of(head), "age", &age.to_string());
                    match self.p.data.get(s, "berries") {
                        Some(v) => self.p.data.with(h, "berries", v),
                        None => h,
                    }
                } else {
                    s
                }
            }
            "NetherPortalBlock" => self.portal_update_shape(s, pos, dir, ns),
            "LeavesBlock" => {
                if self.p.int(s, P::Distance) != self.leaf_distance_at(ns) + 1 {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                s
            }
            _ => return None,
        })
    }

    /// `LeavesBlock.getOptionalDistanceAt`: logs count as 0, other leaves as their distance.
    /// Only leaves carry the 1 to 7 `distance` property, so the class stands in for it.
    pub(crate) fn leaf_distance_at(&self, s: StateId) -> i32 {
        let info = self.p.info(s);
        if info.has_tag("minecraft:prevents_nearby_leaf_decay") {
            0
        } else if info.is_a("LeavesBlock") {
            self.p.int(s, P::Distance)
        } else {
            7
        }
    }

    /// A scheduled tick of a block the simulator has no kind for; false when it does not know it.
    fn vine_has_faces(&self, s: StateId) -> bool {
        ["up", "north", "east", "south", "west"].iter().any(|k| self.p.data.get(s, k) == Some("true"))
    }

    /// `VineBlock.getUpdatedState`: each face it has kept while something holds it there, or the
    /// vine above has the same face. Its top is checked by the top face of the block above, as the
    /// game passes `DOWN` to `isAcceptableNeighbour`.
    fn vine_updated(&self, s: StateId, pos: Pos) -> StateId {
        let mut st = s;
        let on = |st: StateId, k: &str| self.p.data.get(st, k) == Some("true");
        let b = |v: bool| if v { "true" } else { "false" };
        if on(st, "up") {
            st = self.p.data.with(st, "up", b(self.multiface_can_attach(Dir::Down, pos.above())));
        }
        let above = self.get(pos.above());
        let vine_above = self.is(above, self.block(s));
        for (d, k) in [(Dir::North, "north"), (Dir::East, "east"), (Dir::South, "south"), (Dir::West, "west")] {
            if on(st, k) {
                let held = self.multiface_can_attach(d, pos.offset(d)) || vine_above && on(above, k);
                st = self.p.data.with(st, k, b(held));
            }
        }
        st
    }

    /// `DoublePlantBlock.updateShape`: off with its other half, or when it cannot stay.
    fn double_plant_shape(&self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> Option<StateId> {
        let lower = self.p.data.get(s, "half") == Some("lower");
        let same_other_half = self.is(ns, self.block(s)) && self.p.data.get(ns, "half") != self.p.data.get(s, "half");
        Some(if dir.axis() == Axis::Y && lower == (dir == Dir::Up) && !same_other_half {
            self.air()
        } else if !self.class_can_survive(s, pos)? {
            // The lower half's own check on its ground, then `VegetationBlock.updateShape`.
            self.air()
        } else {
            s
        })
    }

    /// `mayPlaceOn`: whether a plant may stand on what is at `at`, by the class that decides it.
    fn may_place_on(&self, s: StateId, at: Pos) -> Option<bool> {
        use crate::fluids::FluidKind;
        let info = self.p.info(s);
        let ground = self.get(at);
        let has = |tag: &str| self.p.info(ground).has_tag(tag);
        // A tag a block keeps in a field, written `#namespace:path`.
        let field_tag = |name: &str| info.fields.get(name).and_then(|v| v.as_str()?.strip_prefix('#'));
        let water_source = |p: Pos| self.fluid_at(p).is_some_and(|f| f.kind == FluidKind::Water && f.source);
        Some(match info.declarer("mayPlaceOn") {
            Some("VegetationBlock") | None => has("minecraft:supports_vegetation"),
            Some("CropBlock" | "PitcherCropBlock") => has("minecraft:supports_crops"),
            Some("AzaleaBlock") => has("minecraft:supports_azalea"),
            Some("DryVegetationBlock") => has("minecraft:supports_dry_vegetation"),
            Some("NetherSproutsBlock") => has("minecraft:supports_nether_sprouts"),
            Some("NetherWartBlock") => has("minecraft:supports_nether_wart"),
            Some("WitherRoseBlock") => has("minecraft:supports_wither_rose"),
            Some("MangrovePropaguleBlock") => has("minecraft:supports_mangrove_propagule"),
            Some("AttachedStemBlock" | "NetherFungusBlock" | "NetherRootsBlock") => has(field_tag("supportBlocks")?),
            Some("StemBlock") => has(field_tag("stemSupportBlocks")?),
            Some("CactusFlowerBlock") => {
                has("minecraft:support_override_cactus_flower") || self.sturdy_pos(at, Dir::Up, Support::Center)
            }
            // The fluid tags `supports_lily_pad` and `supports_frogspawn` hold still water.
            Some("LilyPadBlock") => {
                (water_source(at) || has("minecraft:supports_lily_pad")) && self.fluid_at(at.above()).is_none()
            }
            Some("FrogspawnBlock") => {
                (water_source(at) || has("minecraft:supports_frogspawn")) && self.fluid_at(at.above()).is_none()
            }
            Some("SeaPickleBlock") => self.collision_face_any(at, Dir::Up) || self.sturdy_at(at, Dir::Up),
            Some("SeagrassBlock" | "TallSeagrassBlock") => {
                self.sturdy_at(at, Dir::Up) && !has("minecraft:cannot_support_seagrass")
            }
            _ => return None,
        })
    }

    /// `BellBlock.getConnectedDirection`.
    fn bell_connected(&self, s: StateId) -> Dir {
        match self.p.data.get(s, "attachment") {
            Some("floor") => Dir::Up,
            Some("ceiling") => Dir::Down,
            _ => self.p.dir(s, P::Facing).opposite(),
        }
    }

    /// `BellBlock.updateShape`: off when what holds it goes, and between one and two walls.
    fn bell_update_shape(&self, s: StateId, pos: Pos, dir: Dir, npos: Pos) -> Option<StateId> {
        let attachment = self.p.data.get(s, "attachment");
        let connected = self.bell_connected(s).opposite();
        if connected == dir && !self.class_can_survive(s, pos)? && attachment != Some("double_wall") {
            return Some(self.air());
        }
        let facing = self.p.dir(s, P::Facing);
        if dir.axis() == facing.axis() {
            if attachment == Some("double_wall") && !self.sturdy_pos(npos, dir, Support::Full) {
                let single = self.p.data.with(s, "attachment", "single_wall");
                return Some(self.p.with_dir(single, P::Facing, dir.opposite()));
            }
            if attachment == Some("single_wall")
                && connected.opposite() == dir
                && self.sturdy_pos(npos, facing, Support::Full)
            {
                return Some(self.p.data.with(s, "attachment", "double_wall"));
            }
        }
        Some(s)
    }

    pub(crate) fn class_tick(&mut self, s: StateId, pos: Pos) -> bool {
        if self.nature_tick(s, pos) {
            return true;
        }
        let Some(class) = self.p.info(s).declarer("tick") else { return false };
        match class {
            "TripWireBlock" => self.tripwire_tick(pos),
            "TripWireHookBlock" => self.hook_calculate(pos, s, false, true, -1, None),
            "CactusBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                }
            }
            "FarmlandBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.farmland_to_dirt(s, pos, None);
                }
            }
            "GrowingPlantBlock" | "BambooStalkBlock" | "SugarCaneBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                }
            }
            "LightningRodBlock" | "LecternBlock" | "CreakingHeartBlock" | "CommandBlock" | "BrushableBlock"
            | "BarrelBlock" | "EnderChestBlock" | "SculkSensorBlock" | "SculkShriekerBlock" | "SculkCatalystBlock"
            | "TestBlock" => {
                return self.be_class_tick(s, pos);
            }
            "LeavesBlock" => {
                let mut d = 7;
                for dir in Dir::ALL {
                    d = d.min(self.leaf_distance_at(self.get(pos.offset(dir))) + 1);
                    if d == 1 {
                        break;
                // The game sets it only when it differs, and setting the same state does nothing.
                    }
                }
                self.set_block(pos, self.p.with_int(s, P::Distance, d), flag::ALL);
            }
            _ => return false,
        }
        true
    }

    /// `FarmlandBlock.turnToBaseBlock` with `Block.pushEntitiesUp`: items lying on it are lifted
    /// onto the fuller block.
    pub(crate) fn farmland_to_dirt(&mut self, s: StateId, pos: Pos, by: Option<crate::vibration::Source>) {
        let base = self.p.info(s).fields.get("baseBlock").and_then(|v| v.as_str()).unwrap_or("minecraft:dirt");
        let Some(block) = self.p.data.block_index(base) else { return };
        let new = self.p.default_of(block);
        self.push_entities_up(s, new, pos);
        self.set_block(pos, new, flag::ALL);
        self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::of(by, Some(new)));
    }

    /// `Block.pushEntitiesUp`: entities in the space the fuller block `new` takes over from `s`
    /// are lifted onto it.
    pub(crate) fn push_entities_up(&mut self, s: StateId, new: StateId, pos: Pos) {
        let old_top = self.p.data.boxes(s).iter().map(|b| b[4]).fold(0.0, f64::max);
        let new_top = self.p.data.boxes(new).iter().map(|b| b[4]).fold(0.0, f64::max);
        if new_top > old_top {
            let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
            let slab = [x, y + old_top, z, x + 1.0, y + new_top, z + 1.0];
            for i in self.entities_in(&slab, |_| true) {
                // `Shapes.collide` down by up to a block from a block higher.
                let b = self.entities[i].aabb();
                let down = slab[4] - (b[1] + 1.0);
                let offset = if down <= 1.0e-7 { down.max(-1.0) } else { -1.0 };
                let p = self.entities[i].pos;
                let to = [p[0], p[1] + 1.0 + offset, p[2]];
                // `teleportRelative`, which an attached entity takes through its own `setPos`.
                if matches!(self.entities[i].kind, crate::entity::EntityKind::Attached(_)) {
                    self.attached_set_pos(i, to);
                } else {
                    self.set_entity_pos(i, to);
                }
            }
        }
    }
}

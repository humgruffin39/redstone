//! Each block class's own placement: `getStateForPlacement`, `canBeReplaced` and `setPlacedBy`,
//! chosen by the class whose version the block runs. The redstone blocks the simulator has kinds
//! for are placed in `placing.rs`; this module takes every other class, walking up the class
//! list so that a class's `super.getStateForPlacement` reaches its superclass's version.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::fluids::FluidKind;
use crate::level::flag;
use crate::placing::{Ctx, direction_segment, rotation_segment};
use crate::world::Stack;
use rdk_core::data::{StateId, flags};
use rdk_core::{Axis, Dir, Pos};

/// The classes whose `getStateForPlacement` this module copies.
pub(crate) const PLACEMENT_CLASSES: &[&str] = &[
    "AbstractBedBlock",
    "AbstractCrystalClusterBlock",
    "AbstractFurnaceBlock",
    "AbstractSkullBlock",
    "AnvilBlock",
    "BambooStalkBlock",
    "BannerBlock",
    "BarrelBlock",
    "BarrierBlock",
    "BaseCoralPlantTypeBlock",
    "BaseCoralWallFanBlock",
    "BaseFireBlock",
    "BeehiveBlock",
    "BellBlock",
    "BigDripleafBlock",
    "CalibratedSculkSensorBlock",
    "CampfireBlock",
    "CandleBlock",
    "CarvedPumpkinBlock",
    "CeilingHangingSignBlock",
    "ChainBlock",
    "ChiseledBookShelfBlock",
    "ChorusPlantBlock",
    "CocoaBlock",
    "CommandBlock",
    "ConduitBlock",
    "CopperGolemStatueBlock",
    "CoralBlock",
    "CreakingHeartBlock",
    "DecoratedPotBlock",
    "DoublePlantBlock",
    "DriedGhastBlock",
    "EndPortalFrameBlock",
    "EndRodBlock",
    "EnderChestBlock",
    "FaceAttachedHorizontalDirectionalBlock",
    "FarmlandBlock",
    "FireBlock",
    "FlowerBedBlock",
    "GlazedTerracottaBlock",
    "GrowingPlantBlock",
    "HangingRootsBlock",
    "HeavyCoreBlock",
    "HugeMushroomBlock",
    "IcicleBlock",
    "InfestedRotatedPillarBlock",
    "JigsawBlock",
    "JukeboxBlock",
    "KelpBlock",
    "LadderBlock",
    "LanternBlock",
    "LeafLitterBlock",
    "LeavesBlock",
    "LecternBlock",
    "LightningRodBlock",
    "LoomBlock",
    "MangrovePropaguleBlock",
    "MangroveRootsBlock",
    "MossyCarpetBlock",
    "MultifaceBlock",
    "PathBlock",
    "PitcherCropBlock",
    "PotentSulfurBlock",
    "RotatedPillarBlock",
    "SculkSensorBlock",
    "SculkShriekerBlock",
    "SeaPickleBlock",
    "SeagrassBlock",
    "ShelfBlock",
    "ShelfMushroomBlock",
    "ShulkerBoxBlock",
    "SkullBlock",
    "SlabBlock",
    "SmallDripleafBlock",
    "SnowLayerBlock",
    "SpeleothemBlock",
    "StandingSignBlock",
    "StonecutterBlock",
    "TallSeagrassBlock",
    "TestBlock",
    "TripWireBlock",
    "TripWireHookBlock",
    "TurtleEggBlock",
    "VaultBlock",
    "VineBlock",
    "WallBannerBlock",
    "WallHangingSignBlock",
    "WallSignBlock",
    "WallSkullBlock",
    "WaterloggedTransparentBlock",
];

/// The faces a vine can have, as `VineBlock.PROPERTY_BY_DIRECTION`.
const VINE_FACES: [Dir; 5] = [Dir::Up, Dir::North, Dir::East, Dir::South, Dir::West];

impl Sim {
    pub(crate) fn prop<'a>(&'a self, s: StateId, k: &str) -> &'a str {
        self.p.data.get(s, k).unwrap_or("")
    }

    pub(crate) fn with_prop(&self, s: StateId, k: &str, v: &str) -> StateId {
        self.p.data.with(s, k, v)
    }

    pub(crate) fn set_bool(&self, s: StateId, k: &str, v: bool) -> StateId {
        self.with_prop(s, k, if v { "true" } else { "false" })
    }

    fn set_int(&self, s: StateId, k: &str, v: i64) -> StateId {
        self.with_prop(s, k, &v.to_string())
    }

    fn int_of(&self, s: StateId, k: &str) -> i64 {
        self.prop(s, k).parse().unwrap_or(0)
    }

    pub(crate) fn is_id(&self, s: StateId, id: &str) -> bool {
        self.p.info(s).id == id
    }

    pub(crate) fn default_by_id(&self, id: &str) -> Option<StateId> {
        self.p.data.block_index(id).map(|b| self.p.default_of(b))
    }

    /// `getFluidState(pos).is(Fluids.WATER)`: still water, as a source or a waterlogged block.
    pub(crate) fn water_source_at(&self, pos: Pos) -> bool {
        self.fluid_at(pos).is_some_and(|f| f.kind == FluidKind::Water && f.source)
    }

    /// `getFluidState(pos).is(FluidTags.WATER)` (`Level.isWaterAt`): any water.
    pub(crate) fn water_at(&self, pos: Pos) -> bool {
        self.fluid_at(pos).is_some_and(|f| f.kind == FluidKind::Water)
    }

    /// Water of the tag that is also full: `is(FluidTags.WATER) && isFull()`.
    pub(crate) fn full_water_at(&self, pos: Pos) -> bool {
        self.fluid_at(pos).is_some_and(|f| f.kind == FluidKind::Water && f.amount == 8)
    }

    /// `BlockState.canBeReplaced(BlockPlaceContext)`, by the class whose version the block runs.
    pub(crate) fn replaceable_by(&self, s: StateId, ctx: &Ctx) -> bool {
        let info = self.p.info(s);
        let holds_this = !ctx.item.is_empty() && ctx.item == info.item;
        // `BlockBehaviour.canBeReplaced`.
        let plain = || self.p.has_flag(s, flags::REPLACEABLE) && (ctx.item.is_empty() || !holds_this);
        match info.declarer("canBeReplaced") {
            Some("CandleBlock") => !ctx.sneak() && holds_this && self.int_of(s, "candles") < 4 || plain(),
            Some("SeaPickleBlock") => !ctx.sneak() && holds_this && self.int_of(s, "pickles") < 4 || plain(),
            Some("TurtleEggBlock") => !ctx.sneak() && holds_this && self.int_of(s, "eggs") < 4 || plain(),
            // `SegmentableBlock.canBeReplaced`.
            Some("FlowerBedBlock" | "LeafLitterBlock") => {
                !ctx.sneak() && holds_this && self.segment_amount(s).is_some_and(|(_, n)| n < 4) || plain()
            }
            Some("GrowingPlantBodyBlock") => {
                let result = plain();
                let head_item = self
                    .plant_head(s)
                    .map(|h| self.p.info(self.p.default_of(h)).item.as_str())
                    .is_some_and(|i| !ctx.item.is_empty() && i == ctx.item);
                if result && head_item { false } else { result }
            }
            Some("MultifaceBlock") => {
                !holds_this || Dir::ALL.iter().any(|d| self.p.data.get(s, d.name()).is_some_and(|v| v == "false"))
            }
            Some("PitcherCropBlock") => false,
            Some("ScaffoldingBlock") => holds_this,
            Some("SlabBlock") => {
                let ty = self.prop(s, "type");
                if ty == "double" || !holds_this {
                    false
                } else if ctx.replace_clicked {
                    let above = ctx.hit_y() > 0.5;
                    let face = ctx.face();
                    if ty == "bottom" {
                        face == Dir::Up || above && face.is_horizontal()
                    } else {
                        face == Dir::Down || !above && face.is_horizontal()
                    }
                } else {
                    true
                }
            }
            Some("SnowLayerBlock") => {
                let layers = self.int_of(s, "layers");
                if !holds_this || layers >= 8 {
                    layers == 1
                } else if ctx.replace_clicked {
                    ctx.face() == Dir::Up
                } else {
                    true
                }
            }
            Some("VineBlock") => {
                let clicked = self.get(ctx.pos);
                if self.block(clicked) == self.block(s) {
                    VINE_FACES.iter().filter(|d| self.prop(clicked, d.name()) == "true").count() < VINE_FACES.len()
                } else {
                    plain()
                }
            }
            _ => plain(),
        }
    }

    /// `BlockState.canBeReplaced(Fluid)`: what a bucket's fluid can wash away.
    pub(crate) fn can_be_replaced_by_fluid(&self, s: StateId) -> bool {
        match self.p.info(s).declarer("canBeReplaced") {
            Some("EndGatewayBlock" | "EndPortalBlock") => false,
            _ => self.p.has_flag(s, flags::REPLACEABLE) || !self.p.has_flag(s, flags::SOLID),
        }
    }

    /// The `SegmentableBlock` amount property and its value.
    fn segment_amount(&self, s: StateId) -> Option<(&str, i64)> {
        let info = self.p.info(s);
        let (name, _) = info.props.iter().find(|(n, _)| n.ends_with("_amount"))?;
        Some((name.as_str(), self.int_of(s, name)))
    }

    /// The head block of a growing plant: `kelp` for `kelp_plant`.
    fn plant_head(&self, s: StateId) -> Option<u32> {
        let id = self.p.info(s).id.as_str();
        self.p.data.block_index(id.strip_suffix("_plant").unwrap_or(id))
    }

    /// `getStateForPlacement` of a block the simulator has no kind for: the most specific class's
    /// version, each `super` call going on up the class list, ending at `Block`'s default state.
    pub(crate) fn class_placement(&self, base: StateId, ctx: &Ctx) -> Option<StateId> {
        self.placement_from(base, ctx, 0)
    }

    fn placement_from(&self, base: StateId, ctx: &Ctx, from: usize) -> Option<StateId> {
        let classes = &self.p.info(base).classes;
        for (i, class) in classes.iter().enumerate().skip(from) {
            if PLACEMENT_CLASSES.contains(&class.as_str()) {
                return self.placement_as(class, base, ctx, i);
            }
        }
        // `Block.getStateForPlacement`.
        Some(base)
    }

    fn placement_as(&self, class: &str, base: StateId, ctx: &Ctx, i: usize) -> Option<StateId> {
        let sup = || self.placement_from(base, ctx, i + 1);
        let pos = ctx.pos;
        let water = self.water_source_at(pos);
        let me = self.block(base);
        let facing = |s: StateId, d: Dir| self.with_prop(s, "facing", d.name());
        let wl = |s: StateId| self.set_bool(s, "waterlogged", water);
        let horizontal_loop = |state: StateId, flip: bool, ok: &dyn Fn(StateId) -> bool| {
            ctx.nearest_looking().into_iter().filter(|d| d.is_horizontal()).find_map(|d| {
                let s = facing(state, if flip { d.opposite() } else { d });
                ok(s).then_some(s)
            })
        };
        let s = match class {
            "AbstractFurnaceBlock" | "BeehiveBlock" | "CarvedPumpkinBlock" | "ChiseledBookShelfBlock"
            | "GlazedTerracottaBlock" | "LoomBlock" | "StonecutterBlock" | "VaultBlock" => {
                facing(base, ctx.horizontal().opposite())
            }
            "AbstractBedBlock" => {
                let f = ctx.horizontal();
                if !self.replaceable_by(self.get(pos.offset(f)), ctx) || !self.border.contains_block(pos.offset(f)) {
                    return None;
                }
                facing(base, f)
            }
            // Grindstones; levers and buttons have their kinds.
            "FaceAttachedHorizontalDirectionalBlock" => {
                return ctx.nearest_looking().into_iter().find_map(|d| {
                    let s = if d.axis() == Axis::Y {
                        let s = self.with_prop(base, "face", if d == Dir::Up { "ceiling" } else { "floor" });
                        facing(s, ctx.horizontal())
                    } else {
                        facing(self.with_prop(base, "face", "wall"), d.opposite())
                    };
                    self.can_survive(s, pos).then_some(s)
                });
            }
            "AnvilBlock" => facing(base, ctx.horizontal().clockwise()),
            "BarrelBlock" | "CommandBlock" => facing(base, ctx.nearest().opposite()),
            "EndPortalFrameBlock" => self.set_bool(facing(base, ctx.horizontal().opposite()), "eye", false),
            // A lectern starts with a book only from an operator's item that carries one.
            "LecternBlock" => self.set_bool(facing(base, ctx.horizontal().opposite()), "has_book", false),
            "EnderChestBlock" | "CopperGolemStatueBlock" => wl(facing(base, ctx.horizontal().opposite())),
            "ShelfBlock" => {
                let s = facing(base, ctx.horizontal().opposite());
                wl(self.set_bool(s, "powered", self.has_neighbor_signal(pos)))
            }
            "DecoratedPotBlock" => self.set_bool(wl(facing(base, ctx.horizontal())), "cracked", false),
            "ShulkerBoxBlock" => facing(base, ctx.face()),
            "LightningRodBlock" => wl(facing(base, ctx.face())),
            "AbstractCrystalClusterBlock" => facing(wl(base), ctx.face()),
            "RotatedPillarBlock" | "InfestedRotatedPillarBlock" => self.with_prop(base, "axis", axis_name(ctx.face().axis())),
            "ChainBlock" | "MangroveRootsBlock" | "WaterloggedTransparentBlock" | "HangingRootsBlock" => wl(sup()?),
            "BarrierBlock" | "HeavyCoreBlock" | "SculkSensorBlock" | "SculkShriekerBlock" => wl(base),
            "CalibratedSculkSensorBlock" => facing(sup()?, ctx.horizontal()),
            "BaseCoralPlantTypeBlock" | "ConduitBlock" => self.set_bool(base, "waterlogged", self.full_water_at(pos)),
            "BaseCoralWallFanBlock" => {
                let state = sup()?;
                return horizontal_loop(state, true, &|s| self.can_survive(s, pos));
            }
            "SlabBlock" => {
                let replaced = self.get(pos);
                if self.block(replaced) == me {
                    return Some(self.set_bool(self.with_prop(replaced, "type", "double"), "waterlogged", false));
                }
                let s = wl(self.with_prop(base, "type", "bottom"));
                let face = ctx.face();
                if face != Dir::Down && (face == Dir::Up || ctx.hit_y() <= 0.5) { s } else { self.with_prop(s, "type", "top") }
            }
            "BambooStalkBlock" => {
                if self.fluid_at(pos).is_some() {
                    return None;
                }
                let below = self.get(pos.below());
                if !self.p.info(below).has_tag("minecraft:supports_bamboo") {
                    return None;
                }
                if self.is_id(below, "minecraft:bamboo_sapling") {
                    self.set_int(base, "age", 0)
                } else if self.is_id(below, "minecraft:bamboo") {
                    self.set_int(base, "age", if self.int_of(below, "age") > 0 { 1 } else { 0 })
                } else {
                    let above = self.get(pos.above());
                    if self.is_id(above, "minecraft:bamboo") {
                        self.set_int(base, "age", self.int_of(above, "age"))
                    } else {
                        self.default_by_id("minecraft:bamboo_sapling")?
                    }
                }
            }
            "BannerBlock" => self.set_int(base, "rotation", rotation_segment(ctx.rotation() + 180.0) as i64),
            "StandingSignBlock" => wl(self.set_int(base, "rotation", rotation_segment(ctx.rotation() + 180.0) as i64)),
            "SkullBlock" => self.set_int(sup()?, "rotation", rotation_segment(ctx.rotation()) as i64),
            "AbstractSkullBlock" => self.set_bool(base, "powered", self.has_neighbor_signal(pos)),
            "WallSkullBlock" => {
                let state = sup()?;
                return horizontal_loop(state, true, &|s| {
                    let d = self.p.dir(s, P::Facing).opposite();
                    !self.replaceable_by(self.get(pos.offset(d)), ctx)
                });
            }
            "WallBannerBlock" | "ShelfMushroomBlock" => {
                return horizontal_loop(base, true, &|s| self.can_survive(s, pos));
            }
            "TripWireHookBlock" => {
                let state = self.set_bool(self.set_bool(base, "powered", false), "attached", false);
                return horizontal_loop(state, true, &|s| self.can_survive(s, pos));
            }
            "WallSignBlock" => return horizontal_loop(base, true, &|s| self.can_survive(s, pos)).map(wl),
            "CocoaBlock" => return horizontal_loop(base, false, &|s| self.can_survive(s, pos)),
            "LadderBlock" => {
                if !ctx.replace_clicked {
                    let behind = self.get(pos.offset(ctx.face().opposite()));
                    if self.block(behind) == me && self.prop(behind, "facing") == ctx.face().name() {
                        return None;
                    }
                }
                return horizontal_loop(base, true, &|s| self.can_survive(s, pos)).map(wl);
            }
            "WallHangingSignBlock" => {
                let face_axis = ctx.face().axis();
                return ctx
                    .nearest_looking()
                    .into_iter()
                    .filter(|d| d.is_horizontal() && d.axis() != face_axis)
                    .find_map(|d| {
                        let s = facing(base, d.opposite());
                        (self.can_survive(s, pos) && self.wall_hanging_sign_can_place(s, pos)).then_some(s)
                    })
                    .map(wl);
            }
            "LanternBlock" => {
                return ctx.nearest_looking().into_iter().filter(|d| d.axis() == Axis::Y).find_map(|d| {
                    let s = self.set_bool(base, "hanging", d == Dir::Up);
                    self.can_survive(s, pos).then(|| wl(s))
                });
            }
            "BellBlock" => return self.bell_placement(base, ctx),
            "BigDripleafBlock" => {
                let below = self.get(pos.below());
                let part = self.is_id(below, "minecraft:big_dripleaf") || self.is_id(below, "minecraft:big_dripleaf_stem");
                let d = if part { self.p.dir(below, P::Facing) } else { ctx.horizontal().opposite() };
                facing(wl(base), d)
            }
            "CampfireBlock" => {
                let s = wl(base);
                let s = self.set_bool(s, "signal_fire", self.is_id(self.get(pos.below()), "minecraft:hay_block"));
                facing(self.set_bool(s, "lit", !water), ctx.horizontal())
            }
            "CandleBlock" => {
                let here = self.get(pos);
                if self.block(here) == me {
                    // `cycle`: four candles go round to one.
                    let n = self.int_of(here, "candles") % 4 + 1;
                    return Some(self.set_int(here, "candles", n));
                }
                wl(sup()?)
            }
            "SeaPickleBlock" => {
                let here = self.get(pos);
                if self.block(here) == me {
                    return Some(self.set_int(here, "pickles", (self.int_of(here, "pickles") + 1).min(4)));
                }
                wl(sup()?)
            }
            "TurtleEggBlock" => {
                let here = self.get(pos);
                if self.block(here) == me {
                    return Some(self.set_int(here, "eggs", (self.int_of(here, "eggs") + 1).min(4)));
                }
                sup()?
            }
            "SnowLayerBlock" => {
                let here = self.get(pos);
                if self.block(here) == me {
                    return Some(self.set_int(here, "layers", (self.int_of(here, "layers") + 1).min(8)));
                }
                sup()?
            }
            // `SegmentableBlock.getStateForPlacement`.
            "FlowerBedBlock" | "LeafLitterBlock" => {
                let here = self.get(pos);
                let (name, _) = self.segment_amount(base)?;
                if self.block(here) == me {
                    return Some(self.set_int(here, name, (self.int_of(here, name) + 1).min(4)));
                }
                facing(base, ctx.horizontal().opposite())
            }
            "CeilingHangingSignBlock" => self.ceiling_hanging_sign_placement(base, ctx),
            "ChorusPlantBlock" => {
                let plant = |q: StateId| self.block(q) == me || self.is_id(q, "minecraft:chorus_flower");
                let down = self.get(pos.below());
                let s = self.set_bool(base, "down", plant(down) || self.p.info(down).has_tag("minecraft:supports_chorus_plant"));
                [Dir::Up, Dir::North, Dir::East, Dir::South, Dir::West]
                    .into_iter()
                    .fold(s, |s, d| self.set_bool(s, d.name(), plant(self.get(pos.offset(d)))))
            }
            // Its tick when no water is beside it is scheduled when it is placed; see `placed_notes`.
            "CoralBlock" => base,
            "JukeboxBlock" => self.jukebox_playlist_state(base, pos),
            "CreakingHeartBlock" => {
                let axis = ctx.face().axis();
                let s = self.with_prop(base, "axis", axis_name(axis));
                let logs = [axis_dirs(axis).0, axis_dirs(axis).1].iter().all(|&d| {
                    let n = self.get(pos.offset(d));
                    self.p.info(n).has_tag("minecraft:pale_oak_logs")
                        && self.p.data.get(n, "axis").is_none_or(|a| a == axis_name(axis))
                });
                if logs && self.prop(s, "creaking_heart_state") == "uprooted" {
                    let active = self.creaking_active(pos);
                    self.with_prop(s, "creaking_heart_state", if active { "awake" } else { "dormant" })
                } else {
                    s
                }
            }
            "DoublePlantBlock" => {
                if pos.y < self.max_y() && self.replaceable_by(self.get(pos.above()), ctx) {
                    sup()?
                } else {
                    return None;
                }
            }
            "SmallDripleafBlock" => {
                let s = facing(sup()?, ctx.horizontal().opposite());
                self.copy_waterlogged_from(pos, s)
            }
            "TallSeagrassBlock" => {
                let s = sup()?;
                if !self.full_water_at(pos.above()) {
                    return None;
                }
                s
            }
            "DriedGhastBlock" => facing(wl(sup()?), ctx.horizontal().opposite()),
            "EndRodBlock" => {
                let face = ctx.face();
                let behind = self.get(pos.offset(face.opposite()));
                if self.block(behind) == me && self.prop(behind, "facing") == face.name() {
                    facing(base, face.opposite())
                } else {
                    facing(base, face)
                }
            }
            "FarmlandBlock" | "PathBlock" => {
                if !self.can_survive(base, pos) {
                    // A path also pushes entities in the way up; see `placed_notes`.
                    let field = self.p.info(base).fields.get("baseBlock").and_then(|v| v.as_str());
                    let to = if class == "PathBlock" { None } else { field };
                    self.default_by_id(to.unwrap_or("minecraft:dirt"))?
                } else {
                    sup()?
                }
            }
            "BaseFireBlock" => self.fire_state(pos)?,
            "FireBlock" => self.fire_block_state(base, pos),
            "GrowingPlantBlock" => {
                let grow = match self.p.info(base).fields.get("growthDirection").and_then(|v| v.as_str()) {
                    Some("up") => Dir::Up,
                    _ => Dir::Down,
                };
                let toward = self.get(pos.offset(grow));
                let head = self.plant_head(base)?;
                let body = self.p.data.block_index(&format!("{}_plant", self.p.data.blocks[head as usize].id))?;
                if self.block(toward) == head || self.block(toward) == body {
                    self.p.default_of(body)
                } else if self.p.info(base).is_a("GrowingPlantHeadBlock") {
                    // `GrowingPlantHeadBlock.getStateForPlacement(random)` draws `AGE` from
                    // `random.nextInt(25)`; see `placement_draws`.
                    self.set_int(base, "age", 0)
                } else {
                    base
                }
            }
            "KelpBlock" | "SeagrassBlock" => {
                if !self.full_water_at(pos) {
                    return None;
                }
                sup()?
            }
            "HugeMushroomBlock" => Dir::ALL
                .into_iter()
                .fold(base, |s, d| self.set_bool(s, d.name(), self.block(self.get(pos.offset(d))) != me)),
            "JigsawBlock" => {
                let front = ctx.face();
                let top = if front.axis() == Axis::Y { ctx.horizontal().opposite() } else { Dir::Up };
                self.with_prop(base, "orientation", &format!("{front}_{top}"))
            }
            "LeavesBlock" => {
                let s = wl(self.set_bool(base, "persistent", true));
                let mut distance = 7;
                for d in Dir::ALL {
                    distance = distance.min(self.leaf_distance_at(self.get(pos.offset(d))) + 1);
                    if distance == 1 {
                        break;
                    }
                }
                self.set_int(s, "distance", distance as i64)
            }
            "MangrovePropaguleBlock" => self.set_int(wl(sup()?), "age", 4),
            "MossyCarpetBlock" => self.mossy_carpet_state(base, pos, true),
            "MultifaceBlock" => {
                let old = self.get(pos);
                return ctx.nearest_looking().into_iter().find_map(|d| self.multiface_placement(base, old, pos, d));
            }
            "PitcherCropBlock" | "TestBlock" => base,
            "PotentSulfurBlock" => self.potent_sulfur_state(base, pos),
            "SpeleothemBlock" | "IcicleBlock" => {
                let default_tip = ctx.nearest_vertical().opposite();
                let valid = |tip: Dir| {
                    let behind = pos.offset(tip.opposite());
                    let bs = self.get(behind);
                    self.sturdy_at(behind, tip) || self.speleothem_toward(bs, tip) && self.block(bs) == me
                };
                let tip = if valid(default_tip) {
                    default_tip
                } else if valid(default_tip.opposite()) {
                    default_tip.opposite()
                } else {
                    return None;
                };
                let thickness = self.speleothem_thickness(self.p.default_of(me), pos, tip, !ctx.sneak());
                let s = self.with_prop(base, "vertical_direction", tip.name());
                let s = wl(self.with_prop(s, "thickness", thickness));
                if class == "IcicleBlock" { self.set_bool(s, "attached", self.icicle_starts(s, pos)) } else { s }
            }
            "TripWireBlock" => [Dir::North, Dir::East, Dir::South, Dir::West]
                .into_iter()
                .fold(base, |s, d| self.set_bool(s, d.name(), self.tripwire_connects(self.get(pos.offset(d)), d))),
            "VineBlock" => {
                let clicked = self.get(pos);
                let on_vine = self.block(clicked) == me;
                let result = if on_vine { clicked } else { base };
                for d in ctx.nearest_looking() {
                    if d == Dir::Down {
                        continue;
                    }
                    let occupied = on_vine && self.prop(clicked, d.name()) == "true";
                    if !occupied && self.vine_supports_at(me, pos, d) {
                        return Some(self.set_bool(result, d.name(), true));
                    }
                }
                return on_vine.then_some(result);
            }
            _ => return sup(),
        };
        Some(s)
    }

    /// `BellBlock.getStateForPlacement`.
    fn bell_placement(&self, base: StateId, ctx: &Ctx) -> Option<StateId> {
        let face = ctx.face();
        let pos = ctx.pos;
        let axis = face.axis();
        if axis == Axis::Y {
            let s = self.with_prop(base, "attachment", if face == Dir::Down { "ceiling" } else { "floor" });
            let s = self.with_prop(s, "facing", ctx.horizontal().name());
            return self.can_survive(s, pos).then_some(s);
        }
        let (a, b) = axis_dirs(axis);
        let double = self.sturdy_at(pos.offset(a), b) && self.sturdy_at(pos.offset(b), a);
        let s = self.with_prop(base, "facing", face.opposite().name());
        let s = self.with_prop(s, "attachment", if double { "double_wall" } else { "single_wall" });
        if self.can_survive(s, pos) {
            return Some(s);
        }
        let below = self.sturdy_at(pos.below(), Dir::Up);
        let s = self.with_prop(s, "attachment", if below { "floor" } else { "ceiling" });
        self.can_survive(s, pos).then_some(s)
    }

    /// `CeilingHangingSignBlock.getStateForPlacement`.
    fn ceiling_hanging_sign_placement(&self, base: StateId, ctx: &Ctx) -> StateId {
        let pos = ctx.pos;
        let above = self.get(pos.above());
        let below_sign = self.p.info(above).has_tag("minecraft:all_hanging_signs");
        let yaw = ctx.rotation();
        let direction = [Dir::South, Dir::West, Dir::North, Dir::East][((yaw as f64 / 90.0 + 0.5).floor() as i64 & 3) as usize];
        let mut middle = !self.collision_face_full(pos.above(), Dir::Down) || ctx.sneak();
        if below_sign && !ctx.sneak() {
            if let Some(f) = self.p.data.get(above, "facing").and_then(Dir::parse) {
                if f.axis() == direction.axis() {
                    middle = false;
                }
            } else if let Some(r) = self.p.data.get(above, "rotation") {
                // `RotationSegment.convertToDirection`.
                let d = match r {
                    "0" => Some(Dir::North),
                    "4" => Some(Dir::East),
                    "8" => Some(Dir::South),
                    "12" => Some(Dir::West),
                    _ => None,
                };
                if d.is_some_and(|d| d.axis() == direction.axis()) {
                    middle = false;
                }
            }
        }
        let segment =
            if !middle { direction_segment(direction.opposite()) } else { rotation_segment(yaw + 180.0) };
        let s = self.set_bool(base, "attached", middle);
        let s = self.set_int(s, "rotation", segment as i64);
        self.set_bool(s, "waterlogged", self.water_source_at(pos))
    }

    /// `WallHangingSignBlock.canPlace`: something to hang from on one side or the other.
    pub(crate) fn wall_hanging_sign_can_place(&self, s: StateId, pos: Pos) -> bool {
        let f = self.p.dir(s, P::Facing);
        let attach = |at: Pos, face: Dir| {
            let a = self.get(at);
            if self.p.info(a).has_tag("minecraft:wall_hanging_signs") {
                self.p.dir(a, P::Facing).axis() == f.axis()
            } else {
                self.sturdy_at(at, face)
            }
        };
        attach(pos.offset(f.clockwise()), f.counter_clockwise()) || attach(pos.offset(f.counter_clockwise()), f.clockwise())
    }

    /// `DoublePlantBlock.copyWaterloggedFrom`.
    pub(crate) fn copy_waterlogged_from(&self, pos: Pos, s: StateId) -> StateId {
        if self.p.data.get(s, "waterlogged").is_some() { self.set_bool(s, "waterlogged", self.water_at(pos)) } else { s }
    }

    /// `MultifaceBlock.getStateForPlacement(oldState, level, pos, direction)`.
    pub(crate) fn multiface_placement(&self, base: StateId, old: StateId, pos: Pos, d: Dir) -> Option<StateId> {
        let me = self.block(base);
        let supported = self.p.data.get(base, d.name()).is_some();
        let has = self.block(old) == me && self.prop(old, d.name()) == "true";
        if !supported || has || !self.multiface_can_attach(d, pos.offset(d)) {
            return None;
        }
        let s = if self.block(old) == me {
            old
        } else if self.fluid(old).is_some_and(|f| f.kind == FluidKind::Water && f.source) {
            self.set_bool(base, "waterlogged", true)
        } else {
            base
        };
        Some(self.set_bool(s, d.name(), true))
    }

    /// `VineBlock.canSupportAtFace`.
    pub(crate) fn vine_supports_at(&self, vine: u32, pos: Pos, d: Dir) -> bool {
        if d == Dir::Down {
            return false;
        }
        if self.multiface_can_attach(d, pos.offset(d)) {
            return true;
        }
        if d.axis() == Axis::Y {
            return false;
        }
        let above = self.get(pos.above());
        self.block(above) == vine && self.prop(above, d.name()) == "true"
    }

    /// `MossyCarpetBlock.createTopperWithSideChance`: the carpet that grows on top, each side kept
    /// on a coin flip (`random::nextBoolean`) or always (`() -> true`), or none.
    pub(crate) fn carpet_topper(&mut self, pos: Pos, flip: bool) -> Option<StateId> {
        let above = pos.above();
        let prev = self.get(above);
        let on_carpet = self.is_id(prev, "minecraft:pale_moss_carpet");
        if on_carpet && self.prop(prev, "bottom") == "true"
            || !on_carpet && !self.p.has_flag(prev, flags::REPLACEABLE)
        {
            return None;
        }
        let top = self.with_prop(self.default_by_id("minecraft:pale_moss_carpet")?, "bottom", "false");
        let mut top = self.mossy_carpet_state(top, above, true);
        for d in Dir::HORIZONTAL {
            // The flip is drawn only for a side that is there.
            if self.prop(top, d.name()) != "none" && flip && !self.random.next_bool() {
                top = self.with_prop(top, d.name(), "none");
            }
        }
        (self.carpet_has_faces(top) && top != prev).then_some(top)
    }

    /// `MossyCarpetBlock.getUpdatedState`.
    pub(crate) fn mossy_carpet_state(&self, state: StateId, pos: Pos, create_sides: bool) -> StateId {
        let mut s = state;
        let base = self.prop(state, "bottom") == "true";
        let create = create_sides || base;
        let carpet = |q: StateId| self.is_id(q, "minecraft:pale_moss_carpet");
        for d in Dir::HORIZONTAL {
            let k = d.name();
            // `canSupportAtFace`: never up, else what a multiface block could cling to.
            let mut side = if self.multiface_can_attach(d, pos.offset(d)) {
                if create { "low" } else { self.prop(state, k) }
            } else {
                "none"
            };
            if side == "low" {
                let above = self.get(pos.above());
                if carpet(above) && self.prop(above, k) != "none" && self.prop(above, "bottom") != "true" {
                    side = "tall";
                }
                if !base {
                    let below = self.get(pos.below());
                    if carpet(below) && self.prop(below, k) == "none" {
                        side = "none";
                    }
                }
            }
            s = self.with_prop(s, k, side);
        }
        s
    }

    /// `PotentSulfurBlock.validBlockState`.
    fn potent_sulfur_state(&self, state: StateId, pos: Pos) -> StateId {
        const K: &str = "potent_sulfur_state";
        if !self.water_source_at(pos.above()) {
            return self.with_prop(state, K, "dry");
        }
        let below = self.get(pos.below());
        let source_if_fluid = self.fluid(below).is_none_or(|f| f.source);
        let info = self.p.info(below);
        if info.has_tag("minecraft:causes_continuous_geyser_eruptions") && source_if_fluid {
            self.with_prop(state, K, "continuous")
        } else if info.has_tag("minecraft:causes_periodic_geyser_eruptions") && source_if_fluid {
            // The block entity whose countdown is reset is the one being replaced, never a sulfur's.
            if self.prop(state, K) == "erupting" { state } else { self.with_prop(state, K, "dormant") }
        } else {
            self.with_prop(state, K, "wet")
        }
    }

    /// `CopperChestBlock.getLeastOxidizedChestOfConnectedBlocks`: a pair of copper chests takes the
    /// block of the less weathered one, unwaxed when only one of them is waxed.
    pub(crate) fn least_oxidized_chest(&self, s: StateId, pos: Pos) -> StateId {
        if self.prop(s, "type") == "single" {
            return s;
        }
        let f = self.p.dir(s, P::Facing);
        let d = if self.prop(s, "type") == "left" { f.clockwise() } else { f.counter_clockwise() };
        let other = self.get(pos.offset(d));
        if !self.p.info(other).is_a("CopperChestBlock") {
            return s;
        }
        let waxed = |q: StateId| self.p.info(q).id.starts_with("minecraft:waxed_");
        let unwax = |q: StateId| -> StateId {
            let id = self.p.info(q).id.replacen("minecraft:waxed_", "minecraft:", 1);
            self.default_by_id(&id).map_or(q, |u| self.with_properties_of(self.block(u), q))
        };
        let (mine, theirs) = if waxed(s) != waxed(other) { (unwax(s), unwax(other)) } else { (s, other) };
        let age = |q: StateId| {
            let w = self.p.info(q).fields.get("weatherState").and_then(|v| v.as_str()).unwrap_or("unaffected");
            ["unaffected", "exposed", "weathered", "oxidized"].iter().position(|x| *x == w).unwrap_or(0)
        };
        let least = if age(s) <= age(other) { self.block(mine) } else { self.block(theirs) };
        self.with_properties_of(least, mine)
    }

    /// What `setPlacedBy` and the item's own placing add after a player puts a block down: the
    /// other half of beds, double plants and small dripleaf, a crafter's tick, and notes for what
    /// the simulator leaves out.
    pub(crate) fn set_placed_by(&mut self, pos: Pos, placed: StateId, held: Option<&Stack>) {
        let info = self.p.info(placed);
        let Some(class) = info.declarer("setPlacedBy") else { return };
        match class {
            // `AbstractBedBlock.setPlacedBy`.
            "AbstractBedBlock" => {
                let f = self.p.dir(placed, P::Facing);
                let head = self.with_prop(placed, "part", "head");
                self.set_block(pos.offset(f), head, flag::ALL);
            }
            // `DoublePlantBlock.setPlacedBy`.
            "DoublePlantBlock" => {
                let above = pos.above();
                let upper = self.with_prop(self.p.default_of(self.block(placed)), "half", "upper");
                let upper = self.copy_waterlogged_from(above, upper);
                self.set_block(above, upper, flag::ALL);
            }
            // `SmallDripleafBlock.setPlacedBy`.
            "SmallDripleafBlock" => {
                let above = pos.above();
                let upper = self.with_prop(self.p.default_of(self.block(placed)), "half", "upper");
                let upper = self.with_prop(upper, "facing", self.prop(placed, "facing"));
                let upper = self.copy_waterlogged_from(above, upper);
                self.set_block(above, upper, flag::ALL);
            }
            // `CrafterBlock.setPlacedBy`.
            "CrafterBlock" => {
                if self.p.flag(placed, P::Triggered) {
                    self.schedule(pos, self.block(placed), 4, crate::ticks::priority::NORMAL);
                }
            }
            // `MossyCarpetBlock.setPlacedBy`.
            "MossyCarpetBlock" => {
                if let Some(topper) = self.carpet_topper(pos, true) {
                    self.chance(pos.above(), "a pale moss carpet grew a top layer whose sides are drawn by chance");
                    self.set_block(pos.above(), topper, flag::ALL);
                }
            }
            // `CommandBlock.setPlacedBy`: a plain item sets the block's own `automatic` and whether
            // it tracks its output, then its power.
            "CommandBlock" => {
                let data = held.and_then(|h| crate::loot::component(h, "minecraft:block_entity_data"));
                self.command_placed(placed, pos, data.is_none());
            }
            "SignBlock" => self.sign_placed(pos, held),
            "StructureBlock" => self.structure_placed(pos),
            // `JukeboxBlock.setPlacedBy` is in `apply_item_to_placed`, with the record it reads from the item;
            // `DriedGhastBlock.setPlacedBy` plays a sound; `PitcherCropBlock.setPlacedBy` does nothing.
            _ => {}
        }
    }

    /// What `getStateForPlacement` draws from the level's generator, for the state the click chose:
    /// a plant tip's age, and a dry coral block's check, which is scheduled before the block is
    /// even placed. Returns the state with its drawn age.
    pub(crate) fn placement_draws(&mut self, s: StateId, pos: Pos) -> StateId {
        let info = self.p.info(s);
        match info.declarer("getStateForPlacement") {
            Some("CoralBlock") => {
                if !Dir::ALL.iter().any(|&d| self.water_at(pos.offset(d))) {
                    let delay = 60 + self.random.next_int(40);
                    self.chance(pos, "a coral block out of water checks again after a wait drawn by chance, 60 to 99 ticks");
                    self.schedule(pos, self.block(s), delay, crate::ticks::priority::NORMAL);
                }
                s
            }
            Some("KelpBlock" | "GrowingPlantBlock" | "GrowingPlantHeadBlock") if info.is_a("GrowingPlantHeadBlock") => {
                let age = self.random.next_int(25);
                self.chance(pos, "a placed plant tip takes an age drawn by chance");
                self.set_int(s, "age", age as i64)
            }
            _ => s,
        }
    }

    /// Notes for what a placement drew from randomness or did that the simulator leaves out.
    pub(crate) fn placed_notes(&mut self, pos: Pos, placed: StateId) {
        let info = self.p.info(placed);
        match info.declarer("getStateForPlacement") {
            Some("CoralBlock") | Some("KelpBlock" | "GrowingPlantBlock" | "GrowingPlantHeadBlock") => {}
            Some("LecternBlock" | "CommandBlock") | None => {}
            Some(c) if !PLACEMENT_CLASSES.contains(&c) && !self.kind_places(placed) => {
                self.note(pos, format!("{c}.getStateForPlacement is not simulated"));
            }
            _ => {}
        }
    }

    /// Whether the block's kind has its placement in `placing.rs`.
    fn kind_places(&self, s: StateId) -> bool {
        !matches!(self.p.kind(s), Kind::Plain | Kind::Unmodelled | Kind::Falling | Kind::Carpet | Kind::Liquid)
    }
}

fn axis_name(a: Axis) -> &'static str {
    match a {
        Axis::X => "x",
        Axis::Y => "y",
        Axis::Z => "z",
    }
}

/// `Axis.getDirections`: the negative direction, then the positive one.
fn axis_dirs(a: Axis) -> (Dir, Dir) {
    match a {
        Axis::X => (Dir::West, Dir::East),
        Axis::Y => (Dir::Down, Dir::Up),
        Axis::Z => (Dir::North, Dir::South),
    }
}

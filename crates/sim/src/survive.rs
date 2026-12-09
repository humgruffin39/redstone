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
    "LightningRodBlock",
    "MangroveRootsBlock",
    "SculkSensorBlock",
    "SculkShriekerBlock",
    "ShelfBlock",
    "SignBlock",
    "SlabBlock",
    "SmallDripleafBlock",
    "TrapDoorBlock",
    "WaterloggedTransparentBlock",
];

impl Sim {
    fn solid(&self, pos: Pos) -> bool {
        self.p.has_flag(self.get(pos), flags::SOLID)
    }

    /// `canSurvive`, by the class whose version runs; `None` when the simulator does not know it.
    pub(crate) fn class_can_survive(&self, s: StateId, pos: Pos) -> Option<bool> {
        let info = self.p.info(s);
        let facing = || self.p.dir(s, P::Facing);
        Some(match info.declarer("canSurvive")? {
            "WallSignBlock" => self.solid(pos.offset(facing().opposite())),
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
            "VegetationBlock" | "CropBlock" => {
                let below = self.get(pos.below());
                let tag = match info.declarer("mayPlaceOn") {
                    Some("VegetationBlock") => "minecraft:supports_vegetation",
                    Some("CropBlock") => "minecraft:supports_crops",
                    _ => return None,
                };
                // A crop also needs light 8, which the simulator does not track; it assumes enough.
                self.p.info(below).has_tag(tag)
            }
            "GrowingPlantBlock" => {
                let grow = self.growth_dir(s)?;
                let at = pos.offset(grow.opposite());
                let st = self.get(at);
                let attach = match info.declarer("canAttachTo") {
                    None => true,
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
    fn collision_face_full(&self, pos: Pos, d: Dir) -> bool {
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
            "StandingSignBlock" | "CakeBlock" => {
                if dir == Dir::Down && !survives(self)? { air } else { s }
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
            "SnowLayerBlock" | "VegetationBlock" => {
                if !survives(self)? { air } else { s }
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
                    let age = self.rng.below(25);
                    self.note(pos, "becomes a plant tip of random age, drawn from the simulator's seeded randomness");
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
                let d = self.leaf_distance_at(ns) + 1;
                if d != 1 || self.p.int(s, P::Distance) != d {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
                s
            }
            _ => return None,
        })
    }

    /// `LeavesBlock.getOptionalDistanceAt`: logs count as 0, other leaves as their distance.
    /// Only leaves carry the 1 to 7 `distance` property, so the class stands in for it.
    fn leaf_distance_at(&self, s: StateId) -> i32 {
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

    pub(crate) fn class_tick(&mut self, s: StateId, pos: Pos) -> bool {
        let Some(class) = self.p.info(s).declarer("tick") else { return false };
        match class {
            "CactusBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                }
            }
            "FarmlandBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.farmland_to_dirt(s, pos);
                }
            }
            "GrowingPlantBlock" | "BambooStalkBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, true, crate::level::UPDATE_LIMIT);
                }
            }
            "LeavesBlock" => {
                let mut d = 7;
                for dir in Dir::ALL {
                    d = d.min(self.leaf_distance_at(self.get(pos.offset(dir))) + 1);
                    if d == 1 {
                        break;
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
    fn farmland_to_dirt(&mut self, s: StateId, pos: Pos) {
        let base = self.p.info(s).fields.get("baseBlock").and_then(|v| v.as_str()).unwrap_or("minecraft:dirt");
        let Some(block) = self.p.data.block_index(base) else { return };
        let new = self.p.default_of(block);
        let old_top = self.p.data.boxes(s).iter().map(|b| b[4]).fold(0.0, f64::max);
        let new_top = self.p.data.boxes(new).iter().map(|b| b[4]).fold(0.0, f64::max);
        if new_top > old_top {
            let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
            let slab = [x, y + old_top, z, x + 1.0, y + new_top, z + 1.0];
            for i in self.entities_in(&slab, |_| true) {
                // `Shapes.collide` down by up to a block from a block higher.
                let b = self.entities[i].aabb();
                let offset = (slab[4] - (b[1] + 1.0)).max(-1.0);
                let p = self.entities[i].pos;
                self.set_entity_pos(i, [p[0], p[1] + 1.0 + offset, p[2]]);
            }
        }
        self.set_block(pos, new, flag::ALL);
    }
}

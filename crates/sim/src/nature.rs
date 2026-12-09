//! Plants, coral, eggs and other blocks of the natural world, by the class that declares each
//! method: big dripleaf, chorus, pale hanging moss, pale moss carpet, dirt paths, pointed
//! dripstone and sulfur spikes, coral, frogspawn, turtle and sniffer eggs, dried ghasts and
//! potent sulfur.
//!
//! Where the game draws a random number the simulator draws it the same way from the level's
//! generator and notes the result as decided by chance.

use crate::Sim;
use crate::fluids::FluidKind;
use crate::level::{UPDATE_LIMIT, flag};
use crate::ticks::priority;
use rdk_core::data::{StateId, flags};
use rdk_core::{Axis, Dir, Pos};

const PALE_MOSS_CARPET: &str = "minecraft:pale_moss_carpet";
const SULFUR_STATE: &str = "potent_sulfur_state";

impl Sim {
    fn id_is(&self, s: StateId, id: &str) -> bool {
        self.p.info(s).id == id
    }

    fn has_tag_of(&self, s: StateId, tag: &str) -> bool {
        self.p.info(s).has_tag(tag)
    }

    fn prop_is(&self, s: StateId, key: &str, v: &str) -> bool {
        self.p.data.get(s, key) == Some(v)
    }

    /// A block a class keeps in a field, such as coral's `deadBlock`.
    fn field_block(&self, s: StateId, name: &str) -> Option<u32> {
        let id = self.p.info(s).fields.get(name)?.as_str()?;
        self.p.data.block_index(id)
    }

    /// `Block.withPropertiesOf`: the default state of `block` with each property it shares
    /// with `s`.
    pub(crate) fn with_properties_of(&self, block: u32, s: StateId) -> StateId {
        let info = &self.p.data.blocks[block as usize];
        let mut out = info.default_state;
        for (name, _) in &info.props {
            if let Some(v) = self.p.data.get(s, name) {
                out = self.p.data.with(out, name, v);
            }
        }
        out
    }

    /// `canSurvive` of the classes here; `None` for other classes.
    pub(crate) fn nature_can_survive(&self, s: StateId, pos: Pos) -> Option<bool> {
        let p = self.p.clone();
        let class = p.info(s).declarer("canSurvive")?;
        let this = self.block(s);
        let below = self.get(pos.below());
        Some(match class {
            "BigDripleafBlock" => {
                self.is(below, this)
                    || self.id_is(below, "minecraft:big_dripleaf_stem")
                    || self.has_tag_of(below, "minecraft:supports_big_dripleaf")
            }
            "BigDripleafStemBlock" => {
                let above = self.get(pos.above());
                (self.is(below, this) || self.has_tag_of(below, "minecraft:supports_big_dripleaf"))
                    && (self.is(above, this) || self.id_is(above, "minecraft:big_dripleaf"))
            }
            "ChorusFlowerBlock" => self.chorus_flower_survives(s, pos)?,
            "ChorusPlantBlock" => self.chorus_plant_survives(s, pos),
            "HangingMossBlock" => self.moss_can_stay(s, pos),
            "MossyCarpetBlock" => {
                if self.prop_is(s, "bottom", "true") {
                    !self.is_air(below)
                } else {
                    self.is(below, this) && self.prop_is(below, "bottom", "true")
                }
            }
            "PathBlock" => {
                let above = self.get(pos.above());
                !self.p.has_flag(above, flags::SOLID) || self.p.info(above).is_a("FenceGateBlock")
            }
            "SpeleothemBlock" => self.speleothem_valid(s, pos, self.tip_dir(s)?),
            _ => return None,
        })
    }

    /// `updateShape` of the classes here; `None` for other classes. The water inside a
    /// waterlogged block is woken by `update_shape` itself.
    pub(crate) fn nature_update_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> Option<StateId> {
        let p = self.p.clone();
        let class = p.info(s).declarer("updateShape")?;
        let this = self.block(s);
        let air = self.air();
        Some(match class {
            "BigDripleafBlock" => {
                if dir == Dir::Down && !self.class_can_survive(s, pos)? {
                    air
                } else if dir == Dir::Up && self.is(ns, this) {
                    self.with_properties_of(self.p.data.block_index("minecraft:big_dripleaf_stem")?, s)
                } else {
                    s
                }
            }
            "BigDripleafStemBlock" => {
                if dir.axis() == Axis::Y && !self.class_can_survive(s, pos)? {
                    self.schedule(pos, this, 1, priority::NORMAL);
                }
                s
            }
            "ChorusFlowerBlock" => {
                if dir != Dir::Up && !self.class_can_survive(s, pos)? {
                    self.schedule(pos, this, 1, priority::NORMAL);
                }
                s
            }
            "ChorusPlantBlock" => {
                if !self.chorus_plant_survives(s, pos) {
                    self.schedule(pos, this, 1, priority::NORMAL);
                    s
                } else {
                    let connect = self.is(ns, this)
                        || self.id_is(ns, "minecraft:chorus_flower")
                        || dir == Dir::Down && self.has_tag_of(ns, "minecraft:supports_chorus_plant");
                    self.p.data.with(s, dir.name(), if connect { "true" } else { "false" })
                }
            }
            "HangingMossBlock" => {
                if !self.moss_can_stay(s, pos) {
                    self.schedule(pos, this, 1, priority::NORMAL);
                }
                let tip = !self.is(self.get(pos.below()), this);
                self.p.data.with(s, "tip", if tip { "true" } else { "false" })
            }
            "MossyCarpetBlock" => {
                if !self.class_can_survive(s, pos)? {
                    air
                } else {
                    let n = self.carpet_updated(s, pos, false);
                    if self.carpet_has_faces(n) { n } else { air }
                }
            }
            "PathBlock" => {
                if dir == Dir::Up && !self.class_can_survive(s, pos)? {
                    self.schedule(pos, this, 1, priority::NORMAL);
                }
                s
            }
            "SpeleothemBlock" => self.speleothem_shape(s, pos, dir)?,
            "CoralBlock" => {
                if !self.water_around(pos) {
                    self.coral_schedule_die(s, pos);
                }
                s
            }
            "CoralPlantBlock" | "CoralFanBlock" => {
                // `BaseCoralPlantTypeBlock.updateShape` after it asks the same of the ground.
                if dir == Dir::Down && !self.class_can_survive(s, pos)? {
                    air
                } else {
                    self.coral_try_die(s, pos);
                    s
                }
            }
            "CoralWallFanBlock" => {
                // `BaseCoralWallFanBlock.updateShape` after it asks the same of the wall.
                let facing = Dir::parse(self.p.data.get(s, "facing")?)?;
                if dir.opposite() == facing && !self.class_can_survive(s, pos)? {
                    air
                } else {
                    self.coral_try_die(s, pos);
                    s
                }
            }
            "PotentSulfurBlock" => self.sulfur_valid(s, pos),
            _ => return None,
        })
    }

    /// A scheduled tick of the classes here; false for other classes.
    pub(crate) fn nature_tick(&mut self, s: StateId, pos: Pos) -> bool {
        let p = self.p.clone();
        let Some(class) = p.info(s).declarer("tick") else { return false };
        match class {
            "BigDripleafBlock" => self.dripleaf_tick(s, pos),
            "BigDripleafStemBlock" | "ChorusFlowerBlock" | "ChorusPlantBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                }
            }
            "HangingMossBlock" => {
                if !self.moss_can_stay(s, pos) {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                }
            }
            // `PathBlock.turnToBaseBlock` is farmland's: lift what lies on it, then dirt.
            "PathBlock" => self.farmland_to_dirt(s, pos),
            "SpeleothemBlock" => {
                let Some(tip) = self.tip_dir(s) else { return false };
                if tip == Dir::Up && !self.speleothem_valid(s, pos, tip) {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                } else if tip == Dir::Down {
                    // `spawnFallingStalactite`.
                    self.note(pos, "a stalactite falls as falling block entities, which the simulator does not copy");
                }
            }
            "CoralBlock" => {
                if !self.water_around(pos) {
                    let Some(dead) = self.field_block(s, "deadBlock") else { return false };
                    self.set_block(pos, self.p.default_of(dead), flag::CLIENTS);
                }
            }
            "CoralPlantBlock" | "CoralFanBlock" | "CoralWallFanBlock" => {
                if !self.coral_has_water(s, pos) {
                    let Some(dead) = self.field_block(s, "deadBlock") else { return false };
                    let mut n = self.p.data.with(self.p.default_of(dead), "waterlogged", "false");
                    if class == "CoralWallFanBlock" {
                        n = self.p.data.with(n, "facing", self.p.data.get(s, "facing").unwrap_or("north"));
                    }
                    self.set_block(pos, n, flag::CLIENTS);
                }
            }
            "FrogspawnBlock" => {
                if self.class_can_survive(s, pos) == Some(false) {
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                } else {
                    // `hatchFrogspawn`.
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                    // `random.nextInt(2, 6)` tadpoles at places drawn by chance; none are made.
                    self.note(
                        pos,
                        "frogspawn hatches into a random number of tadpoles, which the simulator does not have",
                    );
                }
            }
            "SnifferEggBlock" => {
                let hatch = self.p.data.get(s, "hatch").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                if hatch != 2 {
                    self.set_block(pos, self.p.data.with(s, "hatch", &(hatch + 1).to_string()), flag::CLIENTS);
                } else {
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                    self.note(pos, "a sniffer egg hatches into a sniffer, which the simulator does not have");
                }
            }
            "DriedGhastBlock" => {
                let level = self.p.data.get(s, "hydration").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                if self.prop_is(s, "waterlogged", "true") {
                    // `tickWaterlogged`.
                    if level != 3 {
                        self.set_block(pos, self.p.data.with(s, "hydration", &(level + 1).to_string()), flag::CLIENTS);
                    } else {
                        // `spawnGhastling`.
                        self.remove_block(pos, false);
                        self.note(pos, "a dried ghast hatches into a ghastling, which the simulator does not have");
                    }
                } else if level > 0 {
                    self.set_block(pos, self.p.data.with(s, "hydration", &(level - 1).to_string()), flag::CLIENTS);
                }
            }
            _ => return false,
        }
        true
    }

    /// `onPlace` of the classes here; false for other classes.
    pub(crate) fn nature_on_place(&mut self, s: StateId, pos: Pos) -> bool {
        let p = self.p.clone();
        let Some(class) = p.info(s).declarer("onPlace") else { return false };
        let this = self.block(s);
        match class {
            "CoralPlantBlock" | "CoralFanBlock" | "CoralWallFanBlock" => self.coral_try_die(s, pos),
            "FrogspawnBlock" => {
                // `random.nextInt(minHatchTickDelay, maxHatchTickDelay)`.
                let delay = self.random.next_int_range(3600, 12000);
                self.chance(pos, "frogspawn hatches after a time drawn by chance, 3600 to 11999 ticks");
                self.schedule(pos, this, delay, priority::NORMAL);
            }
            "SnifferEggBlock" => {
                // The boost only shows particles besides the time it halves.
                let boosted = self.has_tag_of(self.get(pos.below()), "minecraft:sniffer_egg_hatch_boost");
                let hatch_time = if boosted { 12000 } else { 24000 };
                // `progressionTickDelay + level.getRandom().nextInt(300)`.
                let delay = hatch_time / 3 + self.random.next_int(300);
                self.chance(pos, "a sniffer egg cracks after a time drawn by chance, up to 299 ticks more");
                self.schedule(pos, this, delay, priority::NORMAL);
            }
            // Only particles on sand.
            "TurtleEggBlock" => {}
            "PotentSulfurBlock" => {
                // The sound and game event aside, an eruption starts with a block event.
                let st = self.p.data.get(s, SULFUR_STATE);
                if st == Some("erupting") || st == Some("continuous") {
                    self.block_event(pos, this, 0, 0);
                }
            }
            _ => return false,
        }
        true
    }

    /// `neighborChanged` of the classes here; false for other classes.
    pub(crate) fn nature_neighbor_changed(&mut self, s: StateId, pos: Pos) -> bool {
        match self.p.info(s).declarer("neighborChanged") {
            Some("BigDripleafBlock") => {
                if self.has_neighbor_signal(pos) {
                    self.reset_tilt(s, pos);
                }
                true
            }
            _ => false,
        }
    }

    /// `triggerEvent` of the classes here; `None` for other classes.
    pub(crate) fn nature_trigger_event(&mut self, s: StateId) -> Option<bool> {
        match self.p.info(s).declarer("triggerEvent") {
            // It only stamps the block entity's `eruptionTick`, which times the client's plume.
            Some("PotentSulfurBlock") => Some(true),
            _ => None,
        }
    }

    // Big dripleaf.

    /// `BigDripleafBlock.entityInside`: an entity on the leaf starts it tilting.
    pub(crate) fn dripleaf_entity_inside(&mut self, i: usize, s: StateId, pos: Pos) {
        let e = &self.entities[i];
        // `canEntityTilt`: `pos.getY() + 0.6875F` is a float.
        let tilts = e.on_ground && e.pos[1] > (pos.y as f32 + 0.6875f32) as f64;
        if self.prop_is(s, "tilt", "none") && tilts && !self.has_neighbor_signal(pos) {
            self.set_tilt_and_schedule(s, pos, "unstable");
        }
    }

    /// `BigDripleafBlock.tick`.
    fn dripleaf_tick(&mut self, s: StateId, pos: Pos) {
        if self.has_neighbor_signal(pos) {
            self.reset_tilt(s, pos);
        } else {
            match self.p.data.get(s, "tilt") {
                Some("unstable") => self.set_tilt_and_schedule(s, pos, "partial"),
                Some("partial") => self.set_tilt_and_schedule(s, pos, "full"),
                Some("full") => self.reset_tilt(s, pos),
                _ => {}
            }
        }
    }

    /// `setTiltAndScheduleTick`, without its sound; `DELAY_UNTIL_NEXT_TILT_STATE`.
    fn set_tilt_and_schedule(&mut self, s: StateId, pos: Pos, tilt: &str) {
        self.set_tilt(s, pos, tilt);
        let delay = match tilt {
            "unstable" | "partial" => 10,
            "full" => 100,
            _ => -1,
        };
        if delay != -1 {
            self.schedule(pos, self.block(s), delay, priority::NORMAL);
        }
    }

    /// `resetTilt`, without its sound.
    fn reset_tilt(&mut self, s: StateId, pos: Pos) {
        self.set_tilt(s, pos, "none");
    }

    /// `setTilt`; its game event only reaches sculk.
    fn set_tilt(&mut self, s: StateId, pos: Pos, tilt: &str) {
        self.set_block(pos, self.p.data.with(s, "tilt", tilt), flag::CLIENTS);
    }

    // Chorus.

    /// `ChorusFlowerBlock.canSurvive`.
    fn chorus_flower_survives(&self, s: StateId, pos: Pos) -> Option<bool> {
        let plant = self.field_block(s, "plant")?;
        let below = self.get(pos.below());
        if self.is(below, plant) || self.has_tag_of(below, "minecraft:supports_chorus_flower") {
            return Some(true);
        }
        if !self.is_air(below) {
            return Some(false);
        }
        let mut one = false;
        for d in Dir::HORIZONTAL {
            let n = self.get(pos.offset(d));
            if self.is(n, plant) {
                if one {
                    return Some(false);
                }
                one = true;
            } else if !self.is_air(n) {
                return Some(false);
            }
        }
        Some(one)
    }

    /// `ChorusPlantBlock.canSurvive`.
    fn chorus_plant_survives(&self, s: StateId, pos: Pos) -> bool {
        let this = self.block(s);
        let below = self.get(pos.below());
        let above_or_below = !self.is_air(self.get(pos.above())) && !self.is_air(below);
        for d in Dir::HORIZONTAL {
            let np = pos.offset(d);
            if self.is(self.get(np), this) {
                if above_or_below {
                    return false;
                }
                let under = self.get(np.below());
                if self.is(under, this) || self.has_tag_of(under, "minecraft:supports_chorus_plant") {
                    return true;
                }
            }
        }
        self.is(below, this) || self.has_tag_of(below, "minecraft:supports_chorus_plant")
    }

    // Pale moss.

    /// `HangingMossBlock.canStayAtPosition`.
    fn moss_can_stay(&self, s: StateId, pos: Pos) -> bool {
        self.multiface_can_attach(Dir::Up, pos.above()) || self.is(self.get(pos.above()), self.block(s))
    }

    /// `MossyCarpetBlock.hasFaces`.
    fn carpet_has_faces(&self, s: StateId) -> bool {
        self.prop_is(s, "bottom", "true")
            || Dir::HORIZONTAL.iter().any(|d| self.p.data.get(s, d.name()).is_some_and(|v| v != "none"))
    }

    /// `MossyCarpetBlock.getUpdatedState`.
    fn carpet_updated(&self, s: StateId, pos: Pos, create_sides: bool) -> StateId {
        let carpet = self.p.data.block_index(PALE_MOSS_CARPET);
        let is_carpet = |st: StateId| carpet.is_some_and(|c| self.is(st, c));
        let base = self.prop_is(s, "bottom", "true");
        let create = create_sides || base;
        let mut above = None;
        let mut below = None;
        let mut st = s;
        for d in Dir::HORIZONTAL {
            let k = d.name();
            // `canSupportAtFace`, which is never true upward.
            let mut side = if self.multiface_can_attach(d, pos.offset(d)) {
                if create {
                    "low"
                } else {
                    match self.p.data.get(s, k) {
                        Some("low") => "low",
                        Some("tall") => "tall",
                        _ => "none",
                    }
                }
            } else {
                "none"
            };
            if side == "low" {
                let a = *above.get_or_insert_with(|| self.get(pos.above()));
                if is_carpet(a) && !self.prop_is(a, k, "none") && !self.prop_is(a, "bottom", "true") {
                    side = "tall";
                }
                if !base {
                    let b = *below.get_or_insert_with(|| self.get(pos.below()));
                    if is_carpet(b) && self.prop_is(b, k, "none") {
                        side = "none";
                    }
                }
            }
            st = self.p.data.with(st, k, side);
        }
        st
    }

    // Pointed dripstone and sulfur spikes.

    fn tip_dir(&self, s: StateId) -> Option<Dir> {
        Dir::parse(self.p.data.get(s, "vertical_direction")?)
    }

    /// `SpeleothemBlock.isSpeleothemWithDirection`.
    pub(crate) fn speleothem_toward(&self, s: StateId, tip: Dir) -> bool {
        self.has_tag_of(s, "minecraft:speleothems") && self.tip_dir(s) == Some(tip)
    }

    /// `SpeleothemBlock.isValidSpeleothemPlacement`.
    fn speleothem_valid(&self, s: StateId, pos: Pos, tip: Dir) -> bool {
        let behind = pos.offset(tip.opposite());
        let bs = self.get(behind);
        self.sturdy_at(behind, tip) || self.speleothem_toward(bs, tip) && self.is(bs, self.block(s))
    }

    /// `SpeleothemBlock.calculateSpeleothemThickness`.
    pub(crate) fn speleothem_thickness(&self, s: StateId, pos: Pos, tip: Dir, merge: bool) -> &'static str {
        let base = tip.opposite();
        let front = self.get(pos.offset(tip));
        if self.speleothem_toward(front, base) && self.is(front, self.block(s)) {
            if !merge && !self.prop_is(front, "thickness", "tip_merge") { "tip" } else { "tip_merge" }
        } else if !self.speleothem_toward(front, tip) {
            "tip"
        } else if !self.prop_is(front, "thickness", "tip") && !self.prop_is(front, "thickness", "tip_merge") {
            if !self.speleothem_toward(self.get(pos.offset(base)), tip) { "base" } else { "middle" }
        } else {
            "frustum"
        }
    }

    /// `SpeleothemBlock.updateShape`.
    fn speleothem_shape(&mut self, s: StateId, pos: Pos, dir: Dir) -> Option<StateId> {
        if dir.axis() != Axis::Y {
            return Some(s);
        }
        let tip = self.tip_dir(s)?;
        let this = self.block(s);
        Some(if tip == Dir::Down && self.ticks.has(pos, this) {
            s
        } else if dir == tip.opposite() && !self.speleothem_valid(s, pos, tip) {
            self.schedule(pos, this, if tip == Dir::Down { 2 } else { 1 }, priority::NORMAL);
            s
        } else {
            let merge = self.prop_is(s, "thickness", "tip_merge");
            self.p.data.with(s, "thickness", self.speleothem_thickness(s, pos, tip, merge))
        })
    }

    // Coral.

    /// `CoralBlock.scanForWater`: water in any of the six neighbours.
    fn water_around(&self, pos: Pos) -> bool {
        Dir::ALL.iter().any(|&d| self.fluid_at(pos.offset(d)).is_some_and(|f| f.kind == FluidKind::Water))
    }

    /// `BaseCoralPlantTypeBlock.scanForWater`.
    fn coral_has_water(&self, s: StateId, pos: Pos) -> bool {
        self.prop_is(s, "waterlogged", "true") || self.water_around(pos)
    }

    /// `BaseCoralPlantTypeBlock.tryScheduleDieTick`.
    fn coral_try_die(&mut self, s: StateId, pos: Pos) {
        if !self.coral_has_water(s, pos) {
            self.coral_schedule_die(s, pos);
        }
    }

    fn coral_schedule_die(&mut self, s: StateId, pos: Pos) {
        // `60 + random.nextInt(40)`.
        let delay = 60 + self.random.next_int(40);
        self.chance(pos, "coral out of water dies after a time drawn by chance, 60 to 99 ticks");
        self.schedule(pos, self.block(s), delay, priority::NORMAL);
    }

    // Potent sulfur.

    /// `PotentSulfurBlock.validBlockState`.
    fn sulfur_valid(&mut self, s: StateId, pos: Pos) -> StateId {
        let water_source = self.fluid_at(pos.above()).is_some_and(|f| f.kind == FluidKind::Water && f.source);
        if !water_source {
            return self.p.data.with(s, SULFUR_STATE, "dry");
        }
        let below = self.get(pos.below());
        // `isSourceIfFluid`.
        let source_if_fluid = self.fluid(below).is_none_or(|f| f.source);
        if self.has_tag_of(below, "minecraft:causes_continuous_geyser_eruptions") && source_if_fluid {
            self.p.data.with(s, SULFUR_STATE, "continuous")
        } else if self.has_tag_of(below, "minecraft:causes_periodic_geyser_eruptions") && source_if_fluid {
            let erupting = self.prop_is(s, SULFUR_STATE, "erupting");
            let geyser = erupting || self.prop_is(s, SULFUR_STATE, "dormant");
            if !geyser && self.bes.get(pos).is_some() {
                // `resetCountdown`.
                self.note(pos, "a geyser's countdown restarts, which the simulator does not keep");
            }
            if erupting { s } else { self.p.data.with(s, SULFUR_STATE, "dormant") }
        } else {
            self.p.data.with(s, SULFUR_STATE, "wet")
        }
    }
}

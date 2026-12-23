//! Plants, coral, eggs and other blocks of the natural world, by the class that declares each
//! method: big dripleaf, chorus, pale hanging moss, pale moss carpet, dirt paths, pointed
//! dripstone, sulfur spikes and icicles, coral, frogspawn, turtle and sniffer eggs, dried ghasts,
//! potent sulfur, frosted ice and brittle ice.
//!
//! Where the game draws a random number the simulator draws it the same way from the level's
//! generator and notes the result as decided by chance.

use crate::Sim;
use crate::fluids::FluidKind;
use crate::level::{UPDATE_LIMIT, flag};
use crate::ticks::priority;
use rdk_core::data::{StateId, flags};
use rdk_core::nbt::Nbt;
use rdk_core::{Axis, Dir, Pos};

pub(crate) const SULFUR_STATE: &str = "potent_sulfur_state";

impl Sim {
    pub(crate) fn id_is(&self, s: StateId, id: &str) -> bool {
        self.p.info(s).id == id
    }

    pub(crate) fn has_tag_of(&self, s: StateId, tag: &str) -> bool {
        self.p.info(s).has_tag(tag)
    }

    fn prop_is(&self, s: StateId, key: &str, v: &str) -> bool {
        self.p.data.get(s, key) == Some(v)
    }

    /// A block a class keeps in a field, such as coral's `deadBlock`.
    pub(crate) fn field_block(&self, s: StateId, name: &str) -> Option<u32> {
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
                    let n = self.mossy_carpet_state(s, pos, false);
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
            "PathBlock" => self.farmland_to_dirt(s, pos, None),
            "AbstractCauldronBlock" => self.cauldron_drip(s, pos),
            "FrostedIceBlock" => self.frosted_tick(s, pos),
            "FireBlock" => self.fire_tick(s, pos),
            "EyeblossomBlock" => {
                self.eyeblossom_change(s, pos);
            }
            "SpeleothemBlock" => {
                if self.speleothem_toward(s, Dir::Up) && !self.speleothem_valid(s, pos, Dir::Up) {
                    self.destroy_block(pos, true, UPDATE_LIMIT);
                } else {
                    self.spawn_falling_stalactite(s, pos);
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
                    // `hatchFrogspawn`, then `spawnTadpoles`.
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                    self.hatch_tadpoles(pos);
                }
            }
            "SnifferEggBlock" => {
                let hatch = self.p.data.get(s, "hatch").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                // RANDOM: `0.9F + random.nextFloat() * 0.2F` for the crack's or the hatch's pitch.
                self.random.next_float();
                if hatch != 2 {
                    self.set_block(pos, self.p.data.with(s, "hatch", &(hatch + 1).to_string()), flag::CLIENTS);
                } else {
                    self.destroy_block(pos, false, UPDATE_LIMIT);
                    self.hatch_sniffer(pos);
                }
            }
            "DriedGhastBlock" => {
                let level = self.p.data.get(s, "hydration").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                if self.prop_is(s, "waterlogged", "true") {
                    // `tickWaterlogged`.
                    if level != 3 {
                        self.set_block(pos, self.p.data.with(s, "hydration", &(level + 1).to_string()), flag::CLIENTS);
                        self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(s));
                    } else {
                        // `spawnGhastling`.
                        self.remove_block(pos, false);
                        self.hatch_ghastling(s, pos);
                    }
                } else if level > 0 {
                    self.set_block(pos, self.p.data.with(s, "hydration", &(level - 1).to_string()), flag::CLIENTS);
                    self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(s));
                }
            }
            _ => return false,
        }
        true
    }

    /// `FrogspawnBlock.spawnTadpoles`: two to five tadpoles, each made (as a breeding spawn,
    /// with no `finalizeSpawn`) and then placed at a drawn spot and yaw half a block down, kept
    /// for good.
    fn hatch_tadpoles(&mut self, pos: Pos) {
        // RANDOM: `random.nextInt(2, 6)` on the level's generator.
        let n = self.random.next_int_range(2, 6);
        for _ in 0..n {
            let opts = crate::mob::MobOptions { reason: None, persistent: true, ..Default::default() };
            let Some(uid) = self.summon_mob("minecraft:tadpole", [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5], &opts)
            else {
                continue;
            };
            // RANDOM: `getRandomTadpolePositionOffset` for x then z, `random.nextInt(1, 361)`.
            let x = pos.x as f64 + self.random.next_double().clamp(0.2f32 as f64, 0.7999999970197678);
            let z = pos.z as f64 + self.random.next_double().clamp(0.2f32 as f64, 0.7999999970197678);
            let y_rot = self.random.next_int_range(1, 361) as f32;
            let Some(i) = self.index_of(uid) else { continue };
            // `snapTo(x, y, z, yRot, 0)`.
            let at = [x, pos.y as f64 - 0.5, z];
            self.set_entity_pos(i, at);
            self.entities[i].old_pos = at;
            let l = self.living_mut(i);
            l.y_rot = y_rot;
            l.y_rot_o = y_rot;
            l.x_rot = 0.0;
            l.x_rot_o = 0.0;
        }
        self.chance(pos, "frogspawn hatches a number of tadpoles drawn by chance, at drawn spots");
    }

    /// The rest of `DriedGhastBlock.spawnGhastling`: a baby happy ghast, with no
    /// `finalizeSpawn`, facing as the block `s` did.
    fn hatch_ghastling(&mut self, s: StateId, pos: Pos) {
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        let Some(uid) = self.summon_mob("minecraft:happy_ghast", at, &opts) else { return };
        let Some(i) = self.index_of(uid) else { return };
        self.mob_set_baby(i, true);
        let y_rot = crate::boat::to_y_rot(self.p.dir(s, crate::blocks::P::Facing));
        let l = self.living_mut(i);
        l.y_head_rot = y_rot;
        l.y_rot = y_rot;
        l.y_rot_o = y_rot;
        l.x_rot = 0.0;
        l.x_rot_o = 0.0;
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
                self.game_event_at(crate::vibration::GameEvent::BlockPlace, pos, crate::vibration::Context::state(s));
                // `progressionTickDelay + level.getRandom().nextInt(300)`.
                let delay = hatch_time / 3 + self.random.next_int(300);
                self.chance(pos, "a sniffer egg cracks after a time drawn by chance, up to 299 ticks more");
                self.schedule(pos, this, delay, priority::NORMAL);
            }
            // Only particles on sand.
            "TurtleEggBlock" => {}
            "FrostedIceBlock" => {
                // `Mth.nextInt(level.getRandom(), 60, 120)`.
                let delay = self.random.next_int_between(60, 120);
                self.chance(pos, "frosted ice ages and melts at times drawn by chance");
                self.schedule(pos, this, delay, priority::NORMAL);
            }
            "PotentSulfurBlock" => {
                // The sound aside, an eruption starts with a block event and a game event.
                let st = self.p.data.get(s, SULFUR_STATE);
                if st == Some("erupting") || st == Some("continuous") {
                    self.block_event(pos, this, 0, 0);
                    self.game_event_at(crate::vibration::GameEvent::BlockActivate, pos, crate::vibration::Context::state(s));
                }
            }
            _ => return false,
        }
        true
    }

    /// `neighborChanged` of the classes here; false for other classes.
    pub(crate) fn nature_neighbor_changed(&mut self, s: StateId, pos: Pos, block: u32) -> bool {
        match self.p.info(s).declarer("neighborChanged") {
            // `FrostedIceBlock.neighborChanged`: frosted ice next to frosted ice that changed melts
            // when fewer than two of it are around.
            Some("FrostedIceBlock") => {
                if block == self.block(s) && self.frosted_fewer_than(pos, self.block(s), 2) {
                    self.ice_melt(s, pos);
                }
                true
            }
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

    // Frosted and brittle ice.

    /// `FrostedIceBlock.fewerNeigboursThan`.
    fn frosted_fewer_than(&self, pos: Pos, this: u32, limit: i32) -> bool {
        let mut n = 0;
        for d in Dir::ALL {
            if self.is(self.get(pos.offset(d)), this) {
                n += 1;
                if n >= limit {
                    return false;
                }
            }
        }
        true
    }

    /// `FrostedIceBlock.tick`: by chance, or with fewer than four of it around, it ages in light
    /// brighter than 11 less its age; the oldest melts and ages its neighbours.
    fn frosted_tick(&mut self, s: StateId, pos: Pos) {
        let this = self.block(s);
        if self.random.next_int(3) == 0 || self.frosted_fewer_than(pos, this, 4) {
            let end = self.dimension() == crate::Dimension::TheEnd;
            let brightness = if end { self.block_light(pos) } else { self.max_local_raw_brightness(pos) };
            let age = self.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
            let dampening = self.p.data.state(s).dampening as i32;
            if brightness > 11 - age - dampening && self.ice_slightly_melt(s, pos) {
                self.ice_propagate_melting(this, pos);
                return;
            }
        }
        let delay = self.cracking_ice_delay(this);
        self.schedule(pos, this, delay, priority::NORMAL);
    }

    /// `CrackingIceBlock.getTickDelay`: `Mth.nextInt(random, 20, 40)` for frosted ice, and for
    /// brittle ice 24 with no draw.
    fn cracking_ice_delay(&mut self, this: u32) -> i32 {
        if this == self.p.t.brittle_ice { 24 } else { self.random.next_int_between(20, 40) }
    }

    /// `CrackingIceBlock.propagateMelting`: the ice of the same kind around cracks too. What
    /// melts by that goes no further.
    fn ice_propagate_melting(&mut self, this: u32, pos: Pos) {
        for d in Dir::ALL {
            let at = pos.offset(d);
            let ns = self.get(at);
            if self.is(ns, this) && !self.ice_slightly_melt(ns, at) {
                let delay = self.cracking_ice_delay(this);
                self.schedule(at, this, delay, priority::NORMAL);
            }
        }
    }

    /// `CrackingIceBlock.slightlyMelt`: one age older, or at age 3 melted: whether it melted.
    fn ice_slightly_melt(&mut self, s: StateId, pos: Pos) -> bool {
        let age = self.p.data.get(s, "age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        if age < 3 {
            self.set_block(pos, self.p.data.with(s, "age", &(age + 1).to_string()), flag::CLIENTS);
            self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::state(s));
            return false;
        }
        if self.block(s) == self.p.t.brittle_ice {
            // `BrittleIceBlock.melt`.
            self.destroy_block(pos, false, UPDATE_LIMIT);
        } else {
            self.chance(pos, "frosted ice melted");
            self.ice_melt(s, pos);
        }
        true
    }

    /// `BrittleIceBlock.stepOn` for the entity `i` on the brittle ice `s` at `pos`: it cracks,
    /// and not again while the tick it schedules is pending. That tick does nothing else.
    pub(crate) fn brittle_ice_step_on(&mut self, i: usize, s: StateId, pos: Pos) {
        let this = self.block(s);
        // `shouldEntityIncreaseCracking`. Spawn protection is not simulated.
        if !self.is_living(i)
            || self.entity_type_is(i, "minecraft:does_not_break_brittle_ice")
            || !self.is_player(i) && !self.rule_on("mob_griefing", true)
            || self.ticks.has(pos, this)
        {
            return;
        }
        if self.ice_slightly_melt(s, pos) {
            self.ice_propagate_melting(this, pos);
        }
        let delay = self.cracking_ice_delay(this);
        self.schedule(pos, this, delay, priority::NORMAL);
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
    pub(crate) fn set_tilt_and_schedule(&mut self, s: StateId, pos: Pos, tilt: &str) {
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

    /// `setTilt`: a tilt other than the unstable one, when new, is a vibration.
    fn set_tilt(&mut self, s: StateId, pos: Pos, tilt: &str) {
        self.set_block(pos, self.p.data.with(s, "tilt", tilt), flag::CLIENTS);
        if tilt != "unstable" && !self.prop_is(s, "tilt", tilt) {
            self.game_event_at(crate::vibration::GameEvent::BlockChange, pos, crate::vibration::Context::default());
        }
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
    pub(crate) fn carpet_has_faces(&self, s: StateId) -> bool {
        self.prop_is(s, "bottom", "true")
            || Dir::HORIZONTAL.iter().any(|d| self.p.data.get(s, d.name()).is_some_and(|v| v != "none"))
    }

    // Pointed dripstone, sulfur spikes and icicles.

    pub(crate) fn tip_dir(&self, s: StateId) -> Option<Dir> {
        Dir::parse(self.p.data.get(s, "vertical_direction")?)
    }

    /// `SpeleothemBlock.isSpeleothemWithDirection`.
    pub(crate) fn speleothem_toward(&self, s: StateId, tip: Dir) -> bool {
        self.has_tag_of(s, "minecraft:speleothems") && self.tip_dir(s) == Some(tip)
    }

    /// `SpeleothemBlock.spawnFallingStalactite`: the stalactite and each one hanging below it
    /// fall, down to the tip, which carries the damage. The block below is read again after each
    /// fall, as the fall has updated its shape.
    pub(crate) fn spawn_falling_stalactite(&mut self, s: StateId, pos: Pos) {
        let (mut at, mut st) = (pos, s);
        while self.speleothem_toward(st, Dir::Down) {
            let i = self.fall(st, at);
            if self.speleothem_tip(st, true) {
                // `Math.max`, so a short stalactite hurts as one of six.
                let size = (1 + pos.y - at.y).max(6);
                if let crate::entity::EntityKind::FallingBlock { hurts, .. } = &mut self.entities[i].kind {
                    *hurts = Some((size as f32, 40));
                }
                break;
            }
            at = at.below();
            st = self.get(at);
        }
    }

    /// `SpeleothemBlock.isValidSpeleothemPlacement`.
    pub(crate) fn speleothem_valid(&self, s: StateId, pos: Pos, tip: Dir) -> bool {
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
                self.set_be_tag(pos, "countdown", Some(Nbt::Int(-1)));
            }
            if erupting { s } else { self.p.data.with(s, SULFUR_STATE, "dormant") }
        } else {
            self.p.data.with(s, SULFUR_STATE, "wet")
        }
    }

    /// `PotentSulfurBlockEntity.isGeyserPassableBlock`, with `CollisionContext.positionContext`
    /// at height `y`.
    fn geyser_passable(&self, s: StateId, pos: Pos, y: i32) -> bool {
        if self.is_air(s) || self.id_is(s, "minecraft:water") {
            return true;
        }
        let ctx = crate::entity::CollCtx { bottom: y as f64, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false, stands_on_lava: false, ignored: [None; 2] };
        self.collision_boxes(s, pos, &ctx).is_empty()
    }

    /// `PotentSulfurBlockEntity.findNoxiousGasSourceBlock`: the first open block above the water
    /// over the sulfur, up to five blocks up.
    fn noxious_gas_source(&self, origin: Pos) -> Option<Pos> {
        let max_y = origin.y + 4 + 1;
        let mut pos = origin.above();
        while pos.y <= max_y {
            let s = self.get(pos);
            let waterlogged = self.fluid_at(pos).is_some_and(|f| f.kind == FluidKind::Water && f.source);
            if !waterlogged || !self.id_is(s, "minecraft:water") && !self.geyser_passable(s, pos, origin.y) {
                if self.is_air(s) || self.geyser_passable(s, pos, origin.y) {
                    return Some(pos);
                }
                break;
            }
            pos = pos.above();
        }
        None
    }

    /// The ticker `PotentSulfurBlock.getTicker` gives on the server. A wet or dormant sulfur's
    /// nausea only reaches living entities, which the simulator does not have.
    pub(crate) fn sulfur_tick(&mut self, pos: Pos, s: StateId) {
        match self.p.data.get(s, SULFUR_STATE) {
            Some("dormant") => self.sulfur_countdown(pos, s),
            Some("erupting") => {
                self.sulfur_launch(pos);
                self.sulfur_countdown(pos, s);
            }
            Some("continuous") => self.sulfur_launch(pos),
            _ => {}
        }
    }

    /// `PotentSulfurBlockEntity.SERVER_WAITING_COUNTDOWN_TICKER`: every 20 ticks a geyser counts
    /// down, from a wait drawn from the world seed and its position, and turns from dormant to
    /// erupting and back when it runs out.
    fn sulfur_countdown(&mut self, pos: Pos, s: StateId) {
        if !self.time.is_multiple_of(20) {
            return;
        }
        let Some(source) = self.noxious_gas_source(pos) else { return };
        let mut countdown = match self.be_tag(pos, "countdown") {
            Some(Nbt::Int(n)) => n,
            _ => -1,
        };
        let dormant = self.prop_is(s, SULFUR_STATE, "dormant");
        if countdown <= 0 {
            let water = source.y - pos.y - 1;
            // `geyserPositional`: `new XoroshiroRandomSource(seed ^ GEYSER_SALT).forkPositional().at(pos)`.
            let mut r = crate::random::Xoroshiro::from_seed(self.world_seed ^ -904011478).fork_at(pos.x, pos.y, pos.z);
            countdown = if dormant {
                10 * (water - 1) + r.next_int_between(15, 30)
            } else {
                r.next_int_any();
                water - 1 + r.next_int_between(1, 2)
            };
        }
        if countdown > 0 {
            countdown -= 1;
        }
        self.set_be_tag(pos, "countdown", Some(Nbt::Int(countdown)));
        if countdown == 0 {
            let next = if dormant { "erupting" } else { "dormant" };
            self.set_block(pos, self.p.data.with(s, SULFUR_STATE, next), flag::ALL);
            if !dormant {
                self.game_event_at(crate::vibration::GameEvent::BlockDeactivate, pos, crate::vibration::Context::state(s));
            }
        }
    }

    /// `PotentSulfurBlockEntity.LAUNCH_ENTITY_TICKER`: entities in the column over an erupting
    /// geyser, as high as six blocks for each block of water and as nothing blocks it, are pushed
    /// up while they rise slower than the water is deep allows.
    fn sulfur_launch(&mut self, pos: Pos) {
        let Some(source) = self.noxious_gas_source(pos) else { return };
        let water = source.y - pos.y - 1;
        // `getUnobstructedBlockCount`.
        let most = 6 * water;
        let start = pos.above();
        let height = (0..most).find(|&k| {
            let at = Pos::new(start.x, start.y + k, start.z);
            !self.geyser_passable(self.get(at), at, pos.y)
        });
        let height = height.unwrap_or(most);
        // `new AABB(pos.above()).expandTowards(0, height - 1, 0)`.
        let (x, y, z) = (start.x as f64, start.y as f64, start.z as f64);
        let up = (height - 1) as f64;
        let area = [x, y + up.min(0.0), z, x + 1.0, y + 1.0 + up.max(0.0), z + 1.0];
        // `NO_SPECTATORS` and `ENTITY_STILL_ALIVE`.
        for i in self.entities_in(&area, |_| true) {
            if self.is_spectator(i) || !self.is_alive(i) {
                continue;
            }
            let vy = self.entities[i].vel[1];
            // `checkFallDistanceAccumulation`.
            if vy > -0.5 && self.entities[i].fall_distance > 1.0 {
                self.entities[i].fall_distance = 1.0;
            }
            let launched = self.can_simulate_movement(i)
                && !self.is_flying(i)
                && self.entities[i].vehicle.is_none()
                && !self.entity_type_is(i, "minecraft:not_affected_by_geysers");
            if launched && vy < 0.3f32 as f64 + water as f64 * 0.1 {
                self.entities[i].vel[1] += 0.2f32 as f64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerOptions, Rules};
    use rdk_core::BlockState;
    use rdk_core::data::GameData;

    fn sim(rule: Option<(&str, bool)>) -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut data = GameData::from_json(&text).expect("game data");
        if let Some((name, on)) = rule {
            data.settings.game_rules.insert(name.to_string(), on.to_string());
        }
        let data = std::sync::Arc::new(data);
        let mut sim = Sim::new(data.clone(), Rules { random_tick_speed: 0, ..Rules::detect(&data) });
        sim.seed(1);
        sim
    }

    fn put(sim: &mut Sim, at: Pos, text: &str) {
        let s = sim.p.data.id_of(&BlockState::parse(text).unwrap()).unwrap();
        sim.put(at, s);
    }

    fn name(sim: &Sim, at: Pos) -> String {
        sim.p.data.name(sim.get(at)).to_string()
    }

    const ICE: Pos = Pos { x: 0, y: 0, z: 0 };

    fn step(sim: &mut Sim, i: usize) {
        let s = sim.get(ICE);
        sim.brittle_ice_step_on(i, s, ICE);
    }

    /// `BrittleIceBlock.stepOn`: one age a step, and none while the tick 24 ticks on is pending.
    /// `CrackingIceBlock` has no `tick`, so ice nobody stands on cracks no further.
    #[test]
    fn brittle_ice_cracks_once_every_24_ticks_it_is_stepped_on() {
        let mut sim = sim(None);
        put(&mut sim, ICE, "brittle_ice[age=0]");
        let uid = sim.add_player([0.5, 9.0, 0.5], &PlayerOptions::default());
        let i = sim.index_of(uid).unwrap();
        for age in 1..=3 {
            step(&mut sim, i);
            assert_eq!(name(&sim, ICE), format!("brittle_ice[age={age}]"));
            for _ in 0..23 {
                sim.run(1);
                step(&mut sim, i);
                assert_eq!(name(&sim, ICE), format!("brittle_ice[age={age}]"));
            }
            sim.run(1);
            assert_eq!(name(&sim, ICE), format!("brittle_ice[age={age}]"));
        }
        sim.run(100);
        assert_eq!(name(&sim, ICE), "brittle_ice[age=3]");
        step(&mut sim, i);
        assert_eq!(name(&sim, ICE), "air");
        let left_out: Vec<_> = sim.take_notes().into_iter().filter(|n| n.what.contains("does not copy")).collect();
        assert!(left_out.is_empty(), "{left_out:?}");
    }

    /// `CrackingIceBlock.propagateMelting`: ice that breaks cracks the brittle ice around it by
    /// one age. What that breaks passes nothing on, and what it cracks waits 24 ticks. Drops
    /// nothing (`destroyBlock(pos, false)`).
    #[test]
    fn breaking_brittle_ice_cracks_the_ice_around_it() {
        let mut sim = sim(None);
        put(&mut sim, ICE, "brittle_ice[age=3]");
        put(&mut sim, Pos::new(1, 0, 0), "brittle_ice[age=0]");
        put(&mut sim, Pos::new(-1, 0, 0), "brittle_ice[age=3]");
        put(&mut sim, Pos::new(-2, 0, 0), "brittle_ice[age=0]");
        put(&mut sim, Pos::new(0, 0, 1), "frosted_ice[age=0]");
        let uid = sim.add_player([0.5, 9.0, 0.5], &PlayerOptions::default());
        let i = sim.index_of(uid).unwrap();
        step(&mut sim, i);
        let names = [(0, 0), (1, 0), (-1, 0), (-2, 0), (0, 1)].map(|(x, z)| name(&sim, Pos::new(x, 0, z)));
        assert_eq!(names, ["air", "brittle_ice[age=1]", "air", "brittle_ice[age=0]", "frosted_ice[age=0]"]);
        let ice = sim.p.t.brittle_ice;
        assert!(sim.ticks.has(Pos::new(1, 0, 0), ice));
        assert!(!sim.ticks.has(Pos::new(-1, 0, 0), ice));
        // `stepOn` schedules its own tick even where the ice is gone.
        assert!(sim.ticks.has(ICE, ice));
        assert!(sim.take_dropped().is_empty());
    }

    /// `BrittleIceBlock.shouldEntityIncreaseCracking`: a mob needs `mobGriefing`, a stray is in
    /// `does_not_break_brittle_ice`, and an item is no living entity.
    #[test]
    fn who_cracks_brittle_ice() {
        for (mob, griefing, cracks) in [
            ("minecraft:pig", true, true),
            ("minecraft:pig", false, false),
            ("minecraft:stray", true, false),
            ("minecraft:minecart", true, false),
        ] {
            let mut sim = sim(Some(("mob_griefing", griefing)));
            put(&mut sim, ICE, "brittle_ice[age=0]");
            let at = [0.5, 1.0, 0.5];
            let uid = match mob {
                "minecraft:minecart" => sim.summon_minecart("minecart", at, [0.0; 3]),
                _ => sim.summon_mob(mob, at, &crate::MobOptions::default()),
            };
            let uid = uid.unwrap();
            let i = sim.index_of(uid).unwrap();
            step(&mut sim, i);
            assert_eq!(name(&sim, ICE), format!("brittle_ice[age={}]", cracks as i32), "{mob}, griefing {griefing}");
        }
    }
}

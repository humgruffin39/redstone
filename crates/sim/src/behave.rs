//! Each block's reactions, dispatched by kind: `neighborChanged`, `updateShape`, `canSurvive`,
//! `onPlace`, `affectNeighborsAfterRemoval`, `tick` and `triggerEvent`.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::level::flag;
use crate::orientation::Orientation;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::data::{StateId, Support};
use rdk_core::{Dir, Pos};

/// Instruments that sound from a head above a note block, as `worksAboveNoteBlock`.
const HEAD_INSTRUMENTS: &[&str] =
    &["zombie", "skeleton", "creeper", "dragon", "wither_skeleton", "piglin", "custom_head"];

impl Sim {
    pub(crate) fn handle_neighbor_changed(
        &mut self,
        s: StateId,
        pos: Pos,
        block: u32,
        orientation: Option<Orientation>,
        moved: bool,
    ) {
        match self.p.kind(s) {
            Kind::Wire => self.wire_neighbor_changed(s, pos, block, orientation),
            Kind::Repeater | Kind::Comparator => self.diode_neighbor_changed(s, pos),
            Kind::RedstoneTorch | Kind::RedstoneWallTorch => self.torch_neighbor_changed(s, pos),
            Kind::Lamp => {
                let lit = self.p.flag(s, P::Lit);
                if lit != self.has_neighbor_signal(pos) {
                    if lit {
                        self.schedule(pos, self.block(s), 4, priority::NORMAL);
                    } else {
                        self.set_block(pos, self.p.cycle(s, P::Lit), flag::CLIENTS);
                    }
                }
            }
            Kind::Piston => self.piston_check(s, pos),
            Kind::PistonHead => self.head_neighbor_changed(s, pos, block, orientation),
            Kind::NoteBlock => {
                let signal = self.has_neighbor_signal(pos);
                if signal != self.p.flag(s, P::Powered) {
                    if signal {
                        self.play_note(s, pos, None);
                    }
                    self.set_block(pos, self.p.with_flag(s, P::Powered, signal), flag::ALL);
                }
            }
            Kind::Door => self.door_neighbor_changed(s, pos, block),
            Kind::Trapdoor => {
                let signal = self.has_neighbor_signal(pos);
                if signal != self.p.flag(s, P::Powered) {
                    let mut n = s;
                    if self.p.flag(s, P::Open) != signal {
                        n = self.p.with_flag(n, P::Open, signal);
                        self.open_sound(pos, signal, None);
                    }
                    self.set_block(pos, self.p.with_flag(n, P::Powered, signal), flag::CLIENTS);
                    if self.p.flag(s, P::Waterlogged) {
                        self.schedule_water(pos);
                    }
                }
            }
            Kind::FenceGate => {
                let power = self.has_neighbor_signal(pos);
                if self.p.flag(s, P::Powered) != power {
                    let n = self.p.with_flag(self.p.with_flag(s, P::Powered, power), P::Open, power);
                    self.set_block(pos, n, flag::CLIENTS);
                    if self.p.flag(s, P::Open) != power {
                        self.open_sound(pos, power, None);
                    }
                }
            }
            Kind::Hopper => self.hopper_check(s, pos),
            Kind::Shelf => self.shelf_neighbor_changed(s, pos),
            Kind::Skull => {
                let signal = self.has_neighbor_signal(pos);
                if signal != self.p.flag(s, P::Powered) {
                    self.set_block(pos, self.p.with_flag(s, P::Powered, signal), flag::CLIENTS);
                }
            }
            Kind::Dispenser => {
                let trigger = self.has_neighbor_signal(pos)
                    || if self.rules.quasi_connectivity != 1 {
                        self.quasi_signal(pos)
                    } else {
                        self.has_neighbor_signal(pos.above())
                    };
                self.trigger_block(s, pos, trigger);
            }
            Kind::Crafter => {
                let trigger = self.has_neighbor_signal(pos);
                self.trigger_block(s, pos, trigger);
            }
            Kind::CopperBulb => self.bulb_check(s, pos),
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => self.rail_neighbor_changed(s, pos, block, moved),
            Kind::Tnt => self.tnt_check(pos, false),
            Kind::Liquid => self.liquid_check(s, pos),
            Kind::Unmodelled if self.p.info(s).declarer("neighborChanged") == Some("BellBlock") => {
                // `BellBlock.neighborChanged`: rings on a rising signal.
                let signal = self.has_neighbor_signal(pos);
                if signal != self.p.flag(s, P::Powered) {
                    if signal {
                        self.ring_bell(pos, None, None);
                    }
                    self.set_block(pos, self.p.with_flag(s, P::Powered, signal), flag::ALL);
                }
            }
            Kind::Unmodelled if self.class_neighbor_changed(s, pos) => {}
            // The classes `nature` copies answer in the guard.
            Kind::Unmodelled if self.p.info(s).overrides("neighborChanged") && !self.nature_neighbor_changed(s, pos, block) => {
                self.note(pos, "reacts to neighbour updates in a way the simulator does not copy")
            }
            _ => {}
        }
    }

    /// `BlockState.updateShape`: the state the block becomes when its neighbour toward `dir` changes.
    pub(crate) fn update_shape(&mut self, s: StateId, pos: Pos, dir: Dir, npos: Pos, ns: StateId) -> StateId {
        if self.fluid(s).is_some() {
            self.liquid_shape(s, pos, dir, ns);
        }
        match self.p.kind(s) {
            Kind::Falling => {
                self.schedule(pos, self.block(s), self.falling_delay(s), crate::ticks::priority::NORMAL);
                s
            }
            Kind::BubbleColumn => {
                self.bubble_shape(s, pos, dir, ns);
                s
            }
            Kind::ConcretePowder => {
                if self.touches_liquid(pos) {
                    self.concrete_of(s)
                } else {
                    self.schedule(pos, self.block(s), 2, crate::ticks::priority::NORMAL);
                    s
                }
            }
            Kind::Wire => self.wire_update_shape(s, pos, dir, ns),
            Kind::Repeater => self.repeater_update_shape(s, pos, dir, ns),
            Kind::Comparator => {
                if dir == Dir::Down && !self.diode_can_survive_on(pos.below()) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::RedstoneTorch | Kind::Torch => {
                if dir == Dir::Down && !self.can_survive(s, pos) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::RedstoneWallTorch | Kind::WallTorch => {
                if dir.opposite() == self.p.dir(s, P::Facing) && !self.can_survive(s, pos) { self.air() } else { s }
            }
            Kind::Lever | Kind::Button => {
                if self.attached_dir(s).opposite() == dir && !self.can_survive(s, pos) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::PressurePlate => {
                if dir == Dir::Down && !self.can_survive(s, pos) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::Observer => self.observer_update_shape(s, pos, dir),
            Kind::Scaffolding => {
                self.schedule(pos, self.block(s), 1, crate::ticks::priority::NORMAL);
                s
            }
            Kind::Multiface => self.multiface_update_shape(s, dir, npos),
            Kind::PistonHead => {
                if dir.opposite() == self.p.dir(s, P::Facing) && !self.head_can_survive(s, pos) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::NoteBlock => {
                if dir.axis() == rdk_core::Axis::Y {
                    self.note_instrument(s, pos)
                } else {
                    s
                }
            }
            Kind::Door => self.door_update_shape(s, pos, dir, ns),
            Kind::FenceGate => {
                if self.p.dir(s, P::Facing).clockwise().axis() != dir.axis() {
                    s
                } else {
                    let in_wall = self.is_wall(ns) || self.is_wall(self.get(pos.offset(dir.opposite())));
                    self.p.with_flag(s, P::InWall, in_wall)
                }
            }
            Kind::Carpet => {
                if !self.can_survive(s, pos) {
                    self.air()
                } else {
                    s
                }
            }
            Kind::Chest if self.p.info(s).declarer("updateShape") == Some("CopperChestBlock") => {
                self.be_class_update_shape(s, pos, dir, ns).unwrap_or(s)
            }
            Kind::Fence | Kind::Bars | Kind::Wall | Kind::Stairs | Kind::Chest | Kind::Snowy => {
                self.follow_shape(s, pos, dir, ns).unwrap_or(s)
            }
            Kind::Unmodelled | Kind::Plain if self.p.info(s).overrides("updateShape") => {
                self.class_update_shape(s, pos, dir, ns).unwrap_or_else(|| {
                    self.note(pos, "its shape follows its neighbours, which the simulator does not copy");
                    s
                })
            }
            _ => s,
        }
    }

    /// `BlockState.canSurvive`.
    pub(crate) fn can_survive(&self, s: StateId, pos: Pos) -> bool {
        let below = self.get(pos.below());
        let on = |support| self.sturdy_pos(pos.below(), Dir::Up, support);
        match self.p.kind(s) {
            Kind::Wire => self.wire_can_survive_on(pos.below()),
            Kind::Repeater | Kind::Comparator => self.diode_can_survive_on(pos.below()),
            Kind::RedstoneTorch | Kind::Torch => on(Support::Center),
            Kind::RedstoneWallTorch | Kind::WallTorch => {
                let f = self.p.dir(s, P::Facing);
                self.sturdy_at(pos.offset(f.opposite()), f)
            }
            Kind::Lever | Kind::Button => {
                let d = self.attached_dir(s).opposite();
                self.sturdy_at(pos.offset(d), d.opposite())
            }
            Kind::PressurePlate => {
                on(Support::Rigid) || on(Support::Center)
            }
            Kind::PistonHead => self.head_can_survive(s, pos),
            Kind::Door => {
                if self.p.text(s, P::Half) == "lower" {
                    on(Support::Full)
                } else {
                    self.is(below, self.block(s))
                }
            }
            Kind::Carpet => !self.is_air(below),
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => on(Support::Rigid),
            _ => self.class_can_survive(s, pos).unwrap_or(true),
        }
    }

    pub(crate) fn on_place(&mut self, s: StateId, pos: Pos, old: StateId, moved: bool) {
        let fresh = self.block(old) != self.block(s);
        match self.p.kind(s) {
            Kind::Falling | Kind::ConcretePowder => {
                self.schedule(pos, self.block(s), self.falling_delay(s), crate::ticks::priority::NORMAL)
            }
            Kind::Wire => self.wire_on_place(s, pos, old),
            Kind::Repeater | Kind::Comparator => self.update_neighbors_in_front(pos, s),
            Kind::RedstoneTorch | Kind::RedstoneWallTorch => self.torch_notify(s, pos),
            Kind::Observer => self.observer_on_place(s, pos, old),
            Kind::Piston => self.piston_on_place(s, pos, old),
            Kind::Target => {
                if fresh && self.p.index(s, P::Power) > 0 && !self.ticks.has(pos, self.block(s)) {
                    self.set_block(pos, self.p.with_index(s, P::Power, 0), flag::CLIENTS | flag::KNOWN_SHAPE);
                }
            }
            Kind::Hopper if fresh => self.hopper_check(s, pos),
            Kind::CopperBulb if fresh => self.bulb_check(s, pos),
            Kind::Rail | Kind::PoweredRail if fresh => {
                self.rail_update_state(s, pos, moved);
            }
            Kind::DetectorRail if fresh => {
                let s = self.rail_update_state(s, pos, moved);
                self.detector_check(s, pos);
            }
            Kind::Tnt if fresh => self.tnt_check(pos, true),
            Kind::CarvedPumpkin if fresh => self.try_spawn_golem(pos),
            Kind::Scaffolding => self.schedule(pos, self.block(s), 1, crate::ticks::priority::NORMAL),
            Kind::Shelf => self.shelf_on_place(s, pos, old),
            Kind::Composter if self.p.index(s, P::Level) == 7 => {
                self.schedule(pos, self.block(s), 20, crate::ticks::priority::NORMAL)
            }
            Kind::Liquid => self.liquid_check(s, pos),
            Kind::Unmodelled | Kind::Plain if self.p.info(s).is_a("BaseFireBlock") => self.fire_on_place(s, pos, old),
            Kind::Unmodelled if self.is_tripwire(s) => {
                if fresh {
                    self.tripwire_update_source(pos, s);
                }
            }
            Kind::Unmodelled if self.class_on_place(s, pos, old) => {}
            // The classes `nature` copies answer in the guard.
            Kind::Unmodelled if self.p.info(s).overrides("onPlace") && !self.nature_on_place(s, pos) => {
                self.note(pos, "reacts to being placed in a way the simulator does not copy")
            }
            _ => {}
        }
    }

    pub(crate) fn affect_neighbors_after_removal(&mut self, s: StateId, pos: Pos, moved: bool) {
        self.speaking(pos, |sim| sim.after_removal(s, pos, moved));
    }

    fn after_removal(&mut self, s: StateId, pos: Pos, moved: bool) {
        match self.p.kind(s) {
            Kind::Wire => self.wire_after_removal(s, pos, moved),
            Kind::Repeater | Kind::Comparator if !moved => self.update_neighbors_in_front(pos, s),
            Kind::RedstoneTorch | Kind::RedstoneWallTorch if !moved => self.torch_notify(s, pos),
            Kind::Lever | Kind::Button if !moved && self.p.flag(s, P::Powered) => self.attached_notify(s, pos),
            Kind::PressurePlate if !moved && self.own_signal(s, pos) > 0 => self.plate_notify(s, pos),
            Kind::Observer => self.observer_after_removal(s, pos),
            Kind::PistonHead => self.head_after_removal(s, pos),
            Kind::Shelf => {
                self.update_neighbour_for_output_signal(pos, self.block(s));
                self.shelf_powering_down(s, pos);
            }
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail if !moved => {
                let b = self.block(s);
                if self.rail_shape(s).starts_with("ascending") {
                    self.update_neighbors_at(pos.above(), b);
                }
                if self.p.kind(s) != Kind::Rail {
                    self.update_neighbors_at(pos, b);
                    self.update_neighbors_at(pos.below(), b);
                }
            }
            _ if !moved && self.is_tripwire(s) => {
                self.tripwire_update_source(pos, self.p.with_flag(s, P::Powered, true));
            }
            _ if !moved && self.is_hook(s) => self.hook_on_removed(s, pos),
            _ if self.class_after_removal(s, pos) => {}
            _ => {
                if crate::level::container_size(self.p.info(s)).is_some() {
                    self.update_neighbour_for_output_signal(pos, self.block(s));
                }
            }
        }
    }

    pub(crate) fn tick_block(&mut self, s: StateId, pos: Pos) {
        match self.p.kind(s) {
            Kind::Falling | Kind::ConcretePowder => self.falling_tick(s, pos),
            Kind::Scaffolding => self.scaffolding_tick(s, pos),
            Kind::BubbleColumn => self.update_bubble_column(pos),
            Kind::Liquid => self.update_bubble_column(pos),
            Kind::Repeater | Kind::Comparator => self.diode_tick(s, pos),
            Kind::RedstoneTorch | Kind::RedstoneWallTorch => self.torch_tick(s, pos),
            Kind::Observer => self.observer_tick(s, pos),
            Kind::Lamp => {
                if self.p.flag(s, P::Lit) && !self.has_neighbor_signal(pos) {
                    self.set_block(pos, self.p.cycle(s, P::Lit), flag::CLIENTS);
                }
            }
            Kind::Button => {
                if self.p.flag(s, P::Powered) {
                    self.button_check_pressed(s, pos);
                }
            }
            Kind::PressurePlate => {
                let old = self.own_signal(s, pos);
                if old > 0 {
                    self.plate_check(s, pos, old, None);
                }
            }
            Kind::DetectorRail => {
                if self.p.flag(s, P::Powered) {
                    self.detector_check(s, pos);
                }
            }
            Kind::Target => {
                if self.p.index(s, P::Power) != 0 {
                    self.set_block(pos, self.p.with_index(s, P::Power, 0), flag::ALL);
                }
            }
            Kind::Dispenser => {
                if self.p.info(s).is_a("DropperBlock") {
                    self.dropper_fire(s, pos);
                } else {
                    self.dispenser_fire(s, pos);
                }
            }
            Kind::Crafter => self.crafter_fire(s, pos),
            Kind::Composter if self.p.index(s, P::Level) == 7 => {
                self.set_block(pos, self.p.with_index(s, P::Level, 8), flag::ALL);
            }
            Kind::Chest => {
                self.be_class_tick(s, pos);
            }
            Kind::Unmodelled | Kind::Plain if !self.class_tick(s, pos) => {
                self.note(pos, "runs a scheduled tick the simulator does not copy")
            }
            _ => {}
        }
    }

    /// `BlockState.triggerEvent`.
    pub(crate) fn trigger_event(&mut self, s: StateId, pos: Pos, a: i32, b: i32) -> bool {
        match self.p.kind(s) {
            Kind::Piston => self.piston_event(s, pos, a, b),
            Kind::NoteBlock => self.note_block_event(s, pos),
            _ if self.p.info(s).declarer("triggerEvent") == Some("BaseEntityBlock") => {
                self.be_trigger_event(s, pos, a, b)
            }
            Kind::Unmodelled => self.nature_trigger_event(s).unwrap_or_else(|| {
                self.note(pos, "runs a block event the simulator does not copy");
                false
            }),
            _ => false,
        }
    }

    /// `BlockState.updateIndirectNeighbourShapes`.
    pub(crate) fn update_indirect_neighbour_shapes(&mut self, s: StateId, pos: Pos, fl: u32, limit: i32) {
        if self.p.kind(s) == Kind::Wire {
            self.speaking(pos, |sim| sim.wire_indirect_shapes(s, pos, fl, limit));
        }
    }

    // Levers, buttons and pressure plates.

    /// The neighbour updates of a lever or button: around itself, then around the block it hangs on.
    pub(crate) fn attached_notify(&mut self, s: StateId, pos: Pos) {
        let b = self.block(s);
        let front = self.attached_dir(s).opposite();
        let up = if front.is_horizontal() { Dir::Up } else { self.p.dir(s, P::Facing) };
        let orientation = self.initial_orientation(Some(front), Some(up));
        self.update_neighbors_toward(pos, b, orientation);
        self.update_neighbors_toward(pos.offset(front), b, orientation);
    }

    /// `BasePressurePlateBlock.checkPressed`: counts what stands on the plate and follows it;
    /// `by` is the entity that stepped on it.
    pub(crate) fn plate_check(&mut self, s: StateId, pos: Pos, old: i32, by: Option<Source>) {
        let info = self.p.info(s);
        let field = |k: &str| info.fields.get(k);
        let everything = field("type")
            .and_then(|t| t.get("pressurePlateSensitivity"))
            .and_then(|v| v.as_str())
            .is_none_or(|v| v == "everything");
        let weight = field("maxWeight").and_then(|v| v.as_i64());
        let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
        let area = [x + 0.0625, y, z + 0.0625, x + 0.9375, y + 0.25, z + 0.9375];
        // `getEntityCount`: an `everything` (or weighted) plate counts any entity, a `mobs` one
        // only living ones, and neither spectators nor those `isIgnoringBlockTriggers`.
        let count = self
            .entities_in(&area, |e| {
                let spectator = matches!(&e.kind, crate::entity::EntityKind::Living(l)
                    if l.player.as_ref().is_some_and(|p| p.spectator));
                !spectator
                    && !crate::entity::ignores_block_triggers(e)
                    && (everything || weight.is_some() || matches!(e.kind, crate::entity::EntityKind::Living(_)))
            })
            .len() as i64;
        let signal = match weight {
            Some(max) => {
                let c = count.min(max);
                if c > 0 { ((c as f32 / max as f32) * 15.0).ceil() as i32 } else { 0 }
            }
            None => (count > 0) as i32 * 15,
        };
        if old != signal {
            let new = if self.p.has(s, P::Power) {
                self.p.with_index(s, P::Power, signal as u32)
            } else {
                self.p.with_flag(s, P::Powered, signal > 0)
            };
            self.set_block(pos, new, flag::CLIENTS);
            self.plate_notify(new, pos);
        }
        if signal == 0 && old > 0 {
            self.game_event_at(GameEvent::BlockDeactivate, pos, Context::source(by));
        } else if signal > 0 && old == 0 {
            self.game_event_at(GameEvent::BlockActivate, pos, Context::source(by));
        }
        if signal > 0 {
            let time = if weight.is_some() { 10 } else { 20 };
            self.schedule(pos, self.block(s), time, crate::ticks::priority::NORMAL);
        }
    }

    fn plate_notify(&mut self, s: StateId, pos: Pos) {
        let b = self.block(s);
        self.update_neighbors_at(pos, b);
        self.update_neighbors_at(pos.below(), b);
    }

    // Note blocks.

    pub(crate) fn note_instrument(&self, s: StateId, pos: Pos) -> StateId {
        let above = self.p.info(self.get(pos.above())).instrument.clone();
        let inst = if HEAD_INSTRUMENTS.contains(&above.as_str()) {
            above
        } else {
            let below = &self.p.info(self.get(pos.below())).instrument;
            if HEAD_INSTRUMENTS.contains(&below.as_str()) { "harp".to_string() } else { below.clone() }
        };
        self.p.with_text(s, P::Instrument, &inst)
    }

    /// `NoteBlock.playNote`, by `source`.
    pub(crate) fn play_note(&mut self, s: StateId, pos: Pos, source: Option<Source>) {
        if HEAD_INSTRUMENTS.contains(&self.p.text(s, P::Instrument)) || self.is_air(self.get(pos.above())) {
            self.block_event(pos, self.block(s), 0, 0);
            self.game_event_at(GameEvent::NoteBlockPlay, pos, Context::source(source));
        }
    }

    /// `NoteBlock.triggerEvent`: the sound's seed is drawn, but for a player's head with no sound
    /// of its own, which plays nothing.
    fn note_block_event(&mut self, s: StateId, pos: Pos) -> bool {
        let sound = |b: &crate::world::BlockEntity| {
            b.nbt.as_ref().is_some_and(|n| rdk_core::nbt::path(n, &["note_block_sound"]).is_some())
        };
        // `NoteBlockInstrument.hasCustomSound`, then `getCustomSoundId`.
        if self.p.text(s, P::Instrument) == "custom_head" && !self.bes.get(pos.above()).is_some_and(sound) {
            return false;
        }
        // RANDOM: `level.getRandom().nextLong()`, the seed `playSeededSound` takes.
        self.random.next_long();
        true
    }

    // Doors, trapdoors and fence gates.

    fn door_update_shape(&self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> StateId {
        let lower = self.p.text(s, P::Half) == "lower";
        if dir.axis() != rdk_core::Axis::Y || lower != (dir == Dir::Up) {
            if lower && dir == Dir::Down && !self.can_survive(s, pos) { self.air() } else { s }
        } else if self.p.kind(ns) == Kind::Door && self.p.text(ns, P::Half) != self.p.text(s, P::Half) {
            self.p.with_text(ns, P::Half, self.p.text(s, P::Half))
        } else {
            self.air()
        }
    }

    fn door_neighbor_changed(&mut self, s: StateId, pos: Pos, block: u32) {
        let other = if self.p.text(s, P::Half) == "lower" { pos.above() } else { pos.below() };
        let signal = self.has_neighbor_signal(pos) || self.has_neighbor_signal(other);
        if self.block(s) != block && signal != self.p.flag(s, P::Powered) {
            if signal != self.p.flag(s, P::Open) {
                self.open_sound(pos, signal, None);
            }
            let n = self.p.with_flag(self.p.with_flag(s, P::Powered, signal), P::Open, signal);
            self.set_block(pos, n, flag::CLIENTS);
        }
    }

    /// The `playSound` of a door, trapdoor or fence gate opening or closing, then its game event.
    pub(crate) fn open_sound(&mut self, pos: Pos, open: bool, source: Option<Source>) {
        // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the sound's pitch.
        self.random.next_float();
        let event = if open { GameEvent::BlockOpen } else { GameEvent::BlockClose };
        self.game_event_at(event, pos, Context::source(source));
    }

    fn is_wall(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:walls")
    }

    // Containers and machines.

    fn hopper_check(&mut self, s: StateId, pos: Pos) {
        let on = !self.has_neighbor_signal(pos);
        if on != self.p.flag(s, P::Enabled) {
            self.set_block(pos, self.p.with_flag(s, P::Enabled, on), flag::CLIENTS);
        }
    }

    /// The trigger of a dispenser, dropper or crafter.
    fn trigger_block(&mut self, s: StateId, pos: Pos, trigger: bool) {
        let triggered = self.p.flag(s, P::Triggered);
        if trigger && !triggered {
            self.schedule(pos, self.block(s), 4, priority::NORMAL);
            self.set_block(pos, self.p.with_flag(s, P::Triggered, true), flag::CLIENTS);
        } else if !trigger && triggered {
            let mut n = self.p.with_flag(s, P::Triggered, false);
            if self.p.has(n, P::Crafting) {
                n = self.p.with_flag(n, P::Crafting, false);
            }
            self.set_block(pos, n, flag::CLIENTS);
        }
    }

    fn bulb_check(&mut self, s: StateId, pos: Pos) {
        let signal = self.has_neighbor_signal(pos);
        if signal != self.p.flag(s, P::Powered) {
            let mut n = s;
            if !self.p.flag(s, P::Powered) {
                n = self.p.cycle(n, P::Lit);
            }
            self.set_block(pos, self.p.with_flag(n, P::Powered, signal), flag::ALL);
        }
    }

    /// `TntBlock`: power primes it. On placing, Carpet `tntDoNotUpdate` skips the check.
    fn tnt_check(&mut self, pos: Pos, placed: bool) {
        if (!placed || self.rules.tnt_checks_power) && self.has_neighbor_signal(pos) && self.prime_tnt(pos, None) {
            self.remove_block(pos, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::LegacyRandom;

    fn sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        Sim::new(data.clone(), crate::Rules::detect(&data))
    }

    fn state(sim: &Sim, text: &str) -> StateId {
        sim.p.data.id_of(&rdk_core::BlockState::parse(text).unwrap()).unwrap()
    }

    /// Every block of the game that overrides them has its `updateShape`, `neighborChanged`,
    /// `onPlace` and `tick` copied, in every state.
    #[test]
    #[ignore = "26.4.1: the playlist mode of the jukebox is not copied"]
    fn no_block_reacts_in_a_way_that_is_left_out() {
        let mut sim = sim();
        let data = sim.p.data.clone();
        let mut left_out = std::collections::BTreeSet::new();
        for b in data.blocks.iter().filter(|b| b.id.starts_with("minecraft:")) {
            for s in b.first_state..b.first_state + b.state_count {
                let pos = Pos::new(0, 1, 0);
                sim.put(pos, s);
                for d in Dir::ALL {
                    sim.update_shape(s, pos, d, pos.offset(d), sim.air());
                }
                sim.handle_neighbor_changed(s, pos, sim.block(sim.air()), None, false);
                if b.overrides("tick") {
                    sim.tick_block(s, pos);
                }
                for n in sim.take_notes() {
                    if n.what.contains("does not copy") {
                        left_out.insert(format!("{}: {}", b.id, n.what));
                    }
                }
            }
            sim.put(Pos::new(0, 1, 0), sim.air());
        }
        assert!(left_out.is_empty(), "{left_out:#?}");
    }

    /// `BaseCoralPlantTypeBlock.updateShape`: dead coral goes with the face it stands on. A
    /// grindstone's `canSurvive` is always true.
    #[test]
    fn dead_coral_goes_with_its_ground() {
        for (what, stays) in [
            ("dead_tube_coral_fan[waterlogged=false]", false),
            ("dead_tube_coral[waterlogged=false]", false),
            ("grindstone[face=floor,facing=north]", true),
        ] {
            let mut sim = sim();
            let (ground, on, beside) = (Pos::new(0, 1, 0), Pos::new(0, 2, 0), Pos::new(1, 2, 0));
            let (stone, plant) = (state(&sim, "stone"), state(&sim, what));
            sim.put(ground, stone);
            sim.put(on, plant);
            sim.set_block(beside, stone, flag::ALL);
            assert_eq!(sim.get(on), plant, "{what}");
            sim.set_block(ground, sim.air(), flag::ALL);
            assert_eq!(sim.get(on) == plant, stays, "{what}");
        }
    }

    /// `NoteBlock.triggerEvent` draws one long from the level's generator for the sound's seed,
    /// and under a player's head only when the head has a sound.
    #[test]
    fn a_note_draws_its_sounds_seed() {
        let mut sim = sim();
        let pos = Pos::new(0, 1, 0);
        let mut event = |instrument: &str, head: Option<&str>| {
            let s = state(&sim, &format!("note_block[instrument={instrument},note=0,powered=false]"));
            sim.put(pos, s);
            if let Some(tag) = head {
                let skull = sim.p.data.block("minecraft:player_head").unwrap().default_state;
                sim.put(pos.above(), skull);
                sim.load_block_entity(pos.above(), rdk_core::nbt::from_snbt(tag).unwrap());
            }
            sim.random = LegacyRandom::new(7);
            (sim.trigger_event(s, pos, 0, 0), sim.random.next_int(1000))
        };
        let undrawn = LegacyRandom::new(7).next_int(1000);
        let mut r = LegacyRandom::new(7);
        r.next_long();
        let drawn = r.next_int(1000);
        assert_ne!(drawn, undrawn);
        assert_eq!(event("harp", None), (true, drawn));
        assert_eq!(event("custom_head", Some("{}")), (false, undrawn));
        let sound = r#"{note_block_sound:"minecraft:entity.cat.purr"}"#;
        assert_eq!(event("custom_head", Some(sound)), (true, drawn));
    }

    /// `Level.getEntities(null, box)`, which a tripwire's tick and a moving piston ask, leaves
    /// spectators out.
    #[test]
    fn spectators_hold_no_tripwire_and_no_piston_moves_them() {
        for spectator in [false, true] {
            let mut sim = sim();
            let pos = Pos::new(0, 1, 0);
            let wire = "tripwire[attached=false,disarmed=false,east=false,north=false,powered=true,south=false,west=false]";
            let wire = state(&sim, wire);
            sim.put(pos, wire);
            let opts = crate::PlayerOptions { spectator, ..Default::default() };
            let uid = sim.add_player([0.5, 1.0, 0.5], &opts);
            sim.tripwire_tick(pos);
            assert_eq!(sim.p.flag(sim.get(pos), P::Powered), !spectator);

            let i = sim.index_of(uid).unwrap();
            sim.set_entity_pos(i, [2.5, 1.0, 0.5]);
            let head = state(&sim, "piston[facing=east,extended=false]");
            sim.put(Pos::new(0, 1, 0), head);
            let power = state(&sim, "redstone_block");
            sim.place(Pos::new(-1, 1, 0), power).expect("placeable");
            let block = state(&sim, "stone");
            sim.put(Pos::new(1, 1, 0), block);
            let from = sim.entities[i].pos[0];
            sim.run(4);
            let i = sim.index_of(uid).unwrap();
            assert_eq!(sim.entities[i].pos[0] > from, !spectator, "spectator {spectator}");
        }
    }
}

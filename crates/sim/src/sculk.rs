//! Sculk sensors, calibrated sculk sensors, shriekers and catalysts: their phases, ticks and
//! signals. What they hear is in [`vibration`](crate::vibration).

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Data;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// `SculkSensorBlock.COOLDOWN_TICKS`.
const COOLDOWN_TICKS: i32 = 10;
/// `SculkShriekerBlockEntity.SHRIEKING_TICKS`.
const SHRIEKING_TICKS: i32 = 90;

impl Sim {
    fn sensor_phase(&self, s: StateId) -> &str {
        self.p.data.get(s, "sculk_sensor_phase").unwrap_or("inactive")
    }

    fn with_phase(&self, s: StateId, phase: &str) -> StateId {
        self.p.data.with(s, "sculk_sensor_phase", phase)
    }

    /// `SculkSensorBlock.canActivate`.
    pub(crate) fn sensor_can_activate(&self, s: StateId) -> bool {
        self.sensor_phase(s) == "inactive"
    }

    /// `getActiveTicks`: 30, or 10 for a calibrated sensor.
    fn sensor_active_ticks(&self, s: StateId) -> i32 {
        if self.p.info(s).is_a("CalibratedSculkSensorBlock") { 10 } else { 30 }
    }

    fn waterlogged(&self, s: StateId) -> bool {
        self.p.has(s, P::Waterlogged) && self.p.flag(s, P::Waterlogged)
    }

    /// `SculkSensorBlock.updateNeighbours`: around itself and around the block below.
    fn sensor_update_neighbours(&mut self, s: StateId, pos: Pos) {
        let b = self.block(s);
        self.update_neighbors_at(pos, b);
        self.update_neighbors_at(pos.below(), b);
    }

    /// `SculkSensorBlock.onPlace`: a sensor placed with power and no tick to end it loses it.
    pub(crate) fn sensor_on_place(&mut self, s: StateId, pos: Pos, old: StateId) {
        if self.block(s) != self.block(old) && self.p.int(s, P::Power) > 0 && !self.ticks.has(pos, self.block(s)) {
            self.set_block(pos, self.p.with_int(s, P::Power, 0), flag::CLIENTS | flag::KNOWN_SHAPE);
        }
    }

    /// `SculkSensorBlock.affectNeighborsAfterRemoval`.
    pub(crate) fn sensor_after_removal(&mut self, s: StateId, pos: Pos) {
        if self.sensor_phase(s) == "active" {
            self.sensor_update_neighbours(s, pos);
        }
    }

    /// `SculkSensorBlock.tick`: an active sensor cools down, and a cooling one becomes inactive.
    pub(crate) fn sensor_tick(&mut self, s: StateId, pos: Pos) {
        match self.sensor_phase(s) {
            "active" => self.sensor_deactivate(s, pos),
            "cooldown" => {
                self.set_block(pos, self.with_phase(s, "inactive"), flag::ALL);
                if !self.waterlogged(s) {
                    // RANDOM: `level.getRandom().nextFloat() * 0.2F + 0.8F`, the sound's pitch.
                    self.random.next_float();
                }
            }
            _ => {}
        }
    }

    /// `SculkSensorBlock.deactivate`.
    fn sensor_deactivate(&mut self, s: StateId, pos: Pos) {
        let n = self.p.with_int(self.with_phase(s, "cooldown"), P::Power, 0);
        self.set_block(pos, n, flag::ALL);
        self.schedule(pos, self.block(s), COOLDOWN_TICKS, priority::NORMAL);
        self.sensor_update_neighbours(s, pos);
    }

    /// `SculkSensorBlock.activate`, with `tryResonateVibration`.
    pub(crate) fn sensor_activate(&mut self, source: Option<Source>, s: StateId, pos: Pos, power: i32, frequency: i32) {
        let n = self.p.with_int(self.with_phase(s, "active"), P::Power, power);
        self.set_block(pos, n, flag::ALL);
        self.schedule(pos, self.block(s), self.sensor_active_ticks(s), priority::NORMAL);
        self.sensor_update_neighbours(s, pos);
        for d in Dir::ALL {
            let at = pos.offset(d);
            let ns = self.get(at);
            if self.p.info(ns).has_tag("minecraft:vibration_resonators") {
                self.game_event_at(GameEvent::resonance(frequency), at, Context::of(source, Some(ns)));
            }
        }
        self.game_event_at(GameEvent::SculkSensorTendrilsClicking, pos, Context::source(source));
        if !self.waterlogged(s) {
            // RANDOM: `level.getRandom().nextFloat() * 0.2F + 0.8F`, the sound's pitch.
            self.random.next_float();
        }
    }

    /// `SculkSensorBlock.stepOn`: an entity on an inactive sensor sets it off without travel or
    /// occlusion, if the sensor would take a step.
    pub(crate) fn sensor_step_on(&mut self, i: usize, s: StateId, pos: Pos) {
        if !self.sensor_can_activate(s) || self.bes.get(pos).is_none() {
            return;
        }
        let Some(user) = self.vibration_user(pos) else { return };
        if self.can_receive_vibration(pos, user, pos, GameEvent::Step, Context::state(s)) {
            let e = &self.entities[i];
            let (uid, at) = (e.uid, e.pos);
            self.force_schedule_vibration(pos, GameEvent::Step, Context::source(Some(Source::Entity(uid))), at);
        }
    }

    // Shriekers.

    /// `SculkShriekerBlock.tick`: it stops shrieking, then `tryRespond`.
    pub(crate) fn shrieker_tick(&mut self, s: StateId, pos: Pos) {
        if self.p.data.get(s, "shrieking") == Some("true") {
            self.set_block(pos, self.p.data.with(s, "shrieking", "false"), flag::ALL);
            self.shrieker_try_respond(pos);
        }
    }

    /// `SculkShriekerBlockEntity.canRespond`.
    fn shrieker_can_respond(&self, pos: Pos) -> bool {
        self.p.data.get(self.get(pos), "can_summon") == Some("true")
            && self.difficulty_id() != 0
            && self.p.data.settings.game_rule("spawn_wardens") != Some("false")
    }

    /// `SculkShriekerBlockEntity.tryRespond`: a warning answered by a warden's sound or a warden.
    pub(crate) fn shrieker_try_respond(&mut self, pos: Pos) {
        let warning = self.listening(pos).map_or(0, |l| l.level);
        if self.shrieker_can_respond(pos) && warning > 0 {
            self.note(pos, "a shrieker answers its warning with a warden or its sound, which the simulator does not copy");
        }
    }

    /// `SculkShriekerBlockEntity.tryShriek` for the player `tryGetPlayer` finds: only the
    /// player's actions are the simulator's, so only they set it off.
    pub(crate) fn shrieker_try_shriek(&mut self, pos: Pos, source: Option<Source>) {
        let s = self.get(pos);
        match source {
            Some(Source::Player) => {}
            Some(Source::Other) => {
                self.note(pos, "a shrieker heard a vibration a loaded entity made, which may be a player's");
                return;
            }
            _ => return,
        }
        if self.p.data.get(s, "shrieking") == Some("true") {
            return;
        }
        if let Some(Data::Listener(l)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
            l.level = 0;
        }
        if self.shrieker_can_respond(pos) {
            // `tryToWarn`: `WardenSpawnTracker.tryWarn` keeps the player's warnings.
            self.note(pos, "a shrieker that can summon shrieks only when the player's warden warnings allow, which the simulator does not copy");
            return;
        }
        // `shriek`.
        self.set_block(pos, self.p.data.with(s, "shrieking", "true"), flag::CLIENTS);
        self.schedule(pos, self.block(s), SHRIEKING_TICKS, priority::NORMAL);
        self.game_event_at(GameEvent::Shriek, pos, Context::source(source));
    }

    // Catalysts.

    /// `SculkCatalystBlock.tick`: the bloom ends.
    pub(crate) fn catalyst_tick(&mut self, s: StateId, pos: Pos) {
        if self.p.data.get(s, "bloom") == Some("true") {
            self.set_block(pos, self.p.data.with(s, "bloom", "false"), flag::ALL);
        }
    }

    /// `SculkCatalystBlockEntity.serverTick`: `SculkSpreader.updateCursors` does nothing without
    /// cursors, which only a mob dying near by adds.
    pub(crate) fn catalyst_tick_entity(&mut self, pos: Pos) {
        if matches!(self.be_tag(pos, "cursors"), Some(Nbt::List(l)) if !l.is_empty()) {
            self.note(pos, "sculk spreads from a catalyst's charges, which the simulator does not copy");
        }
    }

    /// `spawnAfterBreak` of the sculk blocks: experience, which only orbs carry.
    pub(crate) fn sculk_after_break(&mut self, s: StateId, pos: Pos) {
        if matches!(
            self.p.info(s).declarer("spawnAfterBreak"),
            Some("SculkSensorBlock" | "SculkShriekerBlock" | "SculkCatalystBlock")
        ) {
            self.note(pos, "drops experience, as orbs the simulator does not have");
        }
    }
}

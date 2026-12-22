//! Sculk sensors, calibrated sculk sensors, shriekers and catalysts: their phases, ticks and
//! signals. What they hear is in [`vibration`](crate::vibration).

use crate::Sim;
use crate::blocks::P;
use crate::level::flag;
use crate::mob::spawn_util::SpawnMob;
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

/// A player a shrieker answers: the one the simulator acts as, or a player entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShriekPlayer {
    Hand,
    Entity(usize),
}

/// `WardenSpawnTracker`: a player's warnings toward a warden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WardenSpawnTracker {
    pub ticks_since_last_warning: i32,
    pub warning_level: i32,
    pub cooldown_ticks: i32,
}

impl WardenSpawnTracker {
    /// `tick`: a warning wears off every ten minutes.
    pub fn tick(&mut self) {
        if self.ticks_since_last_warning >= 12000 {
            self.warning_level = (self.warning_level - 1).clamp(0, 4);
            self.ticks_since_last_warning = 0;
        } else {
            self.ticks_since_last_warning += 1;
        }
        if self.cooldown_ticks > 0 {
            self.cooldown_ticks -= 1;
        }
    }

    /// `increaseWarningLevel`.
    fn increase_warning_level(&mut self) {
        if self.cooldown_ticks <= 0 {
            self.ticks_since_last_warning = 0;
            self.cooldown_ticks = 200;
            self.warning_level = (self.warning_level + 1).clamp(0, 4);
        }
    }
}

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
        // A warden walks over sensors without setting them off.
        if !self.sensor_can_activate(s) || self.entity_type_id(i) == "minecraft:warden" || self.bes.get(pos).is_none() {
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
            self.shrieker_try_respond(pos, s);
        }
    }

    /// `SculkShriekerBlockEntity.canRespond`.
    fn shrieker_can_respond(&self, s: StateId) -> bool {
        self.p.data.get(s, "can_summon") == Some("true")
            && self.difficulty_id() != 0
            && self.p.data.settings.game_rule("spawn_wardens") != Some("false")
    }

    /// `SculkShriekerBlockEntity.tryRespond`: a warning answered by a warden emerging at the
    /// fourth, else by a warden's sound somewhere about, and darkness on the players near.
    pub(crate) fn shrieker_try_respond(&mut self, pos: Pos, s: StateId) {
        let warning = self.listening(pos).map_or(0, |l| l.level);
        if !self.shrieker_can_respond(s) || warning <= 0 {
            return;
        }
        // `trySummonWarden`.
        let summoned = warning >= 4 && self.try_spawn_mob(&SpawnMob::warden(pos)).is_some();
        if !summoned && (1..=4).contains(&warning) {
            // `playWardenReplySound`: RANDOM: `Mth.randomBetweenInclusive(level.getRandom(),
            // -10, 10)` for x, y and z.
            for _ in 0..3 {
                self.random.next_int(21);
            }
        }
        if summoned {
            self.note(pos, "a shrieker summons a warden");
        }
        crate::mob::kinds::apply_darkness_around(self, crate::vibration::center(pos), 40.0);
    }

    /// `SculkShriekerBlockEntity.tryGetPlayer`: the player that is the entity, steers it, or
    /// threw it as a projectile or an item.
    pub(crate) fn shrieker_player_of(&self, uid: u64) -> Option<ShriekPlayer> {
        let j = self.index_of(uid)?;
        if self.is_player(j) {
            return Some(ShriekPlayer::Entity(j));
        }
        if let Some(p) = self.controlling_player_of(j) {
            return Some(ShriekPlayer::Entity(p));
        }
        let entity = &self.entities[j];
        if (crate::projectile::is_projectile(entity) || matches!(entity.kind, crate::EntityKind::Item { .. }))
            && let Some(o) = entity.owner.and_then(|o| self.index_of(o))
            && self.is_player(o)
        {
            return Some(ShriekPlayer::Entity(o));
        }
        None
    }

    /// `getControllingPassenger` when it is a player: a mob's rider that steers it, or a boat's
    /// first passenger.
    fn controlling_player_of(&self, j: usize) -> Option<usize> {
        if self.is_mob(j) {
            return self.mob_kind(j).controlling_player(self, j);
        }
        if matches!(self.entities[j].kind, crate::entity::EntityKind::Boat(_)) {
            let first = self.entities[j].passengers.first().and_then(|&u| self.index_of(u))?;
            return self.is_player(first).then_some(first);
        }
        None
    }

    /// The shrieker's `onReceiveVibration`: `tryGetPlayer` of the projectile's owner, else of
    /// what made it.
    pub(crate) fn shrieker_hear(&mut self, pos: Pos, source: Option<Source>, owner: Option<u64>) {
        let player = match (owner, source) {
            (Some(o), _) => self.shrieker_player_of(o),
            (None, Some(Source::Player)) => Some(ShriekPlayer::Hand),
            (None, Some(Source::Entity(u))) => self.shrieker_player_of(u),
            (None, Some(Source::Retained { owner, .. })) => {
                owner.and_then(|u| self.index_of(u)).filter(|&j| self.is_player(j)).map(ShriekPlayer::Entity)
            }
            (None, Some(Source::Other) | None) => None,
        };
        if let Some(p) = player {
            self.shrieker_try_shriek(pos, p);
        }
    }

    /// `SculkShriekerBlock.stepOn`: a player, or what one steers, stepping on it.
    pub(crate) fn shrieker_step_on(&mut self, i: usize, pos: Pos) {
        let uid = self.entities[i].uid;
        if let Some(p) = self.shrieker_player_of(uid) {
            self.shrieker_try_shriek(pos, p);
        }
    }

    /// `SculkShriekerBlockEntity.tryShriek`: a shrieker that can summon shrieks only when the
    /// players' warnings let it.
    pub(crate) fn shrieker_try_shriek(&mut self, pos: Pos, player: ShriekPlayer) {
        let s = self.get(pos);
        if self.bes.get(pos).is_none() || self.p.data.get(s, "shrieking") == Some("true") {
            return;
        }
        if let Some(Data::Listener(l)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
            l.level = 0;
        }
        if self.shrieker_can_respond(s) {
            // `tryToWarn`.
            let Some(warning) = self.warden_try_warn(pos, player) else { return };
            if let Some(Data::Listener(l)) = self.bes.get_mut(pos).map(|b| &mut b.data) {
                l.level = warning;
            }
        }
        // `shriek`.
        self.set_block(pos, self.p.data.with(s, "shrieking", "true"), flag::CLIENTS);
        self.schedule(pos, self.block(s), SHRIEKING_TICKS, priority::NORMAL);
        let source = match player {
            ShriekPlayer::Hand => Source::Player,
            ShriekPlayer::Entity(j) => Source::Entity(self.entities[j].uid),
        };
        self.game_event_at(GameEvent::Shriek, pos, Context::source(Some(source)));
    }

    /// The warden warnings of player entity `player`, or with none of the player the simulator
    /// acts as: `(ticksSinceLastWarning, warningLevel, cooldownTicks)`.
    pub fn warden_warnings(&self, player: Option<u64>) -> Option<(i32, i32, i32)> {
        let t = match player {
            None => self.player.warden_tracker,
            Some(u) => self.player_state(self.index_of(u)?)?.warden_tracker,
        };
        Some((t.ticks_since_last_warning, t.warning_level, t.cooldown_ticks))
    }

    /// The warden spawn tracker of a player.
    fn warden_tracker_mut(&mut self, p: ShriekPlayer) -> &mut WardenSpawnTracker {
        match p {
            ShriekPlayer::Hand => &mut self.player.warden_tracker,
            ShriekPlayer::Entity(j) => &mut self.living_mut(j).player.as_mut().expect("a player").warden_tracker,
        }
    }

    /// `WardenSpawnTracker.tryWarn`: none with a warden within 24 or a player about cooling
    /// down; else the most warned player about is warned once more, and the rest take its count.
    fn warden_try_warn(&mut self, pos: Pos, trigger: ShriekPlayer) -> Option<i32> {
        let c = crate::vibration::center(pos);
        let area = [c[0] - 24.0, c[1] - 24.0, c[2] - 24.0, c[0] + 24.0, c[1] + 24.0, c[2] + 24.0];
        if self.warden_in(&area) {
            return None;
        }
        // `getNearbyPlayers`, in the level's order, then the one that set it off.
        let mut players: Vec<ShriekPlayer> = self
            .player_indices()
            .into_iter()
            .filter(|&j| {
                let p = self.entities[j].pos;
                let d = (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2);
                !self.is_spectator(j) && d < 16.0 * 16.0 && self.is_alive(j)
            })
            .map(ShriekPlayer::Entity)
            .collect();
        if !players.contains(&trigger) {
            players.push(trigger);
        }
        if players.iter().any(|&p| self.warden_tracker_mut(p).cooldown_ticks > 0) {
            return None;
        }
        // `Stream.max`: the first of the most warned.
        let mut best = *self.warden_tracker_mut(players[0]);
        for &p in &players[1..] {
            let t = *self.warden_tracker_mut(p);
            if t.warning_level > best.warning_level {
                best = t;
            }
        }
        best.increase_warning_level();
        for &p in &players {
            *self.warden_tracker_mut(p) = best;
        }
        Some(best.warning_level)
    }

    // Catalysts.

    /// `SculkCatalystBlock.tick`: the bloom ends.
    pub(crate) fn catalyst_tick(&mut self, s: StateId, pos: Pos) {
        if self.p.data.get(s, "bloom") == Some("true") {
            self.set_block(pos, self.p.data.with(s, "bloom", "false"), flag::ALL);
        }
    }

    /// `SculkCatalystBlockEntity.CatalystListener.handleGameEvent` of every catalyst within 8
    /// blocks of where living entity `uid` died, nearest first: the first takes its experience as
    /// a charge for the sculk to spread, and each that finds it not yet taken blooms.
    pub(crate) fn catalysts_hear_death(&mut self, uid: u64, at: [f64; 3]) {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return };
        let c = crate::vibration::containing(at);
        let mut near: Vec<(f64, Pos)> = Vec::new();
        for x in c.x - 8..=c.x + 8 {
            for y in c.y - 8..=c.y + 8 {
                for z in c.z - 8..=c.z + 8 {
                    let p = Pos::new(x, y, z);
                    if self.bes.get(p).is_none() || !self.p.info(self.get(p)).is_a("SculkCatalystBlock") {
                        continue;
                    }
                    // `BlockPositionSource`: the middle of the block.
                    let d = [x as f64 + 0.5 - at[0], y as f64 + 0.5 - at[1], z as f64 + 0.5 - at[2]];
                    let d = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                    if d <= 64.0 {
                        near.push((d, p));
                    }
                }
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, p) in near {
            if self.living(i).experience_consumed {
                continue;
            }
            let killer = self.last_damage_entity(i).and_then(|u| self.index_of(u));
            let xp = self.experience_reward(i, killer);
            if self.should_drop_experience(i) && xp > 0 {
                let from = crate::vibration::containing([at[0], at[1] + 0.5, at[2]]);
                self.catalyst_add_cursors(p, from, xp);
            }
            // `skipDropExperience`, then `bloom`.
            self.living_mut(i).experience_consumed = true;
            let s = self.get(p);
            self.set_block(p, self.p.data.with(s, "bloom", "true"), flag::ALL);
            let block = self.block(s);
            self.schedule(p, block, 8, priority::NORMAL);
            // RANDOM: `0.6F + random.nextFloat() * 0.4F` for the bloom sound's pitch.
            self.random.next_float();
        }
    }

    /// `SculkSpreader.addCursors`: charges of at most 1000 each, while it holds fewer than 32.
    fn catalyst_add_cursors(&mut self, pos: Pos, from: Pos, mut charge: i32) {
        let mut cursors = match self.be_tag(pos, "cursors") {
            Some(Nbt::List(l)) => l,
            _ => Vec::new(),
        };
        while charge > 0 {
            let n = charge.min(1000);
            if cursors.len() < 32 {
                // `ChargeCursor(pos, charge)`: a decay delay of 1 and an update delay of 0.
                let cursor = [
                    ("pos".to_string(), Nbt::IntArray(rdk_core::nbt::IntArray::new(vec![from.x, from.y, from.z]))),
                    ("charge".to_string(), Nbt::Int(n)),
                    ("decay_delay".to_string(), Nbt::Int(1)),
                    ("update_delay".to_string(), Nbt::Int(0)),
                ]
                .into_iter()
                .collect();
                cursors.push(Nbt::Compound(cursor));
            }
            charge -= n;
        }
        self.set_be_tag(pos, "cursors", Some(Nbt::List(cursors)));
    }

    /// `SculkCatalystBlockEntity.serverTick`: `SculkSpreader.updateCursors` does nothing without
    /// cursors, which only a mob dying near by adds.
    pub(crate) fn catalyst_tick_entity(&mut self, pos: Pos) {
        if matches!(self.be_tag(pos, "cursors"), Some(Nbt::List(l)) if !l.is_empty()) {
            self.note(pos, "sculk spreads from a catalyst's charges, which the simulator does not copy");
        }
    }
}

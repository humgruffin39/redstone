//! A player sleeping in a bed (`ServerPlayer.startSleepInBed`), and the night it skips
//! (`SleepStatus` and `ServerLevel.tick`). The dimension's `BedRule` says whether a player may
//! sleep and spawn at a bed, and whether the bed is destroyed by using or leaving it.

use crate::Sim;
use crate::dimension::{BedRule, When};
use crate::explosion::Interaction;
use crate::level::flag;
use crate::entity::EntityKind;
use crate::actor::UseResult;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

/// The time marker `wake_up_from_sleep` of the day timeline, and the timeline's period.
const WAKE_UP: i64 = 0;
const DAY: i64 = 24000;

/// `ServerPlayer.RespawnConfig`: where a player comes back, and which way it looks then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Respawn {
    pub dimension: crate::Dimension,
    pub pos: Pos,
    pub y_rot: f32,
    pub x_rot: f32,
    /// Whether it needs no bed or anchor there, as `/spawnpoint` sets it.
    pub forced: bool,
}

impl Sim {
    /// `AbstractBedBlock.getBedRule` of the bed `s`.
    pub(crate) fn bed_rule(&self, s: StateId) -> BedRule {
        let kind = self.dimension_type();
        if self.p.info(s).is_a("StrawBedBlock") { kind.straw_bed_rule } else { kind.bed_rule }
    }

    /// `BedRule.Rule.test`, with `Level.isDarkOutside`.
    pub(crate) fn bed_rule_holds(&self, when: When) -> bool {
        match when {
            When::Always => true,
            When::WhenDark => !self.dimension_type().has_fixed_time && self.sky_darken() >= 4,
            When::Never => false,
        }
    }

    /// `AbstractBedBlock.destroyOnUse` of the bed with its head at `head`, where the rule has it:
    /// a bed blows up and a straw bed is gone. Returns whether it was destroyed.
    pub(crate) fn destroy_bed_on_use(&mut self, head: Pos) -> bool {
        let s = self.get(head);
        if !self.bed_rule(s).destroy_on_use {
            return false;
        }
        if self.p.info(s).is_a("StrawBedBlock") {
            let air = self.air();
            self.set_block(head, air, flag::ALL);
            return true;
        }
        self.remove_block(head, false);
        if let Some(facing) = self.p.data.get(s, "facing").and_then(Dir::parse) {
            let foot = head.offset(facing.opposite());
            if self.block(self.get(foot)) == self.block(s) {
                self.remove_block(foot, false);
            }
        }
        let center = [head.x as f64 + 0.5, head.y as f64 + 0.5, head.z as f64 + 0.5];
        self.explode(None, Some("minecraft:bad_respawn_point"), None, center, 5.0, true, Interaction::Block);
        true
    }

    /// `AbstractBedBlock.useWithoutItem` by player `i`: a bed with both halves wakes a villager
    /// in it, or takes the player.
    pub(crate) fn player_use_bed(&mut self, i: usize, pos: Pos, s: StateId) -> UseResult {
        let Some(facing) = self.p.data.get(s, "facing").and_then(Dir::parse) else { return UseResult::Consume };
        let is_head = self.p.data.get(s, "part") == Some("head");
        let (other, part) = if is_head { (pos.offset(facing.opposite()), "foot") } else { (pos.offset(facing), "head") };
        let counterpart = self.get(other);
        if self.block(counterpart) != self.block(s) || self.p.data.get(counterpart, "part") != Some(part) {
            return UseResult::Consume;
        }
        let head = if is_head { pos } else { other };
        if self.destroy_bed_on_use(head) {
            return UseResult::Success;
        }
        if self.p.data.get(self.get(head), "occupied") == Some("true") {
            // `kickVillagerOutOfBed`.
            let (x, y, z) = (head.x as f64, head.y as f64, head.z as f64);
            let sleepers = self.entities_in(
                &[x, y, z, x + 1.0, y + 1.0, z + 1.0],
                |e| matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:villager" && l.sleeping.is_some()),
            );
            if let Some(&v) = sleepers.first() {
                self.stop_sleeping(v);
            }
        } else {
            self.start_sleep_in_bed(i, head);
        }
        UseResult::Success
    }

    /// `ServerPlayer.startSleepInBed`: whether the player lay down. It spawns there from now on
    /// even when it may not sleep yet.
    fn start_sleep_in_bed(&mut self, i: usize, pos: Pos) -> bool {
        let s = self.get(pos);
        let facing = self.p.data.get(s, "facing").and_then(Dir::parse).unwrap_or(Dir::North);
        if self.is_sleeping(i) || !self.is_alive(i) {
            return false;
        }
        let foot = pos.offset(facing.opposite());
        let at = self.entities[i].pos;
        // `isReachableBedBlock`.
        let near = |b: Pos| {
            (at[0] - (b.x as f64 + 0.5)).abs() <= 3.0
                && (at[1] - b.y as f64).abs() <= 2.0
                && (at[2] - (b.z as f64 + 0.5)).abs() <= 3.0
        };
        if !near(pos) && !near(foot) {
            return false;
        }
        // `bedBlocked`.
        if [pos.above(), foot.above()].iter().any(|&p| self.suffocating(self.get(p), p)) {
            return false;
        }
        let rule = self.bed_rule(s);
        if self.bed_rule_holds(rule.can_set_spawn) {
            let (y_rot, x_rot) = (self.living(i).y_rot, self.living(i).x_rot);
            let respawn = Respawn { dimension: self.dimension(), pos, y_rot, x_rot, forced: false };
            if let Some(p) = self.living_mut(i).player.as_mut() {
                p.respawn = Some(respawn);
            }
        }
        if !self.bed_rule_holds(rule.can_sleep) {
            return false;
        }
        if !self.is_creative(i) {
            let c = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
            let area = [c[0] - 8.0, c[1] - 5.0, c[2] - 8.0, c[0] + 8.0, c[1] + 5.0, c[2] + 8.0];
            let found = self.entities_in(&area, |e| e.alive && matches!(e.kind, EntityKind::Living(_)));
            // `Monster.isPreventingPlayerRest`, which a zombified piglin does only when angry.
            let unsafe_here = found.into_iter().any(|j| {
                self.entity_is_class(j, "Monster")
                    && (self.living(j).id != "minecraft:zombified_piglin" || self.neutral_angry_at(j, i))
            });
            if unsafe_here {
                return false;
            }
        }
        let straw = self.p.info(s).is_a("StrawBedBlock");
        if !self.start_sleeping(i, pos) {
            return false;
        }
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.sleep_counter = 0;
        }
        self.award_custom(i, if straw { "sleep_in_straw_bed" } else { "sleep_in_bed" }, 1);
        true
    }

    /// `ServerPlayer.stopSleepInBed`: a player gets up, by itself or because something woke it
    /// (`forceful`).
    pub(crate) fn stop_sleep_in_bed(&mut self, i: usize, forceful: bool) {
        self.stop_sleeping(i);
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.sleep_counter = if forceful { 0 } else { 100 };
        }
    }

    /// `ServerboundPlayerCommandPacket.STOP_SLEEPING`: a player leaves its bed.
    pub fn player_leave_bed(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && self.is_sleeping(i)) else { return false };
        self.stop_sleep_in_bed(i, false);
        true
    }

    /// The start of `Player.tick`: a sleeper is fast asleep after 100 ticks, and gets up when it
    /// is no longer dark.
    pub(crate) fn player_sleep_tick(&mut self, i: usize) {
        let sleeps = self.is_sleeping(i);
        let s = self.get(self.entities[i].block_pos());
        let on_bed = sleeps && self.p.info(s).is_a("AbstractBedBlock");
        let may_sleep = self.bed_rule_holds(self.bed_rule(s).can_sleep);
        let Some(p) = self.living_mut(i).player.as_mut() else { return };
        if sleeps {
            p.sleep_counter = (p.sleep_counter + 1).min(100);
            if on_bed && !may_sleep {
                self.stop_sleep_in_bed(i, false);
            }
        } else if p.sleep_counter > 0 {
            p.sleep_counter += 1;
            if p.sleep_counter >= 110 {
                p.sleep_counter = 0;
            }
        }
    }

    /// `ServerLevel.tick`: when enough players are fast asleep the clock moves to the morning,
    /// everyone gets up and the rain ends.
    pub(crate) fn skip_night(&mut self) {
        let players: Vec<usize> = (0..self.entities.len()).filter(|&i| self.entities[i].alive && self.is_player(i)).collect();
        let sleepers: Vec<usize> = players.iter().copied().filter(|&i| self.is_sleeping(i)).collect();
        if sleepers.is_empty() {
            return;
        }
        let active = players.iter().filter(|&&i| !self.is_spectator(i)).count();
        let percentage =
            self.game_rule("players_sleeping_percentage").and_then(|v| v.parse::<i32>().ok()).unwrap_or(100);
        // `SleepStatus.sleepersNeeded`.
        let needed = ((active as i32 * percentage) as f32 / 100.0).ceil().max(1.0) as usize;
        let sleeping = sleepers.iter().filter(|&&i| !self.is_spectator(i)).count();
        let deep = sleepers.iter().filter(|&&i| self.player_state(i).is_some_and(|p| p.sleep_counter >= 100)).count();
        if sleeping < needed || deep < needed {
            return;
        }
        if self.rules.advance_time {
            self.move_clock_to(WAKE_UP, DAY);
        }
        for uid in sleepers.into_iter().map(|i| self.entities[i].uid).collect::<Vec<_>>() {
            if let Some(i) = self.index_of(uid) {
                self.stop_sleep_in_bed(i, false);
            }
        }
        if self.rules.advance_weather && self.is_raining() {
            self.reset_weather_cycle();
        }
    }
}

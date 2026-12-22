//! Command blocks, as `CommandBlock`, `CommandBlockEntity` and `BaseCommandBlock`: power, the
//! condition on the block behind, repeating and chain blocks, and the success count a comparator
//! reads. The block entity keeps its fields in its saved tag (`powered`, `auto`, `conditionMet`,
//! `SuccessCount`, `Command`, `LastExecution`).
//!
//! What a command does is in `commands`; `LastOutput`, which holds the time of day the command ran
//! at, is not kept.

use crate::Sim;
use crate::commands::{Callback, Source};
use crate::ticks::priority;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;
use rdk_core::{Dir, Pos};

/// `CommandBlockEntity.Mode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Sequence,
    Auto,
    Redstone,
}

impl Sim {
    fn is_command_block(&self, s: StateId) -> bool {
        self.p.info(s).is_a("CommandBlock")
    }

    /// `CommandBlockEntity.getMode`.
    fn command_mode(&self, pos: Pos) -> Mode {
        match self.p.info(self.get(pos)).id.as_str() {
            "minecraft:repeating_command_block" => Mode::Auto,
            "minecraft:chain_command_block" => Mode::Sequence,
            _ => Mode::Redstone,
        }
    }

    fn command_flag(&self, pos: Pos, key: &str) -> bool {
        match self.be_tag(pos, key) {
            Some(Nbt::Byte(b)) => b != 0,
            _ => false,
        }
    }

    /// Sets a field of the block entity's tag. A block entity made in the world has no tag yet;
    /// it starts with `auto` from its block's `automatic`, as `CommandBlock.newBlockEntity` sets.
    fn set_command_tag(&mut self, pos: Pos, key: &str, v: Option<Nbt>) {
        if self.bes.get(pos).is_some_and(|b| b.nbt.is_none()) {
            let auto = self.p.info(self.get(pos)).field_bool("automatic").unwrap_or(false);
            self.set_be_tag(pos, "auto", Some(Nbt::Byte(auto as i8)));
        }
        self.set_be_tag(pos, key, v);
    }

    fn set_command_flag(&mut self, pos: Pos, key: &str, v: bool) {
        self.set_command_tag(pos, key, Some(Nbt::Byte(v as i8)));
    }

    /// `isAutomatic`. A loaded tag without `auto` loads as false.
    pub(crate) fn command_auto(&self, pos: Pos) -> bool {
        match self.bes.get(pos).and_then(|b| b.nbt.as_ref()) {
            None => self.p.info(self.get(pos)).field_bool("automatic").unwrap_or(false),
            Some(_) => self.command_flag(pos, "auto"),
        }
    }

    fn success_count(&self, pos: Pos) -> i32 {
        match self.be_tag(pos, "SuccessCount") {
            Some(Nbt::Int(n)) => n,
            _ => 0,
        }
    }

    fn set_success_count(&mut self, pos: Pos, n: i32) {
        self.set_command_tag(pos, "SuccessCount", Some(Nbt::Int(n)));
    }

    /// Counts one more success, unless the command took its own block away.
    pub(crate) fn add_success(&mut self, pos: Pos, uid: u64) {
        if self.bes.get(pos).is_some_and(|b| b.uid == uid) {
            self.set_success_count(pos, self.success_count(pos).wrapping_add(1));
        }
    }

    /// `CommandBlockEntity.isConditional`.
    fn command_conditional(&self, pos: Pos) -> bool {
        let s = self.get(pos);
        self.is_command_block(s) && self.p.data.get(s, "conditional") == Some("true")
    }

    /// `CommandBlockEntity.markConditionMet`.
    fn mark_condition_met(&mut self, pos: Pos) -> bool {
        let mut met = true;
        if self.command_conditional(pos) {
            let facing = self.p.dir(self.get(pos), crate::blocks::P::Facing);
            let behind = pos.offset(facing.opposite());
            met = self.is_command_block(self.get(behind))
                && self.bes.get(behind).is_some()
                && self.success_count(behind) > 0;
        }
        self.set_command_flag(pos, "conditionMet", met);
        met
    }

    /// `CommandBlock.neighborChanged`.
    pub(crate) fn command_neighbor_changed(&mut self, s: StateId, pos: Pos) {
        if self.bes.get(pos).is_some() {
            let powered = self.has_neighbor_signal(pos);
            self.command_set_powered(s, pos, powered);
        }
    }

    /// `CommandBlock.setPlacedBy`: `setTrackOutput` with the game rule and `setAutomatic` with
    /// the block's own `automatic` for a `plain` item, one without block entity data, then the power
    /// around it.
    pub(crate) fn command_placed(&mut self, s: StateId, pos: Pos, plain: bool) {
        if self.bes.get(pos).is_none() {
            return;
        }
        // One whose data did not apply is still as `newBlockEntity` makes it.
        if plain || self.bes.get(pos).is_some_and(|b| b.nbt.is_none()) {
            let auto = self.p.info(s).field_bool("automatic").unwrap_or(false);
            self.set_command_flag(pos, "auto", auto);
        }
        if plain {
            let tracks = self.game_rule("send_command_feedback").is_none_or(|v| v == "true");
            self.set_command_flag(pos, "TrackOutput", tracks);
        }
        let powered = self.has_neighbor_signal(pos);
        self.command_set_powered(s, pos, powered);
    }

    /// `setAutomatic` as `CommandBlockEntity.loadAdditional` calls it in a level: one that was not
    /// automatic and becomes so without power runs in a tick.
    pub(crate) fn command_loaded(&mut self, pos: Pos, was_auto: bool) {
        let mode = self.command_mode(pos);
        if !was_auto && self.command_auto(pos) && !self.command_flag(pos, "powered") && mode != Mode::Sequence {
            self.mark_condition_met(pos);
            self.schedule(pos, self.block(self.get(pos)), 1, priority::NORMAL);
        }
    }

    /// `CommandBlock.setPoweredAndUpdate`.
    fn command_set_powered(&mut self, s: StateId, pos: Pos, powered: bool) {
        if powered == self.command_flag(pos, "powered") {
            return;
        }
        self.set_command_flag(pos, "powered", powered);
        if powered {
            if self.command_auto(pos) || self.command_mode(pos) == Mode::Sequence {
                return;
            }
            self.mark_condition_met(pos);
            self.schedule(pos, self.block(s), 1, priority::NORMAL);
        }
    }

    /// `CommandBlock.tick`.
    pub(crate) fn command_tick(&mut self, s: StateId, pos: Pos) {
        if self.bes.get(pos).is_none() {
            return;
        }
        let set = !self.command_text(pos).is_empty();
        let mode = self.command_mode(pos);
        let was_met = self.command_flag(pos, "conditionMet");
        match mode {
            Mode::Auto => {
                self.mark_condition_met(pos);
                if was_met {
                    self.command_execute(s, pos, set);
                } else if self.command_conditional(pos) {
                    self.set_success_count(pos, 0);
                }
                if self.command_flag(pos, "powered") || self.command_auto(pos) {
                    self.schedule(pos, self.block(s), 1, priority::NORMAL);
                }
            }
            Mode::Redstone => {
                if was_met {
                    self.command_execute(s, pos, set);
                } else if self.command_conditional(pos) {
                    self.set_success_count(pos, 0);
                }
            }
            Mode::Sequence => {}
        }
        self.update_neighbour_for_output_signal(pos, self.block(s));
    }

    fn command_text(&self, pos: Pos) -> String {
        match self.be_tag(pos, "Command") {
            Some(Nbt::String(c)) => c,
            _ => String::new(),
        }
    }

    /// `CommandBlock.execute`.
    fn command_execute(&mut self, s: StateId, pos: Pos, set: bool) {
        if set {
            self.perform_command(pos);
        } else {
            self.set_success_count(pos, 0);
        }
        let facing = self.p.dir(s, crate::blocks::P::Facing);
        self.execute_chain(pos, facing);
    }

    /// `CommandBlock.executeChain`.
    fn execute_chain(&mut self, start: Pos, mut dir: Dir) {
        let rule = self.game_rule("max_command_sequence_length");
        let limit: i64 = rule.and_then(|v| v.parse().ok()).unwrap_or(65536);
        let mut left = limit;
        let mut pos = start;
        loop {
            let go = left > 0;
            left -= 1;
            if !go {
                break;
            }
            pos = pos.offset(dir);
            let s = self.get(pos);
            if self.p.info(s).id != "minecraft:chain_command_block"
                || self.bes.get(pos).is_none()
                || self.command_mode(pos) != Mode::Sequence
            {
                break;
            }
            if self.command_flag(pos, "powered") || self.command_auto(pos) {
                if self.mark_condition_met(pos) {
                    if !self.perform_command(pos) {
                        break;
                    }
                    self.update_neighbour_for_output_signal(pos, self.block(s));
                } else if self.command_conditional(pos) {
                    self.set_success_count(pos, 0);
                }
            }
            dir = self.p.dir(s, crate::blocks::P::Facing);
        }
        if left <= 0 {
            self.note(start, format!("a command block chain runs past {} steps; the game stops it", limit.max(0)));
        }
    }

    /// `BaseCommandBlock.performCommand`, from `CommandBlockEntity.createCommandSourceStack`.
    fn perform_command(&mut self, pos: Pos) -> bool {
        // `LastExecution` counts only while `UpdateLastExecution` is on, as `BaseCommandBlock.load` reads it.
        let update = !matches!(self.be_tag(pos, "UpdateLastExecution"), Some(Nbt::Byte(0)));
        let last = match self.be_tag(pos, "LastExecution") {
            Some(Nbt::Long(n)) if update => n,
            _ => -1,
        };
        if self.time as i64 == last {
            return false;
        }
        let command = self.command_text(pos);
        if java_eq_ignore_case(&command, "Searge") {
            self.set_success_count(pos, 1);
            return true;
        }
        self.set_success_count(pos, 0);
        let Some(uid) = self.bes.get(pos).map(|b| b.uid) else { return true };
        let enabled = self.game_rule("command_blocks_work") != Some("false");
        if enabled && !command.is_empty() {
            let mut source = Source::new([pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5], 2, pos);
            source.rot = [0.0, crate::dispense_behaviors::to_y_rot(self.p.dir(self.get(pos), crate::blocks::P::Facing))];
            source.callbacks.push(Callback::BlockCount(pos, uid));
            self.perform_prefixed_command(&command, source);
        }
        let last = if update { Some(Nbt::Long(self.time as i64)) } else { None };
        if self.bes.get(pos).is_some_and(|b| b.uid == uid) {
            self.set_command_tag(pos, "LastExecution", last);
        }
        true
    }
}

/// `String.equalsIgnoreCase`: UTF-16 units compared through their simple upper and lower cases.
pub(crate) fn java_eq_ignore_case(a: &str, b: &str) -> bool {
    let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    let one = |c: char, up: bool| {
        let mut m: Vec<char> = if up { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
        if m.len() == 1 { m.pop().unwrap_or(c) } else { c }
    };
    let unit = |u: u16| char::from_u32(u as u32);
    a.len() == b.len()
        && a.iter().zip(&b).all(|(&x, &y)| {
            if x == y {
                return true;
            }
            let (Some(x), Some(y)) = (unit(x), unit(y)) else { return false };
            let (ux, uy) = (one(x, true), one(y, true));
            ux == uy || one(ux, false) == one(uy, false)
        })
}

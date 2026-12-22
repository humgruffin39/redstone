//! `/kill` and `/tag`, and what a command finds entities by.

use super::args::{ArgType, Value};
use super::reader::{CommandError, Parsed};
use super::tree::{Context, Tree};
use crate::{EntityKind, Sim};

/// `CommandResponseTracker`: the sum of what was done, and whether anything was.
#[derive(Default)]
pub(super) struct Tracker {
    total: i32,
    any: bool,
}

impl Tracker {
    pub(super) fn track(&mut self, changed: bool) {
        self.add(changed as i32);
    }

    pub(super) fn add(&mut self, value: i32) {
        self.total = self.total.wrapping_add(value);
        self.any |= value != 0;
    }

    /// `sendFeedback`: the sum, or the error `none` if nothing was done.
    pub(super) fn result(&self, none: &str) -> Parsed<i32> {
        if self.any { Ok(self.total) } else { Err(CommandError::failed(none)) }
    }
}

impl Sim {
    /// `EntityArgument.getOptionalEntities`.
    pub(super) fn optional_entities(&mut self, c: &Context, name: &str) -> Parsed<Vec<u64>> {
        match c.arg(name) {
            Some(Value::Selector(s)) => s.find(self, &c.source),
            _ => Ok(Vec::new()),
        }
    }

    /// `EntityArgument.getEntities`.
    pub(super) fn entities_arg(&mut self, c: &Context, name: &str) -> Parsed<Vec<u64>> {
        let found = self.optional_entities(c, name)?;
        if found.is_empty() { Err(CommandError::failed("argument.entity.notfound.entity")) } else { Ok(found) }
    }

    /// `Entity.kill(level)` as each type has it.
    pub(crate) fn kill_entity(&mut self, i: usize) {
        if !self.entities[i].alive {
            return;
        }
        match self.entities[i].kind {
            EntityKind::Living(_) if self.entity_type_id(i) != "minecraft:ender_dragon" => {
                let source = crate::living::DamageSource::of("minecraft:generic_kill");
                self.living_hurt(i, &source, f32::MAX);
                return;
            }
            EntityKind::Living(_) => return self.dragon_kill(i),
            EntityKind::Attached(_) => return self.attached_kill(i, None),
            EntityKind::EndCrystal { .. } => {
                // `EndCrystal.kill`: the dragon fight hears of it while it is still there.
                let source = crate::living::DamageSource::of("minecraft:generic");
                let (uid, pos) = (self.entities[i].uid, self.entities[i].block_pos());
                self.dragon_fight_crystal_destroyed(uid, pos, &source);
                self.remove_entity(i);
            }
            EntityKind::Boat(_) => self.boat_remove(i),
            EntityKind::Minecart(_) => _ = self.minecart_remove(i),
            _ => self.remove_entity(i),
        }
        self.entity_event(i, crate::vibration::GameEvent::EntityDie, None);
    }
}

pub(super) fn register(t: &mut Tree) {
    let kill = t.command("kill", 2);
    t.runs(kill, |sim, c| {
        let victim = c.source.entity.ok_or_else(|| CommandError::failed("permissions.requires.entity"))?;
        Ok(kill_all(sim, &[victim]))
    });
    let targets = t.argument(kill, "targets", ArgType::Entities { single: false });
    t.runs(targets, |sim, c| {
        let victims = sim.entities_arg(c, "targets")?;
        Ok(kill_all(sim, &victims))
    });

    let tag = t.command("tag", 2);
    let targets = t.argument(tag, "targets", ArgType::Entities { single: false });
    let add = t.literal(targets, "add");
    let name = t.argument(add, "name", ArgType::Word);
    t.runs(name, |sim, c| {
        change_tags(sim, c, "commands.tag.add.failed", |tags, name| {
            // `Entity.addTag`: at most 1024, each once.
            let new = tags.len() < 1024 && !tags.iter().any(|t| t == name);
            if new {
                tags.push(name.to_string());
            }
            new
        })
    });
    let remove = t.literal(targets, "remove");
    let name = t.argument(remove, "name", ArgType::Word);
    t.runs(name, |sim, c| {
        change_tags(sim, c, "commands.tag.remove.failed", |tags, name| {
            let before = tags.len();
            tags.retain(|t| t != name);
            tags.len() < before
        })
    });
    let list = t.literal(targets, "list");
    t.runs(list, |sim, c| {
        let found = sim.entities_arg(c, "targets")?;
        let held = found.iter().filter_map(|&u| sim.find_entity(u)).flat_map(|i| &sim.entities[i].tags);
        Ok(held.collect::<std::collections::BTreeSet<_>>().len() as i32)
    });
}

/// `KillCommand.kill`: every victim counts, hurt or not.
fn kill_all(sim: &mut Sim, victims: &[u64]) -> i32 {
    for &uid in victims {
        if let Some(i) = sim.find_entity(uid) {
            sim.kill_entity(i);
        }
    }
    sim.forget_scores_of_the_dead();
    victims.len() as i32
}

/// `addTag` and `removeTag`: how many entities changed, which must be some.
fn change_tags(sim: &mut Sim, c: &Context, none: &str, change: fn(&mut Vec<String>, &str) -> bool) -> Parsed<i32> {
    let mut count = 0;
    for uid in sim.entities_arg(c, "targets")? {
        if let Some(i) = sim.find_entity(uid) {
            count += change(&mut sim.entities[i].tags, c.text("name")) as i32;
        }
    }
    if count == 0 { Err(CommandError::failed(none)) } else { Ok(count) }
}

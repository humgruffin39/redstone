//! `CustomBossEvents` and `/bossbar`. Nothing in the world reads a bar but commands.

use super::args::{ArgType, Value};
use super::callback::Callback;
use super::reader::{CommandError, Parsed};
use super::text::plain;
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use rdk_core::nbt::Nbt;
use std::collections::BTreeSet;

/// `CustomBossEvent`.
#[derive(Clone, Debug)]
pub(crate) struct BossBar {
    id: String,
    name: Nbt,
    colour: &'static str,
    style: &'static str,
    value: i32,
    max: i32,
    visible: bool,
    players: BTreeSet<u64>,
}

impl BossBar {
    /// The field that `value` and `max` name.
    fn number(&mut self, field: &str) -> &mut i32 {
        if field == "max" { &mut self.max } else { &mut self.value }
    }
}

impl Sim {
    /// `BossBarCommands.getBossBar`.
    fn boss_bar(&mut self, c: &Context) -> Parsed<&mut BossBar> {
        let id = c.text("id");
        let bar = self.boss_bars.iter_mut().find(|b| b.id == id);
        bar.ok_or_else(|| CommandError::failed(format!("commands.bossbar.unknown: {id}")))
    }

    /// `ExecuteCommand.storeValue` of a bar.
    pub(super) fn store_boss_bar(&mut self, id: &str, field: &str, value: i32) {
        if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.id == id) {
            *bar.number(field) = value;
        }
    }

    /// How many of a bar's players are on the server.
    fn boss_bar_players(&mut self, c: &Context) -> Parsed<i32> {
        let players = self.boss_bar(c)?.players.clone();
        Ok(players.into_iter().filter(|&u| self.level_of(u).is_some()).count() as i32)
    }
}

/// `execute store result|success bossbar <id> value|max`.
pub(super) fn store_nodes(t: &mut Tree, kind: NodeId, execute: NodeId, result: bool) {
    let bar = t.literal(kind, "bossbar");
    let id = t.argument(bar, "id", ArgType::Id);
    for field in ["value", "max"] {
        let node = t.literal(id, field);
        t.redirects(node, execute, move |sim, c| {
            let id = sim.boss_bar(c)?.id.clone();
            let mut source = c.source.clone();
            source.callbacks.push(Callback::BossBar { id, field, result });
            Ok(source)
        });
    }
}

/// The error of a field that already is what it is to be.
fn change(unchanged: bool, field: &str) -> Parsed<()> {
    if unchanged { Err(CommandError::failed(format!("commands.bossbar.set.{field}.unchanged"))) } else { Ok(()) }
}

pub(super) fn register(t: &mut Tree) {
    let root = t.command("bossbar", 2);
    let add = t.literal(root, "add");
    let id = t.argument(add, "id", ArgType::Id);
    let name = t.argument(id, "name", ArgType::Component);
    t.runs(name, |sim, c| {
        let name = sim.text_arg(c, "name")?;
        let id = c.text("id").to_string();
        if sim.boss_bars.iter().any(|b| b.id == id) {
            return Err(CommandError::failed(format!("commands.bossbar.create.failed: {id}")));
        }
        // RANDOM: `Mth.createInsecureUUID(level.getRandom())`.
        sim.random.next_long();
        sim.random.next_long();
        let (colour, style) = ("white", "progress");
        let players = BTreeSet::new();
        sim.boss_bars.push(BossBar { id, name, colour, style, value: 0, max: 100, visible: true, players });
        Ok(sim.boss_bars.len() as i32)
    });

    let remove = t.literal(root, "remove");
    let id = t.argument(remove, "id", ArgType::Id);
    t.runs(id, |sim, c| {
        let id = sim.boss_bar(c)?.id.clone();
        sim.boss_bars.retain(|b| b.id != id);
        Ok(sim.boss_bars.len() as i32)
    });
    let list = t.literal(root, "list");
    t.runs(list, |sim, _| Ok(sim.boss_bars.len() as i32));

    let set = t.literal(root, "set");
    let id = t.argument(set, "id", ArgType::Id);
    let name = t.literal(id, "name");
    let name = t.argument(name, "name", ArgType::Component);
    t.runs(name, |sim, c| {
        sim.boss_bar(c)?;
        let name = sim.text_arg(c, "name")?;
        let bar = sim.boss_bar(c)?;
        change(plain(&bar.name) == plain(&name), "name")?;
        bar.name = name;
        Ok(0)
    });
    let colours = ["pink", "blue", "red", "green", "yellow", "purple", "white"].as_slice();
    let styles = ["progress", "notched_6", "notched_10", "notched_12", "notched_20"].as_slice();
    for (field, values) in [("color", colours), ("style", styles)] {
        let node = t.literal(id, field);
        for &value in values {
            let node = t.literal(node, value);
            t.runs(node, move |sim, c| {
                let bar = sim.boss_bar(c)?;
                let now = if field == "color" { &mut bar.colour } else { &mut bar.style };
                change(*now == value, field)?;
                *now = value;
                Ok(0)
            });
        }
    }
    for (field, min) in [("value", 0), ("max", 1)] {
        let node = t.literal(id, field);
        let value = t.argument(node, field, ArgType::Int { min, max: i32::MAX });
        t.runs(value, move |sim, c| {
            let (to, bar) = (c.int(field), sim.boss_bar(c)?);
            change(*bar.number(field) == to, field)?;
            *bar.number(field) = to;
            Ok(to)
        });
    }
    let visible = t.literal(id, "visible");
    let visible = t.argument(visible, "visible", ArgType::Bool);
    t.runs(visible, |sim, c| {
        let on = matches!(c.arg("visible"), Some(Value::Bool(true)));
        let bar = sim.boss_bar(c)?;
        if bar.visible == on {
            let state = if on { "visible" } else { "hidden" };
            return Err(CommandError::failed(format!("commands.bossbar.set.visibility.unchanged.{state}")));
        }
        bar.visible = on;
        Ok(0)
    });
    let players = t.literal(id, "players");
    let targets = t.argument(players, "targets", ArgType::Players);
    for node in [players, targets] {
        t.runs(node, |sim, c| {
            sim.boss_bar(c)?;
            let targets = match c.arg("targets") {
                Some(_) => sim.optional_entities(c, "targets")?.into_iter().collect(),
                None => BTreeSet::new(),
            };
            let bar = sim.boss_bar(c)?;
            change(bar.players == targets, "players")?;
            bar.players = targets;
            sim.boss_bar_players(c)
        });
    }

    let get = t.literal(root, "get");
    let id = t.argument(get, "id", ArgType::Id);
    for field in ["value", "max"] {
        let node = t.literal(id, field);
        t.runs(node, move |sim, c| Ok(*sim.boss_bar(c)?.number(field)));
    }
    let visible = t.literal(id, "visible");
    t.runs(visible, |sim, c| Ok(sim.boss_bar(c)?.visible as i32));
    let players = t.literal(id, "players");
    t.runs(players, |sim, c| sim.boss_bar_players(c));
}

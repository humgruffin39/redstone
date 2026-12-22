//! `Scoreboard`: objectives, scores and display slots, and `/scoreboard`.

use super::args::{ArgType, Holders, Value};
use super::reader::{CommandError, Parsed};
use super::team::Team;
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct Objective {
    name: String,
    criteria: String,
}

#[derive(Clone, Copy, Debug)]
struct Score {
    value: i32,
    /// Whether `/trigger` is refused.
    locked: bool,
}

/// `Scoreboard`. The game walks its holders in the order of a hash table; here they go by name.
#[derive(Clone, Default, Debug)]
pub(crate) struct Scoreboard {
    objectives: Vec<Objective>,
    scores: BTreeMap<String, BTreeMap<String, Score>>,
    display: BTreeMap<String, String>,
    pub(super) teams: Vec<Team>,
    /// `teamsByPlayer`: which team each holder is on.
    pub(super) members: BTreeMap<String, String>,
    /// The entities removed in this tick whose scores are gone; what is set after that stays.
    pub(crate) forgotten: std::collections::HashSet<u64>,
}

/// `ObjectiveCriteria.isReadOnly`.
fn read_only(criteria: &str) -> bool {
    matches!(criteria, "health" | "food" | "air" | "armor" | "xp" | "level")
}

impl Scoreboard {
    fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.iter().find(|o| o.name == name)
    }

    pub(crate) fn has_objective(&self, name: &str) -> bool {
        self.objective(name).is_some()
    }

    /// `getPlayerScoreInfo`.
    pub(crate) fn score(&self, who: &str, objective: &str) -> Option<i32> {
        self.scores.get(who)?.get(objective).map(|s| s.value)
    }

    /// `getOrCreatePlayerScore`.
    fn entry(&mut self, who: &str, objective: &str) -> &mut Score {
        let all = self.scores.entry(who.to_string()).or_default();
        all.entry(objective.to_string()).or_insert(Score { value: 0, locked: true })
    }

    /// Sets a score of an objective that still stands.
    pub(crate) fn set(&mut self, who: &str, objective: &str, value: i32) {
        if self.has_objective(objective) {
            self.entry(who, objective).value = value;
        }
    }

    /// Whether any objective is of a criterion.
    pub(crate) fn has_criteria(&self, criteria: &str) -> bool {
        self.objectives.iter().any(|o| o.criteria == criteria)
    }

    /// `forAllObjectives`: changes the score of `who` in every objective of a criterion.
    pub(crate) fn for_all_objectives(&mut self, criteria: &str, who: &str, change: impl Fn(i32) -> i32) {
        for k in 0..self.objectives.len() {
            if self.objectives[k].criteria == criteria {
                let name = self.objectives[k].name.clone();
                let score = self.entry(who, &name);
                score.value = change(score.value);
            }
        }
    }

    pub(super) fn is_trigger(&self, objective: &str) -> bool {
        self.objective(objective).is_some_and(|o| o.criteria == "trigger")
    }

    /// `TriggerCommand.getScore` and the change: the new value of a score that was enabled, which
    /// it no longer is.
    pub(super) fn pull(&mut self, who: &str, objective: &str, change: impl Fn(i32) -> i32) -> Option<i32> {
        let score = self.scores.get_mut(who)?.get_mut(objective).filter(|s| !s.locked)?;
        *score = Score { value: change(score.value), locked: true };
        Some(score.value)
    }

    pub(crate) fn tracked(&self) -> Vec<String> {
        self.scores.keys().cloned().collect()
    }

    fn reset(&mut self, who: &str, objective: &str) {
        if let Some(all) = self.scores.get_mut(who) {
            all.remove(objective);
            if all.is_empty() {
                self.scores.remove(who);
            }
        }
    }
}

impl Sim {
    /// The score of a holder, by its name or UUID, in an objective.
    pub fn score(&self, holder: &str, objective: &str) -> Option<i32> {
        self.scoreboard.score(holder, objective)
    }

    /// `Scoreboard.entityRemoved`: an entity that is gone, unless a player, loses its scores
    /// and its team.
    pub(crate) fn forget_scores_of_the_dead(&mut self) {
        for i in 0..self.entities.len() {
            let gone = !self.entities[i].alive && self.entities[i].moved_to.is_none();
            if gone && !self.is_player(i) && self.scoreboard.forgotten.insert(self.entities[i].uid) {
                let who = self.scoreboard_name(i);
                self.scoreboard.scores.remove(&who);
                self.scoreboard.members.remove(&who);
            }
        }
    }

    /// `ScoreHolderArgument.getNames`: the holders named, with every tracked one for `*`.
    pub(super) fn holders(&mut self, c: &Context, name: &str) -> Parsed<Vec<String>> {
        match c.arg(name) {
            Some(Value::Holders(Holders::All)) => {
                let all = self.scoreboard.tracked();
                if all.is_empty() { Err(CommandError::failed("argument.scoreHolder.empty")) } else { Ok(all) }
            }
            _ => self.named_holders(c, name),
        }
    }

    /// The same where `*` stands for no holder.
    pub(super) fn named_holders(&mut self, c: &Context, name: &str) -> Parsed<Vec<String>> {
        let found = match c.arg(name) {
            Some(Value::Holders(Holders::Name(text))) => {
                let uuid = super::selector::parse_uuid(text);
                let find = |s: &Sim| match uuid {
                    _ if text.starts_with('#') => None,
                    Some(uuid) => s.entity_with_uuid(uuid),
                    None => s.player_named(text),
                };
                vec![self.with_found(find, |s, i| s.scoreboard_name(i)).unwrap_or_else(|| text.clone())]
            }
            Some(Value::Holders(Holders::Selector(s))) => {
                let found = s.find(self, &c.source)?;
                found.into_iter().filter_map(|uid| self.with_entity(uid, |s, i| s.scoreboard_name(i))).collect()
            }
            _ => Vec::new(),
        };
        if found.is_empty() { Err(CommandError::failed("argument.entity.notfound.entity")) } else { Ok(found) }
    }

    /// `ObjectiveArgument.getObjective`: its name, known to exist.
    pub(super) fn objective_arg(&self, c: &Context, name: &str) -> Parsed<String> {
        let name = c.text(name);
        if self.scoreboard.has_objective(name) {
            return Ok(name.to_string());
        }
        Err(CommandError::failed(format!("arguments.objective.notFound: {name}")))
    }

    /// `getWritableObjective`.
    fn writable_objective(&self, c: &Context, name: &str) -> Parsed<String> {
        let name = self.objective_arg(c, name)?;
        match self.scoreboard.objective(&name) {
            Some(o) if read_only(&o.criteria) => {
                Err(CommandError::failed(format!("arguments.objective.readonly: {name}")))
            }
            _ => Ok(name),
        }
    }
}

pub(super) fn register(t: &mut Tree) {
    let root = t.command("scoreboard", 2);
    let objectives = t.literal(root, "objectives");
    let list = t.literal(objectives, "list");
    t.runs(list, |s, _| Ok(s.scoreboard.objectives.len() as i32));
    let add = t.literal(objectives, "add");
    let name = t.argument(add, "objective", ArgType::Word);
    let criteria = t.argument(name, "criteria", ArgType::Criteria);
    t.runs(criteria, add_objective);
    let title = t.argument(criteria, "displayName", ArgType::Component);
    t.runs(title, add_objective);
    let remove = t.literal(objectives, "remove");
    let which = t.argument(remove, "objective", ArgType::Word);
    t.runs(which, |s, c| {
        let name = s.objective_arg(c, "objective")?;
        let board = &mut s.scoreboard;
        board.objectives.retain(|o| o.name != name);
        board.display.retain(|_, o| *o != name);
        // `removeObjective` leaves a holder with no scores left among the tracked ones.
        board.scores.values_mut().for_each(|all| _ = all.remove(&name));
        Ok(board.objectives.len() as i32)
    });
    let modify = t.literal(objectives, "modify");
    let which = t.argument(modify, "objective", ArgType::Word);
    let title = t.literal(which, "displayname");
    let title = t.argument(title, "displayName", ArgType::Component);
    t.runs(title, |s, c| {
        s.objective_arg(c, "objective")?;
        s.text_arg(c, "displayName")?;
        Ok(0)
    });
    let kind = t.literal(which, "rendertype");
    for name in ["integer", "hearts"] {
        let n = t.literal(kind, name);
        t.runs(n, |s, c| s.objective_arg(c, "objective").map(|_| 0));
    }
    t.unsupported(which, "displayautoupdate");
    t.unsupported(which, "numberformat");
    let slot = t.literal(objectives, "setdisplay");
    let slot = t.argument(slot, "slot", ArgType::DisplaySlot);
    t.runs(slot, |s, c| match s.scoreboard.display.remove(c.text("slot")) {
        Some(_) => Ok(0),
        None => Err(CommandError::failed("commands.scoreboard.objectives.display.alreadyEmpty")),
    });
    let shown = t.argument(slot, "objective", ArgType::Word);
    t.runs(shown, |s, c| {
        let name = s.objective_arg(c, "objective")?;
        let old = s.scoreboard.display.insert(c.text("slot").to_string(), name.clone());
        if old == Some(name) {
            return Err(CommandError::failed("commands.scoreboard.objectives.display.alreadySet"));
        }
        Ok(0)
    });

    let players = t.literal(root, "players");
    let list = t.literal(players, "list");
    t.runs(list, |s, _| Ok(s.scoreboard.scores.len() as i32));
    let who = t.argument(list, "target", ArgType::Holders { many: false });
    t.runs(who, |s, c| {
        let who = s.named_holders(c, "target")?;
        Ok(s.scoreboard.scores.get(&who[0]).map_or(0, |all| all.len() as i32))
    });
    let set = targets_and_objective(t, players, "set");
    let n = t.argument(set, "score", ArgType::Int { min: i32::MIN, max: i32::MAX });
    t.runs(n, |s, c| change(s, c, |_, n| n));
    let add = targets_and_objective(t, players, "add");
    let n = t.argument(add, "score", ArgType::Int { min: 0, max: i32::MAX });
    t.runs(n, |s, c| change(s, c, i32::wrapping_add));
    let remove = targets_and_objective(t, players, "remove");
    let n = t.argument(remove, "score", ArgType::Int { min: 0, max: i32::MAX });
    t.runs(n, |s, c| change(s, c, i32::wrapping_sub));
    let get = t.literal(players, "get");
    let who = t.argument(get, "target", ArgType::Holders { many: false });
    let what = t.argument(who, "objective", ArgType::Word);
    t.runs(what, |s, c| {
        let (who, what) = (s.named_holders(c, "target")?, s.objective_arg(c, "objective")?);
        let none = || CommandError::failed(format!("commands.scoreboard.players.get.null: {what} {}", who[0]));
        s.scoreboard.score(&who[0], &what).ok_or_else(none)
    });
    let reset = t.literal(players, "reset");
    let who = t.argument(reset, "targets", ArgType::Holders { many: true });
    t.runs(who, |s, c| {
        let who = s.holders(c, "targets")?;
        who.iter().for_each(|w| _ = s.scoreboard.scores.remove(w));
        Ok(who.len() as i32)
    });
    let what = t.argument(who, "objective", ArgType::Word);
    t.runs(what, |s, c| {
        let (who, what) = (s.holders(c, "targets")?, s.objective_arg(c, "objective")?);
        who.iter().for_each(|w| s.scoreboard.reset(w, &what));
        Ok(who.len() as i32)
    });
    let enable = targets_and_objective(t, players, "enable");
    t.runs(enable, |s, c| {
        let (who, what) = (s.holders(c, "targets")?, s.objective_arg(c, "objective")?);
        if !s.scoreboard.is_trigger(&what) {
            return Err(CommandError::failed("commands.scoreboard.players.enable.invalid"));
        }
        let count = who.iter().filter(|w| std::mem::take(&mut s.scoreboard.entry(w, &what).locked)).count();
        if count == 0 { Err(CommandError::failed("commands.scoreboard.players.enable.failed")) } else { Ok(count as i32) }
    });
    t.unsupported(players, "display");
    let operation = t.literal(players, "operation");
    let who = t.argument(operation, "targets", ArgType::Holders { many: true });
    let what = t.argument(who, "targetObjective", ArgType::Word);
    let how = t.argument(what, "operation", ArgType::Operation);
    let from = t.argument(how, "source", ArgType::Holders { many: true });
    let which = t.argument(from, "sourceObjective", ArgType::Word);
    t.runs(which, operate);
}

fn targets_and_objective(t: &mut Tree, parent: NodeId, name: &str) -> NodeId {
    let n = t.literal(parent, name);
    let who = t.argument(n, "targets", ArgType::Holders { many: true });
    t.argument(who, "objective", ArgType::Word)
}

/// `ScoreboardCommand.addObjective`.
fn add_objective(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let (name, criteria) = (c.text("objective").to_string(), c.text("criteria").to_string());
    if sim.scoreboard.has_objective(&name) {
        return Err(CommandError::failed("commands.scoreboard.objectives.add.duplicate"));
    }
    if !crate::statistics::follows(&criteria) {
        sim.note(c.source.noted_at, format!("the objective `{name}` counts `{criteria}`, which the simulator does not follow"));
    }
    sim.scoreboard.objectives.push(Objective { name, criteria });
    Ok(sim.scoreboard.objectives.len() as i32)
}

/// `setScore`, `addScore` and `removeScore`: the result is the sum of the scores they leave.
fn change(sim: &mut Sim, c: &Context, to: impl Fn(i32, i32) -> i32) -> Parsed<i32> {
    let (who, what) = (sim.holders(c, "targets")?, sim.writable_objective(c, "objective")?);
    let by = c.int("score");
    Ok(who.iter().fold(0, |sum: i32, w| {
        let score = sim.scoreboard.entry(w, &what);
        score.value = to(score.value, by);
        sum.wrapping_add(score.value)
    }))
}

/// `ScoreboardCommand.performOperation`; an error leaves what was done before it.
fn operate(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let who = sim.holders(c, "targets")?;
    let what = sim.writable_objective(c, "targetObjective")?;
    let from = sim.holders(c, "source")?;
    let which = sim.objective_arg(c, "sourceObjective")?;
    let all = |name: &str| matches!(c.arg(name), Some(Value::Holders(Holders::All)));
    if all("targets") && who.len() > 1 || all("source") && from.len() > 1 {
        sim.note(c.source.noted_at, "takes the holders of `*` by name; the game takes them in the order of a hash table");
    }
    let mut total = 0i32;
    for w in &who {
        sim.scoreboard.entry(w, &what);
        for f in &from {
            let b = sim.scoreboard.entry(f, &which).value;
            let a = sim.scoreboard.entry(w, &what).value;
            let zero = || CommandError::failed("arguments.operation.div0");
            let new = match c.text("operation") {
                "=" => b,
                "+=" => a.wrapping_add(b),
                "-=" => a.wrapping_sub(b),
                "*=" => a.wrapping_mul(b),
                // `Mth.floorDiv` and `positiveModulo`.
                "/=" if b == 0 => return Err(zero()),
                "/=" => {
                    let q = a.wrapping_div(b);
                    if a.wrapping_rem(b) != 0 && (a < 0) != (b < 0) { q - 1 } else { q }
                }
                "%=" if b == 0 => return Err(zero()),
                "%=" => {
                    let m = a.wrapping_rem(b);
                    if m != 0 && (m < 0) != (b < 0) { m + b } else { m }
                }
                "<" => a.min(b),
                ">" => a.max(b),
                // `><`: the target takes the source's score first.
                _ => {
                    sim.scoreboard.entry(w, &what).value = b;
                    sim.scoreboard.entry(f, &which).value = a;
                    continue;
                }
            };
            sim.scoreboard.entry(w, &what).value = new;
        }
        total = total.wrapping_add(sim.scoreboard.entry(w, &what).value);
    }
    Ok(total)
}

/// `TeamColor`.
pub(super) const COLOURS: [&str; 16] = [
    "black", "dark_blue", "dark_green", "dark_aqua", "dark_red", "dark_purple", "gold", "gray", "dark_gray", "blue",
    "green", "aqua", "red", "light_purple", "yellow", "white",
];

/// `ObjectiveCriteria.byName`: the name of one of the game's own criteria, of a team's kills, or
/// of a statistic such as `minecraft.mined:minecraft.stone`, which may be written shorter.
pub(super) fn criteria(sim: &Sim, name: &str) -> Option<String> {
    let own = ["dummy", "trigger", "deathCount", "playerKillCount", "totalKillCount"];
    if own.contains(&name) || read_only(name) {
        return Some(name.to_string());
    }
    if let Some(colour) = name.strip_prefix("teamkill.").or_else(|| name.strip_prefix("killedByTeam.")) {
        return COLOURS.contains(&colour).then(|| name.to_string());
    }
    // `Identifier.bySeparator` with a point: without one the namespace is `minecraft`.
    let id = |s: &str| match s.split_once('.') {
        Some(("", path)) => format!("minecraft:{path}"),
        Some((space, path)) => format!("{space}:{path}"),
        None => format!("minecraft:{s}"),
    };
    let (kind, what) = name.split_once(':')?;
    let (kind, what) = (id(kind), id(what));
    let data = &sim.p.data;
    let known = match kind.strip_prefix("minecraft:")? {
        "mined" => data.block_index(&what).is_some(),
        "crafted" | "used" | "broken" | "picked_up" | "dropped" => data.item(&what).is_some(),
        "killed" | "killed_by" => data.entities.iter().any(|(e, _)| *e == what),
        "custom" => what.strip_prefix("minecraft:").is_some_and(|w| crate::statistics::CUSTOM.contains(&w)),
        _ => false,
    };
    known.then(|| format!("{}:{}", kind.replace(':', "."), what.replace(':', ".")))
}

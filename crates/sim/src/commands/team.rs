//! `PlayerTeam`: `/team`, and what being on a team changes for entities.

use super::args::{ArgType, Value};
use super::movement::source_entity;
use super::reader::{CommandError, Parsed};
use super::scoreboard::Scoreboard;
use super::text::plain;
use super::tree::{Context, Tree};
use crate::Sim;
use rdk_core::nbt::Nbt;

/// `PlayerTeam`. Its members are known by [`Scoreboard`], and its prefix and suffix are only shown.
#[derive(Clone, Debug)]
pub(crate) struct Team {
    pub(crate) name: String,
    title: Nbt,
    pub(crate) colour: Option<String>,
    friendly_fire: bool,
    see_invisibles: bool,
    name_tags: &'static str,
    death_messages: &'static str,
    collision: &'static str,
}

const VISIBILITIES: [&str; 4] = ["never", "hideForOtherTeams", "hideForOwnTeam", "always"];
const COLLISIONS: [&str; 4] = ["never", "pushOwnTeam", "pushOtherTeams", "always"];

impl Scoreboard {
    pub(crate) fn team(&self, name: &str) -> Option<&Team> {
        self.teams.iter().find(|t| t.name == name)
    }

    /// `getPlayersTeam`.
    pub(crate) fn team_of(&self, who: &str) -> Option<&Team> {
        self.team(self.members.get(who)?)
    }

    /// `addPlayerToTeam`, which takes the holder off its last team.
    pub(crate) fn join_team(&mut self, who: String, team: &str) {
        self.members.insert(who, team.to_string());
    }
}

impl Sim {
    /// `Entity.getTeam`: a tame animal without a team has its owner's.
    pub(crate) fn team_of(&self, i: usize) -> Option<&Team> {
        if self.scoreboard.members.is_empty() {
            return None;
        }
        let own = self.scoreboard.team_of(&self.scoreboard_name(i));
        own.or_else(|| self.scoreboard.team_of(&self.scoreboard_name(self.tame_owner(i)?)))
    }

    /// `TamableAnimal.getRootOwner` of a tame animal.
    fn tame_owner(&self, i: usize) -> Option<usize> {
        let tame = self.is_mob(i) && self.entity_is_class(i, "TamableAnimal") && self.is_tame(i);
        if tame { self.root_owner(i) } else { None }
    }

    /// `OwnableEntity.getRootOwner`: the owner's owner while that can have one, and none where
    /// owners go round.
    pub(crate) fn root_owner(&self, i: usize) -> Option<usize> {
        let owner_of = |j: usize| self.vex_owner(j).or_else(|| self.mob(j).owner.and_then(|u| self.index_of(u)));
        let ownable = |j: usize| {
            self.is_mob(j) && ["TamableAnimal", "AbstractHorse", "Vex"].iter().any(|c| self.entity_is_class(j, c))
        };
        let (mut seen, mut owner) = (vec![i], owner_of(i)?);
        while ownable(owner) {
            let next = owner_of(owner)?;
            if seen.contains(&next) {
                return None;
            }
            seen.push(owner);
            owner = next;
        }
        Some(owner)
    }

    /// `Entity.isAlliedTo(Team)` with the other's team.
    pub(crate) fn same_team(&self, i: usize, j: usize) -> bool {
        self.team_of(i).is_some_and(|t| self.team_of(j).is_some_and(|o| o.name == t.name))
    }

    /// `considersEntityAsAlly`: a tame animal thinks as its owner does, and the type's own allies
    /// come beside the team's.
    pub(crate) fn considers_ally(&self, i: usize, other: usize) -> bool {
        if let Some(owner) = self.tame_owner(i) {
            return other == owner || self.considers_ally(owner, other);
        }
        self.same_team(i, other) || self.is_mob(i) && self.mob_kind(i).considers_entity_as_ally(self, i, other)
    }

    /// `Entity.doTeamsAllowDamage`.
    pub(crate) fn teams_allow_damage(&self, i: usize, other: usize) -> bool {
        !self.same_team(i, other) || self.team_of(i).is_some_and(|t| t.friendly_fire)
    }

    /// `ServerPlayer.canHarmPlayer`, of two players; anything else is not asked.
    pub(crate) fn player_may_harm(&self, i: usize, other: usize) -> bool {
        !self.is_player(i)
            || !self.is_player(other)
            || self.rule_on("pvp", true) && self.teams_allow_damage(i, other)
    }

    /// What `EntitySelector.pushableBy(entity)` asks of the two teams.
    pub(crate) fn teams_push(&self, i: usize, other: usize) -> bool {
        let rule = |j: usize| self.team_of(j).map_or("always", |t| t.collision);
        let (own, theirs) = (rule(i), rule(other));
        if own == "never" || theirs == "never" {
            return false;
        }
        let same = self.same_team(i, other);
        if (own == "pushOwnTeam" || theirs == "pushOwnTeam") && same {
            return false;
        }
        own != "pushOtherTeams" && theirs != "pushOtherTeams" || same
    }

    /// What a mob made by another gets: the maker's team.
    pub(crate) fn share_team(&mut self, from: usize, to: usize) {
        if let Some(team) = self.team_of(from).map(|t| t.name.clone()) {
            self.scoreboard.join_team(self.scoreboard_name(to), &team);
        }
    }

    /// `TeamArgument.getTeam`.
    fn team_arg(&mut self, c: &Context) -> Parsed<&mut Team> {
        let name = c.text("team");
        let team = self.scoreboard.teams.iter_mut().find(|t| t.name == name);
        team.ok_or_else(|| CommandError::failed(format!("team.notFound: {name}")))
    }
}

pub(super) fn register(t: &mut Tree) {
    let root = t.command("team", 2);
    let list = t.literal(root, "list");
    t.runs(list, |sim, _| Ok(sim.scoreboard.teams.len() as i32));
    let team = t.argument(list, "team", ArgType::Word);
    t.runs(team, |sim, c| Ok(members(sim, c)?.len() as i32));

    let add = t.literal(root, "add");
    let team = t.argument(add, "team", ArgType::Word);
    t.runs(team, add_team);
    let title = t.argument(team, "displayName", ArgType::Component);
    t.runs(title, add_team);

    let remove = t.literal(root, "remove");
    let team = t.argument(remove, "team", ArgType::Word);
    t.runs(team, |sim, c| {
        let name = sim.team_arg(c)?.name.clone();
        let board = &mut sim.scoreboard;
        board.teams.retain(|t| t.name != name);
        board.members.retain(|_, t| *t != name);
        Ok(board.teams.len() as i32)
    });

    let empty = t.literal(root, "empty");
    let team = t.argument(empty, "team", ArgType::Word);
    t.runs(team, |sim, c| {
        let members = members(sim, c)?;
        if members.is_empty() {
            return Err(CommandError::failed("commands.team.empty.unchanged"));
        }
        members.iter().for_each(|who| _ = sim.scoreboard.members.remove(who));
        Ok(members.len() as i32)
    });

    let join = t.literal(root, "join");
    let team = t.argument(join, "team", ArgType::Word);
    t.runs(team, |sim, c| {
        let name = sim.team_arg(c)?.name.clone();
        let me = source_entity(c)?;
        if let Some(i) = sim.index_of(me) {
            sim.scoreboard.join_team(sim.scoreboard_name(i), &name);
        }
        Ok(1)
    });
    let who = t.argument(team, "members", ArgType::Holders { many: true });
    t.runs(who, |sim, c| {
        let name = sim.team_arg(c)?.name.clone();
        let holders = sim.holders(c, "members")?;
        let count = holders.len() as i32;
        holders.into_iter().for_each(|who| sim.scoreboard.join_team(who, &name));
        Ok(count)
    });

    let leave = t.literal(root, "leave");
    let who = t.argument(leave, "members", ArgType::Holders { many: true });
    t.runs(who, |sim, c| {
        // Nobody leaving is a success all the same: `RESPONSE_LEAVE` has no error for it.
        let holders = sim.holders(c, "members")?;
        Ok(holders.iter().filter(|who| sim.scoreboard.members.remove(*who).is_some()).count() as i32)
    });

    let modify = t.literal(root, "modify");
    let team = t.argument(modify, "team", ArgType::Word);
    let title = t.literal(team, "displayName");
    let title = t.argument(title, "displayName", ArgType::Component);
    t.runs(title, |sim, c| {
        sim.team_arg(c)?;
        let title = sim.text_arg(c, "displayName")?;
        let team = sim.team_arg(c)?;
        change(plain(&team.title) == plain(&title), "name")?;
        team.title = title;
        Ok(0)
    });
    let colour = t.literal(team, "color");
    let reset = t.literal(colour, "reset");
    t.runs(reset, |sim, c| {
        let team = sim.team_arg(c)?;
        change(team.colour.is_none(), "color")?;
        team.colour = None;
        Ok(0)
    });
    let value = t.argument(colour, "value", ArgType::TeamColour);
    t.runs(value, |sim, c| {
        let team = sim.team_arg(c)?;
        change(team.colour.as_deref() == Some(c.text("value")), "color")?;
        team.colour = Some(c.text("value").to_string());
        Ok(0)
    });
    for (option, key) in [("friendlyFire", "friendlyfire"), ("seeFriendlyInvisibles", "seeFriendlyInvisibles")] {
        let node = t.literal(team, option);
        let allowed = t.argument(node, "allowed", ArgType::Bool);
        t.runs(allowed, move |sim, c| {
            let on = matches!(c.arg("allowed"), Some(Value::Bool(true)));
            let team = sim.team_arg(c)?;
            let now = if option == "friendlyFire" { &mut team.friendly_fire } else { &mut team.see_invisibles };
            if *now == on {
                let state = if on { "alreadyEnabled" } else { "alreadyDisabled" };
                return Err(CommandError::failed(format!("commands.team.option.{key}.{state}")));
            }
            *now = on;
            Ok(0)
        });
    }
    for (option, values) in [
        ("nametagVisibility", VISIBILITIES),
        ("deathMessageVisibility", VISIBILITIES),
        ("collisionRule", COLLISIONS),
    ] {
        let node = t.literal(team, option);
        for value in values {
            let node = t.literal(node, value);
            t.runs(node, move |sim, c| {
                let team = sim.team_arg(c)?;
                let now = match option {
                    "nametagVisibility" => &mut team.name_tags,
                    "deathMessageVisibility" => &mut team.death_messages,
                    _ => &mut team.collision,
                };
                change(*now == value, option)?;
                *now = value;
                Ok(0)
            });
        }
    }
    for name in ["prefix", "suffix"] {
        let node = t.literal(team, name);
        let text = t.argument(node, name, ArgType::Component);
        t.runs(text, move |sim, c| {
            sim.team_arg(c)?;
            sim.text_arg(c, name)?;
            Ok(1)
        });
    }
}

/// The error of an option that already is what it is to be.
fn change(unchanged: bool, option: &str) -> Parsed<()> {
    if unchanged { Err(CommandError::failed(format!("commands.team.option.{option}.unchanged"))) } else { Ok(()) }
}

/// `PlayerTeam.getPlayers` of the team named.
fn members(sim: &mut Sim, c: &Context) -> Parsed<Vec<String>> {
    let name = sim.team_arg(c)?.name.clone();
    Ok(sim.scoreboard.members.iter().filter(|(_, t)| **t == name).map(|(who, _)| who.clone()).collect())
}

/// `TeamCommand.createTeam`.
fn add_team(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let name = c.text("team").to_string();
    let title = match c.arg("displayName") {
        Some(_) => sim.text_arg(c, "displayName")?,
        None => Nbt::String(name.clone()),
    };
    if sim.scoreboard.team(&name).is_some() {
        return Err(CommandError::failed("commands.team.add.duplicate"));
    }
    sim.scoreboard.teams.push(Team {
        name,
        title,
        colour: None,
        friendly_fire: true,
        see_invisibles: true,
        name_tags: "always",
        death_messages: "always",
        collision: "always",
    });
    Ok(sim.scoreboard.teams.len() as i32)
}

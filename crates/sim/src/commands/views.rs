//! What only players see but commands count: `/posteffect`, `/spectate` and `/waypoint`, and `/recipe`.

use super::args::ArgType;
use super::entities::Tracker;
use super::reader::{CommandError, Parsed};
use super::scoreboard::COLOURS;
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::living::WaypointIcon;

/// `TeamColor.rgb`, in the order of [`COLOURS`].
const RGB: [i32; 16] = [
    0, 170, 43520, 43690, 11141120, 11141290, 16755200, 11184810, 5592405, 5592575, 5635925, 5636095, 16733525,
    16733695, 16777045, 16777215,
];

pub(super) fn register(t: &mut Tree) {
    post_effects(t);
    waypoints(t);
    recipes(t);
    let root = t.command("spectate", 2);
    t.runs(root, |sim, c| {
        let me = sim.source_player(c)?;
        spectate(sim, None, me)
    });
    let target = t.argument(root, "target", ArgType::Entities { single: true });
    t.runs(target, |sim, c| {
        let target = sim.entity_arg(c, "target")?;
        let me = sim.source_player(c)?;
        spectate(sim, Some(target), me)
    });
    let player = t.argument(target, "player", ArgType::Player);
    t.runs(player, |sim, c| {
        let target = sim.entity_arg(c, "target")?;
        let player = sim.player_arg(c, "player")?;
        spectate(sim, Some(target), player)
    });
}

/// `SpectateCommand.spectate`.
fn spectate(sim: &mut Sim, target: Option<u64>, player: u64) -> Parsed<i32> {
    if target == Some(player) {
        return Err(CommandError::failed("commands.spectate.self"));
    }
    if sim.with_entity(player, |sim, i| sim.is_spectator(i)) != Some(true) {
        return Err(CommandError::failed("commands.spectate.not_spectator"));
    }
    // A marker is the only type with a `clientTrackingRange` of 0.
    if target.and_then(|uid| sim.with_entity(uid, |sim, i| sim.entity_type_id(i))).as_deref() == Some("minecraft:marker") {
        return Err(CommandError::failed("commands.spectate.cannot_spectate"));
    }
    sim.with_entity(player, |sim, i| sim.set_camera(i, target));
    Ok(1)
}

/// `RecipeCommand`.
fn recipes(t: &mut Tree) {
    let root = t.command("recipe", 2);
    for (name, gives, none) in
        [("give", true, "commands.recipe.give.failed"), ("take", false, "commands.recipe.take.failed")]
    {
        let node = t.literal(root, name);
        let targets = t.argument(node, "targets", ArgType::Players);
        let run = move |sim: &mut Sim, c: &Context, all: bool| {
            let players = sim.players_arg(c, "targets")?;
            let recipes: Vec<String> = if all {
                sim.p.data.learnable.keys().cloned().collect()
            } else {
                let id = c.text("recipe");
                if !sim.p.data.learnable.contains_key(id) {
                    return Err(CommandError::failed(format!("recipe.notFound: {id}")));
                }
                vec![id.to_string()]
            };
            let change = |&uid| sim.with_entity(uid, |sim, _| sim.change_recipes(uid, &recipes, gives)).unwrap_or(0);
            let changed: u32 = players.iter().map(change).sum();
            // `CommandResponseTracker` fails when no player's book changed.
            if changed == 0 { Err(CommandError::failed(none)) } else { Ok(changed as i32) }
        };
        let one = t.argument(targets, "recipe", ArgType::Id);
        t.runs(one, move |sim, c| run(sim, c, false));
        let all = t.literal(targets, "*");
        t.runs(all, move |sim, c| run(sim, c, true));
    }
}

/// `PostEffectCommand`.
fn post_effects(t: &mut Tree) {
    let root = t.command("posteffect", 2);
    for (name, change, none) in [
        ("add", add_effect as fn(&mut Vec<String>, &str) -> bool, "commands.posteffect.add.failed"),
        ("remove", remove_effect, "commands.posteffect.remove.failed"),
        ("clear", clear_effects, "commands.posteffect.clear.failed"),
    ] {
        let node = t.literal(root, name);
        let mut node = t.argument(node, "targets", ArgType::Players);
        if name != "clear" {
            node = t.argument(node, "posteffect", ArgType::Id);
        }
        t.runs(node, move |sim, c| {
            let mut tracker = Tracker::default();
            for uid in sim.players_arg(c, "targets")? {
                let id = if name == "clear" { "" } else { c.text("posteffect") };
                let changed = sim.with_entity(uid, |sim, _| {
                    sim.player_by_id_mut(uid).is_some_and(|p| change(&mut p.post_effects, id))
                });
                tracker.track(changed == Some(true));
            }
            tracker.result(none)
        });
    }
    let list = t.literal(root, "list");
    let target = t.argument(list, "target", ArgType::Player);
    t.runs(target, |sim, c| {
        let uid = sim.player_arg(c, "target")?;
        Ok(sim.with_entity(uid, |sim, i| sim.player_state(i).map_or(0, |p| p.post_effects.len() as i32)).unwrap_or(0))
    });
}

fn add_effect(all: &mut Vec<String>, id: &str) -> bool {
    let new = !all.iter().any(|e| e == id);
    if new {
        all.push(id.to_string());
    }
    new
}

fn remove_effect(all: &mut Vec<String>, id: &str) -> bool {
    let at = all.iter().position(|e| e == id);
    at.map(|k| all.remove(k)).is_some()
}

fn clear_effects(all: &mut Vec<String>, _: &str) -> bool {
    !std::mem::take(all).is_empty()
}

/// `WaypointCommand`.
fn waypoints(t: &mut Tree) {
    let root = t.command("waypoint", 2);
    let list = t.literal(root, "list");
    t.runs(list, |sim, _| Ok((0..sim.entities.len()).filter(|&i| sim.transmits_waypoint(i)).count() as i32));
    let modify = t.literal(root, "modify");
    let which = t.argument(modify, "waypoint", ArgType::Entities { single: true });
    let colour = t.literal(which, "color");
    let named = t.argument(colour, "color", ArgType::TeamColour);
    changes_icon(t, named, |c, icon| {
        icon.colour = COLOURS.iter().position(|n| *n == c.text("color")).map(|k| RGB[k]);
    });
    let hex = t.literal(colour, "hex");
    let hex = t.argument(hex, "color", ArgType::HexColour);
    changes_icon(t, hex, |c, icon| icon.colour = Some(c.int("color")));
    let reset = t.literal(colour, "reset");
    changes_icon(t, reset, |_, icon| icon.colour = None);
    let style = t.literal(which, "style");
    let reset = t.literal(style, "reset");
    changes_icon(t, reset, |_, icon| icon.style = WaypointIcon::default().style);
    let set = t.literal(style, "set");
    let set = t.argument(set, "style", ArgType::Id);
    changes_icon(t, set, |c, icon| icon.style = c.text("style").to_string());
}

/// `mutateIcon`, whose commands all give 0.
fn changes_icon(t: &mut Tree, node: NodeId, change: fn(&Context, &mut WaypointIcon)) {
    t.runs(node, move |sim, c| {
        let uid = sim.entity_arg(c, "waypoint")?;
        let changed = sim.with_entity(uid, |sim, i| {
            // `WaypointArgument.getWaypoint`: only living entities transmit.
            if !sim.is_living(i) {
                return false;
            }
            change(c, &mut sim.living_mut(i).waypoint_icon);
            // `trackWaypoint` takes in even one that transmits nothing.
            sim.living_mut(i).waypoint_tracked = true;
            true
        });
        if changed == Some(true) { Ok(0) } else { Err(CommandError::failed("argument.waypoint.invalid")) }
    });
}

impl Sim {
    /// Whether `ServerWaypointManager.transmitters` has entity `i`. A crouching player's range is
    /// nothing (`ServerPlayer.updatePlayerAttributes`).
    fn transmits_waypoint(&self, i: usize) -> bool {
        if !self.entities[i].alive || !self.is_living(i) {
            return false;
        }
        let l = self.living(i);
        let hides = l.player.as_ref().is_some_and(|p| p.crouching);
        l.waypoint_tracked || !hides && l.attributes.value("minecraft:waypoint_transmit_range") > 0.0
    }
}

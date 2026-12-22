//! `/experience`, `/enchant`, `/attribute`, `/trigger` and `/spreadplayers`.

use super::args::{ArgType, Value};
use super::entities::Tracker;
use super::reader::{CommandError, Parsed};
use super::tree::{Context, Tree};
use super::world::flat;
use crate::enchant::{enchantments_component, enchantments_in, upgrade_enchantments};
use crate::living::tables::ATTRIBUTES;
use crate::living::{Modifier, Operation};
use crate::portal::Transition;
use crate::random::LegacyRandom;
use crate::{Sim, Slot};
use rdk_core::Pos;

pub(super) fn register(t: &mut Tree) {
    let experience = t.command("experience", 2);
    for (name, min) in [("add", i32::MIN), ("set", 0)] {
        let node = t.literal(experience, name);
        let target = t.argument(node, "target", ArgType::Players);
        let amount = t.argument(target, "amount", ArgType::Int { min, max: i32::MAX });
        let points = t.literal(amount, "points");
        let levels = t.literal(amount, "levels");
        for (node, levels) in [(amount, false), (points, false), (levels, true)] {
            t.runs(node, move |sim, c| change_experience(sim, c, name == "add", levels));
        }
    }
    let query = t.literal(experience, "query");
    let target = t.argument(query, "target", ArgType::Player);
    for name in ["points", "levels"] {
        let node = t.literal(target, name);
        t.runs(node, move |sim, c| {
            let uid = sim.player_arg(c, "target")?;
            let Some(x) = sim.with_entity(uid, |sim, _| sim.player_experience(uid)).flatten() else { return Ok(0) };
            Ok(if name == "levels" {
                x.level
            } else {
                (x.progress * x.needed_for_next_level() as f32).floor() as i32
            })
        });
    }
    let xp = t.command("xp", 2);
    t.continues(xp, experience);

    let enchant = t.command("enchant", 2);
    let targets = t.argument(enchant, "targets", ArgType::Entities { single: false });
    let is_enchantment = |sim: &Sim, id: &str| sim.p.data.enchantments.list.iter().any(|e| e.id == id);
    let kind = t.argument(targets, "enchantment", ArgType::Resource("enchantment", is_enchantment));
    t.runs(kind, |sim, c| enchant_items(sim, c, 1));
    let level = t.argument(kind, "level", ArgType::Int { min: 0, max: i32::MAX });
    t.runs(level, |sim, c| enchant_items(sim, c, c.int("level")));

    register_attribute(t);

    let trigger = t.command("trigger", 0);
    let objective = t.argument(trigger, "objective", ArgType::Word);
    t.runs(objective, |sim, c| pull_trigger(sim, c, |score| score.wrapping_add(1)));
    for name in ["add", "set"] {
        let node = t.literal(objective, name);
        let value = t.argument(node, "value", ArgType::Int { min: i32::MIN, max: i32::MAX });
        t.runs(value, move |sim, c| {
            let value = c.int("value");
            pull_trigger(sim, c, |score| if name == "add" { score.wrapping_add(value) } else { value })
        });
    }

    let spread = t.command("spreadplayers", 2);
    let centre = t.argument(spread, "center", ArgType::Vec2);
    let distance = t.argument(centre, "spreadDistance", ArgType::Float { min: 0.0, max: f32::MAX });
    let range = t.argument(distance, "maxRange", ArgType::Float { min: 1.0, max: f32::MAX });
    let under = t.literal(range, "under");
    let height = t.argument(under, "maxHeight", ArgType::Int { min: i32::MIN, max: i32::MAX });
    for (parent, limited) in [(range, false), (height, true)] {
        let teams = t.argument(parent, "respectTeams", ArgType::Bool);
        let targets = t.argument(teams, "targets", ArgType::Entities { single: false });
        t.runs(targets, move |sim, c| {
            let most = if limited { c.int("maxHeight") } else { sim.max_y() + 1 };
            spread_players(sim, c, most)
        });
    }
}

/// `ExperienceCommand.addExperience` and `setExperience`.
fn change_experience(sim: &mut Sim, c: &Context, add: bool, levels: bool) -> Parsed<i32> {
    let amount = c.int("amount");
    let mut tracker = Tracker::default();
    for uid in sim.players_arg(c, "target")? {
        let changed = sim.with_entity(uid, |sim, i| {
            let x = &mut sim.living_mut(i).player.as_mut()?.experience;
            let limit = x.needed_for_next_level();
            match (add, levels) {
                (true, true) => x.give_levels(amount),
                (true, false) => x.give_points(amount),
                (false, true) => x.level = amount,
                (false, false) if amount >= limit => return Some(false),
                // `ServerPlayer.setExperiencePoints`.
                (false, false) => {
                    let limit = limit as f32;
                    x.progress = (amount as f32 / limit).clamp(0.0, (limit - 1.0) / limit);
                }
            }
            Some(true)
        });
        if let Some(changed) = changed.flatten() {
            tracker.track(changed);
        }
    }
    tracker.result("commands.experience.set.points.invalid")
}

/// `EnchantCommand.enchant`.
fn enchant_items(sim: &mut Sim, c: &Context, level: i32) -> Parsed<i32> {
    let id = c.text("enchantment");
    let targets = sim.entities_arg(c, "targets")?;
    let most = sim.p.data.enchantments.list.iter().find(|e| e.id == id).map_or(0, |e| e.max_level);
    if level > most {
        return Err(CommandError::failed(format!("commands.enchant.failed.level: {level} {most}")));
    }
    let single = targets.len() == 1;
    let mut tracker = Tracker::default();
    for uid in targets {
        match sim.with_found(|s| s.index_of(uid), |sim, i| enchant_item(sim, i, id, level)) {
            Some(None) => tracker.track(true),
            Some(Some(refusal)) if single => {
                return Err(CommandError::failed(format!("commands.enchant.failed.{refusal}")));
            }
            _ => {}
        }
    }
    tracker.result("commands.enchant.failed")
}

/// The part of `enchant` for one entity: why it fails, if it does.
fn enchant_item(sim: &mut Sim, i: usize, id: &str, level: i32) -> Option<&'static str> {
    if !sim.is_living(i) {
        return Some("entity");
    }
    let Some(mut stack) = sim.living(i).item(Slot::MainHand).filter(|s| s.count > 0).cloned() else {
        return Some("itemless");
    };
    let table = &sim.p.data.enchantments;
    let have = enchantments_in(&stack, enchantments_component(&stack));
    // An enchantment is not compatible with itself, so no item gets a better one.
    if !sim.ench_supported_item(id, &stack.item) || !have.iter().all(|(other, _)| table.compatible(other, id)) {
        return Some("incompatible");
    }
    // `ItemEnchantments.Mutable.upgrade` does nothing with level 0.
    if level > 0 {
        upgrade_enchantments(&mut stack, &[(id.to_string(), level)]);
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(stack);
    }
    None
}

/// `AttributeCommand`.
fn register_attribute(t: &mut Tree) {
    let root = t.command("attribute", 2);
    let target = t.argument(root, "target", ArgType::Entities { single: true });
    let is_attribute = |_: &Sim, id: &str| ATTRIBUTES.iter().any(|a| a.id == id);
    let attribute = t.argument(target, "attribute", ArgType::Resource("attribute", is_attribute));

    let get = t.literal(attribute, "get");
    let base = t.literal(attribute, "base");
    let base_get = t.literal(base, "get");
    let modifier = t.literal(attribute, "modifier");
    let value = t.literal(modifier, "value");
    let value_get = t.literal(value, "get");
    let value_get = t.argument(value_get, "id", ArgType::Id);
    type Reading = fn(&Sim, &Context, usize) -> Parsed<f64>;
    let readings: [(_, Reading); 3] = [
        (get, |sim, c, i| Ok(sim.living(i).attributes.value(c.text("attribute")))),
        (base_get, |sim, c, i| Ok(sim.living(i).attributes.base(c.text("attribute")))),
        (value_get, |sim, c, i| {
            let found = sim.living(i).attributes.modifier(c.text("attribute"), c.text("id"));
            found.map(|m| m.amount).ok_or_else(|| no_modifier(c))
        }),
    ];
    for (node, read) in readings {
        t.runs(node, move |sim, c| {
            with_attribute(sim, c, |sim, i| read(sim, c, i).map(|v| v as i32))
        });
        let scale = t.argument(node, "scale", ArgType::Double);
        t.runs(scale, move |sim, c| {
            with_attribute(sim, c, |sim, i| read(sim, c, i).map(|v| (v * c.double("scale")) as i32))
        });
    }

    let set = t.literal(base, "set");
    let to = t.argument(set, "value", ArgType::Double);
    t.runs(to, |sim, c| {
        with_attribute(sim, c, |sim, i| {
            sim.living_mut(i).attributes.set_base(c.text("attribute"), c.double("value"));
            Ok(1)
        })
    });
    let reset = t.literal(base, "reset");
    t.runs(reset, |sim, c| {
        with_attribute(sim, c, |sim, i| {
            let id = c.text("attribute");
            let usual = sim.living(i).info.attributes.iter().find(|(a, _)| *a == id).map(|a| a.1);
            if let Some(usual) = usual {
                sim.living_mut(i).attributes.set_base(id, usual);
            }
            Ok(1)
        })
    });

    let add = t.literal(modifier, "add");
    let id = t.argument(add, "id", ArgType::Id);
    let amount = t.argument(id, "value", ArgType::Double);
    for (name, op) in [
        ("add_value", Operation::AddValue),
        ("add_multiplied_base", Operation::AddMultipliedBase),
        ("add_multiplied_total", Operation::AddMultipliedTotal),
    ] {
        let node = t.literal(amount, name);
        t.runs(node, move |sim, c| {
            with_attribute(sim, c, |sim, i| {
                let (attribute, id) = (c.text("attribute"), c.text("id"));
                let attributes = &mut sim.living_mut(i).attributes;
                if attributes.modifier(attribute, id).is_some() {
                    let why = format!("commands.attribute.failed.modifier_already_present: {id} {attribute}");
                    return Err(CommandError::failed(why));
                }
                attributes.add_modifier(attribute, Modifier { id: id.to_string(), amount: c.double("value"), op });
                Ok(1)
            })
        });
    }
    let remove = t.literal(modifier, "remove");
    let id = t.argument(remove, "id", ArgType::Id);
    t.runs(id, |sim, c| {
        with_attribute(sim, c, |sim, i| {
            let removed = sim.living_mut(i).attributes.remove_modifier(c.text("attribute"), c.text("id"));
            if removed { Ok(1) } else { Err(no_modifier(c)) }
        })
    });
}

fn no_modifier(c: &Context) -> CommandError {
    let (attribute, id) = (c.text("attribute"), c.text("id"));
    CommandError::failed(format!("commands.attribute.failed.no_modifier: {attribute} {id}"))
}

/// Runs `f` for the target, a living entity with the attribute (`getEntityWithAttribute`).
fn with_attribute(sim: &mut Sim, c: &Context, f: impl FnOnce(&mut Sim, usize) -> Parsed<i32>) -> Parsed<i32> {
    let uid = sim.entity_arg(c, "target")?;
    let id = c.text("attribute");
    let done = sim.with_entity(uid, |sim, i| {
        if !sim.is_living(i) {
            return Err(CommandError::failed("commands.attribute.failed.entity"));
        }
        if !sim.living(i).attributes.has(id) {
            return Err(CommandError::failed(format!("commands.attribute.failed.no_attribute: {id}")));
        }
        f(sim, i)
    });
    done.unwrap_or(Ok(0))
}

/// `TriggerCommand`: changes the score of the player that runs it, once for each time it is
/// enabled.
fn pull_trigger(sim: &mut Sim, c: &Context, change: impl Fn(i32) -> i32) -> Parsed<i32> {
    let me = sim.source_player(c)?;
    let objective = sim.objective_arg(c, "objective")?;
    if !sim.scoreboard.is_trigger(&objective) {
        return Err(CommandError::failed("commands.trigger.failed.invalid"));
    }
    let who = sim.with_entity(me, |sim, i| sim.scoreboard_name(i)).unwrap_or_default();
    let changed = sim.scoreboard.pull(&who, &objective, change);
    changed.ok_or_else(|| CommandError::failed("commands.trigger.failed.unprimed"))
}

/// `SpreadPlayersCommand.Position`.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    x: f64,
    z: f64,
}

/// The least and most of x and z.
#[derive(Clone, Copy)]
struct Area {
    min: Place,
    max: Place,
}

impl Place {
    fn random(random: &mut LegacyRandom, a: &Area) -> Place {
        // `Mth.nextDouble(random, min, max)` for each.
        let mut next = |min: f64, max: f64| if min >= max { min } else { random.next_double() * (max - min) + min };
        Place { x: next(a.min.x, a.max.x), z: next(a.min.z, a.max.z) }
    }

    fn distance(self, to: Place) -> f64 {
        let (dx, dz) = (self.x - to.x, self.z - to.z);
        (dx * dx + dz * dz).sqrt()
    }

    /// `getSpawnY`: on the highest block below the limit with two of air above it.
    fn spawn_y(self, sim: &Sim, most: i32) -> i32 {
        let air = |y: i32| sim.is_air(sim.get(Pos::new(self.x.floor() as i32, y, self.z.floor() as i32)));
        let mut y = most + 1;
        let mut second = air(y);
        y -= 1;
        let mut first = air(y);
        while y > sim.min_y() {
            y -= 1;
            let here = air(y);
            if !here && first && second {
                return y + 1;
            }
            (second, first) = (first, here);
        }
        most + 1
    }

    fn is_safe(self, sim: &Sim, most: i32) -> bool {
        let y = self.spawn_y(sim, most) - 1;
        let state = sim.get(Pos::new(self.x.floor() as i32, y, self.z.floor() as i32));
        let id = &sim.p.data.block_of(state).id;
        let liquid = ["minecraft:water", "minecraft:lava", "minecraft:bubble_column"].contains(&id.as_str());
        y < most && !liquid && sim.has_tag_of(state, "minecraft:entities_can_teleport_to")
    }
}

/// `spreadPositions`: moves the places apart until all are far enough and safe; the least distance
/// between two if it takes too long.
fn spread(sim: &Sim, random: &mut LegacyRandom, places: &mut [Place], a: &Area, apart: f64, most: i32) -> Result<(), f64> {
    let mut least = 0.0;
    for round in 1..=10000 {
        let mut again = false;
        least = f32::MAX as f64;
        for i in 0..places.len() {
            let mut near = 0;
            let mut to = Place { x: 0.0, z: 0.0 };
            let here = places[i];
            for (_, other) in places.iter().enumerate().filter(|(j, _)| *j != i) {
                let distance = here.distance(*other);
                least = distance.min(least);
                if distance < apart {
                    near += 1;
                    to = Place { x: to.x + (other.x - here.x), z: to.z + (other.z - here.z) };
                }
            }
            if near > 0 {
                to = Place { x: to.x / near as f64, z: to.z / near as f64 };
                let length = to.distance(Place { x: 0.0, z: 0.0 });
                places[i] = if length > 0.0 {
                    Place { x: here.x - to.x / length, z: here.z - to.z / length }
                } else {
                    Place::random(random, a)
                };
                again = true;
            }
            let p = places[i];
            let inside = Place { x: p.x.clamp(a.min.x, a.max.x), z: p.z.clamp(a.min.z, a.max.z) };
            again |= inside != p;
            places[i] = inside;
        }
        if !again {
            for p in places.iter_mut() {
                if !p.is_safe(sim, most) {
                    *p = Place::random(random, a);
                    again = true;
                }
            }
        }
        // The game counts the last round as a failure whatever came of it.
        if !again && round < 10000 {
            return Ok(());
        }
    }
    Err(if least == f32::MAX as f64 { 0.0 } else { least })
}

/// `SpreadPlayersCommand.spreadPlayers`.
fn spread_players(sim: &mut Sim, c: &Context, most: i32) -> Parsed<i32> {
    let [x, z] = flat(sim, c, "center").map(|v| v as f32 as f64);
    let (apart, range) = (c.double("spreadDistance"), c.double("maxRange"));
    let targets = sim.entities_arg(c, "targets")?;
    let lowest = sim.min_y();
    if most < lowest {
        return Err(CommandError::failed(format!("commands.spreadplayers.failed.invalid.height: {most} {lowest}")));
    }
    sim.chance(c.source.noted_at, "where `spreadplayers` puts entities is drawn by chance");
    // `createThreadLocalInstance` has a seed of its own each time.
    let mut random = LegacyRandom::new(sim.entity_seeds.next_long());

    // Entities of one team go to one place; those that are no players count as without a team.
    let by_team = matches!(c.arg("respectTeams"), Some(Value::Bool(true)));
    let mut groups: Vec<Option<String>> = Vec::new();
    let mut place_of = Vec::new();
    for (k, &uid) in targets.iter().enumerate() {
        if !by_team {
            place_of.push(k);
            continue;
        }
        let team = sim.with_found(
            |s| s.index_of(uid).filter(|&i| s.is_player(i)),
            |s, i| s.team_of(i).map(|t| t.name.clone()),
        );
        let team = team.flatten();
        let at = groups.iter().position(|g| *g == team).unwrap_or_else(|| {
            groups.push(team);
            groups.len() - 1
        });
        place_of.push(at);
    }
    let count = if by_team { groups.len() } else { targets.len() };
    // The bounds are sums of floats.
    let side = |at: f64, by: f64| (at as f32 + by as f32) as f64;
    let area = Area {
        min: Place { x: side(x, -range), z: side(z, -range) },
        max: Place { x: side(x, range), z: side(z, range) },
    };
    let mut places: Vec<Place> = (0..count).map(|_| Place::random(&mut random, &area)).collect();
    if let Err(least) = spread(sim, &mut random, &mut places, &area, apart, most) {
        let what = if by_team { "teams" } else { "entities" };
        let why = format!("commands.spreadplayers.failed.{what}: {count} {x} {z} {least:.2}");
        return Err(CommandError::failed(why));
    }
    for (uid, at) in targets.into_iter().zip(place_of) {
        let p = places[at];
        let pos = [p.x.floor() + 0.5, p.spawn_y(sim, most) as f64, p.z.floor() + 0.5];
        sim.with_found(|s| s.index_of(uid), |sim, i| {
            // `ServerPlayer.teleportTo`.
            if sim.is_player(i) && sim.is_sleeping(i) {
                sim.stop_sleep_in_bed(i, true);
            }
            let to = Transition {
                pos,
                y_rot: sim.entity_y_rot(i),
                x_rot: sim.entity_rot(i).1,
                keeps: [false; 3],
                keeps_y_rot: false,
                keeps_x_rot: false,
                keeps_delta: [false; 3],
                turns_delta: false,
                ticket: crate::portal::Ticket::None,
            };
            sim.teleport_to(i, c.source.dimension, &to, false);
        });
    }
    Ok(count as i32)
}

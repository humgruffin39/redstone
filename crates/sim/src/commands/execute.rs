//! `/execute`: `ExecuteCommand`.

use super::args::{ArgType, Coordinates, Value};
use super::blocks::loaded_pos;
use super::callback::Callback;
use super::data::{Accessor, NUMBERS, PROVIDERS, path_arg};
use super::functions::Special;
use super::living::{ENTITY_TYPE, create_entity};
use super::reader::{CommandError, Parsed};
use super::source::{Anchor, Source};
use super::tree::{Context, NodeId, Tree};
use crate::{Dimension, EntityKind, Sim};
use rdk_core::Pos;
use std::sync::Arc;

/// The entities that stand in some relation to one.
type Relation = fn(&Sim, usize) -> Vec<u64>;

pub(super) fn register(t: &mut Tree) {
    let execute = t.command("execute", 2);
    let run = t.literal(execute, "run");
    t.continues(run, 0);
    for expected in [true, false] {
        conditions(t, execute, expected);
    }

    for_each_entity(t, execute, execute, "as", |_, _, source, uid| Source { entity: Some(uid), ..source });
    for_each_entity(t, execute, execute, "at", |sim, i, source, _| {
        Source { dimension: sim.dimension(), pos: sim.entities[i].pos, rot: rotation_of(sim, i), ..source }
    });

    let positioned = t.literal(execute, "positioned");
    let pos = t.argument(positioned, "pos", ArgType::Vec3);
    t.redirects(pos, execute, |sim, c| {
        Ok(Source { pos: coordinates(c, "pos").position(sim, &c.source), anchor: Anchor::Feet, ..c.source.clone() })
    });
    for_each_entity(t, execute, positioned, "as", |sim, i, source, _| Source { pos: sim.entities[i].pos, ..source });
    let over = t.literal(positioned, "over");
    let over = t.argument(over, "heightmap", ArgType::Heightmap);
    t.redirects(over, execute, |sim, c| {
        let [x, _, z] = c.source.pos;
        let column = Pos::new(x.floor() as i32, 0, z.floor() as i32);
        if !sim.has_chunk_at(column) {
            return Err(CommandError::failed("argument.pos.unloaded"));
        }
        let y = match c.text("heightmap") {
            "world_surface" => sim.heightmap_world_surface(column.x, column.z),
            "ocean_floor" => sim.heightmap_ocean_floor(column.x, column.z),
            "motion_blocking" => sim.heightmap_motion_blocking(column.x, column.z),
            _ => sim.heightmap_pos(column, true).y,
        };
        Ok(Source { pos: [x, y as f64, z], ..c.source.clone() })
    });

    let rotated = t.literal(execute, "rotated");
    let rot = t.argument(rotated, "rot", ArgType::Rotation);
    t.redirects(rot, execute, |_, c| Ok(Source { rot: coordinates(c, "rot").rotation(&c.source), ..c.source.clone() }));
    for_each_entity(t, execute, rotated, "as", |sim, i, source, _| Source { rot: rotation_of(sim, i), ..source });

    let facing = t.literal(execute, "facing");
    let entity = t.literal(facing, "entity");
    let targets = t.argument(entity, "targets", ArgType::Entities { single: false });
    let anchor = t.argument(targets, "anchor", ArgType::Anchor);
    t.forks(anchor, execute, |sim, c| {
        let eyes = matches!(c.arg("anchor"), Some(Value::Anchor(Anchor::Eyes)));
        let found = sim.optional_entities(c, "targets")?;
        let at = found.into_iter().filter_map(|uid| sim.entity_in_levels(uid)).map(|e| {
            let up = if eyes { e.eye_height() as f64 } else { 0.0 };
            c.source.clone().facing(sim, [e.pos[0], e.pos[1] + up, e.pos[2]])
        });
        Ok(at.collect())
    });
    let pos = t.argument(facing, "pos", ArgType::Vec3);
    t.redirects(pos, execute, |sim, c| {
        let to = coordinates(c, "pos").position(sim, &c.source);
        Ok(c.source.clone().facing(sim, to))
    });

    let align = t.literal(execute, "align");
    let axes = t.argument(align, "axes", ArgType::Axes);
    t.redirects(axes, execute, |_, c| {
        let Some(Value::Axes(axes)) = c.arg("axes") else { return Ok(c.source.clone()) };
        let pos = std::array::from_fn(|k| if axes[k] { c.source.pos[k].floor() } else { c.source.pos[k] });
        Ok(Source { pos, ..c.source.clone() })
    });
    let anchored = t.literal(execute, "anchored");
    let anchor = t.argument(anchored, "anchor", ArgType::Anchor);
    t.redirects(anchor, execute, |_, c| match c.arg("anchor") {
        Some(Value::Anchor(anchor)) => Ok(Source { anchor: *anchor, ..c.source.clone() }),
        _ => Ok(c.source.clone()),
    });
    let dimension = t.literal(execute, "in");
    let dimension = t.argument(dimension, "dimension", ArgType::Id);
    t.redirects(dimension, execute, |sim, c| {
        Ok(c.source.clone().in_level(level_arg(sim, c, "dimension")?))
    });

    let on = t.literal(execute, "on");
    for (name, relation) in RELATIONS {
        let n = t.literal(on, name);
        t.forks(n, execute, move |sim, c| {
            let found = c.source.entity.and_then(|uid| sim.with_entity(uid, |sim, i| relation(sim, i)));
            let found = found.into_iter().flatten().filter(|&uid| sim.level_of(uid).is_some());
            Ok(found.map(|uid| Source { entity: Some(uid), ..c.source.clone() }).collect())
        });
    }

    let store = t.literal(execute, "store");
    for (name, result) in [("result", true), ("success", false)] {
        let kind = t.literal(store, name);
        let score = t.literal(kind, "score");
        let targets = t.argument(score, "targets", ArgType::Holders { many: true });
        let objective = t.argument(targets, "objective", ArgType::Word);
        t.redirects(objective, execute, move |sim, c| {
            let (names, objective) = (sim.holders(c, "targets")?, sim.objective_arg(c, "objective")?);
            let mut source = c.source.clone();
            source.callbacks.push(Callback::Score { names, objective, result });
            Ok(source)
        });
        super::bossbar::store_nodes(t, kind, execute, result);
        for (name, argument) in PROVIDERS {
            let target = t.literal(kind, name);
            let target = t.argument(target, "target", argument());
            let path = t.argument(target, "path", ArgType::NbtPath);
            for (name, number) in NUMBERS {
                let n = t.literal(path, name);
                let scale = t.argument(n, "scale", ArgType::Double);
                t.redirects(scale, execute, move |sim, c| {
                    let (accessor, path) = (Accessor::find(sim, c, "target")?, path_arg(c, "path")?.clone());
                    let mut source = c.source.clone();
                    source.callbacks.push(Callback::Data { accessor, path, number, scale: c.double("scale"), result });
                    Ok(source)
                });
            }
        }
    }
    let summon = t.literal(execute, "summon");
    let entity = t.argument(summon, "entity", ENTITY_TYPE);
    t.redirects(entity, execute, |sim, c| {
        let uid = create_entity(sim, c.text("entity"), c.source.pos, Default::default(), true)?;
        // An entity discarded as it was made is still the source, and is found nowhere.
        Ok(Source { entity: uid.or(Some(u64::MAX)), ..c.source.clone() })
    });
}

/// Whether `Level.getPlayerByUUID` finds `uid`.
fn is_player(sim: &Sim, uid: u64) -> bool {
    sim.index_of(uid).is_some_and(|i| sim.is_player(i))
}

/// `createRelationOperations`.
const RELATIONS: [(&str, Relation); 8] = [
    ("owner", |sim, i| {
        if !sim.is_mob(i) {
            return Vec::new();
        }
        // `EntityReference.getLivingEntity` looks in every level.
        let living = |uid: &u64| {
            sim.level_of(*uid).is_some() && sim.entity_in_levels(*uid).is_some_and(|e| matches!(e.kind, EntityKind::Living(_)))
        };
        sim.vex_owner_id(i).filter(living).or(sim.mob(i).owner.filter(living)).into_iter().collect()
    }),
    ("leasher", |sim, i| sim.leash_holder(i).into_iter().collect()),
    ("target", |sim, i| {
        // `Interaction.getTarget`: `getPlayerByUUID`.
        if let EntityKind::Interaction { interaction, .. } = sim.entities[i].kind {
            return interaction.map(|a| a.0).filter(|&u| is_player(sim, u)).into_iter().collect();
        }
        let target = if sim.is_mob(i) { sim.mob_target(i) } else { None };
        target.map(|j| sim.entities[j].uid).into_iter().collect()
    }),
    ("attacker", |sim, i| {
        // `Interaction.getLastAttacker`.
        if let EntityKind::Interaction { attack, .. } = sim.entities[i].kind {
            return attack.map(|a| a.0).filter(|&u| is_player(sim, u)).into_iter().collect();
        }
        if sim.is_living(i) { sim.living(i).last_hurt_by_mob.into_iter().collect() } else { Vec::new() }
    }),
    ("vehicle", |sim, i| sim.entities[i].vehicle.into_iter().collect()),
    ("controller", |sim, i| {
        let first = sim.entities[i].passengers.first().copied();
        let uid = match sim.controlling_player(i) {
            Some(j) => Some(sim.entities[j].uid),
            None if sim.is_mob(i) && sim.mob_has_controlling_passenger(i) => first,
            None => None,
        };
        uid.into_iter().collect()
    }),
    ("origin", |sim, i| {
        let e = &sim.entities[i];
        let owner = match &e.kind {
            EntityKind::AreaEffectCloud(cloud) => cloud.owner,
            EntityKind::EvokerFangs { owner, .. } => *owner,
            EntityKind::Living(_) => sim.vex_owner_id(i),
            _ => e.owner,
        };
        owner.into_iter().collect()
    }),
    ("passengers", |sim, i| sim.entities[i].passengers.clone()),
];

/// `Entity.getRotationVector`: the pitch, then the yaw.
fn rotation_of(sim: &Sim, i: usize) -> [f32; 2] {
    [sim.entity_rot(i).1, sim.entity_y_rot(i)]
}

fn coordinates(c: &Context, name: &str) -> Coordinates {
    match c.arg(name) {
        Some(Value::Coordinates(at)) => *at,
        _ => Coordinates::Local([0.0; 3]),
    }
}

/// `<name> <targets>`: one source for each entity.
fn for_each_entity(
    t: &mut Tree,
    execute: NodeId,
    parent: NodeId,
    name: &str,
    change: fn(&Sim, usize, Source, u64) -> Source,
) {
    let n = t.literal(parent, name);
    let targets = t.argument(n, "targets", ArgType::Entities { single: false });
    t.forks(targets, execute, move |sim, c| {
        let found = sim.optional_entities(c, "targets")?;
        let each = found.into_iter();
        Ok(each.filter_map(|uid| sim.with_entity(uid, |sim, i| change(sim, i, c.source.clone(), uid))).collect())
    });
}

/// `DimensionArgument.getDimension`.
fn dimension_arg(c: &Context, name: &str) -> Parsed<Dimension> {
    let name = c.text(name);
    name.parse().map_err(|_| CommandError::failed(format!("argument.dimension.invalid: {name}")))
}

/// The same for a level to work in, which the simulator has to hold.
pub(super) fn level_arg(sim: &Sim, c: &Context, name: &str) -> Parsed<Dimension> {
    let d = dimension_arg(c, name)?;
    let held = sim.all_levels().contains(&d);
    if held { Ok(d) } else { Err(CommandError::unsupported("the simulator holds one dimension")) }
}

/// `addConditionals` under `if` or `unless`.
fn conditions(t: &mut Tree, execute: NodeId, expected: bool) {
    let parent = t.literal(execute, if expected { "if" } else { "unless" });

    let block = t.literal(parent, "block");
    let pos = t.argument(block, "pos", ArgType::BlockPos);
    let what = t.argument(pos, "block", ArgType::BlockPredicate);
    condition(t, execute, what, expected, |sim, c| {
        let Some(Value::BlockPredicate(p)) = c.arg("block") else { return Ok(false) };
        Ok(p.test(sim, loaded_pos(sim, c, "pos")?))
    });

    let biome = t.literal(parent, "biome");
    let pos = t.argument(biome, "pos", ArgType::BlockPos);
    let what = t.argument(pos, "biome", ArgType::Biome);
    condition(t, execute, what, expected, |sim, c| {
        let pos = loaded_pos(sim, c, "pos")?;
        Ok(match c.text("biome").strip_prefix('#') {
            Some(tag) => sim.biome_is(pos, tag, "`execute if biome`"),
            None => sim.rules.biome_id == c.text("biome"),
        })
    });

    let loaded = t.literal(parent, "loaded");
    let pos = t.argument(loaded, "pos", ArgType::BlockPos);
    condition(t, execute, pos, expected, |sim, c| {
        Ok(sim.chunk_loaded(coordinates(c, "pos").block_pos(sim, &c.source)))
    });

    let dimension = t.literal(parent, "dimension");
    let which = t.argument(dimension, "dimension", ArgType::Id);
    condition(t, execute, which, expected, |_, c| Ok(dimension_arg(c, "dimension")? == c.source.dimension));

    let score = t.literal(parent, "score");
    let target = t.argument(score, "target", ArgType::Holders { many: false });
    let objective = t.argument(target, "targetObjective", ArgType::Word);
    let compare: [(&str, fn(i32, i32) -> bool); 5] = [
        ("=", |a, b| a == b),
        ("<", |a, b| a < b),
        ("<=", |a, b| a <= b),
        (">", |a, b| a > b),
        (">=", |a, b| a >= b),
    ];
    for (sign, holds) in compare {
        let n = t.literal(objective, sign);
        let source = t.argument(n, "source", ArgType::Holders { many: false });
        let other = t.argument(source, "sourceObjective", ArgType::Word);
        condition(t, execute, other, expected, move |sim, c| {
            let a = score_of(sim, c, "target", "targetObjective")?;
            let b = score_of(sim, c, "source", "sourceObjective")?;
            Ok(a.zip(b).is_some_and(|(a, b)| holds(a, b)))
        });
    }
    let matches = t.literal(objective, "matches");
    let range = t.argument(matches, "range", ArgType::IntRange);
    condition(t, execute, range, expected, |sim, c| {
        let score = score_of(sim, c, "target", "targetObjective")?;
        let Some(Value::IntRange(range)) = c.arg("range") else { return Ok(false) };
        Ok(score.is_some_and(|n| range.holds(n)))
    });

    let blocks = t.literal(parent, "blocks");
    let start = t.argument(blocks, "start", ArgType::BlockPos);
    let end = t.argument(start, "end", ArgType::BlockPos);
    let destination = t.argument(end, "destination", ArgType::BlockPos);
    for (name, skip_air) in [("all", false), ("masked", true)] {
        let n = t.literal(destination, name);
        t.forks(n, execute, move |sim, c| Ok(keep(c, expected == same_regions(sim, c, skip_air)?.is_some())));
        t.runs(n, move |sim, c| match (same_regions(sim, c, skip_air)?, expected) {
            (Some(count), true) => Ok(count),
            (None, false) => Ok(1),
            (None, true) => Err(CommandError::failed("commands.execute.conditional.fail")),
            (Some(n), false) => Err(CommandError::failed(format!("commands.execute.conditional.fail_count: {n}"))),
        });
    }

    let entity = t.literal(parent, "entity");
    let which = t.argument(entity, "entities", ArgType::Entities { single: false });
    counted(t, execute, which, expected, |sim, c| Ok(sim.optional_entities(c, "entities")?.len() as i32));

    let data = t.literal(parent, "data");
    for (name, argument) in PROVIDERS {
        let source = t.literal(data, name);
        let source = t.argument(source, "source", argument());
        let path = t.argument(source, "path", ArgType::NbtPath);
        counted(t, execute, path, expected, |sim, c| {
            let data = Accessor::find(sim, c, "source")?.read(sim);
            Ok(path_arg(c, "path")?.count(&data))
        });
    }

    super::inventory::conditions(t, execute, parent, expected);

    let function = t.literal(parent, "function");
    let name = t.argument(function, "name", ArgType::Function);
    t.forks(name, execute, |_, c| Ok(vec![c.source.clone()]));
    t.special(name, Special::IfFunction(expected));

    let predicate = t.literal(parent, "predicate");
    let which = t.argument(predicate, "predicate", ArgType::Predicate);
    condition(t, execute, which, expected, |sim, c| {
        let Some(test) = super::items::element(c, "predicate") else { return Ok(false) };
        let this = sim.source_entity_here(c);
        Ok(sim.predicate_holds(&test, this, c.source.pos, c.source.noted_at))
    });

    t.unsupported(parent, "stopwatch");
}

fn score_of(sim: &mut Sim, c: &Context, holder: &str, objective: &str) -> Parsed<Option<i32>> {
    let (who, what) = (sim.named_holders(c, holder)?, sim.objective_arg(c, objective)?);
    Ok(sim.scoreboard.score(&who[0], &what))
}

/// `expect`: the source goes on or nothing does.
fn keep(c: &Context, on: bool) -> Vec<Source> {
    if on { vec![c.source.clone()] } else { Vec::new() }
}

/// `addConditional`.
fn condition(
    t: &mut Tree,
    execute: NodeId,
    node: NodeId,
    expected: bool,
    test: impl Fn(&mut Sim, &Context) -> Parsed<bool> + Send + Sync + 'static,
) {
    let test = Arc::new(test);
    let same = test.clone();
    t.forks(node, execute, move |sim, c| Ok(keep(c, test(sim, c)? == expected)));
    t.runs(node, move |sim, c| {
        if same(sim, c)? == expected { Ok(1) } else { Err(CommandError::failed("commands.execute.conditional.fail")) }
    });
}

/// A condition on a count, with `createNumericConditionalHandler`.
pub(super) fn counted(
    t: &mut Tree,
    execute: NodeId,
    node: NodeId,
    expected: bool,
    count: impl Fn(&mut Sim, &Context) -> Parsed<i32> + Send + Sync + 'static,
) {
    let count = Arc::new(count);
    let same = count.clone();
    t.forks(node, execute, move |sim, c| Ok(keep(c, (count(sim, c)? > 0) == expected)));
    t.runs(node, move |sim, c| match (same(sim, c)?, expected) {
        (0, true) => Err(CommandError::failed("commands.execute.conditional.fail")),
        (0, false) => Ok(1),
        (n, true) => Ok(n),
        (n, false) => Err(CommandError::failed(format!("commands.execute.conditional.fail_count: {n}"))),
    });
}

/// `checkRegions`: how many blocks were compared, if the regions are alike.
fn same_regions(sim: &Sim, c: &Context, skip_air: bool) -> Parsed<Option<i32>> {
    let (a, b, to) = (loaded_pos(sim, c, "start")?, loaded_pos(sim, c, "end")?, loaded_pos(sim, c, "destination")?);
    let min = Pos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
    let max = Pos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
    let span = |lo: i32, hi: i32| (hi - lo) as i64 + 1;
    let area = span(min.x, max.x) * span(min.y, max.y) * span(min.z, max.z);
    if area > 32768 {
        return Err(CommandError::failed(format!("commands.execute.blocks.toobig: 32768 {area}")));
    }
    let mut count = 0;
    for z in min.z..=max.z {
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let from = Pos::new(x, y, z);
                let there = Pos::new(to.x + x - min.x, to.y + y - min.y, to.z + z - min.z);
                let s = sim.get(from);
                // `is(Blocks.AIR)`: cave air and void air are compared.
                if skip_air && s == sim.air() {
                    continue;
                }
                if s != sim.get(there) {
                    return Ok(None);
                }
                // The data holds the components too, without the position.
                if let Some(be) = sim.bes.get(from) {
                    let mine = sim.saved_block_entity_data(be, s);
                    if sim.bes.get(there).map(|be| sim.saved_block_entity_data(be, s)) != Some(mine) {
                        return Ok(None);
                    }
                }
                count += 1;
            }
        }
    }
    Ok(Some(count))
}

//! `/clone`: `CloneCommands`.

use super::args::{ArgType, Value};
use super::blocks::{PLACE, STRICT, change_limit, loaded_pos};
use super::execute::level_arg;
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::level::flag;
use rdk_core::Pos;
use rdk_core::data::{StateId, flags};
use rdk_core::nbt::Nbt;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Force,
    Move,
    Normal,
}

#[derive(Clone, Copy, PartialEq)]
enum Keeps {
    All,
    NotAir,
    Filter,
}

/// `CloneBlockInfo`: a block to place, what its block entity saves, and what stood there.
struct Cloned {
    pos: Pos,
    state: StateId,
    data: Option<Nbt>,
    previous: StateId,
}

pub(super) fn register(t: &mut Tree) {
    let clone = t.command("clone", 2);
    regions(t, clone);
    let from = t.literal(clone, "from");
    let source = t.argument(from, "sourceDimension", ArgType::Id);
    regions(t, source);
}

/// `beginEndDestinationAndModeSuffix`.
fn regions(t: &mut Tree, parent: NodeId) {
    let begin = t.argument(parent, "begin", ArgType::BlockPos);
    let end = t.argument(begin, "end", ArgType::BlockPos);
    let to = t.literal(end, "to");
    let target = t.argument(to, "targetDimension", ArgType::Id);
    for parent in [end, target] {
        let destination = t.argument(parent, "destination", ArgType::BlockPos);
        modes(t, destination, false);
        let strict = t.literal(destination, "strict");
        modes(t, strict, true);
    }
}

/// `modeSuffix`.
fn modes(t: &mut Tree, node: NodeId, strict: bool) {
    t.runs(node, move |sim, c| clone(sim, c, Keeps::All, Mode::Normal, strict));
    let replace = t.literal(node, "replace");
    let masked = t.literal(node, "masked");
    let filtered = t.literal(node, "filtered");
    let filter = t.argument(filtered, "filter", ArgType::BlockPredicate);
    for (node, keeps) in [(replace, Keeps::All), (masked, Keeps::NotAir), (filter, Keeps::Filter)] {
        t.runs(node, move |sim, c| clone(sim, c, keeps, Mode::Normal, strict));
        for (name, mode) in [("force", Mode::Force), ("move", Mode::Move), ("normal", Mode::Normal)] {
            let n = t.literal(node, name);
            t.runs(n, move |sim, c| clone(sim, c, keeps, mode, strict));
        }
    }
}

/// `CloneCommands.clone`.
fn clone(sim: &mut Sim, c: &Context, keeps: Keeps, mode: Mode, strict: bool) -> Parsed<i32> {
    let level = |sim: &Sim, name: &str| if c.arg(name).is_some() { level_arg(sim, c, name) } else { Ok(c.source.dimension) };
    let (there, here) = (level(sim, "sourceDimension")?, level(sim, "targetDimension")?);
    let limit = change_limit(sim);
    let corner = |sim: &mut Sim, d, name: &str| sim.in_level(d, |sim| loaded_pos(sim, c, name)).expect("a level that is held");
    let (a, b, to) = (corner(sim, there, "begin")?, corner(sim, there, "end")?, corner(sim, here, "destination")?);
    let min = Pos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
    let max = Pos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
    let meets = |to: i32, lo: i32, hi: i32| to <= hi && to + (hi - lo) >= lo;
    if mode == Mode::Normal && there == here && meets(to.x, min.x, max.x) && meets(to.y, min.y, max.y) && meets(to.z, min.z, max.z) {
        return Err(CommandError::failed("commands.clone.overlap"));
    }
    let area = [max.x - min.x, max.y - min.y, max.z - min.z].iter().map(|&n| n as i64 + 1).product::<i64>();
    if area > limit {
        return Err(CommandError::failed(format!("commands.clone.toobig: {limit} {area}")));
    }
    let offset = to - min;
    let (mut solid, mut with_data, mut other) = (Vec::new(), Vec::new(), Vec::new());
    let mut cleared = std::collections::VecDeque::new();
    sim.enter_level(there);
    for z in min.z..=max.z {
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let from = Pos::new(x, y, z);
                let state = sim.get(from);
                let kept = match (keeps, c.arg("filter")) {
                    (Keeps::NotAir, _) => !sim.is_air(state),
                    (Keeps::Filter, Some(Value::BlockPredicate(p))) => p.test(sim, from),
                    _ => true,
                };
                if !kept {
                    continue;
                }
                let pos = from + offset;
                let data = sim.bes.get(from).map(|be| Nbt::Compound(sim.saved_block_entity_data(be, state)));
                let info = Cloned { pos, state, data, previous: sim.air() };
                let whole = sim.p.has_flag(state, flags::SOLID_RENDER) || sim.p.has_flag(state, flags::FULL_COLLISION);
                if info.data.is_some() {
                    with_data.push(info);
                    cleared.push_back(from);
                } else if whole {
                    solid.push(info);
                    cleared.push_back(from);
                } else {
                    other.push(info);
                    cleared.push_front(from);
                }
            }
        }
    }

    let quiet = flag::KNOWN_SHAPE | flag::SUPPRESS_DROPS | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::SKIP_ON_PLACE;
    let flags = if strict { STRICT } else { PLACE & !flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS };
    let barrier = sim.default_by_id("minecraft:barrier").unwrap_or(sim.air());
    // What stands at the destination now, before anything is cleared.
    for b in solid.iter_mut().chain(&mut with_data).chain(&mut other) {
        b.previous = sim.in_level(here, |sim| sim.get(b.pos)).unwrap_or(b.state);
    }
    if mode == Mode::Move {
        for &pos in &cleared {
            sim.set_block(pos, barrier, flags | quiet);
        }
        let air = sim.air();
        for &pos in &cleared {
            sim.set_block(pos, air, if strict { flags } else { flag::NEIGHBORS | flag::CLIENTS });
        }
    }
    let data = solid.len()..solid.len() + with_data.len();
    let blocks: Vec<Cloned> = solid.into_iter().chain(with_data).chain(other).collect();
    let ticks = sim.ticks.in_area(min, max);
    sim.enter_level(here);
    for b in blocks.iter().rev() {
        sim.set_block(b.pos, barrier, flags | quiet);
    }
    let mut count = 0;
    for b in &blocks {
        count += sim.set_block(b.pos, b.state, flags) as i32;
    }
    for b in &blocks[data] {
        if let Some(Nbt::Compound(tag)) = &b.data
            && sim.bes.get(b.pos).is_some()
        {
            // `loadCustomOnly`: a command block that is always active starts.
            sim.load_block_entity_placed(b.pos, tag.clone());
            sim.block_entity_changed(b.pos);
        }
        sim.set_block(b.pos, b.state, flags);
    }
    if !strict {
        for b in blocks.iter().rev() {
            sim.update_neighbours_on_block_set(b.pos, b.previous);
        }
    }
    let ticks = if there == here { sim.ticks.in_area(min, max) } else { ticks };
    sim.ticks.copy_from(ticks, offset);
    sim.enter_level(c.source.dimension);
    if count == 0 { Err(CommandError::failed("commands.clone.failed")) } else { Ok(count) }
}

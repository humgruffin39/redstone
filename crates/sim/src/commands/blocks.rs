//! `/setblock` and `/fill`.

use super::args::{ArgType, BlockInput, BlockPredicate, Value};
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::level::{UPDATE_LIMIT, flag};
use rdk_core::Pos;
use rdk_core::data::StateId;

/// `2 | 256`, and `2 | 816` for `strict`.
pub(super) const PLACE: u32 = flag::CLIENTS | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS;
pub(super) const STRICT: u32 =
    PLACE | flag::KNOWN_SHAPE | flag::SUPPRESS_DROPS | flag::SKIP_ON_PLACE;

/// What a literal of the same shape as others runs.
type Run = fn(&mut Sim, &Context) -> Parsed<i32>;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Replace,
    Outline,
    Hollow,
    Destroy,
}

/// Which blocks may be replaced.
enum Filter<'a> {
    All,
    Empty,
    Matching(&'a BlockPredicate),
}

impl Filter<'_> {
    fn test(&self, sim: &Sim, pos: Pos) -> bool {
        match self {
            Filter::All => true,
            Filter::Empty => sim.is_air(sim.get(pos)),
            Filter::Matching(p) => p.test(sim, pos),
        }
    }
}

pub(super) fn register(t: &mut Tree) {
    let set = t.command("setblock", 2);
    let pos = t.argument(set, "pos", ArgType::BlockPos);
    let block = t.argument(pos, "block", ArgType::Block);
    let modes: [(&str, Run); 4] = [
        ("destroy", |s, c| set_block(s, c, Mode::Destroy, Filter::All, false)),
        ("keep", |s, c| set_block(s, c, Mode::Replace, Filter::Empty, false)),
        ("replace", |s, c| set_block(s, c, Mode::Replace, Filter::All, false)),
        ("strict", |s, c| set_block(s, c, Mode::Replace, Filter::All, true)),
    ];
    t.runs(block, |s, c| set_block(s, c, Mode::Replace, Filter::All, false));
    for (name, run) in modes {
        let n = t.literal(block, name);
        t.runs(n, run);
    }

    let fill = t.command("fill", 2);
    let from = t.argument(fill, "from", ArgType::BlockPos);
    let to = t.argument(from, "to", ArgType::BlockPos);
    let block = t.argument(to, "block", ArgType::Block);
    fill_modes(t, block);
    let replace = t.literal(block, "replace");
    t.runs(replace, |s, c| fill_blocks(s, c, Mode::Replace, false));
    let filter = t.argument(replace, "filter", ArgType::BlockPredicate);
    fill_modes(t, filter);
    let keep = t.literal(block, "keep");
    t.runs(keep, |s, c| fill_filtered(s, c, Mode::Replace, Filter::Empty, false));
}

/// `FillCommand.wrapWithMode`.
fn fill_modes(t: &mut Tree, node: NodeId) {
    let modes: [(&str, Run); 4] = [
        ("outline", |s, c| fill_blocks(s, c, Mode::Outline, false)),
        ("hollow", |s, c| fill_blocks(s, c, Mode::Hollow, false)),
        ("destroy", |s, c| fill_blocks(s, c, Mode::Destroy, false)),
        ("strict", |s, c| fill_blocks(s, c, Mode::Replace, true)),
    ];
    t.runs(node, |s, c| fill_blocks(s, c, Mode::Replace, false));
    for (name, run) in modes {
        let n = t.literal(node, name);
        t.runs(n, run);
    }
}

/// `BlockPosArgument.getLoadedBlockPos`.
pub(super) fn loaded_pos(sim: &Sim, c: &Context, name: &str) -> Parsed<Pos> {
    let Some(Value::Coordinates(at)) = c.arg(name) else { return Err(CommandError::unsupported(name)) };
    let pos = at.block_pos(sim, &c.source);
    if !sim.has_chunk_at(pos) {
        return Err(CommandError::failed("argument.pos.unloaded"));
    }
    if sim.in_bounds(pos) { Ok(pos) } else { Err(CommandError::failed("argument.pos.outofworld")) }
}

fn block<'a>(c: &'a Context) -> Parsed<&'a BlockInput> {
    match c.arg("block") {
        Some(Value::Block(b)) => Ok(b),
        _ => Err(CommandError::unsupported("block")),
    }
}

impl Sim {
    /// `BlockInput.place`.
    fn place_block_input(&mut self, input: &BlockInput, pos: Pos, flags: u32) -> bool {
        let mut state = input.state;
        if flags & flag::KNOWN_SHAPE == 0 {
            state = self.update_from_neighbour_shapes(state, pos);
        }
        if self.is_air(state) {
            state = input.state;
        }
        // `overwriteWithDefinedProperties`: what was written wins over the neighbours.
        if state != input.state {
            for k in &input.set {
                if let Some(v) = self.p.data.get(input.state, k).map(str::to_string) {
                    state = self.p.data.with(state, k, &v);
                }
            }
        }
        let mut affected = self.set_block(pos, state, flags);
        if let Some(tag) = &input.nbt {
            let s = self.get(pos);
            let saved = |sim: &Sim| sim.bes.get(pos).map(|be| sim.saved_block_entity_data(be, s));
            if let Some(before) = saved(self) {
                if let rdk_core::nbt::Nbt::Compound(tag) = tag {
                    self.load_block_entity_placed(pos, tag.clone());
                }
                if saved(self).is_some_and(|after| after != before) {
                    affected = true;
                    self.block_entity_changed(pos);
                }
            }
        }
        affected
    }

    /// `ServerLevel.updateNeighboursOnBlockSet`.
    pub(super) fn update_neighbours_on_block_set(&mut self, pos: Pos, old: StateId) {
        let s = self.get(pos);
        let block = self.block(s);
        if self.block(old) != block {
            self.affect_neighbors_after_removal(old, pos, false);
        }
        self.update_neighbors_at(pos, block);
        if self.p.has_flag(s, rdk_core::data::flags::ANALOG) {
            self.update_neighbour_for_output_signal(pos, block);
        }
    }
}

/// `GameRules.MAX_BLOCK_MODIFICATIONS`.
pub(super) fn change_limit(sim: &Sim) -> i64 {
    let rule = sim.game_rule("max_block_modifications");
    rule.and_then(|v| v.parse().ok()).unwrap_or(32768)
}

/// `SetBlockCommand.setBlock`.
fn set_block(sim: &mut Sim, c: &Context, mode: Mode, filter: Filter, strict: bool) -> Parsed<i32> {
    let (pos, block) = (loaded_pos(sim, c, "pos")?, block(c)?);
    if !filter.test(sim, pos) {
        return Err(CommandError::failed("commands.setblock.failed"));
    }
    let mut place = true;
    if mode == Mode::Destroy {
        sim.destroy_block(pos, true, UPDATE_LIMIT);
        place = !sim.is_air(block.state) || !sim.is_air(sim.get(pos));
    }
    let old = sim.get(pos);
    if place && !sim.place_block_input(block, pos, if strict { STRICT } else { PLACE }) {
        return Err(CommandError::failed("commands.setblock.failed"));
    }
    if !strict {
        sim.update_neighbours_on_block_set(pos, old);
    }
    Ok(1)
}

/// A fill that keeps to the `filter` argument, if there is one.
fn fill_blocks(sim: &mut Sim, c: &Context, mode: Mode, strict: bool) -> Parsed<i32> {
    let filter = match c.arg("filter") {
        Some(Value::BlockPredicate(p)) => Filter::Matching(p),
        _ => Filter::All,
    };
    fill_filtered(sim, c, mode, filter, strict)
}

/// `FillCommand.fillBlocks`.
fn fill_filtered(sim: &mut Sim, c: &Context, mode: Mode, filter: Filter, strict: bool) -> Parsed<i32> {
    let (a, b, block) = (loaded_pos(sim, c, "from")?, loaded_pos(sim, c, "to")?, block(c)?);
    let min = Pos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
    let max = Pos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
    let span = |lo: i32, hi: i32| (hi - lo) as i64 + 1;
    let area = span(min.x, max.x) * span(min.y, max.y) * span(min.z, max.z);
    let limit = change_limit(sim);
    if area > limit {
        return Err(CommandError::failed(format!("commands.fill.toobig: {limit} {area}")));
    }
    let air = BlockInput { state: sim.air(), set: Vec::new(), nbt: None };
    let (mut count, mut placed) = (0, Vec::new());
    // `BlockPos.betweenClosed`: x runs fastest, then y, then z.
    for z in min.z..=max.z {
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let pos = Pos::new(x, y, z);
                if !filter.test(sim, pos) {
                    continue;
                }
                let old = sim.get(pos);
                let destroyed = mode == Mode::Destroy && sim.destroy_block(pos, true, UPDATE_LIMIT);
                let inside =
                    x != min.x && x != max.x && y != min.y && y != max.y && z != min.z && z != max.z;
                let input = match mode {
                    Mode::Outline if inside => continue,
                    Mode::Hollow if inside => &air,
                    _ => block,
                };
                if sim.place_block_input(input, pos, if strict { STRICT } else { PLACE }) {
                    if !strict {
                        placed.push((pos, old));
                    }
                    count += 1;
                } else if destroyed {
                    count += 1;
                }
            }
        }
    }
    for (pos, old) in placed {
        sim.update_neighbours_on_block_set(pos, old);
    }
    if count == 0 { Err(CommandError::failed("commands.fill.failed")) } else { Ok(count) }
}

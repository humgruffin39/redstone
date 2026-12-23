//! Dear blocks that a cheap one can stand in for, and hidden ones of many kinds.

use super::Unit;
use crate::lint::{Machine, runs::Runs};
use rdk_core::data::{GameData, StateId, Support, flags};
use rdk_core::{BlockState, Dir, Pos};
use rdk_sim::blocks::Kind;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Blocks of nine ingots or gems, which builders take for want of another full block.
const DEAR: &[&str] = &[
    "iron_block",
    "gold_block",
    "diamond_block",
    "emerald_block",
    "netherite_block",
    "lapis_block",
    "raw_iron_block",
    "raw_gold_block",
    "raw_copper_block",
];

/// Full blocks that are easy to come by. What is used by its colour, such as concrete and wool, is
/// not among them.
const CHEAP: &[&str] = &[
    "stone",
    "smooth_stone",
    "cobblestone",
    "stone_bricks",
    "andesite",
    "polished_andesite",
    "diorite",
    "polished_diorite",
    "granite",
    "polished_granite",
    "cobbled_deepslate",
    "deepslate_bricks",
    "polished_deepslate",
    "tuff",
    "polished_tuff",
];

/// What needs a block to stand on, to give power to or to take it from.
const PARTS: &[Kind] = &[
    Kind::Wire,
    Kind::Repeater,
    Kind::Comparator,
    Kind::RedstoneTorch,
    Kind::RedstoneWallTorch,
    Kind::Lever,
    Kind::Button,
    Kind::PressurePlate,
    Kind::Observer,
    Kind::Piston,
    Kind::PoweredRail,
    Kind::DetectorRail,
    Kind::Rail,
];

/// Tags that change what the game does with a block that stands there.
const TELLING: &[&str] = &[
    "beacon_base_blocks",
    "dampens_vibrations",
    "occludes_vibration_signals",
    "dragon_immune",
    "wither_immune",
    "nether_portal_frame",
    "infiniburn_overworld",
    "infiniburn_nether",
    "infiniburn_end",
    "soul_fire_base_blocks",
    "climbable",
];

/// What in a design makes a difference between blocks that are otherwise alike.
struct Asks {
    beacon: bool,
    golem: bool,
    blast: bool,
}

/// Whether the game does the same with both blocks, wherever they stand in such a design.
fn alike(data: &GameData, a: StateId, b: StateId, asks: &Asks) -> bool {
    let (s, t, x, y) = (data.state(a), data.state(b), data.block_of(a), data.block_of(b));
    let sturdy = |s: &rdk_core::data::StateInfo| {
        Dir::ALL.map(|d| [Support::Full, Support::Center, Support::Rigid].map(|k| s.sturdy(d, k)))
    };
    let telling = |b: &rdk_core::data::BlockInfo| -> Vec<bool> {
        TELLING
            .iter()
            .filter(|t| asks.beacon || **t != "beacon_base_blocks")
            .map(|t| b.has_tag(&format!("minecraft:{t}")))
            .collect()
    };
    x.overrides.is_empty()
        && y.overrides.is_empty()
        && x.props.is_empty()
        && y.props.is_empty()
        && s.flags == t.flags
        && s.push == t.push
        && s.light == t.light
        && (s.cover, s.dampening, s.skylight) == (t.cover, t.dampening, t.skylight)
        && (s.weak, s.strong, s.analog, s.occlusion) == (t.weak, t.strong, t.analog, t.occlusion)
        && data.boxes(a) == data.boxes(b)
        && sturdy(s) == sturdy(t)
        && (x.ignite, x.burn, x.motion, x.ticker) == (y.ignite, y.burn, y.motion, y.ticker)
        && (!asks.blast || x.resistance == y.resistance)
        && !(asks.golem && x.id == "minecraft:iron_block")
        && telling(x) == telling(y)
}

/// The places somebody outside or in a room of the design looks at.
fn seen(m: &Machine, runs: &Runs) -> BTreeSet<Pos> {
    let around = m.design.area.grow(1);
    let (sim, o) = (runs.rest.simulator().expect("a simulated world"), runs.rest.origin());
    let has = |p: Pos, flag: u32| m.data.state(sim.get(p + o)).has(flag);
    let clear = |p: Pos| !has(p, flags::SOLID_RENDER);
    let stand = |p: Pos| {
        has(p, flags::EMPTY_COLLISION)
            && has(p.above(), flags::EMPTY_COLLISION)
            && !has(p.below(), flags::EMPTY_COLLISION)
    };
    let mut known = vec![false; around.volume()];
    let mut open: VecDeque<Pos> = VecDeque::from([around.min]);
    // A place to stand with another beside it is taken for a room.
    open.extend(m.design.area.iter().filter(|p| stand(*p) && Dir::HORIZONTAL.iter().any(|d| stand(p.offset(*d)))));
    open.iter().for_each(|p| known[around.index(*p)] = true);
    while let Some(p) = open.pop_front() {
        for q in Dir::ALL.map(|d| p.offset(d)).into_iter().filter(|q| around.contains(*q)) {
            if !known[around.index(q)] && clear(q) {
                known[around.index(q)] = true;
                open.push_back(q);
            }
        }
    }
    let shows = |p: &Pos| Dir::ALL.iter().any(|d| known[around.index(p.offset(*d))]);
    m.design.solid().map(|(p, _)| p).filter(shows).collect()
}

/// Whether something in the design may blow up. Which blocks that breaks and what they drop hangs on
/// chance and on what each block is.
fn explodes(m: &Machine) -> bool {
    let explosive = |n: &str| {
        ["tnt", "end_crystal", "respawn_anchor", "creeper", "fireball", "fire_charge"].iter().any(|e| n.contains(e))
    };
    let holds = m.design.block_entities.values().any(|t| explosive(&format!("{t:?}")));
    holds
        || m.design.palette.iter().any(|s| explosive(s.short_name()))
        || m.design.entities.iter().any(|e| explosive(&e.id))
}

pub fn find(m: &Machine, runs: &Runs) -> Vec<Unit> {
    if explodes(m) {
        return Vec::new();
    }
    let sim = runs.rest.simulator().expect("a simulated world");
    let o = runs.rest.origin();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut at: BTreeMap<&str, Vec<Pos>> = BTreeMap::new();
    for (p, s) in m.design.solid() {
        if DEAR.contains(&s.short_name()) || CHEAP.contains(&s.short_name()) {
            *count.entry(s.short_name()).or_default() += 1;
            at.entry(s.short_name()).or_default().push(p);
        }
    }
    let names = || m.design.palette.iter().map(BlockState::short_name);
    let asks = Asks {
        beacon: names().any(|n| n == "beacon"),
        golem: names().any(|n| n.ends_with("pumpkin") || n == "jack_o_lantern"),
        blast: names().any(|n| n == "dispenser") || !m.design.entities.is_empty(),
    };
    let common = CHEAP.iter().copied().max_by_key(|n| (count.get(n).copied().unwrap_or(0), *n == "smooth_stone"));
    let target = common.unwrap_or("smooth_stone");
    let state = BlockState::parse(target).expect("a block's name");
    let Ok(new) = m.data.id_of(&state) else { return Vec::new() };
    let shown = seen(m, runs);
    let other = |c: &&rdk_sim::Change| m.data.state(c.from).block != m.data.state(c.to).block;
    let moved: BTreeSet<Pos> = runs.each.iter().flat_map(|r| r.changes.iter().filter(other)).map(|c| c.pos).collect();
    let mut units = Vec::new();
    for (name, places) in at.into_iter().filter(|(n, _)| *n != target) {
        let Ok(old) = m.data.id_of(&BlockState::parse(name).expect("a block's name")) else { continue };
        if !alike(m.data, old, new, &asks) {
            continue;
        }
        // One that is on show works for the machine if a part of it is right beside; other full blocks,
        // stairs, chests and the like are beside walls and patterns too.
        let part = |p: Pos| PARTS.contains(&sim.kind(sim.get(p + o)));
        let works = |p: &Pos| !moved.contains(p) && Dir::ALL.iter().any(|d| part(p.offset(*d)));
        let plain = DEAR.contains(&name) && places.iter().filter(|p| shown.contains(p)).all(works);
        // The note above it would sound otherwise.
        let sings = |p: &Pos| {
            sim.kind(sim.get(p.above() + o)) == Kind::NoteBlock
                && m.data.block_of(old).instrument != m.data.block_of(new).instrument
        };
        // Plants, fire and the like ask what they stand on.
        let grows = |p: &Pos| {
            let up = m.data.block_of(sim.get(p.above() + o));
            sim.kind(sim.get(p.above() + o)) == Kind::Unmodelled
                || up.is_a("VegetationBlock")
                || up.is_a("BaseFireBlock")
        };
        let here = places.iter().filter(|p| (plain || !shown.contains(p)) && !sings(p) && !grows(p));
        let to: BTreeMap<Pos, BlockState> = here.map(|p| (*p, state.clone())).collect();
        if !to.is_empty() {
            units.push(Unit { to });
        }
    }
    units
}

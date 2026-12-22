//! `SculkSpreader`: the charges a sculk catalyst spreads, and what the blocks they pass do with
//! them (`SculkBehaviour`, `SculkBlock` and `SculkVeinBlock`). The catalyst keeps its cursors in
//! its block entity's `cursors`, as the game saves them.

use crate::Sim;
use crate::explosion::shuffle;
use crate::fluids::FluidKind;
use crate::level::flag;
use rdk_core::data::{StateId, flags};
use rdk_core::nbt::{IntArray, Nbt};
use rdk_core::{Axis, Dir, Pos};
use std::collections::HashMap;

/// `SculkSpreader.MAX_CHARGE`.
const MAX_CHARGE: i32 = 1000;
/// `SculkSpreader.MAX_CURSORS`.
const MAX_CURSORS: usize = 32;
/// `SculkSpreader.MAX_CURSOR_DISTANCE`.
const MAX_CURSOR_DISTANCE: i32 = 1024;
/// What `createLevelSpreader` sets up.
const GROWTH_SPAWN_COST: i32 = 10;
const NO_GROWTH_RADIUS: i32 = 4;
const CHARGE_DECAY_RATE: i32 = 10;
const ADDITIONAL_DECAY_RATE: i32 = 5;
/// `SculkSpreader.SHRIEKER_PLACEMENT_RATE`.
const SHRIEKER_PLACEMENT_RATE: i32 = 11;

/// `SculkSpreader.ChargeCursor`.
#[derive(Clone, Debug)]
struct Cursor {
    pos: Pos,
    charge: i32,
    decay_delay: i32,
    update_delay: i32,
    facings: Option<Vec<Dir>>,
}

/// Whose `SculkBehaviour` a block runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behaviour {
    Default,
    Sculk,
    Vein,
}

/// `SculkVeinBlock`'s two spreaders, by the spread types they try.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spreader {
    /// `veinSpreader`: the same block, the same plane, then round the corner.
    Vein,
    /// `sameSpaceSpreader`.
    SameSpace,
}

impl Cursor {
    fn new(pos: Pos, charge: i32) -> Cursor {
        Cursor { pos, charge, decay_delay: 1, update_delay: 0, facings: None }
    }

    /// `ChargeCursor.CODEC`, decoding.
    fn load(tag: &Nbt) -> Option<Cursor> {
        let Nbt::Compound(m) = tag else { return None };
        let int = |key: &str, or: i32| m.get(key).map_or(Some(or), |v| v.as_i64().map(|n| n as i32));
        let pos = match m.get("pos")? {
            Nbt::IntArray(a) => a.iter().copied().collect::<Vec<i32>>(),
            Nbt::List(l) => l.iter().filter_map(|n| n.as_i64().map(|n| n as i32)).collect(),
            _ => return None,
        };
        let [x, y, z] = pos[..] else { return None };
        let facings = match m.get("facings") {
            Some(Nbt::List(l)) => l
                .iter()
                .map(|f| match f {
                    Nbt::String(s) => Dir::ALL.into_iter().find(|d| d.name() == s),
                    _ => None,
                })
                .collect::<Option<Vec<Dir>>>()
                .map(|l| Dir::ALL.into_iter().filter(|d| l.contains(d)).collect()),
            _ => None,
        };
        Some(Cursor {
            pos: Pos::new(x, y, z),
            charge: int("charge", 0).filter(|n| (0..=MAX_CHARGE).contains(n))?,
            decay_delay: int("decay_delay", 1).filter(|n| (0..=1).contains(n))?,
            update_delay: int("update_delay", 0).filter(|n| *n >= 0)?,
            facings,
        })
    }

    /// `ChargeCursor.CODEC`, encoding.
    fn save(&self) -> Nbt {
        let p = self.pos;
        let mut m: HashMap<String, Nbt> = [
            ("pos".to_string(), Nbt::IntArray(IntArray::new(vec![p.x, p.y, p.z]))),
            ("charge".to_string(), Nbt::Int(self.charge)),
            ("decay_delay".to_string(), Nbt::Int(self.decay_delay)),
            ("update_delay".to_string(), Nbt::Int(self.update_delay)),
        ]
        .into();
        if let Some(f) = &self.facings {
            m.insert("facings".into(), Nbt::List(f.iter().map(|d| Nbt::String(d.name().into())).collect()));
        }
        Nbt::Compound(m)
    }
}

/// `ChargeCursor.NON_CORNER_NEIGHBOURS`, in `BlockPos.betweenClosed`'s order.
fn non_corner_neighbours() -> Vec<Pos> {
    let mut out = Vec::with_capacity(18);
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                if (x == 0 || y == 0 || z == 0) && (x, y, z) != (0, 0, 0) {
                    out.push(Pos::new(x, y, z));
                }
            }
        }
    }
    out
}

fn manhattan(a: Pos, b: Pos) -> i32 {
    (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs()
}

/// `Vec3i.distSqr`.
fn dist_sqr(a: Pos, b: Pos) -> f64 {
    let (x, y, z) = ((a.x - b.x) as f64, (a.y - b.y) as f64, (a.z - b.z) as f64);
    x * x + y * y + z * z
}

/// `SculkBlock.getDecayPenalty`.
fn decay_penalty(pos: Pos, origin: Pos, charge: i32) -> i32 {
    let outer = dist_sqr(pos, origin).sqrt() as f32 - NO_GROWTH_RADIUS as f32;
    let max_reach_squared = (24 - NO_GROWTH_RADIUS) * (24 - NO_GROWTH_RADIUS);
    let factor = (outer * outer / max_reach_squared as f32).min(1.0);
    ((charge as f32 * factor * 0.5) as i32).max(1)
}

impl Sim {
    fn spreader_cursors(&self, catalyst: Pos) -> Vec<Cursor> {
        match self.be_tag(catalyst, "cursors") {
            // `sizeLimitedListOf(32)`: the first ones, without those it cannot read.
            Some(Nbt::List(l)) => l.iter().take(MAX_CURSORS).filter_map(Cursor::load).collect(),
            _ => Vec::new(),
        }
    }

    fn set_spreader_cursors(&mut self, catalyst: Pos, cursors: &[Cursor]) {
        self.set_be_tag(catalyst, "cursors", Some(Nbt::List(cursors.iter().map(Cursor::save).collect())));
    }

    /// `SculkSpreader.addCursors`: charges of at most 1000 each, while it holds fewer than 32.
    pub(crate) fn spreader_add_cursors(&mut self, catalyst: Pos, from: Pos, mut charge: i32) {
        let mut cursors = self.spreader_cursors(catalyst);
        while charge > 0 {
            let n = charge.min(MAX_CHARGE);
            if cursors.len() < MAX_CURSORS {
                cursors.push(Cursor::new(from, n));
            }
            charge -= n;
        }
        self.set_spreader_cursors(catalyst, &cursors);
    }

    /// `SculkCatalystBlockEntity.serverTick`: `SculkSpreader.updateCursors`. Its level events are
    /// particles and sounds.
    pub(crate) fn spreader_update_cursors(&mut self, origin: Pos) {
        let cursors = self.spreader_cursors(origin);
        if cursors.is_empty() {
            return;
        }
        self.chance(origin, "where sculk spreads is drawn by chance");
        let mut processed: Vec<Cursor> = Vec::new();
        // The cursor at each position that others there merge into, by its place in `processed`.
        let mut mergeable: HashMap<Pos, usize> = HashMap::new();
        for mut cursor in cursors {
            let d = cursor.pos - origin;
            if d.x.abs().max(d.y.abs()).max(d.z.abs()) > MAX_CURSOR_DISTANCE {
                continue;
            }
            self.cursor_update(&mut cursor, origin);
            if cursor.charge <= 0 {
                continue;
            }
            match mergeable.get(&cursor.pos).copied() {
                None => {
                    mergeable.insert(cursor.pos, processed.len());
                    processed.push(cursor);
                }
                Some(e) if cursor.charge + processed[e].charge <= MAX_CHARGE => {
                    // `mergeWith`.
                    processed[e].charge += cursor.charge;
                    processed[e].update_delay = processed[e].update_delay.min(cursor.update_delay);
                }
                Some(e) => {
                    if cursor.charge < processed[e].charge {
                        mergeable.insert(cursor.pos, processed.len());
                    }
                    processed.push(cursor);
                }
            }
        }
        self.set_spreader_cursors(origin, &processed);
    }

    /// `ChargeCursor.getBlockBehaviour`.
    fn sculk_behaviour(&self, s: StateId) -> Behaviour {
        let info = self.p.info(s);
        if info.is_a("SculkBlock") {
            Behaviour::Sculk
        } else if info.is_a("SculkVeinBlock") {
            Behaviour::Vein
        } else {
            Behaviour::Default
        }
    }

    /// `ChargeCursor.update`.
    fn cursor_update(&mut self, c: &mut Cursor, origin: Pos) {
        if c.charge <= 0 || !self.chunks.runs_block_events(origin) {
            return;
        }
        if c.update_delay > 0 {
            c.update_delay -= 1;
            return;
        }
        let mut state = self.get(c.pos);
        let mut behaviour = self.sculk_behaviour(state);
        // `canChangeBlockStateOnSpread` is false for sculk alone.
        if self.attempt_spread_vein(behaviour, c.pos, state, c.facings.as_deref()) && behaviour != Behaviour::Sculk {
            state = self.get(c.pos);
            behaviour = self.sculk_behaviour(state);
        }
        c.charge = match behaviour {
            Behaviour::Default => {
                if c.decay_delay > 0 {
                    c.charge
                } else {
                    0
                }
            }
            Behaviour::Sculk => self.sculk_use_charge(c, origin),
            Behaviour::Vein => self.vein_use_charge(c),
        };
        if c.charge <= 0 {
            self.sculk_discharged(behaviour, state, c.pos);
            return;
        }
        if let Some(to) = self.cursor_movement(c.pos) {
            self.sculk_discharged(behaviour, state, c.pos);
            c.pos = to;
            state = self.get(to);
        }
        if self.sculk_behaviour(state) != Behaviour::Default {
            // `MultifaceBlock.availableFaces`: none for sculk.
            c.facings = Some(Dir::ALL.into_iter().filter(|&d| self.vein_has(state, d)).collect());
        }
        // `updateDecayDelay` of the block it was at.
        c.decay_delay = if behaviour == Behaviour::Default { (c.decay_delay - 1).max(0) } else { 1 };
        // `getSculkSpreadDelay`.
        c.update_delay = 1;
    }

    /// `ChargeCursor.getValidMovementPos`: the first sculk vein, in a drawn order, that lies on a
    /// block sculk can replace, else the last sculk block or vein it can reach.
    fn cursor_movement(&mut self, pos: Pos) -> Option<Pos> {
        let mut offsets = non_corner_neighbours();
        shuffle(&mut offsets, &mut self.random);
        let mut to = None;
        for o in offsets {
            let n = pos + o;
            let s = self.get(n);
            if self.sculk_behaviour(s) != Behaviour::Default && self.movement_unobstructed(pos, n) {
                to = Some(n);
                if self.vein_has_substrate(s, n) {
                    break;
                }
            }
        }
        to
    }

    /// `ChargeCursor.isMovementUnobstructed`.
    fn movement_unobstructed(&self, from: Pos, to: Pos) -> bool {
        if manhattan(from, to) == 1 {
            return true;
        }
        let d = to - from;
        let dir = |axis: Axis, v: i32| match (axis, v < 0) {
            (Axis::X, true) => Dir::West,
            (Axis::X, false) => Dir::East,
            (Axis::Y, true) => Dir::Down,
            (Axis::Y, false) => Dir::Up,
            (Axis::Z, true) => Dir::North,
            (Axis::Z, false) => Dir::South,
        };
        let (x, y, z) = (dir(Axis::X, d.x), dir(Axis::Y, d.y), dir(Axis::Z, d.z));
        // `isUnobstructed`.
        let open = |d: Dir| !self.sturdy_at(from.offset(d), d.opposite());
        if d.x == 0 {
            open(y) || open(z)
        } else if d.y == 0 {
            open(x) || open(z)
        } else {
            open(x) || open(y)
        }
    }

    // `SculkBlock`.

    /// `SculkBlock.attemptUseCharge`: far enough from the catalyst a charge grows a sensor or a
    /// shrieker, and otherwise wears away.
    fn sculk_use_charge(&mut self, c: &Cursor, origin: Pos) -> i32 {
        let charge = c.charge;
        // RANDOM: `random.nextInt(spreader.chargeDecayRate())`.
        if charge == 0 || self.random.next_int(CHARGE_DECAY_RATE) != 0 {
            return charge;
        }
        let close = dist_sqr(c.pos, origin) < (NO_GROWTH_RADIUS * NO_GROWTH_RADIUS) as f64;
        if !close && self.can_place_growth(c.pos) {
            // RANDOM: `random.nextInt(xpPerGrowthSpawn)`.
            if self.random.next_int(GROWTH_SPAWN_COST) < charge {
                let at = c.pos.above();
                if let Some(growth) = self.random_growth_state(at) {
                    self.set_block(at, growth, flag::ALL);
                }
            }
            return (charge - GROWTH_SPAWN_COST).max(0);
        }
        // RANDOM: `random.nextInt(spreader.additionalDecayRate())`.
        if self.random.next_int(ADDITIONAL_DECAY_RATE) != 0 {
            charge
        } else {
            charge - if close { 1 } else { decay_penalty(c.pos, origin, charge) }
        }
    }

    /// `SculkBlock.getRandomGrowthState`: one in eleven a shrieker, which cannot summon.
    fn random_growth_state(&mut self, pos: Pos) -> Option<StateId> {
        // RANDOM: `random.nextInt(11)`.
        let id = if self.random.next_int(SHRIEKER_PLACEMENT_RATE) == 0 { "minecraft:sculk_shrieker" } else { "minecraft:sculk_sensor" };
        let mut s = self.default_by_id(id)?;
        if id == "minecraft:sculk_shrieker" {
            s = self.p.data.with(s, "can_summon", "false");
        }
        if self.fluid_at(pos).is_some() { Some(self.p.data.with(s, "waterlogged", "true")) } else { Some(s) }
    }

    /// `SculkBlock.canPlaceGrowth`: air or a water source above, and at most two sensors and
    /// shriekers near.
    fn can_place_growth(&self, pos: Pos) -> bool {
        let above = self.get(pos.above());
        let room = self.is_air(above) || self.is_id(above, "minecraft:water") && self.water_source(above);
        let (lo, hi) = (Pos::new(pos.x - 4, pos.y, pos.z - 4), Pos::new(pos.x + 4, pos.y + 2, pos.z + 4));
        room && self.find_blocks_in(lo, hi, |s| self.p.info(s).has_tag("minecraft:sculk_growth_inhibitors")).len() <= 2
    }

    /// `FluidState.is(Fluids.WATER)`: a source.
    fn water_source(&self, s: StateId) -> bool {
        self.fluid(s).is_some_and(|f| f.kind == FluidKind::Water && f.source)
    }

    // `SculkVeinBlock`.

    fn is_vein(&self, s: StateId) -> bool {
        self.is_id(s, "minecraft:sculk_vein")
    }

    /// `MultifaceBlock.hasFace`.
    fn vein_has(&self, s: StateId, d: Dir) -> bool {
        self.p.info(s).is_a("MultifaceBlock") && self.p.data.get(s, d.name()) == Some("true")
    }

    /// `SculkVeinBlock.hasSubstrateAccess`.
    fn vein_has_substrate(&self, s: StateId, pos: Pos) -> bool {
        self.is_vein(s)
            && Dir::ALL.into_iter().any(|d| {
                self.vein_has(s, d) && self.p.info(self.get(pos.offset(d))).has_tag("minecraft:sculk_replaceable")
            })
    }

    /// `SculkBehaviour.attemptSpreadVein`.
    fn attempt_spread_vein(&mut self, b: Behaviour, pos: Pos, s: StateId, facings: Option<&[Dir]>) -> bool {
        match (b, facings) {
            (Behaviour::Default, None) => self.vein_spread_all(Spreader::SameSpace, s, pos),
            (Behaviour::Default, Some(f)) if !f.is_empty() => {
                (self.is_air(s) || self.water_source(s)) && self.vein_regrow(pos, s, f)
            }
            _ => self.vein_spread_all(Spreader::Vein, s, pos),
        }
    }

    /// `SculkVeinBlock.regrow`.
    fn vein_regrow(&mut self, pos: Pos, existing: StateId, faces: &[Dir]) -> bool {
        let Some(base) = self.default_by_id("minecraft:sculk_vein") else { return false };
        let mut new = base;
        for &d in faces {
            if self.multiface_can_attach(d, pos.offset(d)) {
                new = self.p.data.with(new, d.name(), "true");
            }
        }
        if new == base {
            return false;
        }
        if self.fluid(existing).is_some() {
            new = self.p.data.with(new, "waterlogged", "true");
        }
        self.set_block(pos, new, flag::ALL);
        true
    }

    /// `onDischarged`: a vein loses its faces on sculk, and with none left it goes.
    fn sculk_discharged(&mut self, b: Behaviour, mut s: StateId, pos: Pos) {
        if b != Behaviour::Vein || !self.is_vein(s) {
            return;
        }
        for d in Dir::ALL {
            if self.vein_has(s, d) && self.is_id(self.get(pos.offset(d)), "minecraft:sculk") {
                s = self.p.data.with(s, d.name(), "false");
            }
        }
        if !Dir::ALL.into_iter().any(|d| self.vein_has(s, d)) {
            let id = if self.fluid_at(pos).is_none() { "minecraft:air" } else { "minecraft:water" };
            let Some(left) = self.default_by_id(id) else { return };
            s = left;
        }
        self.set_block(pos, s, flag::ALL);
    }

    /// `SculkVeinBlock.attemptUseCharge`: a vein turns what it lies on to sculk for a charge of
    /// one, or else may lose half its charge.
    fn vein_use_charge(&mut self, c: &Cursor) -> i32 {
        if self.vein_place_sculk(c.pos) {
            c.charge - 1
        } else if self.random.next_int(CHARGE_DECAY_RATE) == 0 {
            // RANDOM: `random.nextInt(spreader.chargeDecayRate())`, drawn above.
            (c.charge as f32 * 0.5).floor() as i32
        } else {
            c.charge
        }
    }

    /// `SculkVeinBlock.attemptPlaceSculk`.
    fn vein_place_sculk(&mut self, pos: Pos) -> bool {
        let s = self.get(pos);
        let mut dirs = Dir::ALL;
        // RANDOM: `Direction.allShuffled(random)`.
        shuffle(&mut dirs, &mut self.random);
        for support in dirs {
            let at = pos.offset(support);
            let on = self.get(at);
            if !self.vein_has(s, support) || !self.p.info(on).has_tag("minecraft:sculk_replaceable") {
                continue;
            }
            let Some(sculk) = self.default_by_id("minecraft:sculk") else { return false };
            self.set_block(at, sculk, flag::ALL);
            self.push_entities_up(on, sculk, at);
            self.vein_spread_all(Spreader::Vein, sculk, at);
            for d in Dir::ALL {
                let n = at.offset(d);
                let ns = self.get(n);
                if d != support.opposite() && self.is_vein(ns) {
                    self.sculk_discharged(Behaviour::Vein, ns, n);
                }
            }
            return true;
        }
        false
    }

    /// `MultifaceSpreader.spreadAll` from every face toward every direction; whether any vein
    /// grew. `s` stays the state the spread began with.
    fn vein_spread_all(&mut self, spreader: Spreader, s: StateId, pos: Pos) -> bool {
        let Some(base) = self.default_by_id("minecraft:sculk_vein") else { return false };
        // `isOtherBlockValidAsSource`.
        let other = !self.is_vein(s);
        let mut grew = false;
        for from in Dir::ALL {
            if !other && !self.vein_has(s, from) {
                continue;
            }
            for d in Dir::ALL {
                // `getSpreadFromFaceTowardDirection`.
                if d.axis() == from.axis() || !other && self.vein_has(s, d) {
                    continue;
                }
                let all = [(pos, d), (pos.offset(d), from), (pos.offset(d).offset(from), d.opposite())];
                let types = if spreader == Spreader::Vein { &all[..] } else { &all[..1] };
                let target = types.iter().copied().find(|&(p, face)| {
                    self.vein_can_replace(pos, p, face) && self.multiface_placement(base, self.get(p), p, face).is_some()
                });
                // `spreadToFace`.
                if let Some((p, face)) = target
                    && let Some(new) = self.multiface_placement(base, self.get(p), p, face)
                    && self.set_block(p, new, flag::CLIENTS)
                {
                    grew = true;
                }
            }
        }
        grew
    }

    /// `SculkVeinSpreaderConfig.stateCanBeReplaced`.
    fn vein_can_replace(&self, source: Pos, at: Pos, face: Dir) -> bool {
        let against = self.p.info(self.get(at.offset(face))).id.as_str();
        if matches!(against, "minecraft:sculk" | "minecraft:sculk_catalyst" | "minecraft:moving_piston") {
            return false;
        }
        if manhattan(source, at) == 2 && self.sturdy_at(source.offset(face.opposite()), face) {
            return false;
        }
        let existing = self.get(at);
        if self.fluid(existing).is_some() && !self.water_source(existing) || self.p.info(existing).has_tag("minecraft:fire")
        {
            return false;
        }
        self.p.has_flag(existing, flags::REPLACEABLE)
            || self.is_air(existing)
            || self.is_vein(existing)
            || self.is_id(existing, "minecraft:water") && self.water_source(existing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_charge_wears_away_by_its_distance() {
        let o = Pos::new(0, 0, 0);
        // 4 blocks out nothing but the least; 14 out (10 / 20) squared of half; at 24 half.
        assert_eq!(decay_penalty(Pos::new(4, 0, 0), o, 1000), 1);
        assert_eq!(decay_penalty(Pos::new(14, 0, 0), o, 1000), 125);
        assert_eq!(decay_penalty(Pos::new(24, 0, 0), o, 1000), 500);
        assert_eq!(decay_penalty(Pos::new(100, 0, 0), o, 1000), 500);
    }

    #[test]
    fn the_neighbours_are_the_eighteen_without_corners() {
        let n = non_corner_neighbours();
        assert_eq!(n.len(), 18);
        assert_eq!((n[0], n[1], n[2]), (Pos::new(0, -1, -1), Pos::new(-1, 0, -1), Pos::new(0, 0, -1)));
    }

    #[test]
    fn a_cursor_is_saved_and_loaded_whole() {
        let c = Cursor {
            pos: Pos::new(1, -2, 3),
            charge: 77,
            decay_delay: 0,
            update_delay: 1,
            facings: Some(vec![Dir::Down, Dir::East]),
        };
        let back = Cursor::load(&c.save()).unwrap();
        assert_eq!(format!("{back:?}"), format!("{c:?}"));
        assert!(Cursor::load(&Cursor { charge: 1001, ..c }.save()).is_none());
    }
}

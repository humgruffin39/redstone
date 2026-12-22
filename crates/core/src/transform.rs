//! Turning and mirroring block states and volumes.
//!
//! The game's own `rotate` and `mirror`, which structures are placed with, are not quite a turn
//! and a mirror: a mirrored double chest comes apart, for one. [`Style`] says which is wanted.

use crate::data::{GameData, StateId};
use crate::nbt::{IntArray, Nbt};
use crate::{Area, BlockState, Dir, Pos, Volume};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A turn seen from above.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    #[default]
    None,
    Cw90,
    Cw180,
    Ccw90,
}

/// A mirror. `X` flips east and west; `Z` flips north and south.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mirror {
    #[default]
    None,
    X,
    Z,
}

impl Rotation {
    pub fn parse(s: &str) -> Result<Rotation> {
        Ok(match s {
            "none" | "0" => Rotation::None,
            "cw90" | "90" => Rotation::Cw90,
            "cw180" | "180" => Rotation::Cw180,
            "ccw90" | "270" | "-90" => Rotation::Ccw90,
            _ => bail!("unknown rotation `{s}`: use none, cw90, cw180 or ccw90"),
        })
    }

    fn quarter_turns(self) -> u32 {
        match self {
            Rotation::None => 0,
            Rotation::Cw90 => 1,
            Rotation::Cw180 => 2,
            Rotation::Ccw90 => 3,
        }
    }

    pub fn dir(self, d: Dir) -> Dir {
        (0..self.quarter_turns()).fold(d, |d, _| d.clockwise())
    }

    /// Turns a position about the origin.
    pub fn pos(self, p: Pos) -> Pos {
        match self {
            Rotation::None => p,
            Rotation::Cw90 => Pos::new(-p.z, p.y, p.x),
            Rotation::Cw180 => Pos::new(-p.x, p.y, -p.z),
            Rotation::Ccw90 => Pos::new(p.z, p.y, -p.x),
        }
    }
}

impl Mirror {
    pub fn parse(s: &str) -> Result<Mirror> {
        Ok(match s {
            "none" => Mirror::None,
            "x" => Mirror::X,
            "z" => Mirror::Z,
            _ => bail!("unknown mirror `{s}`: use none, x or z"),
        })
    }

    pub fn dir(self, d: Dir) -> Dir {
        match (self, d) {
            (Mirror::X, Dir::East | Dir::West) | (Mirror::Z, Dir::North | Dir::South) => d.opposite(),
            _ => d,
        }
    }

    pub fn pos(self, p: Pos) -> Pos {
        match self {
            Mirror::None => p,
            Mirror::X => Pos::new(-p.x, p.y, p.z),
            Mirror::Z => Pos::new(p.x, p.y, -p.z),
        }
    }
}

/// Whether to do as the game does or as geometry has it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// `StructureTemplate.placeInWorld`: what a structure block places. A mirrored anvil, double
    /// chest or stair corner is not a mirror image, an entity keeps the direction it moves in,
    /// and what rides another entity is left behind.
    #[default]
    Game,
    /// The build as it would be had it been built facing the other way.
    Exact,
}

/// A mirror, then a turn: the order the game places structures in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Turn {
    pub mirror: Mirror,
    pub rotation: Rotation,
}

impl Turn {
    pub const NONE: Turn = Turn::new(Mirror::None, Rotation::None);

    pub const fn new(mirror: Mirror, rotation: Rotation) -> Turn {
        Turn { mirror, rotation }
    }

    /// Every pair of a mirror and a turn, the four plain turns first.
    pub fn all() -> impl Iterator<Item = Turn> {
        let turns = [Rotation::None, Rotation::Cw90, Rotation::Cw180, Rotation::Ccw90];
        [Mirror::None, Mirror::X, Mirror::Z].into_iter().flat_map(move |m| turns.map(|r| Turn::new(m, r)))
    }

    pub fn dir(self, d: Dir) -> Dir {
        self.rotation.dir(self.mirror.dir(d))
    }

    /// Moves a block position about the origin.
    pub fn pos(self, p: Pos) -> Pos {
        self.rotation.pos(self.mirror.pos(p))
    }

    /// Takes a position [`pos`](Self::pos) gave back to where it was.
    pub fn undo(self, p: Pos) -> Pos {
        let back = match self.rotation {
            Rotation::Cw90 => Rotation::Ccw90,
            Rotation::Ccw90 => Rotation::Cw90,
            r => r,
        };
        self.mirror.pos(back.pos(p))
    }

    /// Moves a point with the block at the origin. A negated axis also moves by one: that block
    /// spans 0 to 1 and lands on -1 to 0.
    pub fn point(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let (x, z) = match self.mirror {
            Mirror::X => (1.0 - x, z),
            Mirror::Z => (x, 1.0 - z),
            Mirror::None => (x, z),
        };
        match self.rotation {
            Rotation::None => [x, y, z],
            Rotation::Cw90 => [1.0 - z, y, x],
            Rotation::Cw180 => [1.0 - x, y, 1.0 - z],
            Rotation::Ccw90 => [z, y, 1.0 - x],
        }
    }

    /// Turns a vector, such as a motion.
    pub fn vector(self, v: [f64; 3]) -> [f64; 3] {
        let (p, o) = (self.point(v), self.point([0.0; 3]));
        // Adding zero makes a negative zero positive.
        [p[0] - o[0] + 0.0, v[1], p[2] - o[2] + 0.0]
    }

    /// Turns a yaw: `Entity.rotate` and `Entity.mirror`, as `placeEntities` adds them up.
    pub fn yaw(self, y: f32) -> f32 {
        let wrapped = (y + 180.0).rem_euclid(360.0) - 180.0;
        let mirrored = match self.mirror {
            Mirror::None => wrapped,
            Mirror::X => -wrapped,
            Mirror::Z => 180.0 - wrapped,
        };
        mirrored + 90.0 * self.rotation.quarter_turns() as f32
    }

    /// Turns one block state exactly.
    pub fn state(self, s: &BlockState) -> BlockState {
        rotate_state(&mirror_state(s, self.mirror), self.rotation)
    }
}

/// A box moved to another place, turned: where each of its blocks lands, and the way back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placement {
    pub turn: Turn,
    from: Area,
    /// What to add to a position turned about the origin.
    shift: Pos,
}

impl Placement {
    /// Puts the lowest corner of the box `from`, once turned, at `at`.
    pub fn new(from: Area, turn: Turn, at: Pos) -> Placement {
        let low = Area::new(turn.pos(from.min), turn.pos(from.max)).min;
        Placement { turn, from, shift: at - low }
    }

    /// The box where it lands.
    pub fn area(&self) -> Area {
        self.area_of(self.from)
    }

    pub fn area_of(&self, a: Area) -> Area {
        Area::new(self.pos(a.min), self.pos(a.max))
    }

    pub fn pos(&self, p: Pos) -> Pos {
        self.turn.pos(p) + self.shift
    }

    /// Where the block now at `p` came from.
    pub fn back(&self, p: Pos) -> Pos {
        self.turn.undo(p - self.shift)
    }

    pub fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let q = self.turn.point(p);
        [q[0] + self.shift.x as f64, q[1] + self.shift.y as f64, q[2] + self.shift.z as f64]
    }

    /// The volume at its new place. Fails on a block `data` does not have.
    pub fn volume(&self, data: &GameData, v: &Volume, style: Style) -> Result<Volume> {
        let turned = |s| Ok(data.to_state(data.turned(data.id_of(s)?, self.turn, style)));
        Ok(self.moved(v, v.palette.iter().map(turned).collect::<Result<_>>()?, style))
    }

    /// `v` with its states turned to `palette`.
    fn moved(&self, v: &Volume, palette: Vec<BlockState>, style: Style) -> Volume {
        let mut out = Volume::new(self.area_of(v.area));
        for p in v.area.iter() {
            let s = &palette[v.blocks[v.area.index(p)] as usize];
            if !s.is_air() {
                out.set(self.pos(p), s.clone());
            }
        }
        let tag = |n: &Nbt| if style == Style::Exact { self.block_entity(n) } else { n.clone() };
        out.block_entities = v.block_entities.iter().map(|(p, n)| (self.pos(*p), tag(n))).collect();
        out.entities = v.entities.iter().map(|e| self.entity(e, style)).collect();
        out
    }

    /// A block entity's tag, turned exactly: of those that name a direction, a moving block's.
    fn block_entity(&self, tag: &Nbt) -> Nbt {
        let mut tag = tag.clone();
        move_places(&mut tag, &|p| if self.from.contains(p) { self.pos(p) } else { p });
        let Nbt::Compound(m) = &mut tag else { return tag };
        if m.contains_key("blockState") {
            self.saved_direction(m, "facing");
            if let Some(Nbt::Compound(s)) = m.get_mut("blockState") {
                self.saved_state(s);
            }
        }
        tag
    }

    /// Turns a direction in the form `Direction.LEGACY_ID_CODEC` writes it, a byte, or as an int.
    fn saved_direction(&self, m: &mut HashMap<String, Nbt>, key: &str) {
        let turned = |d: usize| self.turn.dir(Dir::from_index(d)).index();
        match m.get_mut(key) {
            Some(Nbt::Byte(d @ 0..6)) => *d = turned(*d as usize) as i8,
            Some(Nbt::Int(d @ 0..6)) => *d = turned(*d as usize) as i32,
            _ => {}
        }
    }

    /// Turns a state in the form `BlockState.CODEC` writes it.
    fn saved_state(&self, s: &mut HashMap<String, Nbt>) {
        let Some(Nbt::Compound(props)) = s.get_mut("properties") else { return };
        let pairs =
            props.iter().filter_map(|(k, v)| if let Nbt::String(v) = v { Some((k.clone(), v.clone())) } else { None });
        let state = pairs.fold(BlockState::air(), |s, (k, v)| s.with(&k, &v));
        let turned = self.turn.state(&state);
        *props = turned.props.iter().map(|(k, v)| (k.clone(), Nbt::String(v.clone()))).collect();
    }

    /// An entity at its new place: `StructureTemplate.placeEntities`.
    pub fn entity(&self, e: &crate::volume::Entity, style: Style) -> crate::volume::Entity {
        let mut e = e.clone();
        let cell = Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32);
        e.pos = self.point(e.pos);
        if let Some(Nbt::Compound(m)) = &mut e.nbt {
            self.entity_tag(m, &e.id, cell, style);
            m.insert("Pos".into(), Nbt::List(e.pos.map(Nbt::Double).to_vec()));
            if style == Style::Game {
                m.remove("UUID");
                m.remove("Passengers");
            }
        }
        if style == Style::Game {
            e.uuid = None;
        }
        e
    }

    fn entity_tag(&self, m: &mut HashMap<String, Nbt>, id: &str, cell: Pos, style: Style) {
        let pos_tag = |p: Pos| Nbt::IntArray(IntArray::new(vec![p.x, p.y, p.z]));
        if let Some(v) = m.get("block_pos") {
            // Files made elsewhere keep the block of the world they were made in.
            let near = |p: &Pos| (p.x - cell.x).abs().max((p.y - cell.y).abs()).max((p.z - cell.z).abs()) < 16;
            let block = read_pos(v).filter(near).unwrap_or(cell);
            m.insert("block_pos".into(), pos_tag(self.pos(block)));
        }
        // `HangingEntity.rotate`, then `mirror`: the other way round from the blocks.
        let turn = |d: Dir| match style {
            Style::Game => self.turn.mirror.dir(self.turn.rotation.dir(d)),
            Style::Exact => self.turn.dir(d),
        };
        let number = |v: Option<&Nbt>| match v {
            Some(Nbt::Byte(n)) => Some(*n as i32),
            Some(Nbt::Int(n)) => Some(*n),
            _ => None,
        };
        let id = id.trim_start_matches("minecraft:");
        match (id, number(m.get("Facing")), number(m.get("facing"))) {
            ("item_frame" | "glow_item_frame", Some(d @ 0..6), _) => {
                m.insert("Facing".into(), Nbt::Byte(turn(Dir::from_index(d as usize)).index() as i8));
            }
            ("painting", _, Some(d @ 0..4)) => {
                // `Direction.LEGACY_ID_CODEC_2D`.
                const FLAT: [Dir; 4] = [Dir::South, Dir::West, Dir::North, Dir::East];
                let turned = turn(FLAT[d as usize]);
                let k = FLAT.iter().position(|f| *f == turned).unwrap_or(0);
                m.insert("facing".into(), Nbt::Byte(k as i8));
            }
            _ => {
                if let Some(Nbt::List(r)) = m.get_mut("Rotation")
                    && let Some(Nbt::Float(y)) = r.first_mut()
                {
                    *y = self.turn.yaw(*y);
                }
            }
        }
        if style == Style::Game {
            return;
        }
        if let Some(Nbt::List(v)) = m.get("Motion")
            && let [Nbt::Double(x), Nbt::Double(y), Nbt::Double(z)] = v[..]
        {
            m.insert("Motion".into(), Nbt::List(self.turn.vector([x, y, z]).map(Nbt::Double).to_vec()));
        }
        let to = |p| if self.from.contains(p) { self.pos(p) } else { p };
        move_named_places(m, &to);
        if let Some(brain) = m.get_mut("Brain") {
            move_places(brain, &to);
        }
        // `Shulker`, `FallingBlockEntity` and `EnderMan`.
        self.saved_direction(m, "AttachFace");
        for key in ["BlockState", "carriedBlockState"] {
            if let Some(Nbt::Compound(s)) = m.get_mut(key) {
                self.saved_state(s);
            }
        }
        if let Some(Nbt::List(riders)) = m.get_mut("Passengers") {
            for r in riders {
                let Nbt::Compound(r) = r else { continue };
                let id = if let Some(Nbt::String(id)) = r.get("id") { id.clone() } else { String::new() };
                let at = r.get("Pos").and_then(read_point);
                if let Some(at) = at {
                    r.insert("Pos".into(), Nbt::List(self.point(at).map(Nbt::Double).to_vec()));
                }
                self.entity_tag(r, &id, cell, style);
            }
        }
    }
}

/// The keys under which entities and block entities save a place in the world, but for `block_pos`,
/// which goes with the entity.
const PLACES: [&str; 10] = [
    "sleeping_pos",
    "home_pos",
    "beam_target",
    "leash",
    "hive_pos",
    "flower_pos",
    "anchor_pos",
    "bound_pos",
    "patrol_target",
    "wander_target",
];

/// Changes every place in the world a saved entity or block entity names, those of its brain and
/// of what rides it too.
pub fn move_places(tag: &mut Nbt, to: &impl Fn(Pos) -> Pos) {
    match tag {
        Nbt::Compound(m) => {
            move_named_places(m, to);
            m.values_mut().for_each(|v| move_places(v, to));
        }
        Nbt::List(l) => l.iter_mut().for_each(|v| move_places(v, to)),
        _ => {}
    }
}

fn move_named_places(m: &mut HashMap<String, Nbt>, to: &impl Fn(Pos) -> Pos) {
    // `GlobalPos.CODEC`, as brains remember places.
    let global = ["pos"].into_iter().filter(|_| m.contains_key("dimension")).collect::<Vec<_>>();
    for key in PLACES.into_iter().chain(global) {
        if let Some(v) = m.get_mut(key)
            && let Some(p) = read_pos(v).map(to)
        {
            *v = Nbt::IntArray(IntArray::new(vec![p.x, p.y, p.z]));
        }
    }
}

fn read_pos(v: &Nbt) -> Option<Pos> {
    match v {
        Nbt::IntArray(a) if a.len() == 3 => Some(Pos::new(a[0], a[1], a[2])),
        _ => None,
    }
}

fn read_point(v: &Nbt) -> Option<[f64; 3]> {
    match v {
        Nbt::List(l) => match l[..] {
            [Nbt::Double(x), Nbt::Double(y), Nbt::Double(z)] => Some([x, y, z]),
            _ => None,
        },
        _ => None,
    }
}

const SIDES: [&str; 4] = ["north", "east", "south", "west"];

/// Turns one block state.
pub fn rotate_state(state: &BlockState, rot: Rotation) -> BlockState {
    if rot == Rotation::None {
        return state.clone();
    }
    map_state(state, |d| rot.dir(d), |r| (r + 4 * rot.quarter_turns() as i32) % 16, false)
}

/// Mirrors one block state exactly: what pairs up to the left does so to the right.
pub fn mirror_state(state: &BlockState, mirror: Mirror) -> BlockState {
    if mirror == Mirror::None {
        return state.clone();
    }
    let mut out = mirror_directions(state, mirror);
    for key in ["hinge", "type", "shape", "side_chain"] {
        if let Some(v) = out.get(key).map(str::to_string) {
            out = out.with(key, other_side(&v));
        }
    }
    out
}

fn other_side(v: &str) -> &str {
    match v {
        "left" => "right",
        "right" => "left",
        "inner_left" => "inner_right",
        "inner_right" => "inner_left",
        "outer_left" => "outer_right",
        "outer_right" => "outer_left",
        v => v,
    }
}

/// Mirrors the directions a state names, and leaves its left and right.
fn mirror_directions(state: &BlockState, mirror: Mirror) -> BlockState {
    let turn = |r| match mirror {
        Mirror::X => (16 - r) % 16,
        Mirror::Z => (24 - r) % 16,
        Mirror::None => r,
    };
    map_state(state, |d| mirror.dir(d), turn, true)
}

impl GameData {
    /// `BlockState.rotate`, by the block's own class.
    pub fn rotated(&self, s: StateId, rot: Rotation) -> StateId {
        let b = self.block_of(s);
        // `BlockBehaviour.rotate`: neither class turns its sides.
        if rot == Rotation::None || b.is_a("BaseFireBlock") || b.is_a("ChorusPlantBlock") {
            return s;
        }
        self.id_of(&rotate_state(&self.to_state(s), rot)).unwrap_or(s)
    }

    /// `BlockState.mirror`, by the block's own class.
    pub fn mirrored(&self, s: StateId, mirror: Mirror) -> StateId {
        let b = self.block_of(s);
        // `BlockBehaviour.mirror`: these classes keep their state.
        if mirror == Mirror::None || ["BaseFireBlock", "ChorusPlantBlock", "AnvilBlock"].iter().any(|c| b.is_a(c)) {
            return s;
        }
        let out = self.id_of(&mirror_directions(&self.to_state(s), mirror)).unwrap_or(s);
        // `DoorBlock.mirror` always moves the hinge over.
        if b.is_a("DoorBlock") {
            return self.with(out, "hinge", other_side(self.get(s, "hinge").unwrap_or_default()));
        }
        // `StairBlock.mirror`: a corner changes sides only when the stairs face along the
        // mirrored axis, and from front to back an inner one not even then.
        if b.is_a("StairBlock")
            && self.get(out, "facing") != self.get(s, "facing")
            && let Some(shape) = self.get(s, "shape")
            && (mirror == Mirror::Z || shape.starts_with("outer"))
        {
            return self.with(out, "shape", other_side(shape));
        }
        out
    }

    /// The state mirrored, then turned.
    pub fn turned(&self, s: StateId, turn: Turn, style: Style) -> StateId {
        match style {
            Style::Game => self.rotated(self.mirrored(s, turn.mirror), turn.rotation),
            Style::Exact => self.id_of(&turn.state(&self.to_state(s))).unwrap_or(s),
        }
    }
}

fn map_state(state: &BlockState, d: impl Fn(Dir) -> Dir, r: impl Fn(i32) -> i32, mirror: bool) -> BlockState {
    let mut out = state.clone();
    if let Some(f) = state.get("facing").and_then(Dir::parse) {
        out = out.with("facing", d(f).name());
    }
    if !mirror && let Some(a) = state.get("axis") {
        let turned = d(Dir::East).axis() == crate::Axis::Z;
        let v = match (a, turned) {
            ("x", true) => "z",
            ("z", true) => "x",
            (a, _) => a,
        };
        out = out.with("axis", v);
    }
    if let Some(v) = state.get("rotation").and_then(|v| v.parse::<i32>().ok()) {
        out = out.with("rotation", &r(v).to_string());
    }
    if SIDES.iter().any(|s| state.get(s).is_some()) {
        for side in SIDES {
            let from = Dir::parse(side).unwrap();
            let value = state.get(side).map(str::to_string);
            let to = d(from).name();
            out = match value {
                Some(v) => out.with(to, &v),
                None => out.without(&[to]),
            };
        }
    }
    if let Some(shape) = state.get("shape").and_then(|s| rail_shape(s, &d)) {
        out = out.with("shape", &shape);
    }
    if let Some(o) = state.get("orientation") {
        let parts: Vec<_> = o.split('_').filter_map(Dir::parse).collect();
        if parts.len() == 2 {
            out = out.with("orientation", &format!("{}_{}", d(parts[0]), d(parts[1])));
        }
    }
    out
}

fn rail_shape(shape: &str, d: &impl Fn(Dir) -> Dir) -> Option<String> {
    if let Some(dir) = shape.strip_prefix("ascending_").and_then(Dir::parse) {
        return Some(format!("ascending_{}", d(dir)));
    }
    let (a, b) = shape.split_once('_')?;
    let (a, b) = (d(Dir::parse(a)?), d(Dir::parse(b)?));
    if a.axis() == b.axis() {
        return Some(if a.axis() == crate::Axis::Z { "north_south" } else { "east_west" }.into());
    }
    let (ns, ew) = if a.axis() == crate::Axis::Z { (a, b) } else { (b, a) };
    Some(format!("{ns}_{ew}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> BlockState {
        BlockState::parse(t).unwrap()
    }

    #[test]
    fn rotates_common_properties() {
        assert_eq!(rotate_state(&s("repeater[facing=north]"), Rotation::Cw90), s("repeater[facing=east]"));
        assert_eq!(rotate_state(&s("oak_log[axis=x]"), Rotation::Cw90), s("oak_log[axis=z]"));
        assert_eq!(rotate_state(&s("rail[shape=north_east]"), Rotation::Cw90), s("rail[shape=south_east]"));
        assert_eq!(rotate_state(&s("rail[shape=ascending_west]"), Rotation::Cw90), s("rail[shape=ascending_north]"));
        assert_eq!(
            rotate_state(&s("redstone_wire[east=side,north=up,south=none,west=none]"), Rotation::Cw90),
            s("redstone_wire[east=up,north=none,south=side,west=none]")
        );
        assert_eq!(rotate_state(&s("oak_sign[rotation=15]"), Rotation::Cw90), s("oak_sign[rotation=3]"));
    }

    #[test]
    fn mirrors_doors_and_sides() {
        assert_eq!(
            mirror_state(&s("oak_door[facing=east,hinge=left]"), Mirror::X),
            s("oak_door[facing=west,hinge=right]")
        );
        assert_eq!(
            mirror_state(&s("oak_door[facing=north,hinge=left]"), Mirror::X),
            s("oak_door[facing=north,hinge=right]")
        );
        assert_eq!(mirror_state(&s("chest[facing=north,type=left]"), Mirror::X), s("chest[facing=north,type=right]"));
    }

    #[test]
    fn a_placement_goes_there_and_back() {
        let from = Area::new(Pos::new(-3, 5, 2), Pos::new(4, 6, 12));
        for turn in Turn::all() {
            let p = Placement::new(from, turn, Pos::new(100, -7, -40));
            assert_eq!(p.area().min, Pos::new(100, -7, -40), "{turn:?}");
            for q in from.iter() {
                assert_eq!(p.back(p.pos(q)), q, "{turn:?}");
                let centre = p.point([q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5]);
                let r = p.pos(q);
                assert_eq!(centre, [r.x as f64 + 0.5, r.y as f64, r.z as f64 + 0.5], "{turn:?}");
            }
        }
    }

    #[test]
    fn what_saved_tags_name_turns_with_the_build() {
        use crate::nbt::{from_snbt, path, to_snbt};
        let from = Area::new(Pos::ZERO, Pos::new(3, 3, 3));
        let to = Placement::new(from, Turn::new(Mirror::None, Rotation::Cw90), Pos::ZERO);
        // `PistonMovingBlockEntity.saveAdditional`: `Direction.LEGACY_ID_CODEC` writes a byte.
        let moving = "{facing:5b,blockState:{id:\"minecraft:observer\",properties:{facing:\"east\"}}}";
        let tag = to.block_entity(&from_snbt(moving).unwrap());
        assert_eq!(path(&tag, &["facing"]), Some(&Nbt::Byte(Dir::South.index() as i8)));
        assert!(to_snbt(&tag).contains("facing:\"south\""), "{}", to_snbt(&tag));
        let hive = to.block_entity(&from_snbt("{flower_pos:[I;1,2,0]}").unwrap());
        assert_eq!(to_snbt(&hive), "{flower_pos:[I;3,2,1]}");

        let turned = |id: &str, nbt: &str| {
            let e = crate::volume::Entity { id: id.into(), pos: [0.5; 3], uuid: None, nbt: Some(from_snbt(nbt).unwrap()) };
            to.entity(&e, Style::Exact).nbt.unwrap()
        };
        let bee = turned("bee", "{hive_pos:[I;1,2,0],flower_pos:[I;50,2,0]}");
        assert_eq!(path(&bee, &["hive_pos"]).map(to_snbt).as_deref(), Some("[I;3,2,1]"));
        // A place outside the build stays.
        assert_eq!(path(&bee, &["flower_pos"]).map(to_snbt).as_deref(), Some("[I;50,2,0]"));
        let site = "{Brain:{memories:{\"minecraft:job_site\":{value:{dimension:\"minecraft:overworld\",pos:[I;1,2,0]}}}}}";
        let villager = to_snbt(&turned("villager", site));
        assert!(villager.contains("pos:[I;3,2,1]"), "{villager}");
        let shulker = turned("shulker", "{AttachFace:5b}");
        assert_eq!(path(&shulker, &["AttachFace"]), Some(&Nbt::Byte(Dir::South.index() as i8)));
        let falling = turned("falling_block", "{BlockState:{id:\"minecraft:anvil\",properties:{facing:\"east\"}}}");
        assert!(to_snbt(&falling).contains("facing:\"south\""), "{}", to_snbt(&falling));
    }

    #[test]
    fn yaws_and_vectors_follow_directions() {
        // `Direction.toYRot`: south 0, west 90, north 180, east 270.
        let yaw = |d: Dir| match d {
            Dir::South => 0.0f32,
            Dir::West => 90.0,
            Dir::North => 180.0,
            _ => 270.0,
        };
        for turn in Turn::all() {
            for d in Dir::HORIZONTAL {
                let to = turn.dir(d);
                assert_eq!(turn.yaw(yaw(d)).rem_euclid(360.0), yaw(to), "{turn:?} {d}");
                let v = |d: Dir| [d.vec().x as f64, 0.25, d.vec().z as f64];
                assert_eq!(turn.vector(v(d)), v(to), "{turn:?} {d}");
            }
        }
    }
}

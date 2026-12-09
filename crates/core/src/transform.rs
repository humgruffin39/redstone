//! Turning and mirroring block states and volumes, as the game's `rotate` and `mirror` do.

use crate::{Area, BlockState, Dir, Pos, Volume};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// A turn seen from above.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    #[default]
    None,
    Cw90,
    Cw180,
    Ccw90,
}

/// A mirror. `X` flips east and west; `Z` flips north and south.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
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
            (Mirror::X, Dir::East | Dir::West) | (Mirror::Z, Dir::North | Dir::South) => {
                d.opposite()
            }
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

const SIDES: [&str; 4] = ["north", "east", "south", "west"];

/// Turns one block state.
pub fn rotate_state(state: &BlockState, rot: Rotation) -> BlockState {
    if rot == Rotation::None {
        return state.clone();
    }
    map_state(
        state,
        |d| rot.dir(d),
        |r| (r + 4 * rot.quarter_turns() as i32) % 16,
        false,
    )
}

/// Mirrors one block state.
pub fn mirror_state(state: &BlockState, mirror: Mirror) -> BlockState {
    if mirror == Mirror::None {
        return state.clone();
    }
    let flips = |facing: Option<Dir>| facing.is_some_and(|f| mirror.dir(f) != f);
    let facing = state.get("facing").and_then(Dir::parse);
    let mut out = map_state(
        state,
        |d| mirror.dir(d),
        |r| match mirror {
            Mirror::X => (16 - r) % 16,
            Mirror::Z => (24 - r) % 16,
            Mirror::None => r,
        },
        true,
    );
    // Mirrors `DoorBlock.mirror`, `ChestBlock.mirror` and `StairBlock.mirror`.
    if flips(facing) {
        fn swap(v: &str) -> &str {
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
        for key in ["hinge", "type", "shape"] {
            if let Some(v) = out.get(key).map(str::to_string) {
                out = out.with(key, swap(&v));
            }
        }
    }
    out
}

fn map_state(
    state: &BlockState,
    d: impl Fn(Dir) -> Dir,
    r: impl Fn(i32) -> i32,
    mirror: bool,
) -> BlockState {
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
        return Some(
            if a.axis() == crate::Axis::Z {
                "north_south"
            } else {
                "east_west"
            }
            .into(),
        );
    }
    let (ns, ew) = if a.axis() == crate::Axis::Z {
        (a, b)
    } else {
        (b, a)
    };
    Some(format!("{ns}_{ew}"))
}

/// Mirrors, then turns, a volume about its own minimum corner, keeping that corner where it is.
pub fn transform_volume(v: &Volume, rot: Rotation, mirror: Mirror) -> Volume {
    let map = |p: Pos| rot.pos(mirror.pos(p - v.area.min));
    let corner = map(v.area.min);
    let far = map(v.area.max);
    let shift = Pos::new(corner.x.min(far.x), 0, corner.z.min(far.z));
    let to = |p: Pos| map(p) - shift + v.area.min;
    let mut out = Volume::new(Area::new(to(v.area.min), to(v.area.max)));
    for (p, s) in v.solid() {
        out.set(to(p), rotate_state(&mirror_state(s, mirror), rot));
    }
    out.block_entities = v
        .block_entities
        .iter()
        .map(|(p, n)| (to(*p), n.clone()))
        .collect();
    // A negated axis also moves by one block: a block at 0 spans 0..1 and lands on -1..0.
    let cont = |x: f64, z: f64| -> (f64, f64) {
        let (x, z) = match mirror {
            Mirror::X => (1.0 - x, z),
            Mirror::Z => (x, 1.0 - z),
            Mirror::None => (x, z),
        };
        match rot {
            Rotation::None => (x, z),
            Rotation::Cw90 => (1.0 - z, x),
            Rotation::Cw180 => (1.0 - x, 1.0 - z),
            Rotation::Ccw90 => (z, 1.0 - x),
        }
    };
    out.entities = v
        .entities
        .iter()
        .map(|e| {
            let mut e = e.clone();
            let (x, z) = cont(
                e.pos[0] - v.area.min.x as f64,
                e.pos[2] - v.area.min.z as f64,
            );
            e.pos = [
                x - shift.x as f64 + v.area.min.x as f64,
                e.pos[1],
                z - shift.z as f64 + v.area.min.z as f64,
            ];
            e
        })
        .collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> BlockState {
        BlockState::parse(t).unwrap()
    }

    #[test]
    fn rotates_common_properties() {
        assert_eq!(
            rotate_state(&s("repeater[facing=north]"), Rotation::Cw90),
            s("repeater[facing=east]")
        );
        assert_eq!(
            rotate_state(&s("oak_log[axis=x]"), Rotation::Cw90),
            s("oak_log[axis=z]")
        );
        assert_eq!(
            rotate_state(&s("rail[shape=north_east]"), Rotation::Cw90),
            s("rail[shape=south_east]")
        );
        assert_eq!(
            rotate_state(&s("rail[shape=ascending_west]"), Rotation::Cw90),
            s("rail[shape=ascending_north]")
        );
        assert_eq!(
            rotate_state(
                &s("redstone_wire[east=side,north=up,south=none,west=none]"),
                Rotation::Cw90
            ),
            s("redstone_wire[east=up,north=none,south=side,west=none]")
        );
        assert_eq!(
            rotate_state(&s("oak_sign[rotation=15]"), Rotation::Cw90),
            s("oak_sign[rotation=3]")
        );
    }

    #[test]
    fn mirrors_doors_and_sides() {
        assert_eq!(
            mirror_state(&s("oak_door[facing=east,hinge=left]"), Mirror::X),
            s("oak_door[facing=west,hinge=right]")
        );
        assert_eq!(
            mirror_state(&s("oak_door[facing=north,hinge=left]"), Mirror::X),
            s("oak_door[facing=north,hinge=left]")
        );
    }

    #[test]
    fn volume_keeps_its_corner() {
        let mut v = Volume::new(Area::new(Pos::new(10, 0, 20), Pos::new(12, 0, 20)));
        v.set(Pos::new(10, 0, 20), s("repeater[facing=east]"));
        let t = transform_volume(&v, Rotation::Cw90, Mirror::None);
        assert_eq!(t.area, Area::new(Pos::new(10, 0, 20), Pos::new(10, 0, 22)));
        assert_eq!(t.get(Pos::new(10, 0, 20)), &s("repeater[facing=south]"));
    }
}

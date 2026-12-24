use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::{Add, Sub};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Pos {
    pub const ZERO: Pos = Pos::new(0, 0, 0);

    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Pos { x, y, z }
    }

    pub fn offset(self, dir: Dir) -> Pos {
        self + dir.vec()
    }

    pub fn offset_n(self, dir: Dir, n: i32) -> Pos {
        let v = dir.vec();
        Pos::new(self.x + v.x * n, self.y + v.y * n, self.z + v.z * n)
    }

    pub fn above(self) -> Pos {
        self.offset(Dir::Up)
    }

    pub fn below(self) -> Pos {
        self.offset(Dir::Down)
    }

    pub fn manhattan(self, other: Pos) -> i32 {
        (self.x - other.x).abs() + (self.y - other.y).abs() + (self.z - other.z).abs()
    }

    /// Between the lower corners, or between the middles alike.
    pub fn dist_sqr(self, other: Pos) -> f64 {
        let (x, y, z) = ((self.x - other.x) as f64, (self.y - other.y) as f64, (self.z - other.z) as f64);
        x * x + y * y + z * z
    }
}

impl Add for Pos {
    type Output = Pos;
    fn add(self, o: Pos) -> Pos {
        Pos::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Pos {
    type Output = Pos;
    fn sub(self, o: Pos) -> Pos {
        Pos::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl fmt::Debug for Pos {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "[{}, {}, {}]", self.x, self.y, self.z)
    }
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} {} {}", self.x, self.y, self.z)
    }
}

impl Serialize for Pos {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.x, self.y, self.z].serialize(s)
    }
}

/// `BlockPos` packs x and z into 26 bits.
const FURTHEST: i32 = 1 << 25;

impl<'de> Deserialize<'de> for Pos {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let all @ [x, y, z] = <[i32; 3]>::deserialize(d)?;
        if all.iter().any(|c| !(-FURTHEST..=FURTHEST).contains(c)) {
            return Err(serde::de::Error::custom(format!("[{x}, {y}, {z}] is further out than any block can be")));
        }
        Ok(Pos::new(x, y, z))
    }
}

/// In the game's order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Dir {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Dir {
    pub const ALL: [Dir; 6] = [Dir::Down, Dir::Up, Dir::North, Dir::South, Dir::West, Dir::East];
    /// In the order `Direction.Plane.HORIZONTAL` iterates.
    pub const HORIZONTAL: [Dir; 4] = [Dir::North, Dir::East, Dir::South, Dir::West];

    pub const fn vec(self) -> Pos {
        match self {
            Dir::Down => Pos::new(0, -1, 0),
            Dir::Up => Pos::new(0, 1, 0),
            Dir::North => Pos::new(0, 0, -1),
            Dir::South => Pos::new(0, 0, 1),
            Dir::West => Pos::new(-1, 0, 0),
            Dir::East => Pos::new(1, 0, 0),
        }
    }

    /// `Direction.from3DDataValue`.
    pub const fn from_index(i: usize) -> Dir {
        Dir::ALL[i % 6]
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn opposite(self) -> Dir {
        match self {
            Dir::Down => Dir::Up,
            Dir::Up => Dir::Down,
            Dir::North => Dir::South,
            Dir::South => Dir::North,
            Dir::West => Dir::East,
            Dir::East => Dir::West,
        }
    }

    pub const fn axis(self) -> Axis {
        match self {
            Dir::Down | Dir::Up => Axis::Y,
            Dir::North | Dir::South => Axis::Z,
            Dir::West | Dir::East => Axis::X,
        }
    }

    pub const fn is_horizontal(self) -> bool {
        !matches!(self, Dir::Down | Dir::Up)
    }

    /// Vertical directions are unchanged.
    pub const fn clockwise(self) -> Dir {
        match self {
            Dir::North => Dir::East,
            Dir::East => Dir::South,
            Dir::South => Dir::West,
            Dir::West => Dir::North,
            d => d,
        }
    }

    pub const fn counter_clockwise(self) -> Dir {
        match self {
            Dir::North => Dir::West,
            Dir::West => Dir::South,
            Dir::South => Dir::East,
            Dir::East => Dir::North,
            d => d,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Dir::Down => "down",
            Dir::Up => "up",
            Dir::North => "north",
            Dir::South => "south",
            Dir::West => "west",
            Dir::East => "east",
        }
    }

    pub fn parse(s: &str) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.name() == s)
    }
}

impl fmt::Display for Dir {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for Dir {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Dir {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Dir::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown direction `{s}`")))
    }
}

/// Both corners are inclusive.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Area {
    pub min: Pos,
    pub max: Pos,
}

impl Area {
    pub fn new(a: Pos, b: Pos) -> Self {
        Area {
            min: Pos::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: Pos::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    pub fn at(origin: Pos, size: Pos) -> Self {
        Area { min: origin, max: origin + size - Pos::new(1, 1, 1) }
    }

    pub fn point(p: Pos) -> Self {
        Area { min: p, max: p }
    }

    pub fn size(&self) -> Pos {
        self.max - self.min + Pos::new(1, 1, 1)
    }

    pub fn volume(&self) -> usize {
        let s = self.size();
        (s.x as usize).saturating_mul(s.y as usize).saturating_mul(s.z as usize)
    }

    pub fn contains(&self, p: Pos) -> bool {
        (self.min.x..=self.max.x).contains(&p.x)
            && (self.min.y..=self.max.y).contains(&p.y)
            && (self.min.z..=self.max.z).contains(&p.z)
    }

    pub fn union(&self, o: &Area) -> Area {
        Area::new(
            Pos::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y), self.min.z.min(o.min.z)),
            Pos::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y), self.max.z.max(o.max.z)),
        )
    }

    /// What both cover, or `None` when they are apart.
    pub fn overlap(&self, o: &Area) -> Option<Area> {
        let min = Pos::new(self.min.x.max(o.min.x), self.min.y.max(o.min.y), self.min.z.max(o.min.z));
        let max = Pos::new(self.max.x.min(o.max.x), self.max.y.min(o.max.y), self.max.z.min(o.max.z));
        (min.x <= max.x && min.y <= max.y && min.z <= max.z).then_some(Area { min, max })
    }

    pub fn grow(&self, n: i32) -> Area {
        Area { min: self.min - Pos::new(n, n, n), max: self.max + Pos::new(n, n, n) }
    }

    /// The order litematics use: x fastest, then z, then y.
    pub fn index(&self, p: Pos) -> usize {
        let s = self.size();
        let r = p - self.min;
        (r.y as usize * s.z as usize + r.z as usize) * s.x as usize + r.x as usize
    }

    /// In [`Area::index`] order.
    pub fn iter(&self) -> impl Iterator<Item = Pos> + '_ {
        let (a, b) = (self.min, self.max);
        (a.y..=b.y).flat_map(move |y| (a.z..=b.z).flat_map(move |z| (a.x..=b.x).map(move |x| Pos::new(x, y, z))))
    }
}

impl fmt::Debug for Area {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "[{:?}, {:?}]", self.min, self.max)
    }
}

impl Serialize for Area {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.min, self.max].serialize(s)
    }
}

impl<'de> Deserialize<'de> for Area {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let [a, b] = <[Pos; 2]>::deserialize(d)?;
        Ok(Area::new(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_index_matches_iteration_order() {
        let a = Area::new(Pos::new(3, -2, 5), Pos::new(1, 0, 4));
        for (i, p) in a.iter().enumerate() {
            assert_eq!(a.index(p), i);
        }
        assert_eq!(a.volume(), 18);
    }

    #[test]
    fn a_place_no_block_can_be_at_is_not_read() {
        let whole: Area =
            serde_json::from_str("[[-33554432,-33554432,-33554432],[33554432,33554432,33554432]]").unwrap();
        assert_eq!(whole.volume(), usize::MAX);
        assert!(serde_json::from_str::<Pos>("[2147483647,0,0]").is_err());
        assert!(serde_json::from_str::<Pos>("[0,0,-2147483648]").is_err());
    }

    #[test]
    fn rotation_round_trips() {
        for d in Dir::HORIZONTAL {
            assert_eq!(d.clockwise().counter_clockwise(), d);
            assert_eq!(d.clockwise().clockwise(), d.opposite());
        }
    }
}

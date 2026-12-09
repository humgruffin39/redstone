use crate::nbt::Nbt;
use crate::{Area, BlockState, Pos};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// An entity as stored in a schematic or read from the game.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    /// The entity type, `minecraft:` left out.
    pub id: String,
    pub pos: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// Every saved field, as the game writes it.
    #[serde(default, skip_serializing_if = "Option::is_none", skip_deserializing)]
    pub nbt: Option<Nbt>,
}

/// The blocks, block entities and entities of a box, at absolute positions.
#[derive(Clone, Debug)]
pub struct Volume {
    pub area: Area,
    pub palette: Vec<BlockState>,
    /// Palette indices in `Area::index` order.
    pub blocks: Vec<u32>,
    pub block_entities: BTreeMap<Pos, Nbt>,
    pub entities: Vec<Entity>,
    lookup: HashMap<BlockState, u32>,
}

impl Volume {
    /// A volume of air.
    pub fn new(area: Area) -> Self {
        let air = BlockState::air();
        Volume {
            area,
            palette: vec![air.clone()],
            blocks: vec![0; area.volume()],
            block_entities: BTreeMap::new(),
            entities: Vec::new(),
            lookup: HashMap::from([(air, 0)]),
        }
    }

    pub fn from_parts(area: Area, palette: Vec<BlockState>, blocks: Vec<u32>) -> Self {
        assert_eq!(blocks.len(), area.volume(), "block count does not fit the area");
        let lookup = palette.iter().enumerate().map(|(i, s)| (s.clone(), i as u32)).collect();
        Volume { area, palette, blocks, block_entities: BTreeMap::new(), entities: Vec::new(), lookup }
    }

    pub fn get(&self, p: Pos) -> &BlockState {
        &self.palette[self.blocks[self.area.index(p)] as usize]
    }

    pub fn try_get(&self, p: Pos) -> Option<&BlockState> {
        self.area.contains(p).then(|| self.get(p))
    }

    pub fn set(&mut self, p: Pos, state: BlockState) {
        let id = self.intern(state);
        let i = self.area.index(p);
        self.blocks[i] = id;
    }

    pub fn intern(&mut self, state: BlockState) -> u32 {
        if let Some(&id) = self.lookup.get(&state) {
            return id;
        }
        let id = self.palette.len() as u32;
        self.lookup.insert(state.clone(), id);
        self.palette.push(state);
        id
    }

    /// Every position that is not air, in index order.
    pub fn solid(&self) -> impl Iterator<Item = (Pos, &BlockState)> {
        self.area.iter().zip(&self.blocks).map(|(p, &i)| (p, &self.palette[i as usize])).filter(|(_, s)| !s.is_air())
    }

    pub fn count_solid(&self) -> usize {
        self.solid().count()
    }

    /// The same contents moved so that the box starts at `origin`.
    pub fn moved_to(&self, origin: Pos) -> Volume {
        let d = origin - self.area.min;
        let mut v = self.clone();
        v.area = Area::at(origin, self.area.size());
        v.block_entities = self.block_entities.iter().map(|(p, n)| (*p + d, n.clone())).collect();
        for e in &mut v.entities {
            e.pos = [e.pos[0] + d.x as f64, e.pos[1] + d.y as f64, e.pos[2] + d.z as f64];
        }
        v
    }

    /// The part of the volume inside `area` (clipped to the volume's own box).
    pub fn crop(&self, area: Area) -> Volume {
        let min =
            Pos::new(area.min.x.max(self.area.min.x), area.min.y.max(self.area.min.y), area.min.z.max(self.area.min.z));
        let max =
            Pos::new(area.max.x.min(self.area.max.x), area.max.y.min(self.area.max.y), area.max.z.min(self.area.max.z));
        let area = Area::new(min, max);
        let mut v = Volume::new(area);
        for p in area.iter() {
            v.set(p, self.get(p).clone());
        }
        v.block_entities = self
            .block_entities
            .range(min..=max)
            .filter(|(p, _)| area.contains(**p))
            .map(|(p, n)| (*p, n.clone()))
            .collect();
        let inside = |e: &&Entity| {
            area.contains(Pos::new(e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32))
        };
        v.entities = self.entities.iter().filter(inside).cloned().collect();
        v
    }

    /// Copies every block, block entity and entity of `other` that lies in this volume's box.
    pub fn paste(&mut self, other: &Volume) {
        let mine = self.area;
        for p in other.area.iter().filter(|p| mine.contains(*p)) {
            self.set(p, other.get(p).clone());
            self.block_entities.remove(&p);
        }
        for (p, n) in &other.block_entities {
            if self.area.contains(*p) {
                self.block_entities.insert(*p, n.clone());
            }
        }
        self.entities.extend(other.entities.iter().cloned());
    }

    /// The smallest box holding every non-air block, or `None` when there is none.
    pub fn bounds(&self) -> Option<Area> {
        self.solid().map(|(p, _)| Area::point(p)).reduce(|a, b| a.union(&b))
    }

    /// How many of each block state there are, air left out, most common first.
    pub fn counts(&self) -> Vec<(BlockState, usize)> {
        let mut n = vec![0usize; self.palette.len()];
        for &i in &self.blocks {
            n[i as usize] += 1;
        }
        let mut out: Vec<_> = self.palette.iter().cloned().zip(n).filter(|(s, c)| *c > 0 && !s.is_air()).collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }
}

/// One position where two volumes differ.
#[derive(Clone, Debug, Serialize)]
pub struct Difference {
    pub pos: Pos,
    pub expected: BlockState,
    pub actual: BlockState,
}

/// Compares `actual` against `expected` over the box of `expected`, ignoring the named properties.
pub fn diff(expected: &Volume, actual: &Volume, ignore: &[&str]) -> Vec<Difference> {
    let mut out = Vec::new();
    for p in expected.area.iter() {
        let e = expected.get(p);
        let a = actual.try_get(p).cloned().unwrap_or_else(BlockState::air);
        if e == &a {
            continue;
        }
        if !ignore.is_empty() && e.name == a.name && e.clone().without(ignore) == a.clone().without(ignore) {
            continue;
        }
        out.push(Difference { pos: p, expected: e.clone(), actual: a });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_and_diff() {
        let area = Area::new(Pos::new(0, 0, 0), Pos::new(2, 1, 2));
        let mut a = Volume::new(area);
        a.set(Pos::new(1, 1, 1), BlockState::parse("repeater[powered=true]").unwrap());
        let mut b = a.clone();
        b.set(Pos::new(1, 1, 1), BlockState::parse("repeater[powered=false]").unwrap());
        assert_eq!(diff(&a, &b, &[]).len(), 1);
        assert!(diff(&a, &b, &["powered"]).is_empty());
        assert_eq!(a.bounds(), Some(Area::point(Pos::new(1, 1, 1))));
        assert_eq!(a.moved_to(Pos::new(10, 0, 0)).get(Pos::new(11, 1, 1)).short_name(), "repeater");
    }
}

#[cfg(test)]
mod crop_tests {
    use super::*;

    #[test]
    fn crop_and_paste_give_back_the_same_volume() {
        let area = Area::new(Pos::new(0, 0, 0), Pos::new(9, 4, 6));
        let mut v = Volume::new(area);
        for (i, p) in area.iter().enumerate() {
            if i % 3 == 0 {
                v.set(p, BlockState::parse(if i % 2 == 0 { "stone" } else { "dirt" }).unwrap());
            }
        }
        let mut out = Volume::new(area);
        for x in [0, 4, 8] {
            out.paste(&v.crop(Area::new(Pos::new(x, 0, 0), Pos::new(x + 3, 4, 6))));
        }
        assert!(area.iter().all(|p| out.get(p) == v.get(p)));
    }
}

//! Where somebody can stand and walk in a design at rest.

use super::Machine;
use super::runs::Runs;
use rdk_core::data::flags;
use rdk_core::{Area, Dir, Pos};
use std::collections::BTreeSet;

pub struct Reach<'a> {
    m: &'a Machine<'a>,
    runs: &'a Runs,
}

impl<'a> Reach<'a> {
    pub fn new(m: &'a Machine, runs: &'a Runs) -> Reach<'a> {
        Reach { m, runs }
    }

    fn open(&self, p: Pos) -> bool {
        let sim = self.runs.rest.simulator().expect("a simulated world");
        let s = self.m.data.state(sim.get(p + self.runs.rest.origin()));
        s.has(flags::EMPTY_COLLISION) && s.fluid.is_empty()
    }

    /// Whether there is a floor and room for a person; around the design the ground is the floor.
    fn stand(&self, p: Pos) -> bool {
        let area = self.m.design.area;
        let beside = !area.contains(Pos::new(p.x, area.min.y, p.z)) && (0..2).contains(&(p.y - area.min.y));
        (beside || (area.contains(p.below()) && !self.open(p.below()))) && self.open(p) && self.open(p.above())
    }

    /// Where somebody gets in so many steps from any of these places, one block up or down at each.
    fn walk(&self, from: impl Iterator<Item = Pos>, steps: usize) -> BTreeSet<Pos> {
        let around = self.m.design.area.grow(1);
        let mut edge: Vec<Pos> = from.filter(|p| self.stand(*p)).collect();
        let mut room: BTreeSet<Pos> = edge.iter().copied().collect();
        for _ in 0..steps {
            let next = edge.iter().flat_map(|p| Dir::HORIZONTAL.map(|d| p.offset(d)));
            let next = next.flat_map(|q| [q, q.above(), q.below()]);
            edge = next.filter(|q| around.contains(*q) && self.stand(*q) && room.insert(*q)).collect();
        }
        room
    }

    /// The places from which an input is worked, and those around them.
    pub fn room(&self, input: Pos, steps: usize) -> BTreeSet<Pos> {
        let by = [0, -1, -2].into_iter().flat_map(|y| {
            let sides = Dir::HORIZONTAL.map(|d| Pos::ZERO.offset(d));
            [Pos::ZERO].into_iter().chain(sides).map(move |s| input + s + Pos::new(0, y, 0))
        });
        self.walk(by, steps)
    }

    /// Where somebody gets who comes from beside the design or works its inputs.
    pub fn all(&self, steps: usize) -> BTreeSet<Pos> {
        let area = self.m.design.area;
        let (low, y) = (area.min, area.min.y);
        let base = Area::new(Pos::new(low.x - 1, y, low.z - 1), Pos::new(area.max.x + 1, y + 1, area.max.z + 1));
        let ring = base.iter().filter(|p| !area.contains(Pos::new(p.x, area.min.y, p.z)));
        let mut all = self.walk(ring, steps);
        for i in &self.runs.inputs {
            all.extend(self.room(i.at, steps));
        }
        all
    }
}

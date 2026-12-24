//! Only a world with the redstone experiment gives its updates an orientation. Elsewhere they carry
//! `None`, and nothing is drawn for them.

use crate::Sim;
use crate::random::LegacyRandom;
use rdk_core::{Axis, Dir};

#[derive(Clone, Copy, Debug)]
pub struct Orientation {
    up: Dir,
    front: Dir,
    /// The side bias, which is left if false.
    right: bool,
    /// Whether chance still decides `up` and `front`; the game does not track this.
    up_drawn: bool,
    front_drawn: bool,
}

const COUNT: i32 = 48;

impl Orientation {
    pub(crate) fn from_index(i: usize) -> Orientation {
        let up = Dir::from_index(i >> 3);
        // `AxisDirection` counts positive first.
        let [positive, negative] = match (up.axis(), i >> 2 & 1) {
            (Axis::Y, 1) | (Axis::Z, 0) => [Dir::East, Dir::West],
            (Axis::Y, _) | (Axis::X, 0) => [Dir::South, Dir::North],
            _ => [Dir::Up, Dir::Down],
        };
        let front = if i >> 1 & 1 == 0 { positive } else { negative };
        Orientation { up, front, right: i & 1 == 1, up_drawn: false, front_drawn: false }
    }

    fn random(random: &mut LegacyRandom) -> Orientation {
        let o = Orientation::from_index(random.next_int(COUNT) as usize);
        Orientation { up_drawn: true, front_drawn: true, ..o }
    }

    #[cfg(test)]
    pub(crate) fn index(self) -> usize {
        assert_ne!(self.up.axis(), self.front.axis());
        let key = match self.up.axis() {
            Axis::Y => (self.front.axis() == Axis::X) as usize,
            _ => (self.front.axis() == Axis::Y) as usize,
        };
        let negative = matches!(self.front, Dir::Down | Dir::North | Dir::West) as usize;
        (((self.up.index() << 2) + (key << 1 | negative)) << 1) + self.right as usize
    }

    pub(crate) fn with_front(self, front: Dir) -> Orientation {
        let turned = front.axis() == self.up.axis();
        let up = match front {
            f if f == self.up => self.front.opposite(),
            _ if turned => self.front,
            _ => self.up,
        };
        let up_drawn = self.up_drawn || (turned && self.front_drawn);
        Orientation { up, front, up_drawn, front_drawn: false, ..self }
    }

    pub(crate) fn with_up(self, up: Dir) -> Orientation {
        let turned = up.axis() == self.front.axis();
        let front = match up {
            u if u == self.front => self.up.opposite(),
            _ if turned => self.up,
            _ => self.front,
        };
        let front_drawn = self.front_drawn || (turned && self.up_drawn);
        Orientation { up, front, up_drawn: false, front_drawn, ..self }
    }

    pub(crate) fn with_front_preserve_up(self, front: Dir) -> Orientation {
        if front.axis() == self.up.axis() { self } else { self.with_front(front) }
    }

    pub(crate) fn with_left_bias(self) -> Orientation {
        Orientation { right: false, ..self }
    }

    pub(crate) fn front_is_drawn(self) -> bool {
        self.front_drawn
    }

    fn side(self) -> Dir {
        let (f, u) = (self.front.vec(), self.up.vec());
        let cross = (f.y * u.z - f.z * u.y, f.z * u.x - f.x * u.z, f.x * u.y - f.y * u.x);
        let right = match cross {
            (1, _, _) => Dir::East,
            (-1, _, _) => Dir::West,
            (_, 1, _) => Dir::Up,
            (_, -1, _) => Dir::Down,
            (_, _, 1) => Dir::South,
            _ => Dir::North,
        };
        if self.right { right } else { right.opposite() }
    }

    /// Back, front, side, other side, down, up.
    pub(crate) fn directions(self) -> [Dir; 6] {
        let side = self.side();
        [self.front.opposite(), self.front, side, side.opposite(), self.up.opposite(), self.up]
    }

    /// The directions off the axis of `up`, which may be vertical in the world.
    pub(crate) fn horizontal(self) -> [Dir; 4] {
        let [back, front, side, other, _, _] = self.directions();
        [back, front, side, other]
    }

    /// The directions on the axis of `up`, which may be horizontal in the world.
    pub(crate) fn vertical(self) -> [Dir; 2] {
        [self.up.opposite(), self.up]
    }
}

impl Sim {
    pub(crate) fn initial_orientation(&mut self, front: Option<Dir>, up: Option<Dir>) -> Option<Orientation> {
        if !self.rules.redstone_experiments {
            return None;
        }
        let mut o = Orientation::random(&mut self.random).with_left_bias();
        if let Some(up) = up {
            o = o.with_up(up);
        }
        if let Some(front) = front {
            o = o.with_front(front);
        }
        Some(o)
    }

    /// `ExperimentalRedstoneWireEvaluator.getInitialOrientation`.
    pub(crate) fn wire_orientation(&mut self, from: Option<Orientation>) -> Orientation {
        let o = from.unwrap_or_else(|| Orientation::random(&mut self.random));
        o.with_up(Dir::Up).with_left_bias()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Dir::*;

    fn of(up: Dir, front: Dir) -> Orientation {
        Orientation { up, front, right: false, up_drawn: false, front_drawn: false }
    }

    #[test]
    fn every_index_gives_the_orientation_the_game_files_under_it() {
        for i in 0..48 {
            assert_eq!(Orientation::from_index(i).index(), i);
        }
    }

    #[test]
    fn directions_run_back_front_side_other_side_down_up() {
        // North cross up is east, so the left side is west.
        assert_eq!(of(Up, North).directions(), [South, North, West, East, Down, Up]);
        assert_eq!(of(Up, East).directions(), [West, East, North, South, Down, Up]);
        assert_eq!(Orientation { right: true, ..of(Up, East) }.horizontal(), [West, East, South, North]);
        assert_eq!(of(East, Up).directions(), [Down, Up, South, North, West, East]);
        assert_eq!(of(East, Up).vertical(), [West, East]);
    }

    #[test]
    fn turning_onto_the_other_axis_swaps_front_and_up() {
        let pair = |o: Orientation| (o.up, o.front);
        assert_eq!(pair(of(Up, North).with_front(West)), (Up, West));
        assert_eq!(pair(of(Up, North).with_front(Up)), (South, Up));
        assert_eq!(pair(of(Up, North).with_front(Down)), (North, Down));
        assert_eq!(pair(of(Up, North).with_up(North)), (North, Down));
        assert_eq!(pair(of(Up, North).with_up(South)), (South, Up));
        assert_eq!(pair(of(Up, North).with_front_preserve_up(Down)), (Up, North));
    }

    #[test]
    fn chance_decides_only_what_nobody_set() {
        let mut r = LegacyRandom::new(5);
        for _ in 0..200 {
            let o = Orientation::random(&mut r);
            assert!(!o.with_front(East).with_up(Up).front_is_drawn());
            assert!(o.with_front(Down).with_up(Up).front_is_drawn());
            assert!(o.with_up(Up).front_is_drawn());
            assert_eq!(o.with_front(East).with_up(Up).front, East);
        }
    }
}

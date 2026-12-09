//! Nether portals, as `PortalShape`: the frame found around a spot, the portal blocks a fire lit
//! inside an empty frame becomes, and a portal block going out when its frame is no longer whole.

use crate::Sim;
use crate::level::flag;
use rdk_core::data::StateId;
use rdk_core::{Axis, Dir, Pos};

/// `PortalShape`.
pub(crate) struct Shape {
    axis: Axis,
    portal_blocks: i32,
    right: Dir,
    bottom_left: Pos,
    width: i32,
    height: i32,
}

impl Shape {
    pub(crate) fn valid(&self) -> bool {
        (2..=21).contains(&self.width) && (3..=21).contains(&self.height)
    }

    pub(crate) fn complete(&self) -> bool {
        self.valid() && self.portal_blocks == self.width * self.height
    }
}

fn offset(p: Pos, d: Dir, n: i32) -> Pos {
    let v = Pos::new(0, 0, 0).offset(d);
    Pos::new(p.x + v.x * n, p.y + v.y * n, p.z + v.z * n)
}

impl Sim {
    fn frame(&self, s: StateId) -> bool {
        self.p.info(s).has_tag("minecraft:nether_portal_frame")
    }

    /// `PortalShape.isEmpty`.
    fn portal_empty(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        self.is_air(s) || info.has_tag("minecraft:fire") || info.id == "minecraft:nether_portal"
    }

    fn edge_above_frame(&self, pos: Pos, d: Dir) -> i32 {
        for w in 0..=21 {
            let at = offset(pos, d, w);
            let s = self.get(at);
            if !self.portal_empty(s) {
                return if self.frame(s) { w } else { 0 };
            }
            if !self.frame(self.get(at.below())) {
                break;
            }
        }
        0
    }

    /// `PortalShape.findAnyShape`.
    pub(crate) fn find_portal_shape(&self, pos: Pos, axis: Axis) -> Shape {
        let right = if axis == Axis::X { Dir::West } else { Dir::South };
        let none = |bottom_left| Shape { axis, portal_blocks: 0, right, bottom_left, width: 0, height: 0 };
        // `calculateBottomLeft`.
        let min_y = (self.p.data.settings.min_y).max(pos.y - 21);
        let mut p = pos;
        while p.y > min_y && self.portal_empty(self.get(p.below())) {
            p = p.below();
        }
        let edge = self.edge_above_frame(p, right.opposite()) - 1;
        if edge < 0 {
            return none(pos);
        }
        let bottom_left = offset(p, right.opposite(), edge);
        let width = self.edge_above_frame(bottom_left, right);
        if !(2..=21).contains(&width) {
            return none(bottom_left);
        }
        // `getDistanceUntilTop`, counting the portal blocks inside.
        let mut count = 0;
        let mut height = 21;
        'rows: for h in 0..21 {
            let row = offset(bottom_left, Dir::Up, h);
            if !self.frame(self.get(offset(row, right, -1))) || !self.frame(self.get(offset(row, right, width))) {
                height = h;
                break;
            }
            for i in 0..width {
                let s = self.get(offset(row, right, i));
                if !self.portal_empty(s) {
                    height = h;
                    break 'rows;
                }
                if self.p.info(s).id == "minecraft:nether_portal" {
                    count += 1;
                }
            }
        }
        let top = (0..width).all(|i| self.frame(self.get(offset(offset(bottom_left, Dir::Up, height), right, i))));
        let height = if (3..=21).contains(&height) && top { height } else { 0 };
        Shape { axis, portal_blocks: count, right, bottom_left, width, height }
    }

    /// `PortalShape.findEmptyPortalShape`: the preferred axis first, then the other.
    pub(crate) fn find_empty_portal(&self, pos: Pos, preferred: Axis) -> Option<Shape> {
        let other = if preferred == Axis::X { Axis::Z } else { Axis::X };
        [preferred, other].into_iter().map(|a| self.find_portal_shape(pos, a)).find(|s| s.valid() && s.portal_blocks == 0)
    }

    /// `PortalShape.createPortalBlocks`.
    pub(crate) fn create_portal_blocks(&mut self, shape: &Shape) {
        let Some(b) = self.p.data.block_index("minecraft:nether_portal") else { return };
        let axis = if shape.axis == Axis::X { "x" } else { "z" };
        let portal = self.p.data.with(self.p.default_of(b), "axis", axis);
        // `BlockPos.betweenClosed` runs x fastest, then y, then z.
        let a = shape.bottom_left;
        let c = offset(offset(a, Dir::Up, shape.height - 1), shape.right, shape.width - 1);
        for z in a.z.min(c.z)..=a.z.max(c.z) {
            for y in a.y.min(c.y)..=a.y.max(c.y) {
                for x in a.x.min(c.x)..=a.x.max(c.x) {
                    self.set_block(Pos::new(x, y, z), portal, flag::CLIENTS | flag::KNOWN_SHAPE);
                }
            }
        }
    }

    /// `NetherPortalBlock.updateShape`: out when a frame side or a portal neighbour on its own
    /// plane goes and the frame is no longer whole.
    pub(crate) fn portal_update_shape(&self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> StateId {
        let axis = if self.p.data.get(s, "axis") == Some("z") { Axis::Z } else { Axis::X };
        let wrong = axis != dir.axis() && dir.axis() != Axis::Y;
        if !wrong && !self.is(ns, self.block(s)) && !self.find_portal_shape(pos, axis).complete() { self.air() } else { s }
    }
}

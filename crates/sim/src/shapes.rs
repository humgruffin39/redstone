//! Blocks whose shape follows their neighbours: fences, panes and bars, walls, stairs, chests and
//! snowy ground. Each mirrors the block's `updateShape` and `getStateForPlacement`.

use crate::Sim;
use crate::blocks::{Kind, P};
use rdk_core::data::{StateId, Support};
use rdk_core::{Dir, Pos};

/// The property for a horizontal side.
fn side(d: Dir) -> P {
    match d {
        Dir::North => P::North,
        Dir::East => P::East,
        Dir::South => P::South,
        _ => P::West,
    }
}

const SIDES: [Dir; 4] = [Dir::North, Dir::East, Dir::South, Dir::West];

/// The property for any face of a `MultifaceBlock`.
fn face(d: Dir) -> P {
    match d {
        Dir::Up => P::Up,
        Dir::Down => P::Down,
        d => side(d),
    }
}

impl Sim {
    /// `ScaffoldingBlock.getDistance`.
    pub(crate) fn scaffolding_distance(&self, pos: Pos) -> u32 {
        let below = self.get(pos.below());
        let mut distance = 7;
        if self.p.kind(below) == Kind::Scaffolding {
            distance = self.p.index(below, P::Distance);
        } else if self.sturdy_pos(pos.below(), Dir::Up, Support::Full) {
            return 0;
        }
        for d in SIDES {
            let n = self.get(pos.offset(d));
            if self.p.kind(n) == Kind::Scaffolding {
                distance = distance.min(self.p.index(n, P::Distance) + 1);
                if distance == 1 {
                    break;
                }
            }
        }
        distance
    }

    /// `ScaffoldingBlock.tick`: works out its distance again, and falls or breaks at 7.
    pub(crate) fn scaffolding_tick(&mut self, s: StateId, pos: Pos) {
        let distance = self.scaffolding_distance(pos);
        let bottom = distance > 0 && self.p.kind(self.get(pos.below())) != Kind::Scaffolding;
        let new = self.p.with_flag(self.p.with_index(s, P::Distance, distance), P::Bottom, bottom);
        if distance == 7 {
            if self.p.index(s, P::Distance) == 7 {
                self.fall(new, pos);
            } else {
                self.destroy_block(pos, true, 512);
            }
        } else if new != s {
            self.set_block(pos, new, crate::level::flag::ALL);
        }
    }

    /// `MultifaceBlock.canAttachTo`: a full face of its support or collision shape.
    pub(crate) fn multiface_can_attach(&self, toward: Dir, n: Pos) -> bool {
        // A moving piston's support and collision shapes are both its block entity's.
        if self.sturdy_pos(n, toward.opposite(), Support::Full) {
            return true;
        }
        let ns = self.get(n);
        if self.p.kind(ns) == Kind::MovingPiston {
            return false;
        }
        match self.p.data.state(ns).collision {
            rdk_core::data::Collision::Block => true,
            rdk_core::data::Collision::Empty => false,
            rdk_core::data::Collision::Shape { faces, .. } => {
                self.p.data.faces[faces[toward.opposite() as usize] as usize].iter().all(|r| *r == 0xffff)
            }
        }
    }

    /// `MultifaceBlock.updateShape`: a face whose block is gone comes off, and with none left
    /// the block goes.
    pub(crate) fn multiface_update_shape(&self, s: StateId, dir: Dir, npos: Pos) -> StateId {
        let any = |s: StateId| Dir::ALL.iter().any(|d| self.p.has(s, face(*d)) && self.p.flag(s, face(*d)));
        if !any(s) {
            return self.air();
        }
        if self.p.has(s, face(dir)) && self.p.flag(s, face(dir)) && !self.multiface_can_attach(dir, npos) {
            let n = self.p.with_flag(s, face(dir), false);
            return if any(n) { n } else { self.air() };
        }
        s
    }

    /// `Block.isExceptionForConnection`.
    fn exception_for_connection(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        info.is_a("LeavesBlock")
            || matches!(
                info.id.as_str(),
                "minecraft:barrier"
                    | "minecraft:carved_pumpkin"
                    | "minecraft:jack_o_lantern"
                    | "minecraft:melon"
                    | "minecraft:pumpkin"
            )
            || info.has_tag("minecraft:shulker_boxes")
    }

    fn tagged(&self, s: StateId, tag: &str) -> bool {
        self.p.info(s).has_tag(tag)
    }

    /// `FenceGateBlock.connectsToDirection`.
    fn gate_connects(&self, s: StateId, face: Dir) -> bool {
        self.p.kind(s) == Kind::FenceGate && self.p.dir(s, P::Facing).axis() == face.clockwise().axis()
    }

    /// Whether the block at `n`, seen from `pos` toward `d`, takes a connection from a block of `kind`.
    /// A moving block counts by its block entity's shape, as `isFaceSturdy` reads it.
    fn connects(&self, me: StateId, n: StateId, at: Pos, d: Dir) -> bool {
        let face = d.opposite();
        let n_pos = at.offset(d);
        let sturdy = if self.get(n_pos) == n {
            self.sturdy_pos(n_pos, face, Support::Full)
        } else {
            self.sturdy(n, face, Support::Full)
        };
        let solid = !self.exception_for_connection(n) && sturdy;
        match self.p.kind(me) {
            Kind::Fence => {
                let same = self.tagged(n, "minecraft:fences")
                    && self.tagged(n, "minecraft:wooden_fences") == self.tagged(me, "minecraft:wooden_fences");
                solid || same || self.gate_connects(n, face)
            }
            Kind::Bars => solid || self.p.kind(n) == Kind::Bars || self.tagged(n, "minecraft:walls"),
            Kind::Wall => {
                self.tagged(n, "minecraft:walls")
                    || solid
                    || self.p.kind(n) == Kind::Bars
                    || self.gate_connects(n, face)
            }
            _ => false,
        }
    }

    /// What the bottom face of the outline (`getShape`) of `s` covers, as
    /// [`rdk_core::data::StateInfo::cover`] tells it for the collision shape: `WallBlock`'s test
    /// shapes for the post and the north, east, south and west sides, by pixel.
    fn outline_cover(&self, s: StateId, pos: Pos) -> u8 {
        let boxes = self.outline_boxes(s, pos, None);
        let covered = |[x0, z0, x1, z1]: [i32; 4]| {
            (x0..x1).all(|x| {
                (z0..z1).all(|z| {
                    let (x, z) = ((x as f64 + 0.5) / 16.0, (z as f64 + 0.5) / 16.0);
                    boxes.iter().any(|b| b[1] < 1.0e-7 && b[0] < x && x < b[3] && b[2] < z && z < b[5])
                })
            })
        };
        [[7, 7, 9, 9], [7, 0, 9, 9], [7, 7, 16, 9], [7, 7, 9, 16], [0, 7, 9, 9]]
            .into_iter()
            .enumerate()
            .fold(0, |bits, (i, r)| if covered(r) { bits | 1 << i } else { bits })
    }

    /// `WallBlock.updateShape(level, state, topPos, top, north, east, south, west)` for a wall at
    /// `at`.
    fn wall_shape(&self, s: StateId, at: Pos, top: StateId, conn: [bool; 4]) -> StateId {
        let p = &self.p;
        let cover = if self.tagged(top, "minecraft:wall_side_shape_override") {
            self.outline_cover(top, at.above())
        } else {
            p.data.state(top).cover
        };
        let mut s = s;
        for (i, d) in SIDES.into_iter().enumerate() {
            let v = if !conn[i] {
                "none"
            } else if cover & (2 << i) != 0 {
                "tall"
            } else {
                "low"
            };
            s = p.with_text(s, side(d), v);
        }
        let text = |d: Dir| p.text(s, side(d));
        let none = |d: Dir| text(d) == "none";
        let tall = |d: Dir| text(d) == "tall";
        let top_post = p.kind(top) == Kind::Wall && p.flag(top, P::Up);
        let corner = (none(Dir::North) && none(Dir::South) && none(Dir::West) && none(Dir::East))
            || none(Dir::North) != none(Dir::South)
            || none(Dir::West) != none(Dir::East);
        let post = if top_post || corner {
            true
        } else if (tall(Dir::North) && tall(Dir::South)) || (tall(Dir::East) && tall(Dir::West)) {
            false
        } else {
            self.tagged(top, "minecraft:wall_post_override") || cover & 1 != 0
        };
        p.with_flag(s, P::Up, post)
    }

    /// `StairBlock.getStairsShape`.
    fn stairs_shape(&self, s: StateId, pos: Pos) -> &'static str {
        let p = &self.p;
        let facing = p.dir(s, P::Facing);
        let half = p.text(s, P::Half);
        let stairs = |q: StateId| p.kind(q) == Kind::Stairs;
        let can_take = |d: Dir| {
            let n = self.get(pos.offset(d));
            !stairs(n) || p.dir(n, P::Facing) != facing || p.text(n, P::Half) != half
        };
        let behind = self.get(pos.offset(facing));
        if stairs(behind) && p.text(behind, P::Half) == half {
            let bf = p.dir(behind, P::Facing);
            if bf.axis() != facing.axis() && can_take(bf.opposite()) {
                return if bf == facing.counter_clockwise() { "outer_left" } else { "outer_right" };
            }
        }
        let front = self.get(pos.offset(facing.opposite()));
        if stairs(front) && p.text(front, P::Half) == half {
            let ff = p.dir(front, P::Facing);
            if ff.axis() != facing.axis() && can_take(ff) {
                return if ff == facing.counter_clockwise() { "inner_left" } else { "inner_right" };
            }
        }
        "straight"
    }

    /// `ChestBlock.getConnectedDirection`.
    pub(crate) fn chest_partner_dir(&self, s: StateId) -> Dir {
        let f = self.p.dir(s, P::Facing);
        if self.p.text(s, P::Type) == "left" { f.clockwise() } else { f.counter_clockwise() }
    }

    /// The new state of a shape-following block after its neighbour toward `dir` became `ns`, or
    /// `None` for blocks this module does not handle.
    pub(crate) fn follow_shape(&mut self, s: StateId, pos: Pos, dir: Dir, ns: StateId) -> Option<StateId> {
        let p = self.p.clone();
        let kind = p.kind(s);
        let out = match kind {
            Kind::Fence | Kind::Bars => {
                if dir.is_horizontal() {
                    p.with_flag(s, side(dir), self.connects(s, ns, pos, dir))
                } else {
                    s
                }
            }
            Kind::Wall => match dir {
                Dir::Down => s,
                Dir::Up => {
                    let conn = SIDES.map(|d| p.text(s, side(d)) != "none");
                    self.wall_shape(s, pos, ns, conn)
                }
                _ => {
                    let conn = SIDES
                        .map(|d| if d == dir { self.connects(s, ns, pos, d) } else { p.text(s, side(d)) != "none" });
                    self.wall_shape(s, pos, self.get(pos.above()), conn)
                }
            },
            Kind::Stairs => {
                if dir.is_horizontal() {
                    p.with_text(s, P::Shape, self.stairs_shape(s, pos))
                } else {
                    s
                }
            }
            Kind::Chest => {
                if p.block(ns) == p.block(s) && dir.is_horizontal() {
                    let nt = p.text(ns, P::Type);
                    if p.text(s, P::Type) == "single"
                        && nt != "single"
                        && p.dir(s, P::Facing) == p.dir(ns, P::Facing)
                        && self.chest_partner_dir(ns) == dir.opposite()
                    {
                        p.with_text(s, P::Type, if nt == "left" { "right" } else { "left" })
                    } else {
                        s
                    }
                } else if p.text(s, P::Type) != "single" && self.chest_partner_dir(s) == dir {
                    p.with_text(s, P::Type, "single")
                } else {
                    s
                }
            }
            Kind::Snowy => {
                if dir == Dir::Up {
                    p.with_flag(s, P::Snowy, self.tagged(ns, "minecraft:snow"))
                } else {
                    s
                }
            }
            _ => return None,
        };
        Some(out)
    }

    /// `getStateForPlacement` of shape-following blocks: `base` with its connections worked out.
    /// `face` is the face clicked, `horizontal` the way the player faces, `top_half` whether the
    /// click asks for the upper half, `sneak` whether the player sneaks.
    pub(crate) fn shape_placement(
        &self,
        base: StateId,
        pos: Pos,
        face: Dir,
        horizontal: Dir,
        top_half: bool,
        sneak: bool,
    ) -> Option<StateId> {
        let p = &self.p;
        let s = match p.kind(base) {
            Kind::Fence | Kind::Bars => SIDES
                .into_iter()
                .fold(base, |s, d| p.with_flag(s, side(d), self.connects(base, self.get(pos.offset(d)), pos, d))),
            Kind::Wall => {
                let conn = SIDES.map(|d| self.connects(base, self.get(pos.offset(d)), pos, d));
                self.wall_shape(base, pos, self.get(pos.above()), conn)
            }
            Kind::Stairs => {
                let s = p.with_dir(base, P::Facing, horizontal);
                let s = p.with_text(s, P::Half, if top_half { "top" } else { "bottom" });
                p.with_text(s, P::Shape, self.stairs_shape(s, pos))
            }
            Kind::Chest => {
                let mut facing = horizontal.opposite();
                let mut ty = "single";
                if face.is_horizontal()
                    && sneak
                    && let Some(nf) = self.chest_partner_facing(base, pos, face.opposite())
                    && nf.axis() != face.axis()
                {
                    facing = nf;
                    ty = if nf.counter_clockwise() == face.opposite() { "right" } else { "left" };
                }
                if ty == "single" && !sneak {
                    ty = self.chest_type(base, pos, facing);
                }
                p.with_text(p.with_dir(base, P::Facing, facing), P::Type, ty)
            }
            Kind::Snowy => p.with_flag(base, P::Snowy, self.tagged(self.get(pos.above()), "minecraft:snow")),
            _ => return None,
        };
        Some(s)
    }

    /// `ChestBlock.candidatePartnerFacing`: the way a single chest that `chest` can join faces,
    /// the way `d` from `pos`. Copper chests join any copper chest, others their own kind.
    fn chest_partner_facing(&self, chest: StateId, pos: Pos, d: Dir) -> Option<Dir> {
        let n = self.get(pos.offset(d));
        let joins =
            if self.p.info(chest).is_a("CopperChestBlock") { self.copper_chest_connects(n) } else { self.p.block(n) == self.p.block(chest) };
        (joins && self.p.text(n, P::Type) == "single").then(|| self.p.dir(n, P::Facing))
    }

    /// `ChestBlock.getChestType` for `chest` put at `pos` facing `facing`.
    pub(crate) fn chest_type(&self, chest: StateId, pos: Pos, facing: Dir) -> &'static str {
        if self.chest_partner_facing(chest, pos, facing.clockwise()) == Some(facing) {
            "left"
        } else if self.chest_partner_facing(chest, pos, facing.counter_clockwise()) == Some(facing) {
            "right"
        } else {
            "single"
        }
    }
}

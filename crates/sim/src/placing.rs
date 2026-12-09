//! How a player's click becomes a block: `BlockPlaceContext`, `BlockItem.getPlacementState` and each
//! block's `getStateForPlacement`, and the bench player's search over clicks for the one that comes
//! closest to a wanted state (`rdk.Actor.place`).

use crate::Sim;
use crate::blocks::{Kind, P};
use rdk_core::data::{StateId, flags};
use rdk_core::{Axis, Dir, Pos, StatePattern};

/// One way of clicking to put a block at a place: the block clicked, its face, where on it, and
/// where the player looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    /// The block clicked: the support, or the empty place itself when nothing is there to click.
    pub clicked: Pos,
    /// The face clicked, pointing from `clicked` toward the new block.
    pub face: Dir,
    pub hit: [f64; 3],
    /// Where the player looks, and how far up or down when looking sideways.
    pub look: Dir,
    pub pitch: f32,
    /// Sneaking, so clicking a block that reacts to clicks places against it instead.
    pub sneak: bool,
    /// Whether a solid block was there to click.
    pub supported: bool,
}

impl Click {
    /// The player's view angles, as `rdk.Actor.aim` sets them.
    fn rotation(&self) -> (f32, f32) {
        let yaw = match self.look {
            Dir::South => 0.0,
            Dir::West => 90.0,
            Dir::North => 180.0,
            Dir::East => -90.0,
            _ => 0.0,
        };
        let pitch = match self.look {
            Dir::Up => -89.9,
            Dir::Down => 89.9,
            _ => self.pitch,
        };
        (yaw, pitch)
    }

    /// `Entity.getDirection`: the horizontal way the player faces.
    pub fn horizontal(&self) -> Dir {
        let (yaw, _) = self.rotation();
        [Dir::South, Dir::West, Dir::North, Dir::East][((yaw as f64 / 90.0 + 0.5).floor() as i64 & 3) as usize]
    }

    /// `Direction.orderedByNearest`: the six directions, nearest to where the player looks first.
    pub fn ordered_by_nearest(&self) -> [Dir; 6] {
        let (yaw_deg, pitch_deg) = self.rotation();
        let rad = (std::f64::consts::PI / 180.0) as f32;
        let pitch = pitch_deg * rad;
        let yaw = -yaw_deg * rad;
        let (ps, pc, ys, yc) = (sin(pitch as f64), cos(pitch as f64), sin(yaw as f64), cos(yaw as f64));
        let (x_pos, y_pos, z_pos) = (ys > 0.0, ps < 0.0, yc > 0.0);
        let x_yaw = if x_pos { ys } else { -ys };
        let y_mag = if y_pos { -ps } else { ps };
        let z_yaw = if z_pos { yc } else { -yc };
        let (x_mag, z_mag) = (x_yaw * pc, z_yaw * pc);
        let ax = if x_pos { Dir::East } else { Dir::West };
        let ay = if y_pos { Dir::Up } else { Dir::Down };
        let az = if z_pos { Dir::South } else { Dir::North };
        let arr = |a: Dir, b: Dir, c: Dir| [a, b, c, c.opposite(), b.opposite(), a.opposite()];
        if x_yaw > z_yaw {
            if y_mag > x_mag {
                arr(ay, ax, az)
            } else if z_mag > y_mag {
                arr(ax, az, ay)
            } else {
                arr(ax, ay, az)
            }
        } else if y_mag > z_mag {
            arr(ay, az, ax)
        } else if x_mag > y_mag {
            arr(az, ax, ay)
        } else {
            arr(az, ay, ax)
        }
    }
}

const SIN_SCALE: f64 = 10430.378350470453;

/// `Mth.sin`: a 65536-entry table lookup, whose rounding decides ties between directions.
fn sin(x: f64) -> f32 {
    let i = ((x * SIN_SCALE) as i64 & 65535) as f64;
    (i / SIN_SCALE).sin() as f32
}

fn cos(x: f64) -> f32 {
    let i = ((x * SIN_SCALE + 16384.0) as i64 & 65535) as f64;
    (i / SIN_SCALE).sin() as f32
}

/// A `BlockPlaceContext` for one click.
struct Ctx {
    click: Click,
    /// Where the block goes.
    pos: Pos,
    /// Whether the clicked block itself is replaced, as clicking into an empty place does.
    replace_clicked: bool,
}

impl Ctx {
    fn nearest(&self) -> Dir {
        self.click.ordered_by_nearest()[0]
    }

    /// `BlockPlaceContext.getNearestLookingDirections`: against a block, its face comes first.
    fn nearest_looking(&self) -> [Dir; 6] {
        let mut d = self.click.ordered_by_nearest();
        if !self.replace_clicked {
            let want = self.click.face.opposite();
            if let Some(i) = d.iter().position(|&x| x == want)
                && i > 0
            {
                d.copy_within(0..i, 1);
                d[0] = want;
            }
        }
        d
    }

    fn horizontal(&self) -> Dir {
        self.click.horizontal()
    }

    /// How far up the block the click landed, from 0 to 1.
    fn hit_y(&self) -> f64 {
        self.click.hit[1] - self.pos.y as f64
    }
}

fn face_center(pos: Pos, face: Dir, up: f64) -> [f64; 3] {
    let v = face.vec();
    let c = [
        pos.x as f64 + 0.5 + v.x as f64 * 0.5,
        pos.y as f64 + 0.5 + v.y as f64 * 0.5,
        pos.z as f64 + 0.5 + v.z as f64 * 0.5,
    ];
    if face.axis() == Axis::Y { c } else { [c[0], pos.y as f64 + up, c[2]] }
}

impl Sim {
    /// Every click that could put a block at `pos`, in the bench player's order: each neighbour
    /// face, each height on a side face, each way of looking.
    pub fn clicks(&self, pos: Pos) -> Vec<Click> {
        let mut out = Vec::new();
        for face in Dir::ALL {
            let clicked = pos.offset(face.opposite());
            let c = self.get(clicked);
            let supported = !self.is_air(c) && !self.p.has_flag(c, flags::REPLACEABLE);
            let target = if supported { clicked } else { pos };
            let sneak = supported && self.reacts_to_clicks(c);
            let ups: &[f64] = if face.axis() == Axis::Y { &[0.5] } else { &[0.25, 0.75] };
            for &up in ups {
                let hit = face_center(pos, face.opposite(), up);
                for look in Dir::ALL {
                    let pitches: &[f32] = if look.axis() == Axis::Y { &[0.0] } else { &[0.0, 50.0, -50.0] };
                    for &pitch in pitches {
                        out.push(Click { clicked: target, face, hit, look, pitch, sneak, supported });
                    }
                }
            }
        }
        out
    }

    /// Whether right-clicking the block does something, so a person sneaks to place against it.
    fn reacts_to_clicks(&self, s: StateId) -> bool {
        let o = &self.p.info(s).overrides;
        o.iter().any(|m| m == "useWithoutItem" || m == "useItemOn")
    }

    /// The state the item for `block` places with this click, or `None` when the click places
    /// nothing there: `BlockItem.getPlacementState`, with `StandingAndWallBlockItem` for torches.
    pub fn state_for_click(&self, block: u32, pos: Pos, click: &Click) -> Option<StateId> {
        let clicked = self.get(click.clicked);
        let replace_clicked = self.p.has_flag(clicked, flags::REPLACEABLE);
        let at = if replace_clicked { click.clicked } else { click.clicked.offset(click.face) };
        if at != pos || !(replace_clicked || self.p.has_flag(self.get(at), flags::REPLACEABLE)) {
            return None;
        }
        let ctx = Ctx { click: *click, pos, replace_clicked };
        let item_block = self.item_block(block);
        let wall = self.wall_variant(item_block);
        let Some(wall) = wall else {
            let s = self.for_placement(item_block, &ctx)?;
            return self.can_survive(s, pos).then_some(s);
        };
        // StandingAndWallBlockItem: the wall form unless the player looks toward the floor first.
        let wall_state = self.for_placement(wall, &ctx);
        for d in ctx.nearest_looking() {
            if d == Dir::Up {
                continue;
            }
            let s = if d == Dir::Down { self.for_placement(item_block, &ctx) } else { wall_state };
            if let Some(s) = s
                && self.can_survive(s, pos)
            {
                return Some(s);
            }
        }
        None
    }

    /// The block whose item places `block`: a wall torch comes from the torch item.
    fn item_block(&self, block: u32) -> u32 {
        let info = self.p.info(self.p.default_of(block));
        self.p
            .data
            .item(&info.item)
            .and_then(|i| i.block.as_deref())
            .and_then(|b| self.p.data.block_index(b))
            .unwrap_or(block)
    }

    /// The wall form a standing block's item can also place.
    fn wall_variant(&self, block: u32) -> Option<u32> {
        match self.p.kind(self.p.default_of(block)) {
            Kind::RedstoneTorch | Kind::Torch => {
                let id = &self.p.info(self.p.default_of(block)).id;
                let wall = id.replacen("torch", "wall_torch", 1);
                self.p.data.block_index(&wall)
            }
            _ => None,
        }
    }

    /// `Block.getStateForPlacement` of each block the simulator models; the default state for blocks
    /// that do not override it.
    fn for_placement(&self, block: u32, ctx: &Ctx) -> Option<StateId> {
        let p = &self.p;
        let base = p.default_of(block);
        let pos = ctx.pos;
        let s = match p.kind(base) {
            Kind::Wire => self.wire_placement(pos),
            Kind::Repeater => {
                let s = p.with_dir(base, P::Facing, ctx.horizontal().opposite());
                p.with_flag(s, P::Locked, self.repeater_locked(pos, s))
            }
            Kind::Comparator => p.with_dir(base, P::Facing, ctx.horizontal().opposite()),
            Kind::Observer => p.with_dir(base, P::Facing, ctx.nearest()),
            Kind::Piston => p.with_flag(p.with_dir(base, P::Facing, ctx.nearest().opposite()), P::Extended, false),
            Kind::Dispenser => p.with_dir(base, P::Facing, ctx.nearest().opposite()),
            Kind::Crafter => {
                let front = ctx.nearest().opposite();
                let top = match front {
                    Dir::Down => ctx.horizontal().opposite(),
                    Dir::Up => ctx.horizontal(),
                    _ => Dir::Up,
                };
                let s = p.with_text(base, P::Orientation, &format!("{front}_{top}"));
                p.with_flag(s, P::Triggered, self.has_neighbor_signal(pos))
            }
            Kind::Hopper => {
                let d = ctx.click.face.opposite();
                let s = p.with_dir(base, P::Facing, if d.axis() == Axis::Y { Dir::Down } else { d });
                p.with_flag(s, P::Enabled, true)
            }
            Kind::Lamp => p.with_flag(base, P::Lit, self.has_neighbor_signal(pos)),
            Kind::Skull => p.with_flag(base, P::Powered, self.has_neighbor_signal(pos)),
            Kind::Shelf => {
                let s = p.with_dir(base, P::Facing, ctx.horizontal().opposite());
                p.with_flag(s, P::Powered, self.has_neighbor_signal(pos))
            }
            Kind::Scaffolding => {
                let distance = self.scaffolding_distance(pos);
                let bottom = distance > 0 && p.kind(self.get(pos.below())) != Kind::Scaffolding;
                p.with_flag(p.with_index(base, P::Distance, distance), P::Bottom, bottom)
            }
            Kind::NoteBlock => self.note_instrument(base, pos),
            Kind::Lever | Kind::Button => {
                return ctx.nearest_looking().into_iter().find_map(|d| {
                    let s = if d.axis() == Axis::Y {
                        let face = if d == Dir::Up { "ceiling" } else { "floor" };
                        p.with_dir(p.with_text(base, P::Face, face), P::Facing, ctx.horizontal())
                    } else {
                        p.with_dir(p.with_text(base, P::Face, "wall"), P::Facing, d.opposite())
                    };
                    self.can_survive(s, pos).then_some(s)
                });
            }
            Kind::WallTorch | Kind::RedstoneWallTorch => {
                return ctx.nearest_looking().into_iter().filter(|d| d.is_horizontal()).find_map(|d| {
                    let s = p.with_dir(base, P::Facing, d.opposite());
                    self.can_survive(s, pos).then_some(s)
                });
            }
            Kind::Door => {
                if pos.y >= crate::world::MAX_Y || !p.has_flag(self.get(pos.above()), flags::REPLACEABLE) {
                    return None;
                }
                let powered = self.has_neighbor_signal(pos) || self.has_neighbor_signal(pos.above());
                let s = p.with_dir(base, P::Facing, ctx.horizontal());
                let s = p.with_text(s, P::Hinge, self.door_hinge(ctx));
                let s = p.with_flag(p.with_flag(s, P::Powered, powered), P::Open, powered);
                p.with_text(s, P::Half, "lower")
            }
            Kind::Trapdoor => {
                let face = ctx.click.face;
                let s = if !ctx.replace_clicked && face.is_horizontal() {
                    let s = p.with_dir(base, P::Facing, face);
                    p.with_text(s, P::Half, if ctx.hit_y() > 0.5 { "top" } else { "bottom" })
                } else {
                    let s = p.with_dir(base, P::Facing, ctx.horizontal().opposite());
                    p.with_text(s, P::Half, if face == Dir::Up { "bottom" } else { "top" })
                };
                if self.has_neighbor_signal(pos) {
                    p.with_flag(p.with_flag(s, P::Open, true), P::Powered, true)
                } else {
                    s
                }
            }
            Kind::FenceGate => {
                let open = self.has_neighbor_signal(pos);
                let d = ctx.horizontal();
                let wall = |q: Pos| self.p.info(self.get(q)).has_tag("minecraft:walls");
                let in_wall = match d.axis() {
                    Axis::Z => wall(pos.offset(Dir::West)) || wall(pos.offset(Dir::East)),
                    _ => wall(pos.offset(Dir::North)) || wall(pos.offset(Dir::South)),
                };
                let s = p.with_flag(p.with_flag(p.with_dir(base, P::Facing, d), P::Open, open), P::Powered, open);
                p.with_flag(s, P::InWall, in_wall)
            }
            Kind::Rail | Kind::PoweredRail | Kind::DetectorRail => {
                let ew = matches!(ctx.horizontal(), Dir::East | Dir::West);
                p.with_text(base, P::Shape, if ew { "east_west" } else { "north_south" })
            }
            Kind::Fence | Kind::Bars | Kind::Wall | Kind::Stairs | Kind::Chest | Kind::Snowy => {
                let face = ctx.click.face;
                let top_half = face == Dir::Down || (face != Dir::Up && ctx.hit_y() > 0.5);
                return self.shape_placement(base, pos, face, ctx.horizontal(), top_half, ctx.click.sneak);
            }
            Kind::ConcretePowder if self.should_solidify(pos, self.get(pos)) => self.concrete_of(base),
            _ => return self.generic_placement(base, ctx),
        };
        Some(s)
    }

    /// Placement for blocks outside the redstone set: pillars take the clicked axis, slabs and the
    /// like the clicked half; anything else that overrides placement keeps its default state.
    fn generic_placement(&self, base: StateId, ctx: &Ctx) -> Option<StateId> {
        let info = self.p.info(base);
        let is = |c: &str| info.classes.iter().any(|k| k == c);
        let d = &self.p.data;
        let state = d.to_state(base);
        let s = if is("RotatedPillarBlock") {
            let axis = match ctx.click.face.axis() {
                Axis::X => "x",
                Axis::Y => "y",
                Axis::Z => "z",
            };
            state.with("axis", axis)
        } else if is("SlabBlock") {
            let face = ctx.click.face;
            let top = face == Dir::Down || (face != Dir::Up && ctx.hit_y() > 0.5);
            state.with("type", if top { "top" } else { "bottom" })
        } else {
            return Some(base);
        };
        d.id_of(&s).ok()
    }

    /// `DoorBlock.getHinge`: toward the side with fewer solid blocks, else from where the click landed.
    fn door_hinge(&self, ctx: &Ctx) -> &'static str {
        let pos = ctx.pos;
        let d = ctx.horizontal();
        let full = |q: Pos| self.p.has_flag(self.get(q), flags::FULL_COLLISION);
        let (l, r) = (d.counter_clockwise(), d.clockwise());
        let (lp, rp, up) = (pos.offset(l), pos.offset(r), pos.above());
        let balance = -(full(lp) as i32) - (full(up.offset(l)) as i32) + full(rp) as i32 + full(up.offset(r)) as i32;
        let lower_door = |q: Pos| {
            let s = self.get(q);
            self.p.kind(s) == Kind::Door && self.p.text(s, P::Half) == "lower"
        };
        let (door_l, door_r) = (lower_door(lp), lower_door(rp));
        if (door_l && !door_r) || balance > 0 {
            return "right";
        }
        if (door_r && !door_l) || balance < 0 {
            return "left";
        }
        let v = d.vec();
        let (cx, cz) = (ctx.click.hit[0] - pos.x as f64, ctx.click.hit[2] - pos.z as f64);
        let left =
            (v.x >= 0 || cz >= 0.5) && (v.x <= 0 || cz <= 0.5) && (v.z >= 0 || cx <= 0.5) && (v.z <= 0 || cx >= 0.5);
        if left { "left" } else { "right" }
    }

    /// The bench player's choice: of every click that places something, the one whose result has
    /// the most of `want`'s properties, then one against a solid block, then one looking level.
    pub fn best_click(&self, pos: Pos, want: &StatePattern) -> Option<(Click, StateId)> {
        let block = self.p.data.block_index(&want.0.name)?;
        let mut best: Option<(i32, Click, StateId)> = None;
        for c in self.clicks(pos) {
            let Some(s) = self.state_for_click(block, pos, &c) else { continue };
            let have = self.p.data.to_state(s);
            let agree = want.0.props.iter().filter(|(k, v)| have.get(k) == Some(v.as_str())).count() as i32;
            let score = agree * 4 + if c.supported { 2 } else { 0 } + if c.pitch == 0.0 { 1 } else { 0 };
            if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                best = Some((score, c, s));
            }
        }
        best.map(|(_, c, s)| (c, s))
    }
}

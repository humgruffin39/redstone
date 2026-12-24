use crate::Sim;
use crate::blocks::{Kind, P};
use crate::world::Stack;
use rdk_core::data::{StateId, flags};
use rdk_core::{Axis, Dir, Pos, StatePattern};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    /// The support, or the empty place itself if there is nothing to click.
    pub clicked: Pos,
    /// Points from `clicked` toward the new block.
    pub face: Dir,
    pub hit: [f64; 3],
    /// `pitch` counts only when `look` is horizontal.
    pub look: Dir,
    pub pitch: f32,
    /// Places against a block that reacts to clicks instead of using it.
    pub sneak: bool,
    /// Whether a solid block was there to click.
    pub supported: bool,
    /// The exact yaw and pitch of a player entity; `None` takes them from `look` and `pitch`.
    pub rot: Option<(f32, f32)>,
}

impl Click {
    /// As `rdk.Actor.aim` sets them.
    pub(crate) fn rotation(&self) -> (f32, f32) {
        self.rot.unwrap_or_else(|| Self::aim(self.look, self.pitch))
    }

    pub(crate) fn aim(look: Dir, pitch: f32) -> (f32, f32) {
        let yaw = match look {
            Dir::South => 0.0,
            Dir::West => 90.0,
            Dir::North => 180.0,
            Dir::East => -90.0,
            _ => 0.0,
        };
        let pitch = match look {
            Dir::Up => -89.9,
            Dir::Down => 89.9,
            _ => pitch,
        };
        (yaw, pitch)
    }

    pub fn horizontal(&self) -> Dir {
        let (yaw, _) = self.rotation();
        [Dir::South, Dir::West, Dir::North, Dir::East][((yaw as f64 / 90.0 + 0.5).floor() as i64 & 3) as usize]
    }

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

/// `Mth.SIN`, which is exact at the quarter turns.
fn sin_table(i: i64) -> f32 {
    match i & 65535 {
        0 | 32768 => 0.0,
        i => (i as f64 / SIN_SCALE).sin() as f32,
    }
}

/// Takes the nearest entry of the table, whose rounding decides ties between directions.
pub(crate) fn sin(x: f64) -> f32 {
    let at = |x: f64| sin_table((x * SIN_SCALE + 0.5) as i64);
    if x >= 0.0 { at(x) } else { -at(-x) }
}

pub(crate) fn cos(x: f64) -> f32 {
    let x = if x >= 0.0 { x } else { -x };
    sin_table((x * SIN_SCALE + 16384.0 + 0.5) as i64)
}

pub(crate) struct Ctx {
    pub(crate) click: Click,
    /// Where the block goes, which is not always the block clicked.
    pub(crate) pos: Pos,
    /// The clicked block itself is replaced, as when clicking into an empty place.
    pub(crate) replace_clicked: bool,
    /// Empty for an empty hand.
    pub(crate) item: String,
    /// The direction of a `DirectionalPlaceContext`, which no player makes.
    pub(crate) directional: Option<Dir>,
}

impl Ctx {
    /// An empty hand on the top of `pos`, looking down, as a landing falling block asks.
    pub(crate) fn directional(pos: Pos) -> Ctx {
        let hit = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        let click = Click {
            clicked: pos,
            face: Dir::Up,
            hit,
            look: Dir::Down,
            pitch: 0.0,
            sneak: false,
            supported: false,
            rot: None,
        };
        Ctx { click, pos, replace_clicked: true, item: String::new(), directional: Some(Dir::Down) }
    }

    pub(crate) fn nearest(&self) -> Dir {
        if self.directional.is_some() {
            return Dir::Down;
        }
        self.click.ordered_by_nearest()[0]
    }

    pub(crate) fn nearest_looking(&self) -> [Dir; 6] {
        use Dir::{Down, East, North, South, Up, West};
        match self.directional {
            Some(Down) => return [Down, North, East, South, West, Up],
            Some(Up) => return [Down, Up, North, East, South, West],
            Some(North) => return [Down, North, East, West, Up, South],
            Some(South) => return [Down, South, East, West, Up, North],
            Some(West) => return [Down, West, South, Up, North, East],
            Some(East) => return [Down, East, South, Up, North, West],
            None => {}
        }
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

    pub(crate) fn nearest_vertical(&self) -> Dir {
        if self.click.rotation().1 < 0.0 { Dir::Up } else { Dir::Down }
    }

    pub(crate) fn horizontal(&self) -> Dir {
        match self.directional {
            Some(d) if d.is_horizontal() => d,
            Some(_) => Dir::North,
            None => self.click.horizontal(),
        }
    }

    pub(crate) fn rotation(&self) -> f32 {
        match self.directional {
            // `get2DDataValue() * 90`, where the value is -1 for up and down.
            Some(Dir::South) => 0.0,
            Some(Dir::West) => 90.0,
            Some(Dir::North) => 180.0,
            Some(Dir::East) => 270.0,
            Some(_) => -90.0,
            None => self.click.rotation().0,
        }
    }

    pub(crate) fn face(&self) -> Dir {
        self.click.face
    }

    pub(crate) fn sneak(&self) -> bool {
        self.click.sneak
    }

    /// How far up the block the click landed.
    pub(crate) fn hit_y(&self) -> f64 {
        self.click.hit[1] - self.pos.y as f64
    }
}

/// Sixteen steps of 22.5 degrees.
pub(crate) fn rotation_segment(degrees: f32) -> u32 {
    ((degrees * (16.0f32 / 360.0f32) + 0.5).floor() as i32 & 15) as u32
}

pub(crate) fn direction_segment(d: Dir) -> u32 {
    match d {
        Dir::South => 0,
        Dir::West => 4,
        Dir::North => 8,
        Dir::East => 12,
        _ => 0,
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
    /// In the order of the bench player, which decides ties in [`Sim::best_click`].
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
                        out.push(Click { clicked: target, face, hit, look, pitch, sneak, supported, rot: None });
                    }
                }
            }
        }
        out
    }

    /// A person sneaks to place against such a block.
    pub(crate) fn reacts_to_clicks(&self, s: StateId) -> bool {
        let o = &self.p.info(s).overrides;
        o.iter().any(|m| m == "useWithoutItem" || m == "useItemOn")
    }

    /// `None` if the click places nothing at `pos`.
    pub fn state_for_click(&self, block: u32, pos: Pos, click: &Click) -> Option<StateId> {
        let item_block = self.item_block(block);
        let wall = self.wall_variant(item_block);
        let (at, s) = self.place_for_click(item_block, wall, click)?;
        (at == pos).then_some(s)
    }

    /// `BlockItem.place` up to choosing the state.
    fn place_for_click(&self, item_block: u32, wall: Option<(u32, Dir)>, click: &Click) -> Option<(Pos, StateId)> {
        let item = self.p.info(self.p.default_of(item_block)).item.clone();
        // The context asks the clicked block while its own `replaceClicked` is still true.
        let probe =
            Ctx { click: *click, pos: click.clicked, replace_clicked: true, item: item.clone(), directional: None };
        let replace_clicked = self.replaceable_by(self.get(click.clicked), &probe);
        let at = if replace_clicked { click.clicked } else { click.clicked.offset(click.face) };
        let ctx = Ctx { click: *click, pos: at, replace_clicked, item, directional: None };
        if !replace_clicked && !self.replaceable_by(self.get(at), &ctx) {
            return None;
        }
        let ctx = self.update_placement_context(item_block, ctx)?;
        let s = self.placement_state_for(item_block, wall, &ctx)?;
        Some((ctx.pos, s))
    }

    fn update_placement_context(&self, item_block: u32, ctx: Ctx) -> Option<Ctx> {
        let base = self.p.default_of(item_block);
        if self.p.kind(base) != Kind::Scaffolding {
            return Some(ctx);
        }
        // `ScaffoldingBlockItem.updatePlacementContext`.
        let pos = ctx.pos;
        if self.p.kind(self.get(pos)) != Kind::Scaffolding {
            return (self.scaffolding_distance(pos) != 7).then_some(ctx);
        }
        let direction = if ctx.sneak() {
            // The bench player's clicks are never inside a block.
            ctx.face()
        } else if ctx.face() == Dir::Up {
            ctx.horizontal()
        } else {
            Dir::Up
        };
        let mut horizontal = 0;
        let mut at = pos.offset(direction);
        while horizontal < 7 {
            if !self.in_bounds(at) {
                break;
            }
            let replaced = self.get(at);
            if self.p.kind(replaced) != Kind::Scaffolding {
                if self.replaceable_by(replaced, &ctx) {
                    // `BlockPlaceContext.at` clicks the centre of the face toward `direction`.
                    let v = direction.vec();
                    let hit = [
                        at.x as f64 + 0.5 + v.x as f64 * 0.5,
                        at.y as f64 + 0.5 + v.y as f64 * 0.5,
                        at.z as f64 + 0.5 + v.z as f64 * 0.5,
                    ];
                    let click = Click { clicked: at, face: direction, hit, ..ctx.click };
                    let probe =
                        Ctx { click, pos: at, replace_clicked: true, item: ctx.item.clone(), directional: None };
                    let replace_clicked = self.replaceable_by(replaced, &probe);
                    let pos = if replace_clicked { at } else { at.offset(direction) };
                    return Some(Ctx { click, pos, replace_clicked, item: ctx.item, directional: None });
                }
                break;
            }
            at = at.offset(direction);
            if direction.is_horizontal() {
                horizontal += 1;
            }
        }
        None
    }

    /// `StandingAndWallBlockItem.getPlacementState` if there is a wall form.
    fn placement_state_for(&self, item_block: u32, wall: Option<(u32, Dir)>, ctx: &Ctx) -> Option<StateId> {
        let pos = ctx.pos;
        let Some((wall, attachment)) = wall else {
            let s = self.for_placement(item_block, ctx)?;
            // `ScaffoldingBlockItem.mustSurvive` is false.
            let must_survive = self.p.kind(s) != Kind::Scaffolding;
            return (!must_survive || self.can_survive(s, pos)).then_some(s);
        };
        let wall_state = self.for_placement(wall, ctx);
        for d in ctx.nearest_looking() {
            if d == attachment.opposite() {
                continue;
            }
            let s = if d == attachment { self.for_placement(item_block, ctx) } else { wall_state };
            if let Some(s) = s
                && self.standing_and_wall_can_place(s, pos)
            {
                return Some(s);
            }
        }
        None
    }

    /// Includes `HangingSignItem.canPlace`.
    fn standing_and_wall_can_place(&self, s: StateId, pos: Pos) -> bool {
        if self.p.info(s).is_a("WallHangingSignBlock") && !self.wall_hanging_sign_can_place(s, pos) {
            return false;
        }
        self.can_survive(s, pos)
    }

    /// The block whose item places `block`, such as a torch for a wall torch.
    pub(crate) fn item_block(&self, block: u32) -> u32 {
        let info = self.p.info(self.p.default_of(block));
        self.p
            .data
            .item(&info.item)
            .and_then(|i| i.block.as_deref())
            .and_then(|b| self.p.data.block_index(b))
            .unwrap_or(block)
    }

    /// The wall form that shares the item of a standing block, and the side the standing form
    /// attaches to.
    fn wall_variant(&self, block: u32) -> Option<(u32, Dir)> {
        let wall = self.p.twins[block as usize]?;
        let info = self.p.info(self.p.default_of(wall));
        let attachment = if info.is_a("WallHangingSignBlock") { Dir::Up } else { Dir::Down };
        Some((wall, attachment))
    }

    pub(crate) fn for_placement(&self, block: u32, ctx: &Ctx) -> Option<StateId> {
        let p = &self.p;
        let base = p.default_of(block);
        let pos = ctx.pos;
        let water = self.water_source_at(pos);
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
                let d = ctx.face().opposite();
                let s = p.with_dir(base, P::Facing, if d.axis() == Axis::Y { Dir::Down } else { d });
                p.with_flag(s, P::Enabled, true)
            }
            Kind::Lamp => p.with_flag(base, P::Lit, self.has_neighbor_signal(pos)),
            Kind::Scaffolding => {
                let distance = self.scaffolding_distance(pos);
                let bottom = distance > 0 && p.kind(self.get(pos.below())) != Kind::Scaffolding;
                let s = p.with_flag(p.with_index(base, P::Distance, distance), P::Bottom, bottom);
                p.with_flag(s, P::Waterlogged, water)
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
                if pos.y >= self.max_y() || !self.replaceable_by(self.get(pos.above()), ctx) {
                    return None;
                }
                let powered = self.has_neighbor_signal(pos) || self.has_neighbor_signal(pos.above());
                let s = p.with_dir(base, P::Facing, ctx.horizontal());
                let s = p.with_text(s, P::Hinge, self.door_hinge(ctx));
                let s = p.with_flag(p.with_flag(s, P::Powered, powered), P::Open, powered);
                p.with_text(s, P::Half, "lower")
            }
            Kind::Trapdoor => {
                let face = ctx.face();
                let s = if !ctx.replace_clicked && face.is_horizontal() {
                    let s = p.with_dir(base, P::Facing, face);
                    p.with_text(s, P::Half, if ctx.hit_y() > 0.5 { "top" } else { "bottom" })
                } else {
                    let s = p.with_dir(base, P::Facing, ctx.horizontal().opposite());
                    p.with_text(s, P::Half, if face == Dir::Up { "bottom" } else { "top" })
                };
                let s = if self.has_neighbor_signal(pos) {
                    p.with_flag(p.with_flag(s, P::Open, true), P::Powered, true)
                } else {
                    s
                };
                p.with_flag(s, P::Waterlogged, water)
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
                let s = p.with_text(base, P::Shape, if ew { "east_west" } else { "north_south" });
                p.with_flag(s, P::Waterlogged, water)
            }
            Kind::Fence | Kind::Bars | Kind::Wall | Kind::Stairs | Kind::Chest | Kind::Snowy => {
                let face = ctx.face();
                let top_half = face == Dir::Down || (face != Dir::Up && ctx.hit_y() > 0.5);
                let s = self.shape_placement(base, pos, face, ctx.horizontal(), top_half, ctx.sneak())?;
                let s = if p.has(s, P::Waterlogged) { p.with_flag(s, P::Waterlogged, water) } else { s };
                if p.info(s).is_a("CopperChestBlock") { self.least_oxidized_chest(s, pos) } else { s }
            }
            Kind::ConcretePowder if self.should_solidify(pos, self.get(pos)) => self.concrete_of(base),
            _ => return self.class_placement(base, ctx),
        };
        Some(s)
    }

    fn door_hinge(&self, ctx: &Ctx) -> &'static str {
        let pos = ctx.pos;
        let d = ctx.horizontal();
        let full = |q: Pos| self.full_collision_at(q);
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

    /// Of every click that places something, takes the one whose result has the most of `want`'s
    /// properties, then one against a solid block, then one looking level.
    pub fn best_click(&self, pos: Pos, want: &StatePattern) -> Option<(Click, StateId)> {
        let block = self.p.data.block_index(&want.0.name)?;
        let item_block = self.item_block(block);
        let wall = self.wall_variant(item_block);
        let mut best: Option<(i32, Click, StateId)> = None;
        for c in self.clicks(pos) {
            let Some((at, s)) = self.place_for_click(item_block, wall, &c) else { continue };
            // `BlockItem.canPlace` also fails if an entity is in the way.
            if at != pos || !self.unobstructed(s, at) {
                continue;
            }
            let have = self.p.data.to_state(s);
            let agree = want.0.props.iter().filter(|(k, v)| have.get(k) == Some(v.as_str())).count() as i32;
            let score = agree * 4 + if c.supported { 2 } else { 0 } + if c.pitch == 0.0 { 1 } else { 0 };
            if best.as_ref().is_none_or(|(b, ..)| score > *b) {
                best = Some((score, c, s));
            }
        }
        best.map(|(_, c, s)| (c, s))
    }

    /// `BlockItem.place` by a player, including `setPlacedBy`. Returns where the block went and its
    /// state.
    pub fn place_click(&mut self, block: u32, click: &Click) -> Option<(Pos, StateId)> {
        self.place_held_click(block, click, None)
    }

    /// `held` is for a block whose saved contents depend on the item.
    pub(crate) fn place_held_click(
        &mut self,
        block: u32,
        click: &Click,
        held: Option<&Stack>,
    ) -> Option<(Pos, StateId)> {
        let item_block = self.item_block(block);
        let wall = self.wall_variant(item_block);
        let (at, s) = self.place_for_click(item_block, wall, click)?;
        // `getStateForPlacement` draws before `canPlace` finds something in the way.
        let s = self.placement_draws(s, at);
        self.path_push(item_block, s, at);
        if !self.unobstructed(s, at) {
            return None;
        }
        Some((at, self.place_state(item_block, at, s, held)?))
    }

    /// `BlockItem.place` with a `DirectionalPlaceContext`, as if against the face `clicked`.
    /// Returns whether the block is there.
    pub(crate) fn place_directional(
        &mut self,
        block: u32,
        pos: Pos,
        direction: Dir,
        clicked: Dir,
        held: &Stack,
    ) -> bool {
        let item_block = self.item_block(block);
        let wall = self.wall_variant(item_block);
        let mut ctx = Ctx::directional(pos);
        ctx.click.face = clicked;
        ctx.click.look = direction;
        ctx.directional = Some(direction);
        ctx.item = held.item.clone();
        if !self.replaceable_by(self.get(pos), &ctx) {
            return false;
        }
        let Some(ctx) = self.update_placement_context(item_block, ctx) else { return false };
        let Some(s) = self.placement_state_for(item_block, wall, &ctx) else { return false };
        let s = self.placement_draws(s, ctx.pos);
        self.path_push(item_block, s, ctx.pos);
        self.unobstructed(s, ctx.pos) && self.place_state_by(item_block, ctx.pos, s, Some(held), None).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{cos, sin};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    #[test]
    fn a_sine_is_the_nearest_entry_of_the_table() {
        let step = TAU / 65536.0;
        assert_eq!((sin(step * 0.4), sin(step * 0.6)), (0.0, step.sin() as f32));
        assert_eq!((sin(PI), sin(FRAC_PI_2), sin(-FRAC_PI_2)), (0.0, 1.0, -1.0));
        assert_eq!((cos(FRAC_PI_2), cos(PI), cos(-PI)), (0.0, -1.0, -1.0));
        assert_eq!((sin(-0.3), cos(-0.3)), (-sin(0.3), cos(0.3)));
    }
}

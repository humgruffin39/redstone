//! Entities held in place by a block, as `BlockAttachedEntity`: item frames and glow item frames
//! (`ItemFrame`, `GlowItemFrame`) and paintings (`Painting`), which hang on a wall as
//! `HangingEntity`, leash knots on fences (`LeashFenceKnotEntity`), and cushions (`Cushion`), seats
//! that rest on top of a block. None of them moves: every hundred ticks each checks it still
//! `survives` and breaks with its drops when it does not; being moved or pushed at all breaks it;
//! explosions and projectiles break it. A comparator reads an item frame through a block, a
//! player puts items in frames and turns them, and the items place them (`HangingEntityItem`,
//! `CushionItem`).
//!
//! The bench player does not sit on a cushion; a player entity does (`Sim::player_interact`).

use crate::Sim;
use crate::actor::UseResult;
use crate::burn::{Act, Effect, Effects};
use crate::entity::{Aabb, CollCtx, EntityKind, cell, intersects};
use crate::fluids::FluidKind;
use crate::placing::Ctx;
use crate::random::LegacyRandom;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::flags;
use rdk_core::nbt::Nbt;
use rdk_core::{Axis, Dir, Pos};

/// `BlockAttachedEntity.CHECK_INTERVAL`.
const CHECK_INTERVAL: i32 = 100;

/// `PaintingVariants.bootstrap`: each variant's width and height in blocks, for
/// game data dumped without the `painting_variant` registry.
pub const PAINTING_VARIANTS: &[(&str, i32, i32)] = &[
    ("kebab", 1, 1),
    ("aztec", 1, 1),
    ("alban", 1, 1),
    ("aztec2", 1, 1),
    ("bomb", 1, 1),
    ("plant", 1, 1),
    ("wasteland", 1, 1),
    ("pool", 2, 1),
    ("courbet", 2, 1),
    ("sea", 2, 1),
    ("sunset", 2, 1),
    ("creebet", 2, 1),
    ("wanderer", 1, 2),
    ("graham", 1, 2),
    ("match", 2, 2),
    ("bust", 2, 2),
    ("stage", 2, 2),
    ("void", 2, 2),
    ("skull_and_roses", 2, 2),
    ("wither", 2, 2),
    ("fighters", 4, 2),
    ("pointer", 4, 4),
    ("pigscene", 4, 4),
    ("burning_skull", 4, 4),
    ("skeleton", 4, 3),
    ("earth", 2, 2),
    ("wind", 2, 2),
    ("water", 2, 2),
    ("fire", 2, 2),
    ("donkey_kong", 4, 3),
    ("baroque", 2, 2),
    ("humble", 2, 2),
    ("meditative", 1, 1),
    ("prairie_ride", 1, 2),
    ("unpacked", 4, 4),
    ("backyard", 3, 4),
    ("bouquet", 3, 3),
    ("cavebird", 3, 3),
    ("changing", 4, 2),
    ("cotan", 3, 3),
    ("endboss", 3, 3),
    ("fern", 3, 3),
    ("finding", 4, 2),
    ("lowmist", 4, 2),
    ("orb", 4, 4),
    ("owlemons", 3, 3),
    ("passage", 4, 2),
    ("pond", 3, 4),
    ("sunflowers", 3, 3),
    ("tides", 3, 3),
    ("dennis", 3, 3),
];

/// `PaintingVariantTagsProvider`: `#minecraft:placeable` in the order the tag lists it, which is
/// the order `Painting.create` picks from, for game data without the tag.
const PLACEABLE: &[&str] = &[
    "kebab",
    "aztec",
    "alban",
    "aztec2",
    "bomb",
    "plant",
    "wasteland",
    "pool",
    "courbet",
    "sea",
    "sunset",
    "creebet",
    "wanderer",
    "graham",
    "match",
    "bust",
    "stage",
    "void",
    "skull_and_roses",
    "wither",
    "fighters",
    "pointer",
    "pigscene",
    "burning_skull",
    "skeleton",
    "donkey_kong",
    "baroque",
    "humble",
    "meditative",
    "prairie_ride",
    "unpacked",
    "backyard",
    "bouquet",
    "cavebird",
    "changing",
    "cotan",
    "endboss",
    "fern",
    "finding",
    "lowmist",
    "orb",
    "owlemons",
    "passage",
    "pond",
    "sunflowers",
    "tides",
    "dennis",
];

/// `VariantUtils.getAny`: the game's registry's first variant, which loads sorted by id.
const DEFAULT_VARIANT: &str = "alban";

/// The width and height of one of the game's own painting variants, by its id with or without the
/// namespace.
pub fn painting_size(variant: &str) -> Option<(i32, i32)> {
    let v = variant.trim_start_matches("minecraft:");
    PAINTING_VARIANTS.iter().find(|p| p.0 == v).map(|p| (p.1, p.2))
}

/// What kind of attached entity, with what only that kind keeps.
#[derive(Clone, Debug, PartialEq)]
pub enum AttachedKind {
    /// `ItemFrame`, or with `glow` a `GlowItemFrame`: its item, `ItemRotation`, `ItemDropChance`,
    /// `Fixed` and `Invisible`.
    ItemFrame { glow: bool, item: Option<Stack>, rotation: i32, drop_chance: f32, fixed: bool, invisible: bool },
    /// `Painting` and its variant, without the namespace if it is the game's, with the variant's
    /// width and height.
    Painting { variant: String, size: (i32, i32) },
    /// `LeashFenceKnotEntity`.
    LeashKnot,
    /// `Cushion` and its dye colour.
    Cushion { color: String },
}

/// An attached entity's own state beside what every entity has.
#[derive(Clone, Debug)]
pub struct Attached {
    pub kind: AttachedKind,
    /// `BlockAttachedEntity.pos`: the block it hangs in, the fence a knot is tied to, or the
    /// block a cushion's position is in.
    pub pos: Pos,
    /// `HangingEntity.getDirection`: the way a frame or painting faces, away from its wall.
    /// Knots and cushions keep south.
    pub facing: Dir,
    /// A cushion's `yRot`.
    pub y_rot: f32,
    /// `getXRot`, which only saved data sets; see [`Attached::rot`].
    pub x_rot: f32,
    /// `Entity.invulnerable`.
    pub invulnerable: bool,
    /// `ticksSinceLastCheck`.
    pub checks: i32,
    /// `ServerEntity.tickCount`, for the map a frame holds.
    pub(crate) tracked: i32,
    /// The bounding box, which `recalculateBoundingBox` sets.
    pub(crate) bb: Aabb,
}

/// `Vec3.atCenterOf(pos).relative(direction, distance)`.
fn center_relative(pos: Pos, d: Dir, distance: f64) -> [f64; 3] {
    relative([pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5], d, distance)
}

/// `Vec3.relative`.
fn relative(v: [f64; 3], d: Dir, distance: f64) -> [f64; 3] {
    let n = d.vec();
    [v[0] + distance * n.x as f64, v[1] + distance * n.y as f64, v[2] + distance * n.z as f64]
}

/// `AABB.ofSize`.
fn of_size(c: [f64; 3], sx: f64, sy: f64, sz: f64) -> Aabb {
    [c[0] - sx / 2.0, c[1] - sy / 2.0, c[2] - sz / 2.0, c[0] + sx / 2.0, c[1] + sy / 2.0, c[2] + sz / 2.0]
}

/// `AABB.getCenter`.
fn center(b: &Aabb) -> [f64; 3] {
    let lerp = |a: f64, b: f64| a + 0.5 * (b - a);
    [lerp(b[0], b[3]), lerp(b[1], b[4]), lerp(b[2], b[5])]
}

/// `AABB.nextDeflated`.
fn next_deflated(b: &Aabb) -> Aabb {
    [b[0].next_up(), b[1].next_up(), b[2].next_up(), b[3].next_down(), b[4].next_down(), b[5].next_down()]
}

/// The block positions `LevelReader.findBlocksIn(box)` and `BlockPos.betweenClosed(box)` walk.
fn cells(b: &Aabb) -> impl Iterator<Item = Pos> {
    let (x0, y0, z0, x1, y1, z1) = (cell(b[0]), cell(b[1]), cell(b[2]), cell(b[3]), cell(b[4]), cell(b[5]));
    (x0..=x1).flat_map(move |x| (y0..=y1).flat_map(move |y| (z0..=z1).map(move |z| Pos::new(x, y, z))))
}

/// `ItemFrame.createBoundingBox`: a 3/4-block square, or a whole block holding a map, one pixel
/// deep against the wall behind.
fn frame_box(pos: Pos, d: Dir, map: bool) -> Aabb {
    let position = center_relative(pos, d, -0.46875);
    let width = if map { 1.0f32 } else { 0.75f32 } as f64;
    let height = width;
    let x = if d.axis() == Axis::X { 0.0625 } else { width };
    let y = if d.axis() == Axis::Y { 0.0625 } else { height };
    let z = if d.axis() == Axis::Z { 0.0625 } else { width };
    of_size(position, x, y, z)
}

/// `Painting.calculateBoundingBox`: even sizes reach half a block left and up from the block.
fn painting_box(pos: Pos, d: Dir, w: i32, h: i32) -> Aabb {
    let wall = center_relative(pos, d, -0.46875);
    let offset = |size: i32| if size % 2 == 0 { 0.5 } else { 0.0 };
    let position = relative(relative(wall, d.counter_clockwise(), offset(w)), Dir::Up, offset(h));
    let x = if d.axis() == Axis::X { 0.0625 } else { w as f64 };
    let z = if d.axis() == Axis::Z { 0.0625 } else { w as f64 };
    of_size(position, x, h as f64, z)
}

/// Whether the held stack's components hold `key`.
fn has_component(st: &Stack, key: &str) -> bool {
    st.components.as_deref().is_some_and(|c| c.contains(key))
}

/// The damage types in `#minecraft:is_explosion`.
fn is_explosion(source: &str) -> bool {
    matches!(
        source,
        "minecraft:fireworks" | "minecraft:explosion" | "minecraft:player_explosion" | "minecraft:bad_respawn_point"
    )
}

/// `Direction.BY_2D_DATA`.
const FACINGS_2D: [Dir; 4] = [Dir::South, Dir::West, Dir::North, Dir::East];

impl Attached {
    /// `getYRot` and `getXRot`: `setDirection` sets both of an item frame and the first of a
    /// painting, whatever was saved.
    pub(crate) fn rot(&self) -> (f32, f32) {
        let y = FACINGS_2D.iter().position(|d| *d == self.facing).unwrap_or(0) as f32 * 90.0;
        match self.kind {
            AttachedKind::ItemFrame { .. } => match self.facing {
                Dir::Up => (0.0, -90.0),
                Dir::Down => (0.0, 90.0),
                _ => (y, 0.0),
            },
            AttachedKind::Painting { .. } => (y, self.x_rot),
            _ => (self.y_rot, self.x_rot),
        }
    }

    fn new(kind: AttachedKind, pos: Pos, facing: Dir) -> Attached {
        Attached { kind, pos, facing, y_rot: 0.0, x_rot: 0.0, invulnerable: false, checks: 0, tracked: 0, bb: [0.0; 6] }
    }

    /// The entity type's id.
    pub fn type_id(&self) -> &'static str {
        match self.kind {
            AttachedKind::ItemFrame { glow: false, .. } => "minecraft:item_frame",
            AttachedKind::ItemFrame { glow: true, .. } => "minecraft:glow_item_frame",
            AttachedKind::Painting { .. } => "minecraft:painting",
            AttachedKind::LeashKnot => "minecraft:leash_knot",
            AttachedKind::Cushion { .. } => "minecraft:cushion",
        }
    }

    /// Whether it is a `HangingEntity`.
    fn hanging(&self) -> bool {
        matches!(self.kind, AttachedKind::ItemFrame { .. } | AttachedKind::Painting { .. })
    }

    /// `ItemFrame.hasFramedMap`.
    fn framed_map(&self) -> bool {
        matches!(&self.kind, AttachedKind::ItemFrame { item: Some(st), .. } if has_component(st, "minecraft:map_id"))
    }

    fn fixed(&self) -> bool {
        matches!(self.kind, AttachedKind::ItemFrame { fixed: true, .. })
    }

    /// `HangingEntity.calculateBoundingBox` of a frame or painting where it is now.
    fn hanging_box(&self) -> Aabb {
        match &self.kind {
            AttachedKind::Painting { size: (w, h), .. } => {
                let (w, h) = (*w, *h);
                painting_box(self.pos, self.facing, w, h)
            }
            _ => frame_box(self.pos, self.facing, self.framed_map()),
        }
    }

    /// `HangingEntity.getPopBox`: an item frame's is its size without a map.
    fn pop_box(&self) -> Aabb {
        match self.kind {
            AttachedKind::ItemFrame { .. } => frame_box(self.pos, self.facing, false),
            _ => self.bb,
        }
    }

    /// `recalculateBoundingBox` for every kind but the cushion, whose box follows the position it
    /// is given: a hanging entity sits at its box's centre, a knot over its fence.
    fn recalc(&mut self) -> [f64; 3] {
        if self.hanging() {
            self.bb = self.hanging_box();
            return center(&self.bb);
        }
        let p = self.pos;
        let at = [p.x as f64 + 0.5, p.y as f64 + 0.375, p.z as f64 + 0.5];
        // `LeashFenceKnotEntity.recalculateBoundingBox`: the type's width halved in doubles.
        let half = 0.375f32 as f64 / 2.0;
        let h = 0.5f32 as f64;
        self.bb = [at[0] - half, at[1], at[2] - half, at[0] + half, at[1] + h, at[2] + half];
        at
    }

    /// `Cushion.recalculateBoundingBox`: `makeBoundingBox` around its position.
    fn cushion_box(at: [f64; 3]) -> Aabb {
        let w = (1.0f32 / 2.0f32) as f64;
        let h = 0.25f32 as f64;
        [at[0] - w, at[1], at[2] - w, at[0] + w, at[1] + h, at[2] + w]
    }

    /// `ItemFrame.getAnalogOutput`.
    pub fn analog_output(&self) -> i32 {
        match &self.kind {
            AttachedKind::ItemFrame { item: Some(_), rotation, .. } => rotation % 8 + 1,
            _ => 0,
        }
    }
}

impl Sim {
    pub(crate) fn attached(&self, i: usize) -> &Attached {
        match &self.entities[i].kind {
            EntityKind::Attached(a) => a,
            _ => unreachable!("not an attached entity"),
        }
    }

    pub(crate) fn attached_mut(&mut self, i: usize) -> &mut Attached {
        match &mut self.entities[i].kind {
            EntityKind::Attached(a) => a,
            _ => unreachable!("not an attached entity"),
        }
    }

    /// An attached entity's state, by its id.
    pub fn attached_by_id(&self, uid: u64) -> Option<&Attached> {
        self.entities.iter().find(|e| e.uid == uid && e.alive).and_then(|e| match &e.kind {
            EntityKind::Attached(a) => Some(&**a),
            _ => None,
        })
    }

    /// `recalculateBoundingBox`, which moves a hanging entity or knot to where its box says.
    fn attached_recalc(&mut self, i: usize) {
        if let AttachedKind::Cushion { .. } = self.attached(i).kind {
            let at = self.entities[i].pos;
            self.attached_mut(i).bb = Attached::cushion_box(at);
            return;
        }
        let at = self.attached_mut(i).recalc();
        self.set_entity_pos(i, at);
    }

    /// `BlockAttachedEntity.setPos`: the block is the one the point is in, and the box follows;
    /// a cushion keeps the point itself (`Cushion.setPos`).
    pub(crate) fn attached_set_pos(&mut self, i: usize, at: [f64; 3]) {
        if let AttachedKind::Cushion { .. } = self.attached(i).kind {
            self.set_entity_pos(i, at);
        }
        self.attached_mut(i).pos = Pos::new(cell(at[0]), cell(at[1]), cell(at[2]));
        self.attached_recalc(i);
    }

    /// Adds an attached entity made earlier, with the id and generator it took then.
    fn add_attached(&mut self, uid: u64, random: LegacyRandom, a: Attached, at: [f64; 3]) -> usize {
        let i = self.add_made_entity(uid, random, EntityKind::Attached(Box::new(a)), at, [0.0; 3]);
        self.attached_recalc(i);
        i
    }

    /// A frame or painting not yet in the world, with its box worked out.
    fn new_hanging(kind: AttachedKind, pos: Pos, facing: Dir) -> (Attached, [f64; 3]) {
        let mut a = Attached::new(kind, pos, facing);
        let at = a.recalc();
        (a, at)
    }

    // Making them.

    /// Hangs an item frame (`glow` for a glow item frame) in the block `pos` facing `facing`,
    /// holding `item` turned `rotation` eighths, as `/summon` with its saved data would: nothing
    /// checks it can stay until its first check a hundred ticks on.
    pub fn summon_item_frame(&mut self, glow: bool, pos: Pos, facing: Dir, item: Option<Stack>, rotation: i32) -> u64 {
        let item = item.map(|st| Stack { count: 1, ..st });
        let kind = AttachedKind::ItemFrame { glow, item, rotation: rotation % 8, drop_chance: 1.0, fixed: false, invisible: false };
        let (a, at) = Self::new_hanging(kind, pos, facing);
        let uid = self.new_entity_id();
        let random = self.new_entity_random();
        self.add_attached(uid, random, a, at);
        uid
    }

    /// A painting of the `painting_variant` registry's `variant`, or nothing when it has none.
    fn painting_of(&self, variant: &str) -> Option<AttachedKind> {
        let variant = variant.trim_start_matches("minecraft:");
        let all = &self.p.data.painting_variants;
        let size = if all.is_empty() {
            painting_size(variant)?
        } else {
            let (_, v) = all.iter().find(|(id, _)| id.trim_start_matches("minecraft:") == variant)?;
            let side = |k: &str| v.get(k).and_then(|n| n.as_i64()).map_or(1, |n| n as i32);
            (side("width"), side("height"))
        };
        Some(AttachedKind::Painting { variant: variant.to_string(), size })
    }

    /// The painting a new one is before it is given a variant: the registry's first.
    fn default_painting(&self) -> AttachedKind {
        let first = self.p.data.painting_variants.first().map_or(DEFAULT_VARIANT, |(id, _)| id.as_str());
        self.painting_of(first).expect("the first variant is one")
    }

    /// Hangs a painting of `variant` in the block `pos` facing `facing`, as `/summon` would.
    /// `None` for an unknown variant or a facing up or down, which `HangingEntity.setDirection`
    /// refuses.
    pub fn summon_painting(&mut self, pos: Pos, facing: Dir, variant: &str) -> Option<u64> {
        let kind = self.painting_of(variant)?;
        if !facing.is_horizontal() {
            return None;
        }
        let (a, at) = Self::new_hanging(kind, pos, facing);
        let uid = self.new_entity_id();
        let random = self.new_entity_random();
        self.add_attached(uid, random, a, at);
        Some(uid)
    }

    /// Ties a leash knot to the block `pos`, as `LeashFenceKnotEntity.createKnot` does.
    pub fn summon_leash_knot(&mut self, pos: Pos) -> u64 {
        let mut a = Attached::new(AttachedKind::LeashKnot, pos, Dir::South);
        let at = a.recalc();
        let uid = self.new_entity_id();
        let random = self.new_entity_random();
        self.add_attached(uid, random, a, at);
        uid
    }

    /// Puts a cushion of `color` at `at`, as `/summon` would. `None` for a colour with no
    /// cushion item.
    pub fn summon_cushion(&mut self, at: [f64; 3], color: &str) -> Option<u64> {
        let color = color.trim_start_matches("minecraft:").to_string();
        self.p.data.item(&format!("minecraft:{color}_cushion"))?;
        let mut a = Attached::new(AttachedKind::Cushion { color }, Pos::new(cell(at[0]), cell(at[1]), cell(at[2])), Dir::South);
        a.bb = Attached::cushion_box(at);
        let uid = self.new_entity_id();
        let random = self.new_entity_random();
        self.add_attached(uid, random, a, at);
        Some(uid)
    }

    /// Loads an item frame, glow item frame, painting, leash knot or cushion from its saved tag,
    /// as loading a world does: `id`, `block_pos` (or `Pos` for a cushion), `Facing` (a frame's,
    /// by 3D data value) or `facing` (a painting's, by 2D data value), `Item`, `ItemRotation`,
    /// `ItemDropChance`, `Fixed`, `Invisible`, `Invulnerable`, `variant` and `color`. `None` when
    /// the tag is no such entity.
    pub fn load_attached(&mut self, tag: &Nbt) -> Option<u64> {
        let Nbt::Compound(m) = tag else { return None };
        let int = |k: &str| match m.get(k) {
            Some(Nbt::Byte(n)) => Some(*n as i64),
            Some(Nbt::Short(n)) => Some(*n as i64),
            Some(Nbt::Int(n)) => Some(*n as i64),
            Some(Nbt::Long(n)) => Some(*n),
            _ => None,
        };
        let text = |k: &str| match m.get(k) {
            Some(Nbt::String(s)) => Some(s.trim_start_matches("minecraft:").to_string()),
            _ => None,
        };
        let flag = |k: &str| int(k).is_some_and(|n| n != 0);
        let Some(Nbt::String(id)) = m.get("id") else { return None };
        let id = id.trim_start_matches("minecraft:");
        let block_pos = match m.get("block_pos") {
            Some(Nbt::IntArray(a)) if a.len() == 3 => Some(Pos::new(a[0], a[1], a[2])),
            _ => None,
        };
        let uid = match id {
            "item_frame" | "glow_item_frame" => {
                let pos = block_pos?;
                let item = m.get("Item").and_then(|t| self.stack_from_nbt(t));
                // `Direction.LEGACY_ID_CODEC`, down when missing.
                let facing = Self::facing_3d(int("Facing"));
                let rotation = int("ItemRotation").unwrap_or(0) as i8 as i32;
                let uid = self.summon_item_frame(id == "glow_item_frame", pos, facing, item, rotation);
                let drop = match m.get("ItemDropChance") {
                    Some(Nbt::Float(f)) => *f,
                    _ => 1.0,
                };
                let i = self.entities.iter().position(|e| e.uid == uid)?;
                if let AttachedKind::ItemFrame { drop_chance, fixed, invisible, .. } = &mut self.attached_mut(i).kind {
                    *drop_chance = drop;
                    *fixed = flag("Fixed");
                    *invisible = flag("Invisible");
                }
                uid
            }
            "painting" => {
                // `Direction.LEGACY_ID_CODEC_2D`, south when missing.
                let facing = Self::facing_2d(int("facing"));
                let known = text("variant").and_then(|v| self.painting_of(&v));
                let AttachedKind::Painting { variant, .. } = known.unwrap_or_else(|| self.default_painting()) else {
                    return None;
                };
                self.summon_painting(block_pos?, facing, &variant)?
            }
            "leash_knot" => self.summon_leash_knot(block_pos?),
            "cushion" => {
                let at = match m.get("Pos") {
                    Some(Nbt::List(l)) if l.len() == 3 => {
                        let d = |v: &Nbt| match v {
                            Nbt::Double(d) => *d,
                            _ => 0.0,
                        };
                        [d(&l[0]), d(&l[1]), d(&l[2])]
                    }
                    _ => return None,
                };
                self.summon_cushion(at, &text("color").unwrap_or_else(|| "white".to_string()))?
            }
            _ => return None,
        };
        let invulnerable = flag("Invulnerable");
        if let Some(i) = self.entities.iter().position(|e| e.uid == uid) {
            self.attached_mut(i).invulnerable = invulnerable;
        }
        Some(uid)
    }

    /// `Direction.LEGACY_ID_CODEC`: `from3DDataValue` of a byte, down when missing.
    fn facing_3d(id: Option<i64>) -> Dir {
        Dir::from_index((id.unwrap_or(0) as i8 % 6).unsigned_abs() as usize)
    }

    /// `Direction.LEGACY_ID_CODEC_2D`: `from2DDataValue` of a byte, south when missing.
    fn facing_2d(id: Option<i64>) -> Dir {
        FACINGS_2D[(id.unwrap_or(0) as i8 % 4).unsigned_abs() as usize]
    }

    /// `readAdditionalSaveData` of attached entity `i`, already in the level.
    pub(crate) fn read_attached(&mut self, i: usize, m: &crate::load::Map) {
        let input = crate::load::Input(m);
        let item = m.get("Item").and_then(|t| self.stack_from_nbt(t)).filter(|s| s.count > 0);
        let near = |p: &Pos, at: Pos| {
            let d = *p - at;
            (d.x as i64).pow(2) + (d.y as i64).pow(2) + (d.z as i64).pow(2) < 256
        };
        let at = self.entities[i].block_pos();
        let block = input.block_pos("block_pos").filter(|p| near(p, at));
        let was = match &self.attached(i).kind {
            AttachedKind::ItemFrame { item, .. } => item.clone(),
            _ => None,
        };
        if let Some(old) = was.filter(|old| Some(old) != item.as_ref()) {
            self.remove_framed_map(i, &old);
        }
        let painted = input.text("variant").and_then(|v| self.painting_of(v));
        let a = self.attached_mut(i);
        a.invulnerable = input.flag("Invulnerable");
        if let Some(p) = block {
            a.pos = p;
        }
        match &mut a.kind {
            AttachedKind::ItemFrame { item: held, rotation, drop_chance, fixed, invisible, .. } => {
                *held = item.map(|s| Stack { count: 1, ..s });
                *rotation = (input.int_or("ItemRotation", 0) as i8 % 8) as i32;
                *drop_chance = input.float_or("ItemDropChance", 1.0);
                *fixed = input.flag("Fixed");
                *invisible = input.flag("Invisible");
                a.facing = Self::facing_3d(input.int("Facing").map(i64::from));
            }
            AttachedKind::Painting { .. } => {
                a.facing = Self::facing_2d(input.int("facing").map(i64::from));
                if let Some(painted) = painted {
                    a.kind = painted;
                }
            }
            AttachedKind::LeashKnot => {}
            AttachedKind::Cushion { color } => *color = input.text("color").unwrap_or("white").to_string(),
        }
        self.attached_recalc(i);
    }

    // Ticking and staying.

    /// `BlockAttachedEntity.tick`: below the world it is gone; every hundred and first tick it
    /// checks it can stay, and breaks with its drops when it cannot.
    pub(crate) fn attached_tick(&mut self, i: usize) {
        // `checkBelowWorld`.
        if self.entities[i].pos[1] < (self.min_y() - 64) as f64 {
            self.entities[i].alive = false;
        }
        let a = self.attached_mut(i);
        let due = a.checks >= CHECK_INTERVAL;
        a.checks += 1;
        if !due {
            return;
        }
        self.attached_mut(i).checks = 0;
        if let AttachedKind::Cushion { .. } = self.attached(i).kind {
            self.cushion_check_tick(i);
        }
        if self.entities[i].alive && !self.attached_survives(i) {
            // `discard`, then `dropItem` with nobody behind it.
            self.entities[i].alive = false;
            self.attached_drop(i, None);
        }
    }

    /// `survives` of entity `i`.
    fn attached_survives(&self, i: usize) -> bool {
        let a = self.attached(i).clone();
        let uid = self.entities[i].uid;
        self.survives(&a, self.entities[i].pos[1], Some(uid))
    }

    /// `survives` of `a`, whose position is `y` high, which may not be in the world yet; `me` is
    /// its id when it is.
    fn survives(&self, a: &Attached, y: f64, me: Option<u64>) -> bool {
        match &a.kind {
            // `ItemFrame.survives`: the block behind holds it, and no frame or painting facing
            // the same way overlaps it.
            AttachedKind::ItemFrame { fixed, .. } => {
                if *fixed {
                    return true;
                }
                if self.collides_with_blocks(&a.pop_box(), y) {
                    return false;
                }
                let s = self.get(a.pos.offset(a.facing.opposite()));
                let holds = self.p.has_flag(s, flags::SOLID) || a.facing.is_horizontal() && self.p.info(s).is_a("DiodeBlock");
                holds && self.can_coexist(a, true, me)
            }
            // `HangingEntity.survives`: every block behind is solid or a diode, and no other
            // painting, nor a frame facing the same way, overlaps it.
            AttachedKind::Painting { .. } => {
                if self.collides_with_blocks(&a.pop_box(), y) {
                    return false;
                }
                let n = a.facing.vec();
                // `getDirection().step().mul(-0.5F)`, in floats.
                let step = [n.x as f32 * -0.5f32, n.y as f32 * -0.5f32, n.z as f32 * -0.5f32].map(|v| v as f64);
                let b = a.bb;
                let e = 1.0e-7;
                let support = [
                    b[0] + step[0] + e,
                    b[1] + step[1] + e,
                    b[2] + step[2] + e,
                    b[3] + step[0] - e,
                    b[4] + step[1] - e,
                    b[5] + step[2] - e,
                ];
                let supported = cells(&support).all(|p| {
                    let s = self.get(p);
                    self.p.has_flag(s, flags::SOLID) || self.p.info(s).is_a("DiodeBlock")
                });
                supported && self.can_coexist(a, false, me)
            }
            // `LeashFenceKnotEntity.survives`.
            AttachedKind::LeashKnot => self.p.info(self.get(a.pos)).has_tag("minecraft:fences"),
            AttachedKind::Cushion { .. } => self.cushion_would_survive(&a.bb),
        }
    }

    /// `HangingEntity.canBePlaced`: it stays and its box is clear of the world border, which no
    /// longer matters once it hangs.
    fn can_be_placed(&self, a: &Attached, y: f64, me: Option<u64>) -> bool {
        // The entity's place is the middle of its box.
        let c = a.bb;
        let at = [(c[0] + c[3]) / 2.0, y, (c[2] + c[5]) / 2.0];
        self.no_border_collision(Some(at), &a.pop_box()) && self.survives(a, y, me)
    }

    /// `HangingEntity.collidesWithBlocks`: a block's collision shape meets the box.
    fn collides_with_blocks(&self, b: &Aabb, y: f64) -> bool {
        let ctx = CollCtx { bottom: y, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false, stands_on_lava: false, ignored: [None; 2] };
        !self.colliders(b, &ctx).is_empty()
    }

    /// `HangingEntity.canCoexist`: no other hanging entity in the pop box that is of the same
    /// type (unless `same_type_ok`) or faces the same way.
    fn can_coexist(&self, a: &Attached, same_type_ok: bool, me: Option<u64>) -> bool {
        let ty = a.type_id();
        self.entities_in(&a.pop_box(), |e| match &e.kind {
            EntityKind::Attached(o) if o.hanging() => {
                Some(e.uid) != me && (!same_type_ok && o.type_id() == ty || o.facing == a.facing)
            }
            _ => false,
        })
        .is_empty()
    }

    // Breaking.

    /// Whether `by` is a player.
    fn by_player(&self, by: Option<Source>) -> bool {
        match by {
            Some(Source::Player) => true,
            Some(Source::Entity(u)) => self.index_of(u).is_some_and(|p| self.is_player(p)),
            _ => false,
        }
    }

    /// Whether `by` is a player with `hasInfiniteMaterials`.
    pub(crate) fn creative(&self, by: Option<Source>) -> bool {
        match by {
            Some(Source::Player) => self.player.creative,
            Some(Source::Entity(u)) => self.index_of(u).is_some_and(|p| self.is_player(p) && self.is_creative(p)),
            _ => false,
        }
    }

    /// `BlockAttachedEntity.kill(level, source)`: an item frame forgets its map first. A shrieker
    /// and a warden put the event down to the last to damage it (`getLastDamagingEntity`).
    pub(crate) fn attached_kill(&mut self, i: usize, by: Option<Source>) {
        if let AttachedKind::ItemFrame { item: Some(st), .. } = &self.attached(i).kind {
            let st = st.clone();
            self.remove_framed_map(i, &st);
        }
        self.entities[i].alive = false;
        let me = Source::Entity(self.entities[i].uid);
        let at = self.entities[i].pos;
        self.post_to_listeners(GameEvent::EntityDie, at, Context::of(Some(by.unwrap_or(me)), None));
    }

    /// `BlockAttachedEntity.thunderHit` does nothing; `Cushion.thunderHit` breaks the cushion, whose
    /// item the bolt then spares (`setInvulnerableTime(20)`).
    pub(crate) fn attached_thunder_hit(&mut self, i: usize, bolt: u64) {
        if !matches!(self.attached(i).kind, AttachedKind::Cushion { .. }) || !self.entities[i].alive {
            return;
        }
        // `damageSources().lightningBolt()` names no entity.
        self.attached_kill(i, None);
        let before = self.entities.len();
        self.attached_drop(i, Some(Source::Entity(bolt)));
        for e in &mut self.entities[before..] {
            e.invulnerable_time = 20;
        }
    }

    /// `ItemFrame.removeFramedMap`.
    fn remove_framed_map(&mut self, i: usize, st: &Stack) {
        if has_component(st, "minecraft:map_id") {
            let (at, me) = (self.attached(i).pos, self.entities[i].uid);
            if let Some(map) = self.map_data_mut(st) {
                map.removed_from_frame(at, me);
            }
        }
    }

    /// `dropItem(level, causedBy)` of each kind.
    fn attached_drop(&mut self, i: usize, by: Option<Source>) {
        match self.attached(i).kind.clone() {
            AttachedKind::ItemFrame { .. } => {
                // `ItemFrame.dropItem`: the break sound, then frame and item, then the event.
                self.frame_drop(i, by, true);
                let at = self.entities[i].pos;
                self.game_event(GameEvent::BlockChange, at, Context::of(by, None));
            }
            AttachedKind::Painting { .. } => {
                if self.rule_on("entity_drops", true) && !self.creative(by) {
                    self.hanging_spawn(i, "minecraft:painting", 0.0);
                }
            }
            // `LeashFenceKnotEntity.dropItem` only sounds.
            AttachedKind::LeashKnot => {}
            AttachedKind::Cushion { color } => {
                // The break particles only show.
                let item = format!("minecraft:{color}_cushion");
                if self.rule_on("entity_drops", true) && !self.creative(by) {
                    // `Entity.spawnAtLocation`, at its position, with the default pickup delay.
                    let at = self.entities[i].pos;
                    let st = self.with_entity_name(i, self.stack_of(&item));
                    self.spawn_item(at, st, 10);
                }
            }
        }
    }

    /// `HangingEntity.spawnAtLocation`: the item comes out 0.15 off the wall, with the default
    /// pickup delay.
    fn hanging_spawn(&mut self, i: usize, item: &str, y_offset: f32) {
        let st = self.with_entity_name(i, self.stack_of(item));
        self.hanging_spawn_stack(i, st, y_offset);
    }

    fn hanging_spawn_stack(&mut self, i: usize, st: Stack, y_offset: f32) {
        if self.is_broken(&st) {
            return;
        }
        let n = self.attached(i).facing.vec();
        let p = self.entities[i].pos;
        let at = [p[0] + (n.x as f32 * 0.15f32) as f64, p[1] + y_offset as f64, p[2] + (n.z as f32 * 0.15f32) as f64];
        self.spawn_item(at, st, 10);
    }

    /// The private `ItemFrame.dropItem(level, causedBy, withFrame)`: the item comes out, with the
    /// frame itself when `with_frame`, unless drops are off or a creative player broke it.
    fn frame_drop(&mut self, i: usize, by: Option<Source>, with_frame: bool) {
        let AttachedKind::ItemFrame { glow, item, drop_chance, fixed, .. } = self.attached(i).kind.clone() else { return };
        if fixed {
            return;
        }
        self.set_frame_item(i, None, true);
        if !self.rule_on("entity_drops", true) {
            if by.is_none()
                && let Some(st) = &item
            {
                self.remove_framed_map(i, st);
            }
            return;
        }
        if self.creative(by) {
            if let Some(st) = &item {
                self.remove_framed_map(i, st);
            }
            return;
        }
        // Under a ceiling they come out lower, so as not to be inside the block.
        let y_offset = if self.attached(i).facing == Dir::Down { -0.25f32 } else { 0.0 };
        if with_frame {
            self.hanging_spawn(i, if glow { "minecraft:glow_item_frame" } else { "minecraft:item_frame" }, y_offset);
        }
        if let Some(st) = item {
            self.remove_framed_map(i, &st);
            // RANDOM: this.random.nextFloat() < this.dropChance, from the frame's own generator.
            let r = self.entities[i].random.next_float();
            if drop_chance > 0.0 && drop_chance < 1.0 {
                let at = self.attached(i).pos;
                self.chance(at, "an item frame drops its item by its drop chance");
            }
            if r < drop_chance {
                self.hanging_spawn_stack(i, st, y_offset);
            }
        }
    }

    /// `ItemFrame.setItem(stack, updateNeighbours)`: one of the stack, the box resized for a map,
    /// and comparators by it told.
    pub(crate) fn set_frame_item(&mut self, i: usize, st: Option<Stack>, update: bool) {
        let st = st.map(|s| Stack { count: 1, ..s });
        if let AttachedKind::ItemFrame { item, .. } = &mut self.attached_mut(i).kind {
            *item = st;
        }
        // `onItemChanged`.
        self.attached_recalc(i);
        if update {
            let pos = self.attached(i).pos;
            let air = self.block(self.air());
            self.update_neighbour_for_output_signal(pos, air);
        }
    }

    /// `ItemFrame.interact` by player `p`: an empty frame takes one of the item held, a full one
    /// turns by an eighth.
    pub(crate) fn frame_interact(&mut self, i: usize, p: usize, hand: crate::living::Slot) -> UseResult {
        let empty = matches!(&self.attached(i).kind, AttachedKind::ItemFrame { item: None, .. });
        let held = self.living(p).item(hand).cloned();
        let (frame, player) = (self.entities[i].uid, self.entities[p].uid);
        let used = self.acting_as(player, hand, |sim| sim.use_entity(frame, held.as_ref()));
        if used && empty {
            self.player_consume(p, hand, 1);
        }
        used.into()
    }

    /// `ItemFrame.setRotation(rotation, true)`.
    fn set_frame_rotation(&mut self, i: usize, r: i32) {
        if let AttachedKind::ItemFrame { rotation, .. } = &mut self.attached_mut(i).kind {
            *rotation = r % 8;
        }
        let pos = self.attached(i).pos;
        let air = self.block(self.air());
        self.update_neighbour_for_output_signal(pos, air);
    }

    /// `hurtServer` of each kind: `source` is the damage type and `by` its `getEntity`. Anything
    /// that hurts one breaks it, except that an item frame with an item gives up only the item to
    /// what is not an explosion, and a fixed frame takes nothing it can be hurt by here.
    pub(crate) fn attached_hurt(&mut self, i: usize, source: &str, by: Option<Source>) -> bool {
        let a = self.attached(i).clone();
        let bypasses = matches!(source, "minecraft:fell_out_of_world" | "minecraft:generic_kill");
        let creative = self.creative(by);
        // `isInvulnerableToBase`: removed, or invulnerable to what does not bypass it.
        let invulnerable = !self.entities[i].alive || a.invulnerable && !bypasses && !creative;
        if let AttachedKind::ItemFrame { fixed, item, .. } = &a.kind {
            if *fixed {
                // `canHurtWhenFixed`.
                return (bypasses || creative) && self.attached_hurt_base(i, invulnerable, by);
            }
            if invulnerable {
                return false;
            }
            // `shouldDamageDropItem`.
            if !is_explosion(source) && item.is_some() {
                self.frame_drop(i, by, false);
                let at = self.entities[i].pos;
                self.game_event(GameEvent::BlockChange, at, Context::of(by, None));
                return true;
            }
        }
        // `Cushion.isBreakingDeniedFor` and `isBreakingDeniedAtPosFor`.
        let builds = !matches!(by, Some(Source::Entity(u)) if self.index_of(u).is_some_and(|p| !self.may_build(p)));
        if matches!(a.kind, AttachedKind::Cushion { .. })
            && self.by_player(by)
            && !(builds && self.border.contains_block(a.pos))
        {
            return false;
        }
        self.attached_hurt_base(i, invulnerable, by)
    }

    /// `BlockAttachedEntity.hurtServer`: a mob's damage does nothing without `mobGriefing`.
    fn attached_hurt_base(&mut self, i: usize, invulnerable: bool, by: Option<Source>) -> bool {
        if invulnerable {
            return false;
        }
        let by_mob = match by {
            Some(Source::Entity(u)) => self.index_of(u).is_some_and(|m| self.is_mob(m)),
            _ => false,
        };
        if by_mob && !self.rule_on("mob_griefing", true) {
            return false;
        }
        if self.entities[i].alive {
            self.attached_kill(i, by);
            self.attached_drop(i, by);
        }
        true
    }

    /// `BlockAttachedEntity.move` and `push`: any movement at all breaks it, unless it is a fixed
    /// item frame.
    pub(crate) fn attached_moved(&mut self, i: usize, delta: [f64; 3]) {
        if self.attached(i).fixed() || !self.entities[i].alive {
            return;
        }
        if delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2] > 0.0 {
            let me = Source::Entity(self.entities[i].uid);
            self.attached_kill(i, Some(me));
            self.attached_drop(i, None);
        }
    }

    /// `BlockAttachedEntity.ignoreExplosion`: when the exploding entity is in water, or the
    /// explosion leaves block-like entities be.
    pub(crate) fn attached_ignores_explosion(&self, source: Option<usize>, blocklike: bool) -> bool {
        source.is_some_and(|s| self.is_in_water(s)) || !blocklike
    }

    // Comparators.

    /// `ComparatorBlock.getItemFrame`: the one item frame in block `t` that faces `dir`, and its
    /// `getAnalogOutput`; `None` when there is none or more than one.
    pub(crate) fn item_frame_signal(&self, dir: Dir, t: Pos) -> Option<i32> {
        let (x, y, z) = (t.x as f64, t.y as f64, t.z as f64);
        let area = [x, y, z, x + 1.0, y + 1.0, z + 1.0];
        let found = self.entities_in(&area, |e| {
            matches!(&e.kind, EntityKind::Attached(a) if matches!(a.kind, AttachedKind::ItemFrame { .. }) && a.facing == dir)
        });
        (found.len() == 1).then(|| self.attached(found[0]).analog_output())
    }

    // Players.

    /// A player uses (right-clicks) the entity `uid` holding `held`, `None` for an empty hand, as
    /// `Player.interactOn` runs `Entity.interact`. An item frame takes the held item when empty
    /// and turns its item an eighth otherwise; nothing else here reacts. The player's inventory is
    /// not simulated, so the item is not used up. Returns whether the click was used.
    pub fn use_entity(&mut self, uid: u64, held: Option<&Stack>) -> bool {
        let Some(i) = self.entities.iter().position(|e| e.uid == uid && e.alive) else { return false };
        let at = self.entities[i].block_pos();
        // `handleInteract`: nothing beyond the world border.
        if !self.border.contains_block(at) {
            return false;
        }
        let EntityKind::Attached(a) = &self.entities[i].kind else {
            self.note(at, "using this entity is not simulated");
            return false;
        };
        match a.kind.clone() {
            AttachedKind::ItemFrame { fixed: true, .. } => false,
            // `ItemFrame.interact`.
            AttachedKind::ItemFrame { item: None, .. } => {
                let Some(h) = held.filter(|h| h.count > 0) else { return false };
                if self.map_data(h).is_some_and(|m| m.tracked_over_limit()) {
                    return false;
                }
                self.set_frame_item(i, Some(h.clone()), true);
                let p = self.entities[i].pos;
                self.game_event(GameEvent::BlockChange, p, Context::of(Some(self.actor_source()), None));
                true
            }
            AttachedKind::ItemFrame { rotation, .. } => {
                let r = rotation + 1;
                self.set_frame_rotation(i, r);
                let p = self.entities[i].pos;
                self.game_event(GameEvent::BlockChange, p, Context::of(Some(self.actor_source()), None));
                true
            }
            // Nothing is leashed to the bench player; a player entity uses a knot through
            // `Sim::player_interact`.
            AttachedKind::LeashKnot | AttachedKind::Painting { .. } => false,
            // `Cushion.interact`: the player sits down.
            AttachedKind::Cushion { .. } => {
                self.note(at, "the bench player does not sit on a cushion; a player entity does");
                true
            }
        }
    }

    /// `Item.useOn` of the items that make these entities: `HangingEntityItem`,
    /// `ItemFrameItem`, `CushionItem` and `LeadItem`. `None` for any other item.
    pub(crate) fn attached_item_use_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> Option<UseResult> {
        let used = match held.item.as_str() {
            "minecraft:item_frame" | "minecraft:glow_item_frame" | "minecraft:painting" => {
                self.hanging_item_use_on(pos, held, face)
            }
            // `LeadItem.useOn`.
            "minecraft:lead" => {
                let fence = self.p.info(self.get(pos)).has_tag("minecraft:fences");
                let bound = fence && self.actor().is_some_and(|p| self.bind_player_mobs(p, pos));
                return Some(if bound { UseResult::Success } else { UseResult::Pass });
            }
            _ if self.held_tagged(Some(held), "minecraft:cushions") => self.cushion_use_on(pos, held, face, hit, facing),
            _ => return None,
        };
        Some(used)
    }

    /// `HangingEntityItem.useOn`: a frame or painting goes in front of the face clicked if it can
    /// stay there.
    fn hanging_item_use_on(&mut self, pos: Pos, held: &Stack, face: Dir) -> UseResult {
        let at = pos.offset(face);
        let painting = held.item == "minecraft:painting";
        // `mayPlace`: a painting only on a wall, a frame anywhere in the build height; the bench
        // player may use items everywhere.
        let may = if painting { face.is_horizontal() } else { (self.min_y()..=self.max_y()).contains(&at.y) };
        if !may {
            return UseResult::Fail;
        }
        let (uid, random, a) = if painting {
            match self.painting_create(at, face) {
                Some(made) => made,
                None => return UseResult::Consume,
            }
        } else {
            let glow = held.item == "minecraft:glow_item_frame";
            let kind = AttachedKind::ItemFrame { glow, item: None, rotation: 0, drop_chance: 1.0, fixed: false, invisible: false };
            let uid = self.new_entity_id();
            let random = self.new_entity_random();
            (uid, random, Self::new_hanging(kind, at, face).0)
        };
        let c = center(&a.bb);
        if held.components.is_none() {
            if !self.can_be_placed(&a, c[1], None) {
                return UseResult::Consume;
            }
            self.add_attached(uid, random, a, c);
        } else {
            // `EntityType.createDefaultStackConfig`: the stack's components go to the entity, and
            // may decide whether it can stay.
            let i = self.add_attached(uid, random, a, c);
            self.apply_stack_config(i, held);
            let made = self.attached(i).clone();
            if !self.can_be_placed(&made, center(&made.bb)[1], Some(uid)) {
                self.entities[i].alive = false;
                return UseResult::Consume;
            }
        }
        // The placing sound only plays; `gameEvent(player, ENTITY_PLACE, entity.position())`.
        let c = self.index_of(uid).map_or(c, |i| self.entities[i].pos);
        self.game_event(GameEvent::EntityPlace, c, Context::of(Some(self.actor_source()), None));
        self.hand_consume(1);
        UseResult::Success
    }

    /// `Painting.create`: of the placeable variants that would stay here, the largest are kept,
    /// and one is drawn from the painting's own generator.
    fn painting_create(&mut self, at: Pos, face: Dir) -> Option<(u64, LegacyRandom, Attached)> {
        // `new Painting(level, pos)`: the entity is made, with its id and generator, first.
        let uid = self.new_entity_id();
        let mut random = self.new_entity_random();
        let (mut a, _) = Self::new_hanging(self.default_painting(), at, face);
        let data = self.p.data.clone();
        let tag = data.registry_tags.get("minecraft:painting_variant");
        let placeable: Vec<&str> = match tag.and_then(|t| t.get("minecraft:placeable")) {
            Some(ids) => ids.iter().map(String::as_str).collect(),
            None if tag.is_some() => Vec::new(),
            None => PLACEABLE.to_vec(),
        };
        let mut fits = Vec::new();
        for kind in placeable.into_iter().filter_map(|v| self.painting_of(v)) {
            a.kind = kind;
            let y = center(&a.recalc_box())[1];
            if self.can_be_placed(&a, y, None) {
                fits.push(a.kind.clone());
            }
        }
        let area = |k: &AttachedKind| match k {
            AttachedKind::Painting { size: (w, h), .. } => w * h,
            _ => 0,
        };
        let largest = fits.iter().map(area).max()?;
        fits.retain(|k| area(k) >= largest);
        // RANDOM: Util.getRandomSafe(potentialVariants, candidate.random), a nextInt(size) from
        // the painting's own generator.
        let k = random.next_int(fits.len() as i32) as usize;
        if fits.len() > 1 {
            self.chance(at, "a placed painting picks one of the largest variants that fit by chance");
        }
        a.kind = fits.swap_remove(k);
        a.recalc();
        Some((uid, random, a))
    }

    /// `Painting.applyImplicitComponent` and `Cushion.applyImplicitComponent`: whether entity `i`
    /// takes the component.
    pub(crate) fn attached_apply_component(&mut self, i: usize, key: &str, value: &Nbt) -> bool {
        let Nbt::String(v) = value else { return false };
        let painted = self.painting_of(v);
        let EntityKind::Attached(a) = &mut self.entities[i].kind else { return false };
        match &mut a.kind {
            AttachedKind::Painting { .. } if key == "minecraft:painting/variant" => {
                if let Some(painted) = painted {
                    a.kind = painted;
                }
                self.attached_recalc(i);
                true
            }
            AttachedKind::Cushion { color } if key == "minecraft:cushion/color" => {
                *color = v.to_string();
                true
            }
            _ => false,
        }
    }

    // Cushions.

    /// `CushionItem.useOn`: a cushion goes on the top of a block, where it has something under
    /// it, is not buried, and no other cushion is.
    fn cushion_use_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        // `recalculateContextForSpecialCollisionShapes`: the player's eye is followed to the
        // collision shape.
        let clicked = self.get(pos);
        let (mut face, mut hit) = (face, hit);
        if self.p.info(clicked).has_tag("minecraft:cushion_uses_collision_shape")
            && let Some(i) = self.actor()
        {
            let [x, _, z] = self.entities[i].pos;
            let from = [x, self.eye_y(i), z];
            let ray = [hit[0] - from[0], hit[1] - from[1], hit[2] - from[2]];
            // `Vec3.normalize`, which gives nothing for next to nothing.
            let len = crate::entity::len_sqr(ray).sqrt();
            let on = |k: usize| if len < 1.0e-5f32 as f64 { 0.0 } else { ray[k] / len * 0.001 };
            let to = [hit[0] + on(0), hit[1] + on(1), hit[2] + on(2)];
            let boxes = self.collision_boxes(clicked, pos, &crate::entity::CollCtx::EMPTY);
            if let Some(met) = crate::projectile::shape_clip(&boxes, from, to, pos) {
                (face, hit) = (met.dir, met.loc);
            }
        }
        if face != Dir::Up {
            return UseResult::Fail;
        }
        // `BlockPlaceContext.getClickedPos`.
        let click = self.use_click(pos, face, hit, facing);
        let probe = Ctx { click, pos, replace_clicked: true, item: held.item.clone() };
        let replace = self.replaceable_by(self.get(pos), &probe);
        let block = if replace { pos } else { pos.offset(face) };
        let at = [block.x as f64 + 0.5, hit[1], block.z as f64 + 0.5];
        // `EntityType.getSpawnAABB`.
        let spawn = Attached::cushion_box(at);
        if !self.cushion_would_survive(&spawn) || self.cushion_anchor_buried(&spawn) {
            return UseResult::Fail;
        }
        let cushions = self.entities_in(&spawn, |e| {
            matches!(&e.kind, EntityKind::Attached(a) if matches!(a.kind, AttachedKind::Cushion { .. }))
        });
        if !cushions.is_empty() {
            return UseResult::Fail;
        }
        let color = held.item.trim_start_matches("minecraft:").trim_end_matches("_cushion").to_string();
        // `EntityType.create`: the entity, then its spawn yaw.
        let uid = self.new_entity_id();
        let random = self.new_entity_random();
        // RANDOM: Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F), the yaw `snapTo`
        // replaces at once.
        self.random.next_float();
        let mut a = Attached::new(AttachedKind::Cushion { color }, Pos::new(cell(at[0]), cell(at[1]), cell(at[2])), Dir::South);
        // `Direction.fromYRot(placeContext.getRotation()).toYRot()`.
        a.y_rot = crate::boat::to_y_rot(click.horizontal());
        a.bb = Attached::cushion_box(at);
        let y_rot = a.y_rot;
        let i = self.add_attached(uid, random, a, at);
        if self.apply_stack_config(i, held) {
            // `snapTo` comes after the item's data.
            self.set_entity_pos(i, at);
            self.attached_mut(i).y_rot = y_rot;
        }
        self.cushion_fire_check(i);
        // The placing sound only plays; `cushion.gameEvent(ENTITY_PLACE, player)`.
        let p = self.entities[i].pos;
        self.game_event(GameEvent::EntityPlace, p, Context::of(Some(self.actor_source()), None));
        self.hand_consume(1);
        UseResult::Success
    }

    /// `Cushion.wouldSurviveAt`.
    fn cushion_would_survive(&self, b: &Aabb) -> bool {
        self.cushion_anchor_below(b) && !self.cushion_covered(b)
    }

    /// `Cushion.hasAnchorBelow`: a block whose shape's bounds reach into the sixty-fourth of a
    /// block under the cushion. The game data holds collision shapes only, so they stand in for
    /// the outline shapes `getShape` gives.
    fn cushion_anchor_below(&self, b: &Aabb) -> bool {
        let anchor = [b[0], b[1] - 0.015625, b[2], b[3].next_down(), b[1], b[5].next_down()];
        let search = [anchor[0], anchor[1] - 0.125, anchor[2], anchor[3], anchor[4], anchor[5]];
        cells(&search).any(|p| {
            let s = self.get(p);
            let boxes = match self.open_shulker_shape(p) {
                Some(b) => vec![b],
                None => self.offset_boxes(s, p, self.p.data.boxes(s).to_vec()),
            };
            if boxes.is_empty() {
                return false;
            }
            let o = [p.x as f64, p.y as f64, p.z as f64];
            let mut bounds = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
            for q in &boxes {
                for k in 0..3 {
                    bounds[k] = bounds[k].min(q[k] + o[k]);
                    bounds[k + 3] = bounds[k + 3].max(q[k + 3] + o[k]);
                }
            }
            intersects(&bounds, &anchor)
        })
    }

    /// `Cushion.isAnchorBuried`: the slice the cushion rests in is filled by collision shapes.
    fn cushion_anchor_buried(&self, b: &Aabb) -> bool {
        let slice = next_deflated(&[b[0], b[1], b[2], b[3], b[1] + 0.015625, b[5]]);
        let ctx = crate::projectile::empty_ctx();
        let boxes = self.colliders(&slice, &ctx);
        covered(&slice, &boxes)
    }

    /// `Cushion.isCoveredBySuffocatingBlocks`.
    fn cushion_covered(&self, b: &Aabb) -> bool {
        cells(&next_deflated(b)).all(|p| self.suffocating(self.get(p), p))
    }

    /// `Cushion.tickAtCheckInterval`: the fluid at its block acts on it, then fire under it burns it.
    fn cushion_check_tick(&mut self, i: usize) {
        let bp = self.entities[i].block_pos();
        if let Some(f) = self.fluid_at(bp) {
            // `collidedWithFluid` with no movement: the centre inside the fluid's box grown by
            // half the cushion.
            let h = self.fluid_height(bp) as f64;
            let fb = [bp.x as f64, bp.y as f64, bp.z as f64, bp.x as f64 + 1.0, bp.y as f64 + h, bp.z as f64 + 1.0];
            let b = self.attached(i).bb;
            let half = [(b[3] - b[0]) * 0.5 - 1.0e-7, (b[4] - b[1]) * 0.5 - 1.0e-7, (b[5] - b[2]) * 0.5 - 1.0e-7];
            let c = center(&b);
            let inside = (0..3).all(|k| c[k] >= fb[k] - half[k] && c[k] < fb[k + 3] + half[k]);
            if inside {
                let mut fx = Effects::default();
                if f.kind == FluidKind::Lava {
                    fx.apply(Effect::ClearFreeze);
                    fx.apply(Effect::LavaIgnite);
                    fx.run_after(Effect::LavaIgnite, Act::LavaHurt);
                } else {
                    fx.apply(Effect::Extinguish);
                }
                self.run_effects(i, fx);
            }
        }
        self.cushion_fire_check(i);
    }

    /// `Cushion.destroyIfInFire`: a fire block in its box hurts it once.
    fn cushion_fire_check(&mut self, i: usize) {
        if !self.entities[i].alive {
            return;
        }
        let b = next_deflated(&self.attached(i).bb);
        if cells(&b).any(|p| self.p.info(self.get(p)).has_tag("minecraft:fire")) {
            self.attached_hurt(i, "minecraft:in_fire", None);
        }
    }
}

impl Attached {
    /// The box `recalc` gives, worked out again.
    fn recalc_box(&mut self) -> Aabb {
        self.recalc();
        self.bb
    }
}

/// Whether the boxes fill `slice` wholly, as `Shapes.join(slice, colliders, ONLY_FIRST)` leaving
/// nothing.
fn covered(slice: &Aabb, boxes: &[Aabb]) -> bool {
    let mut cuts: [Vec<f64>; 3] = Default::default();
    for (k, c) in cuts.iter_mut().enumerate() {
        c.push(slice[k]);
        c.push(slice[k + 3]);
        for b in boxes {
            for v in [b[k], b[k + 3]] {
                if v > slice[k] && v < slice[k + 3] {
                    c.push(v);
                }
            }
        }
        c.sort_by(f64::total_cmp);
        c.dedup();
    }
    let mid = |c: &Vec<f64>, n: usize| (c[n] + c[n + 1]) / 2.0;
    for x in 0..cuts[0].len() - 1 {
        for y in 0..cuts[1].len() - 1 {
            for z in 0..cuts[2].len() - 1 {
                let p = [mid(&cuts[0], x), mid(&cuts[1], y), mid(&cuts[2], z)];
                if !boxes.iter().any(|b| (0..3).all(|k| b[k] <= p[k] && p[k] <= b[k + 3])) {
                    return false;
                }
            }
        }
    }
    true
}

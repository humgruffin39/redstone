//! Projectiles a dispenser fires, as `ProjectileDispenseBehavior` makes them: arrows
//! (`AbstractArrow`, `Arrow`, `SpectralArrow`), thrown items (`ThrowableProjectile`,
//! `ThrowableItemProjectile` and its snowballs, eggs, potions and bottles o' enchanting), fire
//! charges (`SmallFireball`), wind charges (`AbstractWindCharge`, `WindCharge`) and firework
//! rockets (`FireworkRocketEntity`). How they find what they hit is `ProjectileUtil` and
//! `BlockGetter.clip`; what the blocks they hit do is in `hit.rs`.
//!
//! A dispensed projectile has no owner, so the owner checks of `Projectile` always pass as they do
//! for `null`. Rotations, particles and sounds are left out, but every draw a sound's pitch makes
//! from a generator is made, so later draws stay the game's.

use crate::Sim;
use crate::burn::Effects;
use crate::living::DamageSource;
use crate::entity::{Aabb, CollCtx, EntityKind, cell, intersects, len_sqr};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Dir, Pos};

/// The entity types copied here, for the coverage list.
pub const COPIED_TYPES: &[&str] = &[
    "minecraft:arrow",
    "minecraft:spectral_arrow",
    "minecraft:snowball",
    "minecraft:egg",
    "minecraft:splash_potion",
    "minecraft:lingering_potion",
    "minecraft:experience_bottle",
    "minecraft:small_fireball",
    "minecraft:wind_charge",
    "minecraft:firework_rocket",
    "minecraft:trident",
    "minecraft:fireball",
    "minecraft:dragon_fireball",
    "minecraft:wither_skull",
    "minecraft:breeze_wind_charge",
    "minecraft:shulker_bullet",
    "minecraft:llama_spit",
    "minecraft:ender_pearl",
    "minecraft:eye_of_ender",
    "minecraft:fishing_bobber",
];

/// The `ThrowableItemProjectile`s a dispenser throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Throwable {
    /// `Snowball`.
    Snowball,
    /// `IceBall`.
    IceBall,
    /// `ThrownEgg`, for any of the three eggs.
    Egg,
    /// `ThrownSplashPotion`.
    SplashPotion,
    /// `ThrownLingeringPotion`.
    LingeringPotion,
    /// `ThrownExperienceBottle`.
    ExperienceBottle,
    /// `ThrownEnderpearl`.
    EnderPearl,
}

/// `AbstractArrow.Pickup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pickup {
    Disallowed,
    Allowed,
    CreativeOnly,
}

/// What an `AbstractArrow` keeps beyond the fields of `EntityKind::Arrow`: `baseDamage`, the
/// crit flag, `PierceLevel`, `firedFromWeapon`, `piercingIgnoreEntityIds` and
/// `piercedAndKilledEntities` (by entity id, `None` until the first pierce makes them), and a
/// `SpectralArrow`'s glowing `duration`.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrowState {
    pub base_damage: f64,
    pub crit: bool,
    pub pierce_level: u8,
    pub weapon: Option<Stack>,
    pub(crate) pierce_ignore: Option<Vec<u64>>,
    pub(crate) pierced_killed: Option<Vec<u64>>,
    pub glow_duration: i32,
}

impl Default for ArrowState {
    fn default() -> ArrowState {
        ArrowState {
            base_damage: 2.0,
            crit: false,
            pierce_level: 0,
            weapon: None,
            pierce_ignore: None,
            pierced_killed: None,
            glow_duration: 200,
        }
    }
}

/// `ProjectileDeflection`: what an entity a projectile hits does to it instead of being hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deflection {
    /// `NONE`: the hit goes on.
    None,
    /// `REVERSE`: back the way it came at half speed, turned by a drawn angle.
    Reverse,
    /// `AIM_DEFLECT`: along where the deflecting entity looks.
    AimDeflect,
    /// `MOMENTUM_DEFLECT`: along the deflecting entity's last movement.
    MomentumDeflect,
}

/// A `BlockHitResult`: a miss carries where the ray ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockHit {
    pub(crate) miss: bool,
    pub(crate) loc: [f64; 3],
    pub(crate) dir: Dir,
    pub(crate) pos: Pos,
    /// `isWorldBorderHit`.
    pub(crate) border: bool,
}

/// What a projectile may hit: an entity, and which part of it if it is a dragon.
type Target = (usize, Option<usize>);

/// A `HitResult` of a projectile's move: a block (or a miss), or an entity and where it was met.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Hit {
    Block(BlockHit),
    Entity(usize, [f64; 3]),
    /// A dragon and which of its parts.
    Part(usize, usize, [f64; 3]),
}

impl Hit {
    fn on(target: Target, loc: [f64; 3]) -> Hit {
        match target {
            (j, None) => Hit::Entity(j, loc),
            (j, Some(part)) => Hit::Part(j, part, loc),
        }
    }

    pub(crate) fn miss(&self) -> bool {
        matches!(self, Hit::Block(b) if b.miss)
    }

    pub(crate) fn loc(&self) -> [f64; 3] {
        match self {
            Hit::Block(b) => b.loc,
            Hit::Entity(_, l) | Hit::Part(_, _, l) => *l,
        }
    }
}

pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn dist_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    len_sqr(sub(a, b))
}

/// `Vec3.normalize`.
pub(crate) fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = len_sqr(v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

pub(crate) fn step(d: Dir) -> [f64; 3] {
    let v = d.vec();
    [v.x as f64, v.y as f64, v.z as f64]
}

/// `BlockPos.containing`.
pub(crate) fn containing(v: [f64; 3]) -> Pos {
    Pos::new(cell(v[0]), cell(v[1]), cell(v[2]))
}

/// `AABB.expandTowards`.
fn expand_towards(b: &Aabb, d: [f64; 3]) -> Aabb {
    let mut o = *b;
    for k in 0..3 {
        if d[k] < 0.0 {
            o[k] += d[k];
        } else if d[k] > 0.0 {
            o[k + 3] += d[k];
        }
    }
    o
}

/// `AABB.inflate`.
fn inflate(b: &Aabb, v: f64) -> Aabb {
    [b[0] - v, b[1] - v, b[2] - v, b[3] + v, b[4] + v, b[5] + v]
}

/// `AABB.contains(Vec3)`.
fn contains(b: &Aabb, p: [f64; 3]) -> bool {
    (0..3).all(|k| p[k] >= b[k] && p[k] < b[k + 3])
}

/// `Direction.getApproximateNearest`, in floats, starting from `Float.MIN_VALUE`.
fn approximate_nearest(d: [f64; 3]) -> Dir {
    let (x, y, z) = (d[0] as f32, d[1] as f32, d[2] as f32);
    let mut result = Dir::North;
    let mut best = f32::from_bits(1);
    for dir in Dir::ALL {
        let n = dir.vec();
        let dot = x * n.x as f32 + y * n.y as f32 + z * n.z as f32;
        if dot > best {
            best = dot;
            result = dir;
        }
    }
    result
}

/// `AABB.clipPoint`.
#[allow(clippy::too_many_arguments)]
fn clip_point(
    scale: &mut f64,
    dir: Option<Dir>,
    da: f64,
    db: f64,
    dc: f64,
    point: f64,
    min_b: f64,
    max_b: f64,
    min_c: f64,
    max_c: f64,
    new_dir: Dir,
    from_a: f64,
    from_b: f64,
    from_c: f64,
) -> Option<Dir> {
    let s = (point - from_a) / da;
    let pb = from_b + s * db;
    let pc = from_c + s * dc;
    if 0.0 < s && s < *scale && min_b - 1.0e-7 < pb && pb < max_b + 1.0e-7 && min_c - 1.0e-7 < pc && pc < max_c + 1.0e-7 {
        *scale = s;
        Some(new_dir)
    } else {
        dir
    }
}

/// `AABB.getDirection`: the face of `b` the segment enters first, nearer than `scale` so far.
fn box_direction(b: &Aabb, from: [f64; 3], scale: &mut f64, mut dir: Option<Dir>, d: [f64; 3]) -> Option<Dir> {
    let [dx, dy, dz] = d;
    let [fx, fy, fz] = from;
    if dx > 1.0e-7 {
        dir = clip_point(scale, dir, dx, dy, dz, b[0], b[1], b[4], b[2], b[5], Dir::West, fx, fy, fz);
    } else if dx < -1.0e-7 {
        dir = clip_point(scale, dir, dx, dy, dz, b[3], b[1], b[4], b[2], b[5], Dir::East, fx, fy, fz);
    }
    if dy > 1.0e-7 {
        dir = clip_point(scale, dir, dy, dz, dx, b[1], b[2], b[5], b[0], b[3], Dir::Down, fy, fz, fx);
    } else if dy < -1.0e-7 {
        dir = clip_point(scale, dir, dy, dz, dx, b[4], b[2], b[5], b[0], b[3], Dir::Up, fy, fz, fx);
    }
    if dz > 1.0e-7 {
        dir = clip_point(scale, dir, dz, dx, dy, b[2], b[0], b[3], b[1], b[4], Dir::North, fz, fx, fy);
    } else if dz < -1.0e-7 {
        dir = clip_point(scale, dir, dz, dx, dy, b[5], b[0], b[3], b[1], b[4], Dir::South, fz, fx, fy);
    }
    dir
}

/// The static `AABB.clip(Iterable<AABB>, from, to, pos)`: boxes relative to `pos`.
fn boxes_clip(boxes: &[Aabb], from: [f64; 3], to: [f64; 3], pos: Pos) -> Option<BlockHit> {
    let mut scale = 1.0;
    let mut dir = None;
    let d = sub(to, from);
    let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
    for b in boxes {
        let moved = [b[0] + x, b[1] + y, b[2] + z, b[3] + x, b[4] + y, b[5] + z];
        dir = box_direction(&moved, from, &mut scale, dir, d);
    }
    let dir = dir?;
    Some(BlockHit { miss: false, loc: [from[0] + scale * d[0], from[1] + scale * d[1], from[2] + scale * d[2]], dir, pos, border: false })
}

/// A ray against a block's shape `boxes`, taking the face of its interaction shape `over` when the
/// ray meets that first.
pub(crate) fn shape_hit(boxes: &[Aabb], over: &[Aabb], from: [f64; 3], to: [f64; 3], p: Pos) -> Option<BlockHit> {
    let mut hit = shape_clip(boxes, from, to, p)?;
    if let Some(o) = shape_clip(over, from, to, p)
        && len_sqr(sub(o.loc, from)) < len_sqr(sub(hit.loc, from))
    {
        hit.dir = o.dir;
    }
    Some(hit)
}

/// `VoxelShape.clip`: a start inside the shape is hit at once, from the side the ray looks back
/// through.
pub(crate) fn shape_clip(boxes: &[Aabb], from: [f64; 3], to: [f64; 3], pos: Pos) -> Option<BlockHit> {
    if boxes.is_empty() {
        return None;
    }
    let diff = sub(to, from);
    if len_sqr(diff) < 1.0e-7 {
        return None;
    }
    let test = add(from, scale(diff, 0.001));
    let rel = [test[0] - pos.x as f64, test[1] - pos.y as f64, test[2] - pos.z as f64];
    if boxes.iter().any(|b| contains(b, rel)) {
        return Some(BlockHit { miss: false, loc: test, dir: approximate_nearest(diff).opposite(), pos, border: false });
    }
    boxes_clip(boxes, from, to, pos)
}

/// `CollisionContext.empty()`: scaffolding counts as stood on, powder snow as empty.
pub(crate) fn empty_ctx() -> CollCtx {
    CollCtx { bottom: f64::INFINITY, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false, stands_on_lava: false, ignored: [None; 2] }
}

/// `Mth.ceil` of a double.
fn ceil(v: f64) -> i32 {
    let i = v as i32;
    if v > i as f64 { i + 1 } else { i }
}

/// `ProjectileUtil.computeMargin`.
fn compute_margin(ticks: u32) -> f32 {
    0.0f32.max(0.3f32.min((ticks as i32 - 2) as f32 / 20.0f32))
}

/// The potion of a stack's `minecraft:potion_contents`, and whether it adds effects of its own.
fn potion_of(stack: &Stack) -> (Option<String>, bool) {
    let Some(c) = stack.components.as_deref().and_then(|c| from_snbt(c).ok()) else { return (None, false) };
    let id = |s: &str| if s.contains(':') { s.to_string() } else { format!("minecraft:{s}") };
    match path(&c, &["minecraft:potion_contents"]) {
        Some(Nbt::String(s)) => (Some(id(s)), false),
        Some(v @ Nbt::Compound(_)) => {
            let potion = match path(v, &["potion"]) {
                Some(Nbt::String(s)) => Some(id(s)),
                _ => None,
            };
            let custom = matches!(path(v, &["custom_effects"]), Some(Nbt::List(l)) if !l.is_empty());
            (potion, custom)
        }
        _ => (None, false),
    }
}

/// `yRot` and `xRot` along movement `v`, as `Projectile.shoot` and `updateRotation` work them out.
pub(crate) fn movement_rotation(v: [f64; 3]) -> [f32; 2] {
    let degrees = |y: f64, x: f64| (crate::minecart::atan2(y, x) * 180.0 / std::f32::consts::PI as f64) as f32;
    [degrees(v[0], v[2]), degrees(v[1], (v[0] * v[0] + v[2] * v[2]).sqrt())]
}

/// `Projectile.lerpRotation`'s turns: `from` brought within half a turn of `to`.
fn nearest_turn(mut from: f32, to: f32) -> f32 {
    while to - from < -180.0 {
        from -= 360.0;
    }
    while to - from >= 180.0 {
        from += 360.0;
    }
    from
}

/// `PotionContents.is(tag)` of the potion tags, which all hold only `minecraft:water`; custom
/// effects make it false.
pub(crate) fn is_plain_water(stack: &Stack) -> bool {
    let (potion, custom) = potion_of(stack);
    !custom && potion.as_deref() == Some("minecraft:water")
}

/// `PotionContents.hasEffects`: the potions without effects are water and the three bases.
pub(crate) fn potion_has_effects(stack: &Stack) -> bool {
    let (potion, custom) = potion_of(stack);
    let plain = |p: &str| {
        matches!(p, "minecraft:water" | "minecraft:mundane" | "minecraft:thick" | "minecraft:awkward")
    };
    custom || potion.is_some_and(|p| !plain(&p))
}

/// A firework item's `minecraft:fireworks`: its flight duration and how many explosions it has.
/// The rocket's own default is one flight and none; a removed component has neither.
fn fireworks_of(stack: &Stack) -> Option<(i32, usize)> {
    let c = stack.components.as_deref().and_then(|c| from_snbt(c).ok());
    let Some(c) = c else { return Some((1, 0)) };
    if path(&c, &["!minecraft:fireworks"]).is_some() {
        return None;
    }
    let Some(f) = path(&c, &["minecraft:fireworks"]) else { return Some((1, 0)) };
    let flight = match path(f, &["flight_duration"]) {
        Some(Nbt::Byte(n)) => *n as i32,
        Some(Nbt::Short(n)) => *n as i32,
        Some(Nbt::Int(n)) => *n,
        _ => 0,
    };
    let explosions = match path(f, &["explosions"]) {
        Some(Nbt::List(l)) => l.len(),
        _ => 0,
    };
    Some((flight, explosions))
}


/// Whether entity `e` is a `Projectile`.
pub(crate) fn is_projectile(e: &crate::entity::Entity) -> bool {
    matches!(
        e.kind,
        EntityKind::Arrow { .. }
            | EntityKind::Thrown { .. }
            | EntityKind::SmallFireball { .. }
            | EntityKind::WindCharge { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_)
            | EntityKind::LlamaSpit
            | EntityKind::FishingBobber(_)
            | EntityKind::Firework { .. }
    )
}

impl Sim {
    // Dispensing.

    /// `ProjectileDispenseBehavior.execute`: makes the projectile the item's `asProjectile` gives,
    /// shoots it (`Projectile.spawnProjectileUsingShoot`) and uses up one item.
    pub(crate) fn dispense_projectile(&mut self, pos: Pos, facing: Dir, st: Stack) -> Option<Stack> {
        let item = st.item.trim_start_matches("minecraft:").to_string();
        let one = Stack { count: 1, ..st.clone() };
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let s = step(facing);
        // `DispenseConfig.DEFAULT`'s place: `getDispensePosition(source, 0.7, (0, 0.1, 0))`.
        let default_at = [c[0] + (0.7 * s[0] + 0.0), c[1] + (0.7 * s[1] + 0.1), c[2] + (0.7 * s[2] + 0.0)];
        // Fire and wind charges: `getDispensePosition(source, 1.0, Vec3.ZERO)`.
        let charge_at = [c[0] + (1.0 * s[0] + 0.0), c[1] + (1.0 * s[1] + 0.0), c[2] + (1.0 * s[2] + 0.0)];
        // `FireworkRocketItem.getEntityJustOutsideOfBlockPos`.
        let k = 0.5000099999997474;
        let firework_at = [c[0] + s[0] * k, c[1] + s[1] * k, c[2] + s[2] * k];
        let Some((i, power, uncertainty)) = self.as_projectile(one, [default_at, charge_at, firework_at], s, pos) else {
            self.note(pos, format!("fires {item}, which the simulator does not copy"));
            return Some(st);
        };
        self.shoot(i, s, power, uncertainty);
        self.chance(pos, "fires a projectile whose spread is drawn by chance");
        Some(Stack { count: st.count - 1, ..st })
    }

    /// Whether an item is a `ProjectileItem`.
    pub(crate) fn is_projectile_item(item: &str) -> bool {
        matches!(
            item.trim_start_matches("minecraft:"),
            "arrow"
                | "tipped_arrow"
                | "spectral_arrow"
                | "snowball"
                | "egg"
                | "blue_egg"
                | "brown_egg"
                | "experience_bottle"
                | "splash_potion"
                | "lingering_potion"
                | "fire_charge"
                | "wind_charge"
                | "firework_rocket"
                | "trident"
        )
    }

    /// `ProjectileItem.asProjectile` for one item, with the `power` and `uncertainty` of its
    /// `createDispenseConfig`. `at` is where the caller puts it: most projectiles at the first,
    /// fire and wind charges at the second, rockets at the third. `s` is the way it is sent, which
    /// the charges draw their first direction around. `None` for an item the simulator does not
    /// copy as a projectile.
    pub(crate) fn as_projectile(&mut self, one: Stack, at: [[f64; 3]; 3], s: [f64; 3], pos: Pos) -> Option<(usize, f32, f32)> {
        let item = one.item.trim_start_matches("minecraft:").to_string();
        let [default_at, charge_at, firework_at] = at;
        Some(match item.as_str() {
            "arrow" | "tipped_arrow" | "spectral_arrow" => {
                // `ArrowItem.asProjectile` and `SpectralArrowItem.asProjectile`.
                let kind = EntityKind::Arrow {
                    spectral: item == "spectral_arrow",
                    trident: None,
                    stack: one,
                    in_ground: false,
                    in_ground_time: 0,
                    life: 0,
                    shake: 0,
                    pickup: Pickup::Allowed,
                    last_state: None,
                    extra: Default::default(),
                };
                (self.add_entity(kind, default_at, [0.0; 3]), 1.1f32, 6.0f32)
            }
            "snowball" | "egg" | "blue_egg" | "brown_egg" | "experience_bottle" | "splash_potion"
            | "lingering_potion" => {
                let what = match item.as_str() {
                    "snowball" => Throwable::Snowball,
                    "experience_bottle" => Throwable::ExperienceBottle,
                    "splash_potion" => Throwable::SplashPotion,
                    "lingering_potion" => Throwable::LingeringPotion,
                    _ => Throwable::Egg,
                };
                let i = self.add_entity(EntityKind::Thrown { what, stack: one }, default_at, [0.0; 3]);
                // `ThrowablePotionItem.createDispenseConfig`: half the spread, a quarter more power.
                let potion = matches!(what, Throwable::SplashPotion | Throwable::LingeringPotion);
                if potion { (i, 1.1f32 * 1.25f32, 6.0f32 * 0.5f32) } else { (i, 1.1f32, 6.0f32) }
            }
            "fire_charge" | "wind_charge" => {
                // `FireChargeItem.asProjectile` and `WindChargeItem.asProjectile`: the direction the
                // constructor is given is drawn from the level's generator, then replaced by `shoot`.
                // RANDOM: level.getRandom().triangle(direction.getStepX(), 0.11485000000000001), then
                // the same for Y and Z.
                let dir = [
                    self.random.triangle(s[0], 0.11485000000000001),
                    self.random.triangle(s[1], 0.11485000000000001),
                    self.random.triangle(s[2], 0.11485000000000001),
                ];
                // `AbstractHurtingProjectile(type, x, y, z, direction, level)`.
                let vel = scale(normalize(dir), 0.1);
                let kind = if item == "fire_charge" {
                    EntityKind::SmallFireball { stack: one, acceleration: 0.1 }
                } else {
                    EntityKind::WindCharge { acceleration: 0.0, no_deflect: 5, breeze: false }
                };
                // `WindChargeItem` sets the drawn direction as the speed; `shoot` replaces it.
                let vel = if item == "wind_charge" { dir } else { vel };
                (self.add_entity(kind, charge_at, vel), 1.0f32, 6.6666665f32)
            }
            "firework_rocket" => {
                let i = self.new_firework(one, firework_at);
                self.chance(pos, "fires a firework rocket whose flight time is drawn by chance");
                (i, 0.5f32, 1.0f32)
            }
            "trident" => {
                // `TridentItem.asProjectile`.
                let weapon = one.clone();
                let kind = EntityKind::Arrow {
                    spectral: false,
                    trident: Some(crate::Trident { loyalty: 0, dealt_damage: false }),
                    stack: one,
                    in_ground: false,
                    in_ground_time: 0,
                    life: 0,
                    shake: 0,
                    pickup: Pickup::Allowed,
                    last_state: None,
                    extra: Default::default(),
                };
                let i = self.add_entity(kind, default_at, [0.0; 3]);
                // `getLoyaltyFromItem`.
                let back = self.ench_trident_return(&weapon, i).clamp(0, 127);
                if let EntityKind::Arrow { trident: Some(t), .. } = &mut self.entities[i].kind {
                    t.loyalty = back;
                }
                (i, 1.1f32, 6.0f32)
            }
            _ => return None,
        })
    }

    /// `new FireworkRocketEntity(level, x, y, z, stack)` shot at an angle (`shotAtAngle`, as
    /// dispensers and crossbows make them): a little sideways drift and its flight time drawn.
    pub(crate) fn new_firework(&mut self, one: Stack, at: [f64; 3]) -> usize {
        let flight = 1 + fireworks_of(&one).map_or(0, |f| f.0);
        let kind = EntityKind::Firework { stack: one, life: 0, lifetime: 0, at_angle: true, attached: None };
        let i = self.add_entity(kind, at, [0.0; 3]);
        let r = &mut self.entities[i].random;
        // RANDOM: this.random.triangle(0.0, 0.002297) for x, then for z.
        let vx = r.triangle(0.0, 0.002297);
        let vz = r.triangle(0.0, 0.002297);
        // RANDOM: this.lifetime = 10 * flightCount + this.random.nextInt(6) + this.random.nextInt(7).
        let a = r.next_int(6);
        let b = r.next_int(7);
        self.entities[i].vel = [vx, 0.05, vz];
        if let EntityKind::Firework { lifetime, .. } = &mut self.entities[i].kind {
            *lifetime = 10 * flight + a + b;
        }
        i
    }

    /// `Projectile.shoot` (and `AbstractArrow.shoot`, which restarts `life`).
    pub(crate) fn shoot(&mut self, i: usize, d: [f64; 3], power: f32, uncertainty: f32) {
        let n = normalize(d);
        let spread = 0.0172275 * uncertainty as f64;
        let r = &mut self.entities[i].random;
        // RANDOM: getMovementToShoot: this.random.triangle(0.0, 0.0172275 * uncertainty) for x, y, z.
        let a = r.triangle(0.0, spread);
        let b = r.triangle(0.0, spread);
        let c = r.triangle(0.0, spread);
        let p = power as f64;
        self.entities[i].vel = [(n[0] + a) * p, (n[1] + b) * p, (n[2] + c) * p];
        if let EntityKind::Arrow { life, .. } = &mut self.entities[i].kind {
            *life = 0;
        }
        self.entities[i].rot = movement_rotation(self.entities[i].vel);
    }

    // Ticking.

    /// The tick of a projectile entity, or of an eye of ender.
    pub(crate) fn projectile_tick(&mut self, i: usize) {
        match self.entities[i].kind {
            EntityKind::Arrow { .. } => self.arrow_tick(i),
            EntityKind::Thrown { what: Throwable::EnderPearl, .. } if self.pearl_vanishes(i) => {
                self.entities[i].alive = false;
            }
            EntityKind::Thrown { what: Throwable::EnderPearl, .. } => {
                let (uid, before) = (self.entities[i].uid, self.entities[i].pos);
                self.throwable_tick(i);
                self.pearl_ticket(uid, before);
            }
            EntityKind::Thrown { .. } => self.throwable_tick(i),
            EntityKind::SmallFireball { .. }
            | EntityKind::WindCharge { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. } => self.hurting_tick(i),
            EntityKind::Firework { .. } => self.firework_tick(i),
            EntityKind::ShulkerBullet(_) => self.bullet_tick(i),
            EntityKind::LlamaSpit => self.spit_tick(i),
            EntityKind::EyeOfEnder { .. } => self.eye_tick(i),
            EntityKind::FishingBobber(_) => self.bobber_tick(i),
            _ => {}
        }
    }

    /// Whether `ThrownEnderpearl.tick` discards pearl `i`: its owner is a dead player
    /// (`findOwnerIncludingDeadPlayer`) and `ender_pearls_vanish_on_death` is on.
    fn pearl_vanishes(&self, i: usize) -> bool {
        let Some(owner) = self.entities[i].owner.and_then(|u| self.entity_in_levels(u)) else { return false };
        let dead = matches!(&owner.kind, EntityKind::Living(l) if l.player.is_some() && (!owner.alive || l.health <= 0.0));
        dead && self.rule_on("ender_pearls_vanish_on_death", true)
    }

    /// `Projectile.tick`: the game event of being shot the first time (`hasBeenShot`, which a
    /// new projectile has not), from its owner; `checkLeftOwner`; `Entity.baseTick`; and
    /// `leftOwnerChecked` cleared for the next tick.
    pub(crate) fn projectile_base_tick(&mut self, i: usize) {
        if !std::mem::replace(&mut self.entities[i].has_been_shot, true) {
            // `gameEvent(PROJECTILE_SHOOT, getOwner())`.
            let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
            let at = self.entities[i].pos;
            self.game_event(GameEvent::ProjectileShoot, at, Context::source(owner));
        }
        self.check_left_owner(i);
        self.base_tick(i);
        self.entities[i].left_owner_checked = false;
    }

    /// `Entity.isAffectedByBlocks`: not while passing through blocks, but a shulker bullet always
    /// is while it is there.
    pub(crate) fn affected_by_blocks(&self, i: usize) -> bool {
        let e = &self.entities[i];
        // `Vex.isAffectedByBlocks` ignores the `noPhysics` its tick sets.
        e.alive
            && (!e.no_physics
                || matches!(e.kind, EntityKind::ShulkerBullet(_))
                || matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:vex"))
    }

    /// `Entity.applyEffectsFromBlocks()` for a projectile, with the extinguishing sound's draws.
    pub(crate) fn projectile_effects(&mut self, i: usize) {
        let (affected, was) = (self.affected_by_blocks(i), self.on_fire(i));
        self.apply_block_effects(i);
        if affected {
            self.extinguished(i, was);
        }
    }

    /// `Entity.applyEffectsFromBlocks(from, to)` for a projectile.
    fn projectile_effects_between(&mut self, i: usize, from: [f64; 3], to: [f64; 3]) {
        let (affected, was) = (self.affected_by_blocks(i), self.on_fire(i));
        self.apply_effects_between(i, from, to);
        if affected {
            self.extinguished(i, was);
        }
    }

    /// `playEntityOnFireExtinguishedSound`, when the blocks put a burning projectile out; a
    /// `Fireball`, small or large, plays none.
    fn extinguished(&mut self, i: usize, was: bool) {
        let fireball = matches!(self.entities[i].kind, EntityKind::SmallFireball { .. } | EntityKind::LargeFireball { .. });
        if was && !self.on_fire(i) && !fireball {
            let r = &mut self.entities[i].random;
            // RANDOM: 1.6F + (this.random.nextFloat() - this.random.nextFloat()) * 0.4F for the pitch.
            r.next_float();
            r.next_float();
        }
    }

    fn in_ground(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { in_ground: true, .. })
    }

    fn set_in_ground(&mut self, i: usize, v: bool) {
        if let EntityKind::Arrow { in_ground, .. } = &mut self.entities[i].kind {
            *in_ground = v;
        }
    }

    /// `AbstractArrow.tick`, then the server half of `Arrow.tick`; for a trident first the start
    /// of `ThrownTrident.tick`, where one stuck for over four ticks counts as having dealt its
    /// damage, and a loyal one that has (or passes through blocks) flies back to its owner.
    fn arrow_tick(&mut self, i: usize) {
        if let EntityKind::Arrow { trident: Some(t), in_ground_time, .. } = &mut self.entities[i].kind
            && *in_ground_time > 4
        {
            t.dealt_damage = true;
        }
        if !self.trident_return(i) {
            return;
        }
        let trident = matches!(self.entities[i].kind, EntityKind::Arrow { trident: Some(_), .. });
        let physics = !self.entities[i].no_physics;
        let movement = self.entities[i].vel;
        let bp = self.entities[i].block_pos();
        let bs = self.get(bp);
        if !self.is_air(bs) && physics {
            // `getCollisionShape(level, pos)`, with the empty context.
            let at = self.entities[i].pos;
            let o = [bp.x as f64, bp.y as f64, bp.z as f64];
            for b in self.collision_boxes(bs, bp, &empty_ctx()) {
                let moved = [b[0] + o[0], b[1] + o[1], b[2] + o[2], b[3] + o[0], b[4] + o[1], b[5] + o[2]];
                if contains(&moved, at) {
                    self.entities[i].vel = [0.0; 3];
                    self.set_in_ground(i, true);
                    break;
                }
            }
        }
        if let EntityKind::Arrow { shake, .. } = &mut self.entities[i].kind
            && *shake > 0
        {
            *shake -= 1;
        }
        if self.is_in_water_or_rain(i) {
            self.entities[i].fire = self.entities[i].fire.min(0);
        }
        if self.in_ground(i) && physics {
            let last = match self.entities[i].kind {
                EntityKind::Arrow { last_state, .. } => last_state,
                _ => None,
            };
            if last != Some(bs) && self.arrow_should_fall(i) {
                self.arrow_start_falling(i);
            } else {
                // `tickDespawn`, which `ThrownTrident` skips for a loyal trident anyone may take.
                let e = &mut self.entities[i];
                if let EntityKind::Arrow { life, trident, pickup, .. } = &mut e.kind
                    && trident.is_none_or(|t| *pickup != Pickup::Allowed || t.loyalty <= 0)
                {
                    *life += 1;
                    if *life >= 1200 {
                        e.alive = false;
                    }
                }
            }
            if let EntityKind::Arrow { in_ground_time, .. } = &mut self.entities[i].kind {
                *in_ground_time += 1;
            }
            if self.entities[i].alive {
                self.projectile_effects(i);
            }
        } else {
            if let EntityKind::Arrow { in_ground_time, .. } = &mut self.entities[i].kind {
                *in_ground_time = 0;
            }
            let origin = self.entities[i].pos;
            if self.is_in_water(i) {
                // `getWaterInertia`, the same for both arrows; a trident keeps more.
                let inertia = if trident { 0.99f32 } else { 0.6f32 };
                self.entities[i].vel = scale(self.entities[i].vel, inertia as f64);
            }
            // It turns to the movement the tick began with, or backwards when it returns.
            let sign = if physics { 1.0 } else { -1.0 };
            let to = movement_rotation([movement[0] * sign, movement[1], movement[2] * sign]);
            self.turn_to(i, to, 0.2);
            // `checkLeftOwner` before the move, which `Projectile.tick` then does not repeat.
            self.check_left_owner(i);
            if physics {
                let ctx = self.coll_ctx(i);
                let hit = self.clip_including_border(origin, add(origin, movement), &ctx);
                self.arrow_step(i, hit);
            } else {
                self.set_entity_pos(i, add(origin, movement));
                self.projectile_effects(i);
            }
            if !self.is_in_water(i) {
                self.entities[i].vel = scale(self.entities[i].vel, 0.99f32 as f64);
            }
            if physics && !self.in_ground(i) {
                self.entities[i].vel[1] -= self.entities[i].gravity();
            }
            self.projectile_base_tick(i);
        }
        // `Arrow.tick`: a tipped arrow left in the ground for 600 ticks turns plain.
        let tipped = match &self.entities[i].kind {
            EntityKind::Arrow { spectral: false, trident: None, stack, in_ground: true, in_ground_time, .. } => {
                *in_ground_time != 0 && *in_ground_time >= 600 && potion_of(stack) != (None, false)
            }
            _ => false,
        };
        if tipped {
            let max = self.p.data.item("minecraft:arrow").map_or(64, |it| it.max_stack);
            if let EntityKind::Arrow { stack, .. } = &mut self.entities[i].kind {
                *stack = Stack { item: "minecraft:arrow".to_string(), count: 1, max, components: None };
            }
        }
    }

    /// The loyalty half of `ThrownTrident.tick`: false when the trident is gone. An owner that is
    /// gone, dead or a spectator lets it drop (as an item if anyone may take it); a non-player
    /// owner within its width and one of its eyes takes it back; otherwise it passes through
    /// blocks toward the owner's eyes, faster with more loyalty.
    fn trident_return(&mut self, i: usize) -> bool {
        let (loyalty, dealt, pickup) = match &self.entities[i].kind {
            EntityKind::Arrow { trident: Some(t), pickup, .. } => (t.loyalty, t.dealt_damage, *pickup),
            _ => return true,
        };
        let Some(o) = self.projectile_owner(i) else { return true };
        if loyalty <= 0 || !(dealt || self.entities[i].no_physics) {
            return true;
        }
        // `isAcceptibleReturnOwner`.
        if !self.entity_is_alive(o) || self.is_player(o) && self.is_spectator(o) {
            if pickup == Pickup::Allowed
                && let EntityKind::Arrow { stack, .. } = &self.entities[i].kind
            {
                let stack = stack.clone();
                let p = self.entities[i].pos;
                self.spawn_item([p[0], p[1] + 0.1f32 as f64, p[2]], stack, 10);
            }
            self.entities[i].alive = false;
            return false;
        }
        let eye = [self.entities[o].pos[0], self.entities[o].pos[1] + self.entities[o].eye_height() as f64, self.entities[o].pos[2]];
        let p = self.entities[i].pos;
        if !self.is_player(o) && dist_sqr(p, eye).sqrt() < self.entities[o].size().0 as f64 + 1.0 {
            self.entities[i].alive = false;
            return false;
        }
        self.entities[i].no_physics = true;
        let vec = sub(eye, p);
        // `setPosRaw`: only the height, without moving the box's section.
        let y = p[1] + vec[1] * 0.015 * loyalty as f64;
        self.set_entity_pos(i, [p[0], y, p[2]]);
        let accel = 0.05 * loyalty as f64;
        self.entities[i].vel = add(scale(self.entities[i].vel, 0.95), scale(normalize(vec), accel));
        // The return sound is played with a fixed pitch.
        true
    }

    /// `AbstractArrow.shouldFall`: nothing to rest on near its tip. Entities that can be stood on
    /// (boats, shulkers) are not among the simulator's.
    fn arrow_should_fall(&self, i: usize) -> bool {
        let p = self.entities[i].pos;
        let area = inflate(&[p[0], p[1], p[2], p[0], p[1], p[2]], 0.06);
        self.in_ground(i) && self.no_collision(&area, &empty_ctx())
    }

    /// `AbstractArrow.startFalling`.
    fn arrow_start_falling(&mut self, i: usize) {
        self.set_in_ground(i, false);
        let r = &mut self.entities[i].random;
        // RANDOM: this.random.nextFloat() * 0.2F for x, y and z.
        let f = [r.next_float() * 0.2f32, r.next_float() * 0.2f32, r.next_float() * 0.2f32];
        let v = self.entities[i].vel;
        self.entities[i].vel = [v[0] * f[0] as f64, v[1] * f[1] as f64, v[2] * f[2] as f64];
        if let EntityKind::Arrow { life, .. } = &mut self.entities[i].kind {
            *life = 0;
        }
        let at = self.entities[i].block_pos();
        self.chance(at, "an arrow loses its hold and falls at a speed drawn by chance");
    }

    /// `AbstractArrow.move` after a piston moved it: it falls when nothing holds it any more.
    pub(crate) fn projectile_pushed(&mut self, i: usize) {
        if matches!(self.entities[i].kind, EntityKind::Arrow { .. }) && self.arrow_should_fall(i) {
            self.arrow_start_falling(i);
        }
    }

    /// `AbstractArrow.stepMoveAndHit`. Dispensed arrows never pierce, and neither do tridents.
    fn arrow_step(&mut self, i: usize, block: BlockHit) {
        while self.entities[i].alive {
            let initial = self.entities[i].pos;
            let mut hits = match self.entities[i].kind {
                // `ThrownTrident.findHitEntities`: the nearest one, until it has dealt damage.
                EntityKind::Arrow { trident: Some(t), .. } => {
                    if t.dealt_damage {
                        Vec::new()
                    } else {
                        let e = &self.entities[i];
                        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
                        self.entity_hit_result(i, initial, block.loc, &area, compute_margin(e.ticks)).into_iter().collect()
                    }
                }
                _ => self.arrow_entity_hits(i, initial, block.loc),
            };
            hits.sort_by(|a, b| {
                let da = dist_sqr(initial, self.spot_of(a.0.0, a.0.1));
                let db = dist_sqr(initial, self.spot_of(b.0.0, b.0.1));
                da.total_cmp(&db)
            });
            let next = hits.first().map_or(block.loc, |h| h.1);
            self.set_entity_pos(i, next);
            self.projectile_effects_between(i, initial, next);
            if self.inside_portal_this_tick(i) {
                self.handle_portal(i);
            }
            if hits.is_empty() {
                if self.entities[i].alive && !block.miss {
                    self.hit_target_or_deflect(i, Hit::Block(block));
                }
                break;
            } else if self.entities[i].alive && !self.entities[i].no_physics {
                // `hitTargetsOrDeflectSelf`, until it is gone or deflected; a piercing arrow that
                // was not deflected looks again from where it is.
                let mut deflection = Deflection::None;
                for (target, loc) in hits {
                    deflection = self.hit_target_or_deflect(i, Hit::on(target, loc));
                    if !self.entities[i].alive || deflection != Deflection::None {
                        break;
                    }
                }
                let pierce = match &self.entities[i].kind {
                    EntityKind::Arrow { extra, .. } => extra.pierce_level,
                    _ => 0,
                };
                if pierce > 0 && deflection == Deflection::None {
                    continue;
                }
                break;
            }
        }
    }

    /// `Projectile.updateRotation`.
    pub(crate) fn update_rotation(&mut self, i: usize) {
        self.turn_to(i, movement_rotation(self.entities[i].vel), 0.2);
    }

    /// `Projectile.lerpRotation` on both axes: `speed` of the way to `to` from the rotation it had.
    fn turn_to(&mut self, i: usize, to: [f32; 2], speed: f32) {
        for (rot, to) in self.entities[i].rot.iter_mut().zip(to) {
            let from = nearest_turn(*rot, to);
            *rot = from + speed * (to - from);
        }
    }

    /// `ProjectileUtil.rotateTowardsMovement`.
    pub(crate) fn rotate_towards_movement(&mut self, i: usize, speed: f32) {
        let v = self.entities[i].vel;
        if v[0] * v[0] + v[1] * v[1] + v[2] * v[2] != 0.0 {
            let degrees = |y: f64, x: f64| (crate::minecart::atan2(y, x) * 180.0 / std::f32::consts::PI as f64) as f32;
            let across = (v[0] * v[0] + v[2] * v[2]).sqrt();
            self.turn_to(i, [degrees(v[2], v[0]) + 90.0, degrees(across, v[1]) - 90.0], speed);
        }
    }

    /// `ThrowableProjectile.tick`.
    fn throwable_tick(&mut self, i: usize) {
        if self.entities[i].first_tick {
            // `handleFirstTickBubbleColumn`.
            let b = self.entities[i].aabb();
            let (lo, hi) = (containing([b[0], b[1], b[2]]), containing([b[3], b[4], b[5]]));
            for z in lo.z..=hi.z {
                for y in lo.y..=hi.y {
                    for x in lo.x..=hi.x {
                        let p = Pos::new(x, y, z);
                        let s = self.get(p);
                        if self.p.kind(s) == crate::blocks::Kind::BubbleColumn {
                            self.bubble_inside(i, s, p, true);
                        }
                    }
                }
            }
        }
        let g = self.entities[i].gravity();
        if g != 0.0 {
            self.entities[i].vel[1] -= g;
        }
        let inertia = if self.is_in_water(i) { 0.8f32 } else { 0.99f32 };
        self.entities[i].vel = scale(self.entities[i].vel, inertia as f64);
        let hit = self.hit_on_move_vector(i);
        let to = if hit.miss() { add(self.entities[i].pos, self.entities[i].vel) } else { hit.loc() };
        self.set_entity_pos(i, to);
        self.update_rotation(i);
        self.projectile_effects(i);
        self.projectile_base_tick(i);
        if !hit.miss() && self.entities[i].alive {
            self.hit_target_or_deflect(i, hit);
        }
    }

    /// `AbstractHurtingProjectile.tick`, with `AbstractWindCharge.tick` and `WindCharge.tick`
    /// around it, for fire charges, wind charges, ghasts' fireballs, dragon fireballs and wither
    /// skulls. With no owner none is gone.
    fn hurting_tick(&mut self, i: usize) {
        let wind = matches!(self.entities[i].kind, EntityKind::WindCharge { .. });
        if wind && self.entities[i].block_pos().y > self.max_y() + 30 {
            let at = self.entities[i].pos;
            self.wind_charge_explode(i, at);
            self.entities[i].alive = false;
            return;
        }
        // `getInertia`, `getLiquidInertia` and `shouldBurn`: a dangerous wither skull slows the
        // most, and only fireballs burn.
        let (accel, inertia, liquid, burns) = match self.entities[i].kind {
            EntityKind::SmallFireball { acceleration, .. } | EntityKind::LargeFireball { acceleration, .. } => {
                (acceleration, 0.95f32, 0.8f32, true)
            }
            EntityKind::DragonFireball { acceleration } => (acceleration, 0.95f32, 0.8f32, false),
            EntityKind::WitherSkull { acceleration, dangerous } => {
                (acceleration, if dangerous { 0.73f32 } else { 0.95f32 }, 0.8f32, false)
            }
            EntityKind::WindCharge { acceleration, .. } => (acceleration, 1.0f32, 1.0f32, false),
            _ => return,
        };
        // A removed owner is no owner (`EntityReference.getEntity`), so the fireball flies on
        // and `owner.isRemoved()` never discards it here.
        let f = if self.is_in_water(i) { liquid } else { inertia } as f64;
        let v = self.entities[i].vel;
        let n = scale(normalize(v), accel);
        self.entities[i].vel = scale(add(v, n), f);
        if !self.has_chunk_at(self.entities[i].block_pos()) {
            self.entities[i].alive = false;
            return;
        }
        let hit = self.hit_on_move_vector(i);
        let to = if hit.miss() { add(self.entities[i].pos, self.entities[i].vel) } else { hit.loc() };
        self.rotate_towards_movement(i, 0.2);
        self.set_entity_pos(i, to);
        self.projectile_effects(i);
        self.projectile_base_tick(i);
        if burns {
            // `shouldBurn`: `igniteForSeconds(1.0F)`.
            self.ignite(i, 20);
        }
        if !hit.miss() && self.entities[i].alive {
            self.hit_target_or_deflect(i, hit);
        }
        if let EntityKind::WindCharge { no_deflect, .. } = &mut self.entities[i].kind
            && *no_deflect > 0
        {
            *no_deflect -= 1;
        }
    }

    /// `FireworkRocketEntity.tick` for a rocket on its own.
    fn firework_tick(&mut self, i: usize) {
        self.projectile_base_tick(i);
        let EntityKind::Firework { at_angle, attached, .. } = self.entities[i].kind else { return };
        if let Some(j) = attached.and_then(|u| self.index_of(u)) {
            self.firework_carries(i, j);
        } else if attached.is_none() && !at_angle {
            let h = if self.entities[i].horizontal_collision { 1.0 } else { 1.15 };
            let v = self.entities[i].vel;
            self.entities[i].vel = [v[0] * h, v[1] * 1.0 + 0.04, v[2] * h];
        }
        let movement = self.entities[i].vel;
        let hit = self.hit_on_move_vector(i);
        if attached.is_none() {
            self.entity_move(i, movement);
            self.projectile_effects(i);
            self.entities[i].vel = movement;
        }
        if !self.entities[i].no_physics && self.entities[i].alive && !hit.miss() {
            self.hit_target_or_deflect(i, hit);
        }
        self.update_rotation(i);
        let (life, lifetime) = match &mut self.entities[i].kind {
            EntityKind::Firework { life, lifetime, .. } => {
                *life += 1;
                (*life, *lifetime)
            }
            _ => return,
        };
        if life > lifetime {
            self.firework_explode(i);
        }
    }

    /// `FireworkRocketEntity.explode`: an explosion game event from its owner, then
    /// `dealExplosionDamage`, then it is gone.
    fn firework_explode(&mut self, i: usize) {
        let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
        let at = self.entities[i].pos;
        self.game_event(GameEvent::Explode, at, Context::source(owner));
        self.firework_damage(i);
        self.entities[i].alive = false;
    }

    /// `FireworkRocketEntity.dealExplosionDamage`: a rocket with explosions hurts every living
    /// entity within five blocks that it sees at its feet or its middle, by 5 and 2 for each
    /// explosion, less with distance (`fireworks(this, owner)`), and the entity it is stuck to in
    /// full.
    fn firework_damage(&mut self, i: usize) {
        let (n, attached) = match &self.entities[i].kind {
            EntityKind::Firework { stack, attached, .. } => (fireworks_of(stack).map_or(0, |f| f.1), *attached),
            _ => (0, None),
        };
        if n == 0 {
            return;
        }
        let amount = 5.0f32 + (n * 2) as f32;
        let rocket = self.entities[i].pos;
        let area = inflate(&self.entities[i].aabb(), 5.0);
        let targets = self.entities_in(&area, |e| matches!(e.kind, EntityKind::Living(_)));
        let ctx = self.coll_ctx(i);
        let owner = self.projectile_owner(i);
        if let Some(j) = attached.and_then(|u| self.index_of(u)) {
            let src = self.source_from(i, "minecraft:fireworks", owner);
            self.hurt_with(j, &src, amount);
        }
        for t in targets {
            if !self.entities[t].alive || attached == Some(self.entities[t].uid) || dist_sqr(rocket, self.entities[t].pos) > 25.0 {
                continue;
            }
            let p = self.entities[t].pos;
            let h = self.entities[t].size().1 as f64;
            // `target.getY(0.5 * testStep)` for steps 0 and 1.
            let sees = (0..2).any(|k| self.clip_hit(rocket, [p[0], p[1] + h * (0.5 * k as f64), p[2]], &ctx).miss);
            if sees {
                let damage = amount * ((5.0 - self.distance_to(i, t) as f64) / 5.0).sqrt() as f32;
                let src = self.source_from(i, "minecraft:fireworks", owner);
                self.hurt_with(t, &src, damage);
            }
        }
    }

    // Finding what is hit.

    /// `CollisionGetter.clipIncludingBorder`: `clip_hit`, but a ray from inside the world border
    /// ends there.
    pub(crate) fn clip_including_border(&self, from: [f64; 3], to: [f64; 3], ctx: &CollCtx) -> BlockHit {
        let hit = self.clip_hit(from, to, ctx);
        if !self.border.contains(from[0], from[2]) || self.border.contains(hit.loc[0], hit.loc[2]) {
            return hit;
        }
        let loc = self.border.clamp(hit.loc);
        BlockHit { miss: false, loc, dir: approximate_nearest(sub(hit.loc, from)), pos: containing(loc), border: true }
    }

    /// `BlockGetter.clip` with `ClipContext.Block.COLLIDER` and `ClipContext.Fluid.NONE`.
    pub(crate) fn clip_hit(&self, from: [f64; 3], to: [f64; 3], ctx: &CollCtx) -> BlockHit {
        self.clip_with(from, to, |p| {
            let s = self.get(p);
            self.clip_shape(s, &self.collision_boxes(s, p, ctx), from, to, p)
        })
    }

    /// `BlockGetter.traverseBlocks` with what `cell` finds in each block on the way.
    pub(crate) fn clip_with(&self, from: [f64; 3], to: [f64; 3], cell: impl Fn(Pos) -> Option<BlockHit>) -> BlockHit {
        let miss = BlockHit { miss: true, loc: to, dir: approximate_nearest(sub(from, to)), pos: containing(to), border: false };
        if from == to {
            return miss;
        }
        let lerp = |d: f64, a: f64, b: f64| a + d * (b - a);
        let t = [0, 1, 2].map(|k| lerp(-1.0e-7, to[k], from[k]));
        let f = [0, 1, 2].map(|k| lerp(-1.0e-7, from[k], to[k]));
        let mut cur = f.map(|v| v.floor() as i32);
        let at = |c: [i32; 3]| Pos::new(c[0], c[1], c[2]);
        if let Some(h) = cell(at(cur)) {
            return h;
        }
        let d = [0, 1, 2].map(|k| t[k] - f[k]);
        let sign = d.map(|v| if v == 0.0 { 0 } else if v > 0.0 { 1 } else { -1 });
        let delta = [0, 1, 2].map(|k| if sign[k] == 0 { f64::MAX } else { sign[k] as f64 / d[k] });
        let frac = |v: f64| v - v.floor();
        let mut tt = [0, 1, 2].map(|k| delta[k] * if sign[k] > 0 { 1.0 - frac(f[k]) } else { frac(f[k]) });
        while tt[0] <= 1.0 || tt[1] <= 1.0 || tt[2] <= 1.0 {
            let k = if tt[0] < tt[1] {
                if tt[0] < tt[2] { 0 } else { 2 }
            } else if tt[1] < tt[2] {
                1
            } else {
                2
            };
            cur[k] += sign[k];
            tt[k] += delta[k];
            if let Some(h) = cell(at(cur)) {
                return h;
            }
        }
        miss
    }

    /// `BlockGetter.clipWithInteractionOverride` of a block's shape `boxes`, which takes the face
    /// of the block's interaction shape when the ray meets that first.
    pub(crate) fn clip_shape(&self, s: StateId, boxes: &[Aabb], from: [f64; 3], to: [f64; 3], p: Pos) -> Option<BlockHit> {
        shape_hit(boxes, &self.interaction_boxes(s), from, to, p)
    }

    /// `getInteractionShape`, for the blocks that have one.
    pub(crate) fn interaction_boxes(&self, s: StateId) -> Vec<Aabb> {
        let px = |v: [f64; 6]| v.map(|c| c / 16.0);
        match self.p.info(s).declarer("getInteractionShape") {
            Some("ComposterBlock" | "ScaffoldingBlock") => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            // `SHAPE_INSIDE`.
            Some("AbstractCauldronBlock") => vec![px([2.0, 4.0, 2.0, 14.0, 16.0, 14.0])],
            Some("HopperBlock") => {
                let inside = px([2.0, 11.0, 2.0, 14.0, 16.0, 14.0]);
                let spout = match self.p.data.get(s, "facing") {
                    Some("north") => px([6.0, 8.0, 0.0, 10.0, 10.0, 4.0]),
                    Some("south") => px([6.0, 8.0, 12.0, 10.0, 10.0, 16.0]),
                    Some("west") => px([0.0, 8.0, 6.0, 4.0, 10.0, 10.0]),
                    Some("east") => px([12.0, 8.0, 6.0, 16.0, 10.0, 10.0]),
                    _ => return vec![inside],
                };
                vec![inside, spout]
            }
            _ => Vec::new(),
        }
    }

    /// `Entity.isPickable`: of the simulator's entities, living entities while in the level
    /// (`LivingEntity.isPickable`) but not a marker armor stand (`ArmorStand.isPickable`), a
    /// spectator (`Player.isPickable`) or a mob type that says no (the ender dragon, whose parts
    /// are picked instead); falling blocks, primed TNT, minecarts and boats while in the level;
    /// shulker bullets, end crystals, attached entities (`BlockAttachedEntity`) and interactions
    /// always; and the projectiles in `minecraft:redirectable_projectile` (ghasts' fireballs and
    /// wind charges). Arrows would be picked only when flying, but they are not in that tag.
    pub(crate) fn pickable(&self, j: usize) -> bool {
        let e = &self.entities[j];
        match &e.kind {
            EntityKind::Living(l) => {
                e.alive
                    && !l.is_marker()
                    && !self.is_spectator(j)
                    && (!self.is_mob(j) || self.mob_kind(j).is_pickable(self, j))
            }
            EntityKind::FallingBlock { .. } | EntityKind::PrimedTnt { .. } | EntityKind::Minecart(_) | EntityKind::Boat(_) => {
                e.alive
            }
            EntityKind::ShulkerBullet(_)
            | EntityKind::WindCharge { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::Attached(_)
            | EntityKind::EndCrystal { .. }
            | EntityKind::Interaction { .. } => true,
            _ => false,
        }
    }

    /// `Entity.canBeHitByProjectile`: `isAlive() && isPickable()`, which an interaction refuses
    /// (`Interaction.canBeHitByProjectile`). A living entity is alive with health left.
    pub(crate) fn hittable(&self, j: usize) -> bool {
        let e = &self.entities[j];
        let alive = match &e.kind {
            EntityKind::Living(l) => e.alive && l.health > 0.0,
            EntityKind::Interaction { .. } => false,
            _ => e.alive,
        };
        alive && self.pickable(j)
    }

    /// `canHitEntity` of projectile `i` for entity `j`: `Projectile.canHitEntity` (hittable, and
    /// not riding with the owner until the projectile has left it), with what each kind adds.
    fn can_hit_entity(&self, i: usize, j: usize) -> bool {
        if i == j {
            return false;
        }
        let other = &self.entities[j];
        let base = self.hittable(j)
            && match self.projectile_owner(i) {
                None => true,
                Some(o) => self.entities[i].left_owner || !self.same_vehicle_e(&self.entities[o], other),
            };
        match &self.entities[i].kind {
            // `AbstractHurtingProjectile.canHitEntity` and `ShulkerBullet.canHitEntity`.
            EntityKind::SmallFireball { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_) => base && !other.no_physics,
            // `AbstractWindCharge.canHitEntity`: never another wind charge nor an end crystal.
            EntityKind::WindCharge { .. } => {
                !matches!(other.kind, EntityKind::WindCharge { .. } | EntityKind::EndCrystal { .. })
                    && base
                    && !other.no_physics
            }
            // `FishingHook.canHitEntity`: items too.
            EntityKind::FishingBobber(_) => base || other.alive && matches!(other.kind, EntityKind::Item { .. }),
            // `AbstractArrow.canHitEntity`: not what it has already pierced. nor
            // a player its owner may not harm.
            EntityKind::Arrow { extra, .. } => {
                base
                    && self.projectile_owner(i).is_none_or(|o| self.player_may_harm(o, j))
                    && extra.pierce_ignore.as_ref().is_none_or(|ids| !ids.contains(&other.uid))
            }
            _ => base,
        }
    }

    /// `Projectile.getOwner`: the owner by its id (`EntityReference.getEntity`), while it is in
    /// the level; a removed owner is no owner.
    pub(crate) fn projectile_owner(&self, i: usize) -> Option<usize> {
        self.entities[i].owner.and_then(|u| self.met(u))
    }

    /// `Projectile.setOwner(EntityReference)`: the owner by entity id, or none.
    pub(crate) fn set_owner_ref(&mut self, i: usize, owner: Option<u64>) {
        self.entities[i].owner = owner;
    }

    /// `Projectile.setOwner(Entity)` with `AbstractArrow.setOwner`'s pickup rule: an arrow a
    /// player owns may be picked up when it could not, and one an ominous item spawner owns may
    /// not.
    pub(crate) fn set_projectile_owner(&mut self, i: usize, owner: Option<usize>) {
        let uid = owner.map(|o| self.entities[o].uid);
        self.set_owner_ref(i, uid);
        let by_player = owner.is_some_and(|o| self.is_player(o));
        let by_spawner = owner.is_some_and(|o| matches!(self.entities[o].kind, EntityKind::OminousItemSpawner { .. }));
        if let EntityKind::Arrow { pickup, .. } = &mut self.entities[i].kind {
            if by_player && *pickup == Pickup::Disallowed {
                *pickup = Pickup::Allowed;
            } else if by_spawner {
                *pickup = Pickup::Disallowed;
            }
        }
    }

    /// Sets a projectile's owner or a dropped item's thrower. Mirrors `Projectile.setOwner`
    /// (including an arrow's pickup rule) and `ItemEntity.setThrower`.
    pub fn set_owner(&mut self, entity: u64, owner: Option<u64>) -> bool {
        let Some(i) = self.index_of(entity) else { return false };
        let o = owner.and_then(|u| self.index_of(u));
        self.set_projectile_owner(i, o);
        if o.is_none() {
            self.set_owner_ref(i, owner);
        }
        true
    }

    /// The projectile's owner or dropped item's thrower, by entity id.
    pub fn owner_of(&self, entity: u64) -> Option<u64> {
        self.index_of(entity).and_then(|i| self.entities[i].owner)
    }

    /// Whether projectile `projectile` has left its owner (`leftOwner`).
    pub fn left_owner(&self, projectile: u64) -> Option<bool> {
        self.index_of(projectile).map(|i| self.entities[i].left_owner)
    }

    /// `Projectile.checkLeftOwner`: once a tick (`leftOwnerChecked`), until it has left.
    fn check_left_owner(&mut self, i: usize) {
        if !self.entities[i].left_owner && !self.entities[i].left_owner_checked {
            self.entities[i].left_owner = self.outside_owner_collision_range(i);
            self.entities[i].left_owner_checked = true;
        }
    }

    /// `Projectile.isOutsideOwnerCollisionRange`: no owner, or none of the pickable entities
    /// riding with the owner (`getRootVehicle().getSelfAndPassengers()` with `CAN_BE_PICKED`)
    /// meets the projectile's box swept along its motion and grown by one.
    fn outside_owner_collision_range(&self, i: usize) -> bool {
        let Some(o) = self.projectile_owner(i) else { return true };
        let e = &self.entities[i];
        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
        let root = self.root_vehicle(&self.entities[o]);
        !self.entities.iter().enumerate().any(|(k, x)| {
            x.alive && self.root_vehicle(x) == root && self.pickable(k) && intersects(&area, &x.aabb())
        })
    }

    /// `level.getEntities(source, area, canHitEntity)`.
    fn hit_candidates(&self, i: usize, area: &Aabb) -> Vec<Target> {
        let found = self.entities_in(area, |_| true);
        let mut out: Vec<Target> = found.into_iter().filter(|&j| self.can_hit_entity(i, j)).map(|j| (j, None)).collect();
        for (j, k) in self.dragon_parts_in(area, None) {
            // A part is on no vehicle, so it is never its owner's own.
            let hittable = match &self.entities[i].kind {
                EntityKind::Arrow { extra, .. } => {
                    let id = self.dragon_part_id(j, k);
                    extra.pierce_ignore.as_ref().is_none_or(|ids| !ids.contains(&id))
                }
                _ => true,
            };
            if hittable {
                out.push((j, Some(k)));
            }
        }
        out
    }

    /// `ProjectileUtil.getHitResultOnMoveVector` with `ClipContext.Block.COLLIDER`.
    pub(crate) fn hit_on_move_vector(&self, i: usize) -> Hit {
        let e = &self.entities[i];
        let (from, delta, margin, b) = (e.pos, e.vel, compute_margin(e.ticks), e.aabb());
        let mut to = add(from, delta);
        let ctx = self.coll_ctx(i);
        let block = self.clip_including_border(from, to, &ctx);
        if !block.miss {
            to = block.loc;
        }
        let area = inflate(&expand_towards(&b, delta), 1.0);
        match self.entity_hit_result(i, from, to, &area, margin) {
            Some((target, loc)) => Hit::on(target, loc),
            None => Hit::Block(block),
        }
    }

    /// `ProjectileUtil.getEntityHitResult`: the nearest entity the segment meets.
    fn entity_hit_result(&self, i: usize, from: [f64; 3], to: [f64; 3], area: &Aabb, margin: f32) -> Option<(Target, [f64; 3])> {
        let mut nearest = f64::MAX;
        let mut found = None;
        for j in self.hit_candidates(i, area) {
            let b = inflate(&self.box_of(j.0, j.1), margin as f64);
            if let Some(loc) = crate::inside::clip(&b, from, to) {
                let dd = dist_sqr(from, loc);
                if dd < nearest {
                    nearest = dd;
                    found = Some((j, loc));
                }
            }
        }
        found
    }

    /// `AbstractArrow.findHitEntities`: `ProjectileUtil.getManyEntityHitResult` without the
    /// entities the start is in and with the outside hit kept.
    fn arrow_entity_hits(&self, i: usize, from: [f64; 3], to: [f64; 3]) -> Vec<(Target, [f64; 3])> {
        let e = &self.entities[i];
        let margin = compute_margin(e.ticks);
        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
        let ctx = self.coll_ctx(i);
        let mut out = Vec::new();
        for j in self.hit_candidates(i, &area) {
            let b = self.box_of(j.0, j.1);
            if let Some(loc) = crate::inside::clip(&b, from, to) {
                out.push((j, loc));
            } else if margin > 0.0 || margin.is_nan() {
                let Some(outside) = crate::inside::clip(&inflate(&b, margin as f64), from, to) else { continue };
                let mut towards = [(b[0] + b[3]) * 0.5, (b[1] + b[4]) * 0.5, (b[2] + b[5]) * 0.5];
                let block = self.clip_including_border(outside, towards, &ctx);
                if !block.miss {
                    towards = block.loc;
                }
                if crate::inside::clip(&b, outside, towards).is_some() {
                    out.push((j, outside));
                }
            }
        }
        out
    }

    // Hitting.

    /// `Projectile.hitTargetOrDeflectSelf`: an entity that deflects the projectile
    /// (`Entity.deflection`) turns it instead of being hit, once in a row for the same entity
    /// (`lastDeflectedBy`); a block hit on what has become air is no hit; arrows and fishing
    /// bobbers bounce off the world border (`shouldBounceOnWorldBorder`). Returns the deflection.
    pub(crate) fn hit_target_or_deflect(&mut self, i: usize, hit: Hit) -> Deflection {
        match hit {
            Hit::Part(j, part, loc) => {
                return self.striking(j, Some(part), |s| s.hit_target_or_deflect(i, Hit::Entity(j, loc)));
            }
            Hit::Entity(j, _) => {
                let d = self.entity_deflection(j, i);
                if d != Deflection::None {
                    let by = self.entities[j].uid;
                    let owner = self.entities[i].owner;
                    if self.entities[i].last_deflected_by != Some(by) && self.deflect(i, d, Some(j), owner, false, [1.0; 3]) {
                        self.entities[i].last_deflected_by = Some(by);
                    }
                    return d;
                }
            }
            Hit::Block(b) if b.border => {
                let bounces = matches!(self.entities[i].kind, EntityKind::Arrow { .. } | EntityKind::FishingBobber(_));
                let owner = self.entities[i].owner;
                if bounces && self.deflect(i, Deflection::Reverse, None, owner, false, [0.2; 3]) {
                    return Deflection::Reverse;
                }
            }
            Hit::Block(b) => {
                if self.is_air(self.get(b.pos)) {
                    return Deflection::None;
                }
            }
        }
        self.on_hit(i, hit);
        Deflection::None
    }

    /// `Entity.deflection(projectile)`: the entity types in `minecraft:deflects_projectiles`
    /// reverse it, and a mob type may say otherwise (`MobKind::deflection`).
    pub(crate) fn entity_deflection(&self, j: usize, i: usize) -> Deflection {
        if self.is_mob(j) {
            return self.mob_kind(j).deflection(self, j, i);
        }
        if self.entity_type_is(j, "minecraft:deflects_projectiles") { Deflection::Reverse } else { Deflection::None }
    }

    /// `Projectile.deflect(deflection, deflectingEntity, newOwner, byAttack, power)`: the
    /// deflection moves it, it takes the new owner, and `onDeflection` runs. A wind charge shot
    /// less than five ticks ago is not deflected (`WindCharge.deflect`).
    pub(crate) fn deflect(
        &mut self,
        i: usize,
        d: Deflection,
        by: Option<usize>,
        new_owner: Option<u64>,
        by_attack: bool,
        power: [f64; 3],
    ) -> bool {
        if matches!(self.entities[i].kind, EntityKind::WindCharge { no_deflect, .. } if no_deflect > 0) {
            return false;
        }
        match d {
            Deflection::None => {}
            Deflection::Reverse => {
                // RANDOM: REVERSE: 170.0F + random.nextFloat() * 20.0F for the turn.
                let turn = 170.0 + self.entities[i].random.next_float() * 20.0;
                self.entities[i].rot[0] += turn;
                let v = self.entities[i].vel;
                self.entities[i].vel = [v[0] * (-power[0] * 0.5), v[1] * (-power[1] * 0.5), v[2] * (-power[2] * 0.5)];
            }
            Deflection::AimDeflect => {
                if let Some(e) = by {
                    let l = self.look_angle(e);
                    self.entities[i].vel = [l[0] * power[0], l[1] * power[1], l[2] * power[2]];
                }
            }
            Deflection::MomentumDeflect => {
                if let Some(e) = by {
                    let m = normalize(self.known_speed(e));
                    self.entities[i].vel = [m[0] * power[0], m[1] * power[1], m[2] * power[2]];
                }
            }
        }
        self.set_owner_ref(i, new_owner);
        // `AbstractHurtingProjectile.onDeflection`.
        match &mut self.entities[i].kind {
            EntityKind::SmallFireball { acceleration, .. }
            | EntityKind::LargeFireball { acceleration, .. }
            | EntityKind::DragonFireball { acceleration }
            | EntityKind::WitherSkull { acceleration, .. }
            | EntityKind::WindCharge { acceleration, .. } => {
                if by_attack {
                    *acceleration = 0.1;
                } else {
                    *acceleration *= 0.5;
                }
            }
            _ => {}
        }
        true
    }

    /// `Entity.getLookAngle`: the view vector of its pitch and yaw.
    pub(crate) fn look_angle(&self, e: usize) -> [f64; 3] {
        let (y_rot, x_rot) = self.entity_rot(e);
        crate::shooter::view_vector(x_rot, y_rot)
    }

    /// `Projectile.onHit` with what each kind adds after it.
    fn on_hit(&mut self, i: usize, hit: Hit) {
        let me = Some(Source::Entity(self.entities[i].uid));
        match hit {
            Hit::Part(j, part, loc) => {
                return self.striking(j, Some(part), |s| s.on_hit(i, Hit::Entity(j, loc)));
            }
            Hit::Entity(j, loc) => {
                if self.entity_type_is(j, "minecraft:redirectable_projectile") {
                    self.redirected(i, j);
                }
                self.on_hit_entity(i, j, loc);
                self.game_event(GameEvent::ProjectileLand, loc, Context::source(me));
            }
            Hit::Block(b) => {
                self.on_hit_block(i, &b);
                let s = self.get(b.pos);
                self.game_event_at(GameEvent::ProjectileLand, b.pos, Context::of(me, Some(s)));
            }
        }
        let at = self.entities[i].block_pos();
        let what = match self.entities[i].kind {
            EntityKind::Thrown { what, .. } => Some(what),
            EntityKind::SmallFireball { .. } | EntityKind::WindCharge { .. } => {
                self.entities[i].alive = false;
                None
            }
            EntityKind::LargeFireball { power, .. } => {
                // `LargeFireball.onHit`: it bursts where it is, setting fire under `mobGriefing`.
                let grief = self.rule_on("mob_griefing", true);
                let pos = self.entities[i].pos;
                self.explode(Some(i), None, None, pos, power as f32, grief, crate::explosion::Interaction::Mob);
                self.entities[i].alive = false;
                None
            }
            EntityKind::WitherSkull { .. } => {
                // `WitherSkull.onHit`.
                let pos = self.entities[i].pos;
                self.explode(Some(i), None, None, pos, 1.0, false, crate::explosion::Interaction::Mob);
                self.entities[i].alive = false;
                None
            }
            EntityKind::DragonFireball { .. } => {
                // `DragonFireball.onHit`: unless it hit its owner, a cloud of dragon's breath.
                let owned = matches!(hit, Hit::Entity(j, _) if self.entities[i].owner == Some(self.entities[j].uid));
                if !owned {
                    self.dragon_breath_cloud(i);
                    self.entities[i].alive = false;
                }
                None
            }
            EntityKind::ShulkerBullet(_) => {
                self.bullet_destroy(i);
                None
            }
            _ => None,
        };
        match what {
            Some(Throwable::Snowball | Throwable::IceBall) => {}
            Some(Throwable::Egg) => self.egg_hatch(i),
            Some(Throwable::ExperienceBottle) => {
                let r = &mut self.entities[i].random;
                // RANDOM: 3 + this.random.nextInt(5) + this.random.nextInt(5) experience.
                let mut amount = 3 + r.next_int(5);
                amount += r.next_int(5);
                self.chance(at, "a bottle o' enchanting gives an amount of experience drawn by chance");
                // `awardWithDirection`: off the face hit, or back the way it came.
                let (loc, dir) = match hit {
                    Hit::Block(b) => (b.loc, step(b.dir)),
                    Hit::Entity(..) | Hit::Part(..) => (hit.loc(), scale(self.entities[i].vel, -1.0)),
                };
                self.award_experience_toward(loc, dir, amount);
            }
            Some(Throwable::SplashPotion | Throwable::LingeringPotion) => {
                // `AbstractThrownPotion.onHit`: water first (`affectEntitiesAround`), then a
                // potion with effects splashes them (`ThrownSplashPotion.onHitAsPotion`) or
                // leaves a cloud (`ThrownLingeringPotion.onHitAsPotion`), on the entity it hit or
                // where it is.
                let stack = match &self.entities[i].kind {
                    EntityKind::Thrown { stack, .. } => stack.clone(),
                    _ => return,
                };
                self.potion_affect_entities_around(i, &stack);
                if potion_has_effects(&stack) {
                    if what == Some(Throwable::LingeringPotion) {
                        let cloud_at = match hit {
                            Hit::Entity(j, _) => self.struck_part(j).map_or(self.entities[j].pos, |p| p.pos),
                            Hit::Part(j, part, _) => self.spot_of(j, Some(part)),
                            Hit::Block(_) => self.entities[i].pos,
                        };
                        // `cloud.setOwner(owner)` when it is living.
                        let owner = self.projectile_owner(i).filter(|&o| self.is_living(o)).map(|o| self.entities[o].uid);
                        self.lingering_cloud(cloud_at, &stack, owner);
                    } else {
                        self.splash_potion(i, &stack, hit.loc());
                    }
                }
            }
            Some(Throwable::EnderPearl) => {
                // `ThrownEnderpearl.onHit`: the portal particles' places and speeds are drawn on
                // the server too.
                let r = &mut self.entities[i].random;
                for _ in 0..32 {
                    // RANDOM: this.getY() + this.random.nextDouble() * 2.0, then
                    // this.random.nextGaussian() twice for the particle's speed.
                    r.next_double();
                    r.next_gaussian();
                    r.next_gaussian();
                }
                if self.entities[i].alive {
                    self.ender_pearl_teleport(i);
                }
            }
            None => return,
        }
        self.entities[i].alive = false;
    }

    /// `Projectile.onRedirectProjectile`: projectile `i` turns the projectile `j` it hit toward
    /// where its owner looks (`AIM_DEFLECT`; with no owner it keeps its course), or a shulker
    /// bullet sends it the way the bullet last moved (`MOMENTUM_DEFLECT`); `j` takes `i`'s owner
    /// and speeds up (`onDeflection(true)`).
    fn redirected(&mut self, i: usize, j: usize) {
        let owner = self.entities[i].owner;
        if matches!(self.entities[i].kind, EntityKind::ShulkerBullet(_)) {
            self.deflect(j, Deflection::MomentumDeflect, Some(i), owner, true, [1.0; 3]);
        } else {
            let by = self.projectile_owner(i);
            self.deflect(j, Deflection::AimDeflect, by, owner, true, [1.0; 3]);
        }
    }

    /// The owner of projectile `i` if it is living, by index.
    fn living_owner(&self, i: usize) -> Option<usize> {
        self.projectile_owner(i).filter(|&o| self.is_living(o))
    }

    /// A damage source of `kind` whose direct entity is projectile `i` and whose causing entity
    /// is `causing` (an index).
    fn source_from(&self, i: usize, kind: &'static str, causing: Option<usize>) -> DamageSource {
        DamageSource { kind, direct: Some(self.entities[i].uid), causing: causing.map(|c| self.entities[c].uid), at: None }
    }

    /// `Entity.isAlive`: in the level, and with health left if living.
    pub(crate) fn entity_is_alive(&self, j: usize) -> bool {
        match &self.entities[j].kind {
            EntityKind::Living(l) => self.entities[j].is_there() && l.health > 0.0,
            _ => self.entities[j].is_there(),
        }
    }

    /// `Entity.projectileReceivesSideEffectsOnHit(wasHurt)`: true but for mob types that say
    /// otherwise (an enderman only when hurt).
    fn receives_side_effects(&self, j: usize, was_hurt: bool) -> bool {
        !self.is_mob(j) || self.mob_kind(j).projectile_receives_side_effects_on_hit(self, j, was_hurt)
    }

    /// `onHitEntity` of each kind: the damage it deals to entity `j` and what follows, from its
    /// owner when it has one.
    fn on_hit_entity(&mut self, i: usize, j: usize, _loc: [f64; 3]) {
        let owner = self.projectile_owner(i);
        match self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), .. } => self.trident_hit_entity(i, j),
            EntityKind::Arrow { .. } => self.arrow_hit_entity(i, j),
            // `Snowball.onHitEntity`: 3 to a blaze, else nothing, thrown by the owner.
            EntityKind::Thrown { what: Throwable::Snowball, .. } => {
                let damage = if self.entity_type_id(j) == "minecraft:blaze" { 3.0 } else { 0.0 };
                let src = self.source_from(i, "minecraft:thrown", owner);
                self.hurt_with(j, &src, damage);
            }
            // `ThrownEgg.onHitEntity` and `ThrownEnderpearl.onHitEntity`: a hurt of nothing.
            EntityKind::Thrown { what: Throwable::Egg | Throwable::EnderPearl, .. } => {
                let src = self.source_from(i, "minecraft:thrown", owner);
                self.hurt_with(j, &src, 0.0);
            }
            // `SmallFireball.onHitEntity`: set alight for five seconds and hurt; the fire is
            // taken back when the hurt fails, else the post-attack enchantment effects act.
            EntityKind::SmallFireball { .. } => {
                let src = self.fireball_source(i);
                let fire = self.entities[j].fire;
                self.ignite(j, 100);
                if !self.hurt_with(j, &src, 5.0) {
                    self.entities[j].fire = fire;
                } else {
                    self.ench_post_attack_effects(j, &src);
                }
            }
            // `LargeFireball.onHitEntity`: hurt, then the post-attack enchantment effects either way.
            EntityKind::LargeFireball { .. } => {
                let src = self.fireball_source(i);
                self.hurt_with(j, &src, 6.0);
                self.ench_post_attack_effects(j, &src);
            }
            // `WitherSkull.onHitEntity`: 8 from a living owner, who heals 5 when it kills, else
            // magic 5 from nobody; then withering by the difficulty.
            EntityKind::WitherSkull { .. } => {
                let living = self.living_owner(i);
                let was_hurt = match living {
                    Some(o) => {
                        let src = self.source_from(i, "minecraft:wither_skull", Some(o));
                        let hurt = self.hurt_with(j, &src, 8.0);
                        if hurt && self.entity_is_alive(j) {
                            self.ench_post_attack_effects(j, &src);
                        } else if hurt && self.entities[o].alive {
                            self.living_heal(o, 5.0);
                        }
                        hurt
                    }
                    None => self.hurt_with(j, &DamageSource::of("minecraft:magic"), 5.0),
                };
                if was_hurt && self.is_living(j) && self.entities[j].alive {
                    let seconds = match self.difficulty_id() {
                        2 => 10,
                        3 => 40,
                        _ => 0,
                    };
                    if seconds > 0 {
                        self.add_effect_from(j, "minecraft:wither", 20 * seconds, 1);
                    }
                }
            }
            // `ShulkerBullet.onHitEntity`: 4 from its living owner, then levitation.
            EntityKind::ShulkerBullet(_) => {
                let src = self.source_from(i, "minecraft:mob_projectile", self.living_owner(i));
                if self.hurt_with(j, &src, 4.0) {
                    self.ench_post_attack_effects(j, &src);
                    if self.is_living(j) && self.entities[j].alive {
                        self.add_effect_from(j, "minecraft:levitation", 200, 0);
                    }
                }
            }
            // `AbstractWindCharge.onHitEntity`: hurt by its living owner, then the burst.
            EntityKind::WindCharge { .. } => {
                let living = self.living_owner(i);
                if let Some(o) = living {
                    self.set_last_hurt_mob(o, j);
                }
                let src = self.source_from(i, "minecraft:wind_charge", living);
                if self.hurt_with(j, &src, 1.0) && self.is_living(j) {
                    self.ench_post_attack_effects(j, &src);
                }
                let at = self.entities[i].pos;
                self.wind_charge_explode(i, at);
            }
            // `LlamaSpit.onHitEntity`: 1 from a living owner, nothing without one.
            EntityKind::LlamaSpit => {
                if let Some(o) = self.living_owner(i) {
                    let src = self.source_from(i, "minecraft:spit", Some(o));
                    if self.hurt_with(j, &src, 1.0) {
                        self.ench_post_attack_effects(j, &src);
                    }
                }
            }
            EntityKind::Firework { .. } => self.firework_explode(i),
            // `FishingHook.onHitEntity`: it hooks what it hit.
            EntityKind::FishingBobber(_) => self.hook_entity(i, j),
            // `DragonFireball` does nothing to what it hits; potions and bottles o' enchanting
            // act in `onHit`.
            _ => {}
        }
    }

    /// `DamageSources.fireball(fireball, owner)`: `fireball` from the owner, or with no owner
    /// `unattributed_fireball` from the fireball itself.
    fn fireball_source(&self, i: usize) -> DamageSource {
        match self.projectile_owner(i) {
            Some(o) => self.source_from(i, "minecraft:fireball", Some(o)),
            None => self.source_from(i, "minecraft:unattributed_fireball", Some(i)),
        }
    }

    /// `LivingEntity.setLastHurtMob(target)` of a mob or a player: the target if living, else
    /// none, and the time.
    pub(crate) fn set_last_hurt_mob(&mut self, o: usize, target: usize) {
        let uid = self.strikes_living(target).then(|| self.entities[target].uid);
        let ticks = self.entities[o].ticks;
        if self.is_mob(o) {
            let m = self.mob_mut(o);
            m.last_hurt_mob = uid;
            m.last_hurt_mob_timestamp = ticks;
        } else if let Some(p) = self.living_mut(o).player.as_mut() {
            p.last_hurt_mob = uid;
            p.last_hurt_mob_timestamp = ticks;
        }
    }

    /// The arrow state of arrow `i`.
    pub(crate) fn arrow_state(&self, i: usize) -> &ArrowState {
        match &self.entities[i].kind {
            EntityKind::Arrow { extra, .. } => extra,
            _ => unreachable!("not an arrow"),
        }
    }

    pub(crate) fn arrow_state_mut(&mut self, i: usize) -> &mut ArrowState {
        match &mut self.entities[i].kind {
            EntityKind::Arrow { extra, .. } => extra,
            _ => unreachable!("not an arrow"),
        }
    }

    /// `AbstractArrow.getWeaponItem`: the weapon it was fired from; a trident's own item.
    pub(crate) fn arrow_weapon(&self, i: usize) -> Option<Stack> {
        match &self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), stack, .. } => Some(stack.clone()),
            EntityKind::Arrow { extra, .. } => extra.weapon.clone(),
            _ => None,
        }
    }

    /// Puts back the weapon an arrow was shot from (a trident's own item), as its enchantments
    /// left it.
    fn put_arrow_weapon(&mut self, i: usize, w: Option<Stack>) {
        match &mut self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), stack, .. } => {
                if let Some(w) = w {
                    *stack = w;
                }
            }
            EntityKind::Arrow { extra, .. } => extra.weapon = w,
            _ => {}
        }
    }

    /// `AbstractArrow.onHitEntity`.
    fn arrow_hit_entity(&mut self, i: usize, j: usize) {
        let owner = self.projectile_owner(i);
        let pow = len_sqr(self.entities[i].vel).sqrt() as f32;
        let mut arrow_damage = self.arrow_state(i).base_damage;
        // `arrow(this, owner)`, the arrow itself behind it when it has no owner.
        let src = self.source_from(i, "minecraft:arrow", Some(owner.unwrap_or(i)));
        if let Some(w) = self.arrow_weapon(i) {
            arrow_damage = self.enchant_modify_damage(&w, j, &src, arrow_damage as f32) as f64;
        }
        let mut damage = ceil((pow as f64 * arrow_damage).clamp(0.0, 2.147483647E9));
        let pierce = self.arrow_state(i).pierce_level;
        if pierce > 0 {
            let uid = self.struck_part(j).map_or(self.entities[j].uid, |p| p.id);
            let st = self.arrow_state_mut(i);
            st.pierced_killed.get_or_insert_with(Vec::new);
            let ignore = st.pierce_ignore.get_or_insert_with(Vec::new);
            // `size() >= pierceLevel + 1`.
            if ignore.len() > pierce as usize {
                self.entities[i].alive = false;
                return;
            }
            ignore.push(uid);
        }
        if self.arrow_state(i).crit {
            // RANDOM: long dmgIncrease = this.random.nextInt(damage / 2 + 2).
            let inc = self.entities[i].random.next_int(damage / 2 + 2) as i64;
            damage = (inc + damage as i64).min(i32::MAX as i64) as i32;
            let p = self.entities[i].block_pos();
            self.chance(p, "a critical arrow adds damage drawn by chance");
        }
        if let Some(o) = owner.filter(|&o| self.is_living(o)) {
            self.set_last_hurt_mob(o, j);
        }
        let fire = self.entities[j].fire;
        if self.projectile_on_fire(i) {
            // `igniteForSeconds(5.0F)`.
            self.ignite(j, 100);
        }
        if self.hurt_with(j, &src, damage as f32) {
            if self.strikes_living(j) {
                if pierce == 0 {
                    // `setArrowCount(getArrowCount() + 1)`.
                    self.living_mut(j).arrows += 1;
                }
                self.arrow_knockback(i, j, &src);
                // `doPostAttackEffectsWithItemSource` with `getWeaponItem`.
                let w = self.arrow_weapon(i);
                if let Some(left) = self.ench_post_attack(j, &src, w, false) {
                    self.put_arrow_weapon(i, Some(left));
                }
                self.arrow_post_hurt_effects(i, j);
                if !self.entity_is_alive(j) {
                    let uid = self.entities[j].uid;
                    if let Some(k) = self.arrow_state_mut(i).pierced_killed.as_mut() {
                        k.push(uid);
                    }
                }
            }
            // RANDOM: playSound(soundEvent, 1.0F, 1.2F / (this.random.nextFloat() * 0.2F + 0.9F)).
            self.entities[i].random.next_float();
            if pierce == 0 {
                self.entities[i].alive = false;
            }
        } else if self.receives_side_effects(j, false) {
            self.entities[j].fire = fire;
            let owner_ref = self.entities[i].owner;
            self.deflect(i, Deflection::Reverse, Some(j), owner_ref, false, [0.2; 3]);
            if len_sqr(self.entities[i].vel) < 1.0e-7 {
                let pickup = matches!(self.entities[i].kind, EntityKind::Arrow { pickup: Pickup::Allowed, .. });
                if pickup && let EntityKind::Arrow { stack, .. } = &self.entities[i].kind {
                    // `spawnAtLocation(level, getPickupItem(), 0.1F)`.
                    let stack = stack.clone();
                    let p = self.entities[i].pos;
                    self.spawn_item([p[0], p[1] + 0.1f32 as f64, p[2]], stack, 10);
                }
                self.entities[i].alive = false;
            }
        }
    }

    /// `AbstractArrow.doKnockback`: the weapon's knockback (`EnchantmentHelper.modifyKnockback`
    /// on `firedFromWeapon`) pushes the target along the arrow's way across.
    fn arrow_knockback(&mut self, i: usize, j: usize, src: &DamageSource) {
        let Some(w) = self.arrow_state(i).weapon.clone() else { return };
        let knockback = self.enchant_modify_knockback(&w, j, src, 0.0) as f64;
        if knockback > 0.0 {
            let resistance = (1.0 - self.living(j).attributes.value("minecraft:knockback_resistance")).max(0.0);
            let v = self.entities[i].vel;
            let m = scale(normalize([v[0], 0.0, v[2]]), knockback * 0.6 * resistance);
            if len_sqr(m) > 0.0 {
                self.entity_push_by(j, [m[0], 0.1, m[2]]);
            }
        }
    }

    /// `doPostHurtEffects`: a spectral arrow makes the target glow; a tipped arrow gives its
    /// potion's effects, their durations scaled by the item's `potion_duration_scale`
    /// (`PotionContents.forEachEffect`), from the arrow's effect source.
    fn arrow_post_hurt_effects(&mut self, i: usize, j: usize) {
        let (spectral, stack, glow) = match &self.entities[i].kind {
            EntityKind::Arrow { spectral, trident: None, stack, extra, .. } => (*spectral, stack.clone(), extra.glow_duration),
            _ => return,
        };
        if spectral {
            self.add_effect_from(j, "minecraft:glowing", glow, 0);
            return;
        }
        let scale = crate::shooter::potion_duration_scale(&stack);
        for e in crate::shooter::potion_effects(&stack) {
            let e = crate::shooter::with_scaled_duration(e, scale);
            if self.is_living(j) && self.entities[j].alive {
                self.living_add_effect(j, e);
            }
        }
    }

    /// `ThrownTrident.onHitEntity`: 8 (and impaling) from its owner or itself; it has dealt its
    /// damage either way, and bounces back unless an enderman dodged it.
    fn trident_hit_entity(&mut self, i: usize, j: usize) {
        let owner = self.projectile_owner(i);
        let src = self.source_from(i, "minecraft:trident", Some(owner.unwrap_or(i)));
        let stack = self.arrow_weapon(i).expect("a trident's item");
        let dmg = self.enchant_modify_damage(&stack, j, &src, 8.0);
        if let EntityKind::Arrow { trident: Some(t), .. } = &mut self.entities[i].kind {
            t.dealt_damage = true;
        }
        let was_hurt = self.hurt_with(j, &src, dmg);
        if was_hurt {
            // `doPostAttackEffectsWithItemSourceOnBreak`: channeling's lightning in a thunderstorm;
            // a weapon that breaks with no living thrower takes the trident with it.
            let left = self.ench_post_attack(j, &src, Some(stack), true);
            if let Some(left) = left {
                if left.count == 0 && owner.is_none_or(|o| !self.is_living(o)) {
                    self.entities[i].alive = false;
                }
                self.put_arrow_weapon(i, Some(left));
            }
            if self.strikes_living(j) {
                self.arrow_knockback(i, j, &src);
            }
        }
        if self.receives_side_effects(j, was_hurt) {
            let owner_ref = self.entities[i].owner;
            self.deflect(i, Deflection::Reverse, Some(j), owner_ref, false, [0.02, 0.2, 0.02]);
        }
    }

    /// `onHitBlock` of each kind, around `Projectile.onHitBlock`'s `onProjectileHit`.
    fn on_hit_block(&mut self, i: usize, b: &BlockHit) {
        match self.entities[i].kind {
            EntityKind::Arrow { .. } => {
                let s = self.get(b.pos);
                if let EntityKind::Arrow { last_state, .. } = &mut self.entities[i].kind {
                    *last_state = Some(s);
                }
                self.projectile_hit_block(i, b);
                // `hitBlockEnchantmentEffects` at the hit clamped into the block: channeling's
                // lightning on a rod. A weapon that breaks is dropped by an arrow and takes a
                // trident with it.
                if let Some(w) = self.arrow_weapon(i) {
                    let c = |v: f64, lo: i32| v.clamp(lo as f64 + 1.0e-5f32 as f64, lo as f64 + 1.0 - 1.0e-5f32 as f64);
                    let at = [c(b.loc[0], b.pos.x), c(b.loc[1], b.pos.y), c(b.loc[2], b.pos.z)];
                    let owner = self.projectile_owner(i).filter(|&o| self.is_living(o));
                    let state = self.get(b.pos);
                    let left = self.ench_hit_block(&w, owner, i, at, state);
                    let trident = matches!(self.entities[i].kind, EntityKind::Arrow { trident: Some(_), .. });
                    if left.count == 0 {
                        if trident {
                            self.entities[i].alive = false;
                        } else {
                            self.arrow_state_mut(i).weapon = None;
                        }
                    } else {
                        self.put_arrow_weapon(i, Some(left));
                    }
                }
                let v = self.entities[i].vel;
                let off = scale(v.map(|c| if c > 0.0 { 1.0 } else if c < 0.0 { -1.0 } else { c }), 0.05f32 as f64);
                let p = self.entities[i].pos;
                self.set_entity_pos(i, sub(p, off));
                self.entities[i].vel = [0.0; 3];
                // RANDOM: playSound(..., 1.2F / (this.random.nextFloat() * 0.2F + 0.9F)).
                self.entities[i].random.next_float();
                if let EntityKind::Arrow { in_ground, shake, extra, .. } = &mut self.entities[i].kind {
                    *in_ground = true;
                    *shake = 7;
                    // `setCritArrow(false)`, `setPierceLevel(0)` and `resetPiercedEntities`.
                    extra.crit = false;
                    extra.pierce_level = 0;
                    if let Some(v) = extra.pierce_ignore.as_mut() {
                        v.clear();
                    }
                    if let Some(v) = extra.pierced_killed.as_mut() {
                        v.clear();
                    }
                }
            }
            EntityKind::Thrown { what, .. } => {
                self.projectile_hit_block(i, b);
                let water = match &self.entities[i].kind {
                    EntityKind::Thrown { stack, .. } => is_plain_water(stack),
                    _ => false,
                };
                // `AbstractThrownPotion.onHitBlock`: water (`minecraft:douses_fire`) puts out fire.
                if matches!(what, Throwable::SplashPotion | Throwable::LingeringPotion) && water {
                    let at = b.pos.offset(b.dir);
                    self.douse_fire(i, at);
                    self.douse_fire(i, at.offset(b.dir.opposite()));
                    for d in Dir::HORIZONTAL {
                        self.douse_fire(i, at.offset(d));
                    }
                }
            }
            EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_) => self.projectile_hit_block(i, b),
            EntityKind::LlamaSpit => {
                self.projectile_hit_block(i, b);
                self.entities[i].alive = false;
            }
            EntityKind::FishingBobber(_) => {
                // `FishingHook.onHitBlock`: its speed becomes `HitResult.distanceTo`, which is the
                // square of the distance to where it hit.
                self.projectile_hit_block(i, b);
                let dist = len_sqr(sub(b.loc, self.entities[i].pos));
                self.entities[i].vel = scale(normalize(self.entities[i].vel), dist);
            }
            EntityKind::SmallFireball { .. } => {
                self.projectile_hit_block(i, b);
                // A mob's fireball sets fire only under `mobGriefing`; with no owner it is not
                // asked.
                let by_mob = self.projectile_owner(i).is_some_and(|o| self.is_mob(o));
                let at = b.pos.offset(b.dir);
                if (!by_mob || self.rule_on("mob_griefing", true))
                    && self.is_air(self.get(at))
                    && let Some(fire) = self.fire_state(at)
                {
                    self.set_block(at, fire, crate::level::flag::ALL);
                }
            }
            EntityKind::WindCharge { .. } => {
                self.projectile_hit_block(i, b);
                let at = add(b.loc, scale(step(b.dir), 0.25));
                self.wind_charge_explode(i, at);
                self.entities[i].alive = false;
            }
            EntityKind::Firework { .. } => {
                // `entityInside` of the block hit, with effects going nowhere.
                let s = self.get(b.pos);
                let mut fx = Effects::default();
                self.entity_inside(i, s, b.pos, true, &mut fx);
                let explodes = match &self.entities[i].kind {
                    EntityKind::Firework { stack, .. } => fireworks_of(stack).is_some_and(|f| f.1 > 0),
                    _ => false,
                };
                if explodes {
                    self.firework_explode(i);
                }
                self.projectile_hit_block(i, b);
            }
            _ => {}
        }
    }

    /// `AbstractThrownPotion.douseFire` of potion `i`.
    fn douse_fire(&mut self, i: usize, pos: Pos) {
        let s = self.get(pos);
        let info = self.p.info(s);
        let lit = self.p.data.get(s, "lit") == Some("true");
        if info.has_tag("minecraft:fire") {
            let potion = Source::Entity(self.entities[i].uid);
            self.destroy_block_by(pos, false, Some(potion), crate::level::UPDATE_LIMIT);
        } else if lit && (info.has_tag("minecraft:candles") || info.has_tag("minecraft:candle_cakes")) {
            // `AbstractCandleBlock.extinguish`.
            self.extinguish(pos, s);
            self.game_event_at(GameEvent::BlockChange, pos, Context::default());
        } else if lit && info.has_tag("minecraft:campfires") {
            // `CampfireBlock.douse`, before the block changes.
            let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
            self.game_event_at(GameEvent::BlockChange, pos, Context::source(owner));
            self.set_block(pos, self.p.data.with(s, "lit", "false"), crate::level::flag::ALL);
        }
    }

    /// `WindCharge.explode` and `BreezeWindCharge.explode`: a burst of radius 1.2, or 3 for a
    /// breeze's, with no fire, `ExplosionInteraction.TRIGGER` and the wind charge's damage
    /// calculator; its particles and sound only show.
    pub(crate) fn wind_charge_explode(&mut self, i: usize, at: [f64; 3]) {
        let breeze = matches!(self.entities[i].kind, EntityKind::WindCharge { breeze: true, .. });
        let radius = if breeze { 3.0 } else { 1.2 };
        let calc = Some(crate::explosion::Calculator::WindCharge);
        self.explode(Some(i), None, calc, at, radius, false, crate::explosion::Interaction::Trigger);
    }

    /// Whether projectile `i` is on fire (`Entity.isOnFire`).
    pub(crate) fn projectile_on_fire(&self, i: usize) -> bool {
        self.on_fire(i)
    }

    /// `Projectile.mayBreak`: impact projectiles (`minecraft:impact_projectiles`) under
    /// `projectiles_can_break_blocks`. One whose owner is anything but a player outside adventure
    /// mode breaks only what its `can_break` allows, which an arrow has from its item. With no
    /// owner, adventure mode would only stop it as the server's default game mode, which the
    /// simulator takes to be survival.
    pub(crate) fn projectile_may_break(&mut self, i: usize, pos: Pos) -> bool {
        let impact = matches!(
            self.entities[i].kind,
            EntityKind::Arrow { .. }
                | EntityKind::Firework { .. }
                | EntityKind::Thrown { what: Throwable::Snowball | Throwable::Egg, .. }
                | EntityKind::SmallFireball { .. }
                | EntityKind::LargeFireball { .. }
                | EntityKind::DragonFireball { .. }
                | EntityKind::WitherSkull { .. }
                | EntityKind::WindCharge { .. }
        );
        if !impact || self.game_rule("projectiles_can_break_blocks") == Some("false") {
            return false;
        }
        match self.projectile_owner(i) {
            Some(o) if self.player_state(o).is_none_or(|p| p.game_mode() == "adventure") => self.arrow_can_break(i, pos),
            _ => true,
        }
    }

    /// Whether the item arrow `i` was shot from can break the block at `pos` in adventure mode.
    pub(crate) fn arrow_can_break(&mut self, i: usize, pos: Pos) -> bool {
        let EntityKind::Arrow { stack, .. } = &self.entities[i].kind else { return false };
        let stack = stack.clone();
        self.adventure_allows(&stack, "minecraft:can_break", pos)
    }

    /// Whether `i` is an `AbstractArrow`, a trident among them.
    pub(crate) fn is_arrow(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { .. })
    }

    /// Whether `i` is a `ThrownTrident`.
    pub(crate) fn is_trident(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { trident: Some(_), .. })
    }

    /// `Projectile.onAboveBubbleColumn` and `onInsideBubbleColumn`, which push without a limit,
    /// and `AbstractArrow`'s, which do nothing in the ground: whether it pushed. `None` for the
    /// entities that are pushed as any entity is, an ender pearl among them.
    pub(crate) fn projectile_bubble(&mut self, i: usize, above: bool, drag: bool) -> Option<bool> {
        let in_ground = match self.entities[i].kind {
            EntityKind::Arrow { in_ground, .. } => in_ground,
            EntityKind::Thrown { what: Throwable::EnderPearl, .. } => return None,
            EntityKind::Thrown { .. }
            | EntityKind::SmallFireball { .. }
            | EntityKind::WindCharge { .. }
            | EntityKind::Firework { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_)
            | EntityKind::LlamaSpit
            | EntityKind::FishingBobber(_) => false,
            _ => return None,
        };
        if in_ground {
            return Some(false);
        }
        let e = &mut self.entities[i];
        if above {
            e.vel[1] += if drag { -0.03 } else { 0.1 };
        } else {
            e.vel[1] += if drag { -0.03 } else { 0.06 };
            e.fall_distance = 0.0;
        }
        Some(true)
    }

    /// The arrows whose boxes meet `area`, as `getEntitiesOfClass(AbstractArrow.class, area)`.
    pub(crate) fn arrows_in(&self, area: &Aabb) -> bool {
        self.entities.iter().any(|e| e.alive && matches!(e.kind, EntityKind::Arrow { .. }) && intersects(&e.aabb(), area))
    }
}

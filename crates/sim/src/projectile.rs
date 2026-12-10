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
use crate::entity::{Aabb, CollCtx, EntityKind, cell, intersects, len_sqr};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::{self, Stack};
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

/// A `BlockHitResult`: a miss carries where the ray ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockHit {
    pub(crate) miss: bool,
    pub(crate) loc: [f64; 3],
    pub(crate) dir: Dir,
    pub(crate) pos: Pos,
}

/// A `HitResult` of a projectile's move: a block (or a miss), or an entity and where it was met.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Hit {
    Block(BlockHit),
    Entity(usize, [f64; 3]),
}

impl Hit {
    pub(crate) fn miss(&self) -> bool {
        matches!(self, Hit::Block(b) if b.miss)
    }

    pub(crate) fn loc(&self) -> [f64; 3] {
        match self {
            Hit::Block(b) => b.loc,
            Hit::Entity(_, l) => *l,
        }
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dist_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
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
fn containing(v: [f64; 3]) -> Pos {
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
    Some(BlockHit { miss: false, loc: [from[0] + scale * d[0], from[1] + scale * d[1], from[2] + scale * d[2]], dir, pos })
}

/// `VoxelShape.clip`: a start inside the shape is hit at once, from the side the ray looks back
/// through.
fn shape_clip(boxes: &[Aabb], from: [f64; 3], to: [f64; 3], pos: Pos) -> Option<BlockHit> {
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
        return Some(BlockHit { miss: false, loc: test, dir: approximate_nearest(diff).opposite(), pos });
    }
    boxes_clip(boxes, from, to, pos)
}

/// `CollisionContext.empty()`: scaffolding counts as stood on, powder snow as empty.
pub(crate) fn empty_ctx() -> CollCtx {
    CollCtx { bottom: f64::INFINITY, falling_block: false, fall_distance: 0.0, who: None, walks_on_snow: false }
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
                let flight = 1 + fireworks_of(&one).map_or(0, |f| f.0);
                let kind = EntityKind::Firework { stack: one, life: 0, lifetime: 0, at_angle: true };
                let i = self.add_entity(kind, firework_at, [0.0; 3]);
                // `new FireworkRocketEntity(level, x, y, z, stack)`.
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
                self.chance(pos, "fires a firework rocket whose flight time is drawn by chance");
                (i, 0.5f32, 1.0f32)
            }
            _ => return None,
        })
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
    }

    // Ticking.

    /// The tick of a projectile entity, or of an eye of ender.
    pub(crate) fn projectile_tick(&mut self, i: usize) {
        match self.entities[i].kind {
            EntityKind::Arrow { .. } => self.arrow_tick(i),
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
            EntityKind::FishingBobber => self.bobber_tick(i),
            _ => {}
        }
    }

    /// `Projectile.tick`'s game event of being shot, the first time (`hasBeenShot`, which a new
    /// projectile has not), then its call up to `Entity.baseTick`. With no owner there is no
    /// owner to leave.
    pub(crate) fn projectile_base_tick(&mut self, i: usize) {
        if self.entities[i].first_tick {
            // The owner is the source, and the simulator's projectiles have none.
            let at = self.entities[i].pos;
            self.game_event(GameEvent::ProjectileShoot, at, Context::default());
        }
        self.base_tick(i);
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
    /// damage. A trident's loyalty brings it back only to an owner, which it never has here.
    fn arrow_tick(&mut self, i: usize) {
        if let EntityKind::Arrow { trident: Some(t), in_ground_time, .. } = &mut self.entities[i].kind
            && *in_ground_time > 4
        {
            t.dealt_damage = true;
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
            if physics {
                let ctx = self.coll_ctx(i);
                let hit = self.clip_hit(origin, add(origin, movement), &ctx);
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
                let da = dist_sqr(initial, self.entities[a.0].pos);
                let db = dist_sqr(initial, self.entities[b.0].pos);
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
                // `hitTargetsOrDeflectSelf`: none of the simulator's entities deflects.
                for (j, loc) in hits {
                    self.hit_target_or_deflect(i, Hit::Entity(j, loc));
                    if !self.entities[i].alive {
                        break;
                    }
                }
                break;
            }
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
        self.projectile_effects(i);
        self.projectile_base_tick(i);
        if !hit.miss() && self.entities[i].alive {
            self.hit_target_or_deflect(i, hit);
        }
    }

    /// `AbstractHurtingProjectile.tick`, with `AbstractWindCharge.tick` and `WindCharge.tick`
    /// around it, for fire charges, wind charges, ghasts' fireballs, dragon fireballs and wither
    /// skulls. Every chunk the simulator has is loaded, and with no owner none is gone.
    fn hurting_tick(&mut self, i: usize) {
        let wind = matches!(self.entities[i].kind, EntityKind::WindCharge { .. });
        if wind && self.entities[i].block_pos().y > world::MAX_Y + 30 {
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
        let hit = self.hit_on_move_vector(i);
        let to = if hit.miss() { add(self.entities[i].pos, self.entities[i].vel) } else { hit.loc() };
        self.set_entity_pos(i, to);
        self.projectile_effects(i);
        // `Projectile.tick`: whether it has left its owner, then `Entity.tick`.
        self.check_left_owner(i);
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
        let at_angle = matches!(self.entities[i].kind, EntityKind::Firework { at_angle: true, .. });
        if !at_angle {
            let h = if self.entities[i].horizontal_collision { 1.0 } else { 1.15 };
            let v = self.entities[i].vel;
            self.entities[i].vel = [v[0] * h, v[1] * 1.0 + 0.04, v[2] * h];
        }
        let movement = self.entities[i].vel;
        let hit = self.hit_on_move_vector(i);
        self.entity_move(i, movement);
        self.projectile_effects(i);
        self.entities[i].vel = movement;
        if !self.entities[i].no_physics && self.entities[i].alive && !hit.miss() {
            self.hit_target_or_deflect(i, hit);
        }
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

    /// `FireworkRocketEntity.explode`: its damage reaches only living entities.
    fn firework_explode(&mut self, i: usize) {
        self.entities[i].alive = false;
    }

    // Finding what is hit.

    /// `BlockGetter.clip` with `ClipContext.Block.COLLIDER` and `ClipContext.Fluid.NONE`, as
    /// `Level.clipIncludingBorder` runs it; the world border is too far to meet.
    pub(crate) fn clip_hit(&self, from: [f64; 3], to: [f64; 3], ctx: &CollCtx) -> BlockHit {
        let miss = BlockHit { miss: true, loc: to, dir: approximate_nearest(sub(from, to)), pos: containing(to) };
        if from == to {
            return miss;
        }
        // `BlockGetter.traverseBlocks`.
        let lerp = |d: f64, a: f64, b: f64| a + d * (b - a);
        let t = [0, 1, 2].map(|k| lerp(-1.0e-7, to[k], from[k]));
        let f = [0, 1, 2].map(|k| lerp(-1.0e-7, from[k], to[k]));
        let mut cur = f.map(|v| v.floor() as i32);
        let at = |c: [i32; 3]| Pos::new(c[0], c[1], c[2]);
        if let Some(h) = self.clip_cell_hit(at(cur), from, to, ctx) {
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
            if let Some(h) = self.clip_cell_hit(at(cur), from, to, ctx) {
                return h;
            }
        }
        miss
    }

    /// One block of `BlockGetter.clip`: `clipWithInteractionOverride`, which takes the face of the
    /// block's interaction shape when the ray meets that first. No fluid is clipped.
    fn clip_cell_hit(&self, p: Pos, from: [f64; 3], to: [f64; 3], ctx: &CollCtx) -> Option<BlockHit> {
        let s = self.get(p);
        let boxes = self.collision_boxes(s, p, ctx);
        let mut hit = shape_clip(&boxes, from, to, p)?;
        let over = self.interaction_boxes(s);
        if let Some(o) = shape_clip(&over, from, to, p)
            && len_sqr(sub(o.loc, from)) < len_sqr(sub(hit.loc, from))
        {
            hit.dir = o.dir;
        }
        Some(hit)
    }

    /// `getInteractionShape`, for the blocks that have one.
    fn interaction_boxes(&self, s: StateId) -> Vec<Aabb> {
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

    /// `Entity.canBeHitByProjectile`, alive and `isPickable`: of the simulator's entities, falling
    /// blocks, primed TNT, minecarts, boats, shulker bullets, end crystals, attached entities
    /// (`BlockAttachedEntity`), and the projectiles in `minecraft:redirectable_projectile` (ghasts'
    /// fireballs and wind charges). Arrows would be picked only when flying, but they are not in
    /// that tag.
    fn hittable(&self, j: usize) -> bool {
        let e = &self.entities[j];
        // `LivingEntity.isPickable` with `isAlive`: a living entity with health left, but not a
        // marker armor stand (`ArmorStand.isPickable`) nor a spectator (`Player.isPickable`).
        if let EntityKind::Living(l) = &e.kind {
            return e.alive && l.health > 0.0 && !l.is_marker() && !self.is_spectator(j);
        }
        e.alive
            && matches!(
                e.kind,
                EntityKind::FallingBlock { .. }
                    | EntityKind::PrimedTnt { .. }
                    | EntityKind::Minecart(_)
                    | EntityKind::Boat(_)
                    | EntityKind::ShulkerBullet(_)
                    | EntityKind::WindCharge { .. }
                    | EntityKind::LargeFireball { .. }
                    | EntityKind::Attached(_)
                    | EntityKind::EndCrystal { .. }
            )
    }

    /// `canHitEntity` of projectile `i` for entity `j`. With no owner, `Projectile`'s own check
    /// only asks `canBeHitByProjectile`.
    fn can_hit_entity(&self, i: usize, j: usize) -> bool {
        if i == j {
            return false;
        }
        // `Projectile.canHitEntity`: not what rides with the owner until it has left the owner.
        if let Some(o) = self.projectile_owner(i)
            && !self.entities[i].left_owner
            && self.same_vehicle_e(&self.entities[o], &self.entities[j])
            && self.hittable(j)
        {
            return false;
        }
        let other = &self.entities[j];
        match self.entities[i].kind {
            // `AbstractHurtingProjectile.canHitEntity` and `ShulkerBullet.canHitEntity`.
            EntityKind::SmallFireball { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_) => self.hittable(j) && !other.no_physics,
            // `AbstractWindCharge.canHitEntity`: never another wind charge.
            EntityKind::WindCharge { .. } => {
                !matches!(other.kind, EntityKind::WindCharge { .. }) && self.hittable(j) && !other.no_physics
            }
            // `FishingHook.canHitEntity`: items too.
            EntityKind::FishingBobber => {
                self.hittable(j) || other.alive && matches!(other.kind, EntityKind::Item { .. })
            }
            _ => self.hittable(j),
        }
    }

    /// `Projectile.getOwner`: the owner while it is in the level.
    // OWNER: `getOwner`.
    pub(crate) fn projectile_owner(&self, i: usize) -> Option<usize> {
        self.entities[i].owner.and_then(|u| self.index_of(u)).filter(|&o| self.entities[o].alive)
    }

    /// `Projectile.checkLeftOwner`: once nothing pickable riding with the owner is near the
    /// projectile's box swept along its motion, it has left the owner for good.
    // OWNER: `checkLeftOwner`.
    fn check_left_owner(&mut self, i: usize) {
        if self.entities[i].left_owner {
            return;
        }
        let Some(o) = self.projectile_owner(i) else {
            // OWNER: `leftOwner`.
            self.entities[i].left_owner = true;
            return;
        };
        let e = &self.entities[i];
        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
        let root = self.root_vehicle(&self.entities[o]);
        let near = self.entities.iter().enumerate().any(|(k, x)| {
            x.alive
                && self.root_vehicle(x) == root
                && self.hittable(k)
                && intersects(&area, &x.aabb())
        });
        // OWNER: `leftOwner`.
        self.entities[i].left_owner = !near;
    }

    /// `level.getEntities(source, area, canHitEntity)`.
    pub(crate) fn hit_candidates(&self, i: usize, area: &Aabb) -> Vec<usize> {
        let found = self.entities_in(area, |_| true);
        found.into_iter().filter(|&j| self.can_hit_entity(i, j)).collect()
    }

    /// `ProjectileUtil.getHitResultOnMoveVector` with `ClipContext.Block.COLLIDER`.
    pub(crate) fn hit_on_move_vector(&self, i: usize) -> Hit {
        let e = &self.entities[i];
        let (from, delta, margin, b) = (e.pos, e.vel, compute_margin(e.ticks), e.aabb());
        let mut to = add(from, delta);
        let ctx = self.coll_ctx(i);
        let block = self.clip_hit(from, to, &ctx);
        if !block.miss {
            to = block.loc;
        }
        let area = inflate(&expand_towards(&b, delta), 1.0);
        match self.entity_hit_result(i, from, to, &area, margin) {
            Some((j, loc)) => Hit::Entity(j, loc),
            None => Hit::Block(block),
        }
    }

    /// `ProjectileUtil.getEntityHitResult`: the nearest entity the segment meets.
    fn entity_hit_result(&self, i: usize, from: [f64; 3], to: [f64; 3], area: &Aabb, margin: f32) -> Option<(usize, [f64; 3])> {
        let mut nearest = f64::MAX;
        let mut found = None;
        for j in self.hit_candidates(i, area) {
            let b = inflate(&self.entities[j].aabb(), margin as f64);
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
    fn arrow_entity_hits(&self, i: usize, from: [f64; 3], to: [f64; 3]) -> Vec<(usize, [f64; 3])> {
        let e = &self.entities[i];
        let margin = compute_margin(e.ticks);
        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
        let ctx = self.coll_ctx(i);
        let mut out = Vec::new();
        for j in self.hit_candidates(i, &area) {
            let b = self.entities[j].aabb();
            if let Some(loc) = crate::inside::clip(&b, from, to) {
                out.push((j, loc));
            } else if margin > 0.0 || margin.is_nan() {
                let Some(outside) = crate::inside::clip(&inflate(&b, margin as f64), from, to) else { continue };
                let mut towards = [(b[0] + b[3]) * 0.5, (b[1] + b[4]) * 0.5, (b[2] + b[5]) * 0.5];
                let block = self.clip_hit(outside, towards, &ctx);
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

    /// `Projectile.hitTargetOrDeflectSelf`: only breezes deflect, and the simulator has none; a
    /// block hit on what has become air is no hit.
    pub(crate) fn hit_target_or_deflect(&mut self, i: usize, hit: Hit) {
        if let Hit::Block(b) = hit
            && self.is_air(self.get(b.pos))
        {
            return;
        }
        self.on_hit(i, hit);
    }

    /// `Projectile.onHit` with what each kind adds after it.
    fn on_hit(&mut self, i: usize, hit: Hit) {
        let me = Some(Source::Entity(self.entities[i].uid));
        match hit {
            Hit::Entity(j, loc) => {
                if matches!(self.entities[j].kind, EntityKind::WindCharge { .. } | EntityKind::LargeFireball { .. }) {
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
                // `DragonFireball.onHit`: with no owner, whatever it hit, it leaves a cloud of
                // dragon's breath, which would move onto a living entity within four blocks.
                self.note(at, "a dragon fireball leaves an area effect cloud of harming, which the simulator does not have");
                self.entities[i].alive = false;
                None
            }
            EntityKind::ShulkerBullet(_) => {
                self.bullet_destroy(i);
                None
            }
            _ => None,
        };
        match what {
            Some(Throwable::Snowball) => {}
            Some(Throwable::Egg) => {
                let r = &mut self.entities[i].random;
                // RANDOM: this.random.nextInt(8) == 0, then this.random.nextInt(32) == 0 for four.
                if r.next_int(8) == 0 {
                    let count = if r.next_int(32) == 0 { 4 } else { 1 };
                    self.note(at, format!("an egg hatches {count} chicken(s); mobs are not simulated"));
                }
                self.chance(at, "an egg hatches a chicken or not, by chance");
            }
            Some(Throwable::ExperienceBottle) => {
                let r = &mut self.entities[i].random;
                // RANDOM: 3 + this.random.nextInt(5) + this.random.nextInt(5) experience.
                let mut amount = 3 + r.next_int(5);
                amount += r.next_int(5);
                self.chance(at, "a bottle o' enchanting gives an amount of experience drawn by chance");
                // `awardWithDirection`: off the face hit, or back the way it came.
                let (loc, dir) = match hit {
                    Hit::Block(b) => (b.loc, step(b.dir)),
                    Hit::Entity(_, loc) => (loc, scale(self.entities[i].vel, -1.0)),
                };
                self.award_experience_toward(loc, dir, amount);
            }
            Some(Throwable::SplashPotion | Throwable::LingeringPotion) => {
                // `AbstractThrownPotion.onHit`: its effects reach only living entities, but a
                // lingering potion leaves a cloud (`ThrownLingeringPotion.onHitAsPotion`), on the
                // entity it hit or where it is.
                let lingering = what == Some(Throwable::LingeringPotion);
                let stack = match &self.entities[i].kind {
                    EntityKind::Thrown { stack, .. } => Some(stack.clone()),
                    _ => None,
                };
                if let Some(stack) = stack.filter(|s| lingering && potion_has_effects(s)) {
                    let cloud_at = match hit {
                        Hit::Entity(j, _) => self.entities[j].pos,
                        Hit::Block(_) => self.entities[i].pos,
                    };
                    self.lingering_cloud(cloud_at, &stack);
                }
            }
            Some(Throwable::EnderPearl) => {
                // `ThrownEnderpearl.onHit`: the portal particles' places and speeds are drawn on
                // the server too; with no owner nobody is teleported.
                let r = &mut self.entities[i].random;
                for _ in 0..32 {
                    // RANDOM: this.getY() + this.random.nextDouble() * 2.0, then
                    // this.random.nextGaussian() twice for the particle's speed.
                    r.next_double();
                    r.next_gaussian();
                    r.next_gaussian();
                }
            }
            None => return,
        }
        self.entities[i].alive = false;
    }

    /// `Projectile.onRedirectProjectile`: projectile `i` turns the projectile `j` it hit and makes
    /// it speed up (`onDeflection(true)`), unless `j` is a wind charge shot under five ticks ago.
    /// With no owner, `AIM_DEFLECT` keeps its course; a shulker bullet's `MOMENTUM_DEFLECT` sends
    /// it the way the bullet last moved, at a speed of one.
    fn redirected(&mut self, i: usize, j: usize) {
        if matches!(self.entities[j].kind, EntityKind::WindCharge { no_deflect, .. } if no_deflect > 0) {
            return;
        }
        if let EntityKind::ShulkerBullet(b) = &self.entities[i].kind {
            self.entities[j].vel = normalize(b.known_speed);
        }
        if let EntityKind::WindCharge { acceleration, .. } | EntityKind::LargeFireball { acceleration, .. } =
            &mut self.entities[j].kind
        {
            *acceleration = 0.1;
        }
    }

    /// `onHitEntity` of each kind: the damage it deals to entity `j`, which among the simulator's
    /// entities only items, boats, minecarts, end crystals and shulker bullets take; attached
    /// entities break.
    fn on_hit_entity(&mut self, i: usize, j: usize, _loc: [f64; 3]) {
        let uid = Some(self.entities[i].uid);
        match self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), .. } => {
                // `ThrownTrident.onHitEntity`: 8 damage, then it bounces back whatever happened.
                if let EntityKind::Arrow { trident: Some(t), .. } = &mut self.entities[i].kind {
                    t.dealt_damage = true;
                }
                self.hurt_from(j, "minecraft:trident", 8.0, uid, uid);
                // RANDOM: REVERSE: 170.0F + random.nextFloat() * 20.0F for the turn.
                self.entities[i].random.next_float();
                let v = self.entities[i].vel;
                self.entities[i].vel = [v[0] * (-0.02 * 0.5), v[1] * (-0.2 * 0.5), v[2] * (-0.02 * 0.5)];
            }
            EntityKind::Arrow { pickup, .. } => {
                // `AbstractArrow.onHitEntity`: a dispensed arrow is never critical nor piercing,
                // so its damage draws nothing.
                let pow = len_sqr(self.entities[i].vel).sqrt() as f32;
                let damage = ceil((pow as f64 * 2.0).clamp(0.0, 2.147483647E9));
                let fire = self.entities[j].fire;
                if self.projectile_on_fire(i) {
                    // `igniteForSeconds(5.0F)`.
                    self.ignite(j, 100);
                }
                // `arrow(this, owner)` with no owner: the arrow itself is behind the damage.
                if self.hurt_from(j, "minecraft:arrow", damage as f32, uid, uid) {
                    // RANDOM: 1.2F / (this.random.nextFloat() * 0.2F + 0.9F), the hit sound's pitch.
                    self.entities[i].random.next_float();
                    self.entities[i].alive = false;
                    return;
                }
                self.entities[j].fire = fire;
                // The hurt failed, and it bounces back (`ProjectileDeflection.REVERSE` at 0.2).
                // RANDOM: REVERSE: 170.0F + random.nextFloat() * 20.0F for the turn.
                self.entities[i].random.next_float();
                let v = self.entities[i].vel;
                self.entities[i].vel = [v[0] * (-0.2 * 0.5), v[1] * (-0.2 * 0.5), v[2] * (-0.2 * 0.5)];
                if len_sqr(self.entities[i].vel) < 1.0e-7 {
                    if pickup == Pickup::Allowed
                        && let EntityKind::Arrow { stack, .. } = &self.entities[i].kind
                    {
                        let stack = stack.clone();
                        let p = self.entities[i].pos;
                        self.spawn_item([p[0], p[1] + 0.1f32 as f64, p[2]], stack, 10);
                    }
                    self.entities[i].alive = false;
                }
            }
            // `Snowball.onHitEntity` (no blaze here), `ThrownEgg.onHitEntity` and
            // `ThrownEnderpearl.onHitEntity`: a hurt of nothing, from nobody.
            EntityKind::Thrown { what: Throwable::Snowball | Throwable::Egg | Throwable::EnderPearl, .. } => {
                self.hurt_from(j, "minecraft:thrown", 0.0, uid, None);
            }
            // `SmallFireball.onHitEntity`: set alight for five seconds and hurt, by the fireball
            // itself when it has no owner; the fire is taken back when the hurt fails.
            EntityKind::SmallFireball { .. } => {
                let (kind, by) = self.fireball_source(i);
                let fire = self.entities[j].fire;
                self.ignite(j, 100);
                if !self.hurt_from(j, kind, 5.0, uid, by) {
                    self.entities[j].fire = fire;
                }
            }
            // `LargeFireball.onHitEntity`: with no owner the fireball itself is behind it.
            EntityKind::LargeFireball { .. } => {
                let (kind, by) = self.fireball_source(i);
                self.hurt_from(j, kind, 6.0, uid, by);
            }
            EntityKind::WitherSkull { .. } => {
                // With no owner, magic damage from nobody; withering reaches only living entities.
                self.hurt_from(j, "minecraft:magic", 5.0, None, None);
            }
            EntityKind::ShulkerBullet(_) => {
                // `mobProjectile(this, null)`: no causing entity. Levitation reaches only living
                // entities.
                self.hurt_from(j, "minecraft:mob_projectile", 4.0, uid, None);
            }
            // `AbstractWindCharge.onHitEntity`: hurt, then the burst.
            EntityKind::WindCharge { .. } => {
                self.hurt_from(j, "minecraft:wind_charge", 1.0, uid, None);
                let at = self.entities[i].pos;
                self.wind_charge_explode(i, at);
            }
            EntityKind::Firework { .. } => self.firework_explode(i),
            // `DragonFireball` and, with no owner, `LlamaSpit` do nothing to what they hit.
            _ => {}
        }
    }

    /// `DamageSources.fireball(fireball, owner)`: `fireball` from the owner, or with no owner
    /// `unattributed_fireball` from the fireball itself.
    // OWNER: owner-attributed fireball damage.
    fn fireball_source(&self, i: usize) -> (&'static str, Option<u64>) {
        match self.projectile_owner(i) {
            Some(o) => ("minecraft:fireball", Some(self.entities[o].uid)),
            None => ("minecraft:unattributed_fireball", Some(self.entities[i].uid)),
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
                // A trident's enchantments act here (`hitBlockEnchantmentEffects`); the simulator
                // keeps none but loyalty, so channeling's lightning on a rod in a thunderstorm is left out.
                if self.is_thundering() && self.p.info(s).has_tag("minecraft:lightning_rods") {
                    self.note(b.pos, "a channeling trident would call lightning here, which the simulator does not copy");
                }
                self.projectile_hit_block(i, b);
                let v = self.entities[i].vel;
                let off = scale(v.map(|c| if c > 0.0 { 1.0 } else if c < 0.0 { -1.0 } else { c }), 0.05f32 as f64);
                let p = self.entities[i].pos;
                self.set_entity_pos(i, sub(p, off));
                self.entities[i].vel = [0.0; 3];
                // RANDOM: playSound(..., 1.2F / (this.random.nextFloat() * 0.2F + 0.9F)).
                self.entities[i].random.next_float();
                if let EntityKind::Arrow { in_ground, shake, .. } = &mut self.entities[i].kind {
                    *in_ground = true;
                    *shake = 7;
                }
            }
            EntityKind::Thrown { what, .. } => {
                self.projectile_hit_block(i, b);
                let water = match &self.entities[i].kind {
                    EntityKind::Thrown { stack, .. } => potion_of(stack).0.as_deref() == Some("minecraft:water"),
                    _ => false,
                };
                // `AbstractThrownPotion.onHitBlock`: water (`minecraft:douses_fire`) puts out fire.
                if matches!(what, Throwable::SplashPotion | Throwable::LingeringPotion) && water {
                    let at = b.pos.offset(b.dir);
                    self.douse_fire(at);
                    self.douse_fire(at.offset(b.dir.opposite()));
                    for d in Dir::HORIZONTAL {
                        self.douse_fire(at.offset(d));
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
            EntityKind::FishingBobber => {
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

    /// `AbstractThrownPotion.douseFire`.
    fn douse_fire(&mut self, pos: Pos) {
        let s = self.get(pos);
        let info = self.p.info(s);
        let lit = self.p.data.get(s, "lit") == Some("true");
        if info.has_tag("minecraft:fire") {
            self.destroy_block(pos, false, crate::level::UPDATE_LIMIT);
        } else if lit && (info.has_tag("minecraft:candles") || info.has_tag("minecraft:candle_cakes")) {
            // `AbstractCandleBlock.extinguish`.
            self.set_block(pos, self.p.data.with(s, "lit", "false"), 11);
        } else if lit && info.has_tag("minecraft:campfires") {
            // `CampfireBlock.douse` only sends a game event.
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
    /// `projectiles_can_break_blocks`. With no owner, adventure mode would only stop it as the
    /// server's default game mode, which the simulator takes to be survival.
    pub(crate) fn projectile_may_break(&self, i: usize) -> bool {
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
        impact && self.p.data.settings.game_rule("projectiles_can_break_blocks") != Some("false")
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
            | EntityKind::FishingBobber => false,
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

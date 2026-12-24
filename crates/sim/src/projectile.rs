//! Particles and most sounds are left out, but every draw for the pitch of a sound is made, so that
//! later draws stay the same as in the game.

use crate::Sim;
use crate::burn::Effects;
use crate::entity::{Aabb, CollCtx, EntityKind, cell, intersects, len_sqr};
use crate::living::DamageSource;
use crate::mob::util::dist_sqr;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Dir, Pos};
use serde_json::Value;

/// For the coverage list.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Throwable {
    Snowball,
    IceBall,
    /// Any of the three eggs.
    Egg,
    SplashPotion,
    LingeringPotion,
    ExperienceBottle,
    EnderPearl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pickup {
    Disallowed,
    Allowed,
    CreativeOnly,
}

/// What `AbstractArrow` keeps beyond [`EntityKind::Arrow`]. The pierce lists hold entity ids and
/// are `None` until the first pierce. `glow_duration` is for a `SpectralArrow`.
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

/// What an entity does to a projectile that hits it, instead of being hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deflection {
    None,
    /// Back the way it came at half speed, turned by a drawn angle.
    Reverse,
    /// Along where the deflecting entity looks.
    AimDeflect,
    /// Along the last movement of the deflecting entity.
    MomentumDeflect,
}

/// A miss carries where the ray ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockHit {
    pub(crate) miss: bool,
    pub(crate) loc: [f64; 3],
    pub(crate) dir: Dir,
    pub(crate) pos: Pos,
    pub(crate) border: bool,
}

/// An entity, and which part of it for a dragon.
type Target = (usize, Option<usize>);

/// A miss is a [`Hit::Block`].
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

pub(crate) fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = len_sqr(v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

pub(crate) fn step(d: Dir) -> [f64; 3] {
    let v = d.vec();
    [v.x as f64, v.y as f64, v.z as f64]
}

pub(crate) fn containing(v: [f64; 3]) -> Pos {
    Pos::new(cell(v[0]), cell(v[1]), cell(v[2]))
}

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

fn inflate(b: &Aabb, v: f64) -> Aabb {
    [b[0] - v, b[1] - v, b[2] - v, b[3] + v, b[4] + v, b[5] + v]
}

fn contains(b: &Aabb, p: [f64; 3]) -> bool {
    (0..3).all(|k| p[k] >= b[k] && p[k] < b[k + 3])
}

/// In floats. Gives down, the first of the six, for no direction at all.
fn approximate_nearest(d: [f64; 3]) -> Dir {
    let (x, y, z) = (d[0] as f32, d[1] as f32, d[2] as f32);
    let mut result = Dir::North;
    let mut best = f32::NEG_INFINITY;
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
    if 0.0 < s && s < *scale && min_b - 1.0e-7 < pb && pb < max_b + 1.0e-7 && min_c - 1.0e-7 < pc && pc < max_c + 1.0e-7
    {
        *scale = s;
        Some(new_dir)
    } else {
        dir
    }
}

/// The face of `b` that the segment enters first, if nearer than `scale`.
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

/// The boxes are relative to `pos`.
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
    Some(BlockHit {
        miss: false,
        loc: [from[0] + scale * d[0], from[1] + scale * d[1], from[2] + scale * d[2]],
        dir,
        pos,
        border: false,
    })
}

/// `over` is the interaction shape, whose face is taken if the ray meets it first.
pub(crate) fn shape_hit(boxes: &[Aabb], over: &[Aabb], from: [f64; 3], to: [f64; 3], p: Pos) -> Option<BlockHit> {
    let mut hit = shape_clip(boxes, from, to, p)?;
    if let Some(o) = shape_clip(over, from, to, p)
        && len_sqr(sub(o.loc, from)) < len_sqr(sub(hit.loc, from))
    {
        hit.dir = o.dir;
    }
    Some(hit)
}

/// A start inside the shape is a hit at once, from the side the ray looks back through.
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
        return Some(BlockHit {
            miss: false,
            loc: test,
            dir: approximate_nearest(diff).opposite(),
            pos,
            border: false,
        });
    }
    boxes_clip(boxes, from, to, pos)
}

/// `CollisionContext.empty()`: scaffolding counts as stood on, powder snow as empty.
pub(crate) fn empty_ctx() -> CollCtx {
    CollCtx {
        bottom: f64::INFINITY,
        falling_block: false,
        fall_distance: 0.0,
        who: None,
        walks_on_snow: false,
        stands_on_lava: false,
        ignored: [None; 2],
    }
}

fn ceil(v: f64) -> i32 {
    let i = v as i32;
    if v > i as f64 { i + 1 } else { i }
}

fn compute_margin(ticks: u32) -> f32 {
    0.0f32.max(0.3f32.min((ticks as i32 - 2) as f32 / 20.0f32))
}

/// The potion, and whether the stack adds effects of its own.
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

/// The yaw and pitch along `v`, as `Projectile.shoot` and `updateRotation` work them out.
pub(crate) fn movement_rotation(v: [f64; 3]) -> [f32; 2] {
    let degrees = |y: f64, x: f64| (crate::minecart::atan2(y, x) * 180.0 / std::f32::consts::PI as f64) as f32;
    [degrees(v[0], v[2]), degrees(v[1], (v[0] * v[0] + v[2] * v[2]).sqrt())]
}

/// The turns of `Projectile.lerpRotation`: brings `from` within half a turn of `to`.
fn nearest_turn(mut from: f32, to: f32) -> f32 {
    while to - from < -180.0 {
        from -= 360.0;
    }
    while to - from >= 180.0 {
        from += 360.0;
    }
    from
}

/// `PotionContents.is` of the potion tags, which all hold only `minecraft:water`. Custom effects
/// make it false.
pub(crate) fn is_plain_water(stack: &Stack) -> bool {
    let (potion, custom) = potion_of(stack);
    !custom && potion.as_deref() == Some("minecraft:water")
}

pub(crate) fn potion_has_effects(stack: &Stack) -> bool {
    let (potion, custom) = potion_of(stack);
    let plain =
        |p: &str| matches!(p, "minecraft:water" | "minecraft:mundane" | "minecraft:thick" | "minecraft:awkward");
    custom || potion.is_some_and(|p| !plain(&p))
}

/// The flight duration and the number of explosions. By default a rocket has one flight and no
/// explosions; a removed component gives `None`.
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

/// The power and uncertainty, by default those of `ShootProjectileDispenseBehavior.DEFAULT`.
pub(crate) fn shot_config(behavior: Option<&Value>) -> (f32, f32) {
    let num = |k: &str, or: f32| behavior.and_then(|b| b.get(k)?.as_f64()).map_or(or, |n| n as f32);
    (num("power", 1.1), num("uncertainty", 6.0))
}

impl Sim {
    /// `ShootProjectileDispenseBehavior`. Returns whether a projectile was fired.
    pub(crate) fn dispense_projectile(&mut self, behavior: &Value, pos: Pos, facing: Dir, st: &mut Stack) -> bool {
        let c = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let s = step(facing);
        let scale = behavior.get("scale").and_then(Value::as_f64).unwrap_or(0.0);
        let offset = |k: usize| behavior.get("offset").and_then(|o| o.get(k)?.as_f64()).unwrap_or(0.0);
        // `DispenserBlock.getDispensePosition`.
        let at = [0, 1, 2].map(|k| c[k] + (scale * s[k] + offset(k)));
        let Some(i) = self.as_projectile(Stack { count: 1, ..st.clone() }, at, s, pos) else {
            if Self::is_projectile_item(&st.item) {
                self.note(
                    pos,
                    format!("fires {}, which the simulator does not copy", st.item.trim_start_matches("minecraft:")),
                );
            }
            return false;
        };
        let (power, uncertainty) = shot_config(Some(behavior));
        self.shoot(i, s, power, uncertainty);
        self.chance(pos, "fires a projectile whose spread is drawn by chance");
        st.count -= 1;
        true
    }

    pub(crate) fn is_projectile_item(item: &str) -> bool {
        matches!(
            item.trim_start_matches("minecraft:"),
            "arrow"
                | "tipped_arrow"
                | "spectral_arrow"
                | "snowball"
                | "ice_ball"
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

    /// `s` is the direction it is sent, around which the charges draw their first direction. `None`
    /// for an item that is not simulated as a projectile.
    pub(crate) fn as_projectile(&mut self, one: Stack, at: [f64; 3], s: [f64; 3], pos: Pos) -> Option<usize> {
        let item = one.item.trim_start_matches("minecraft:").to_string();
        Some(match item.as_str() {
            "arrow" | "tipped_arrow" | "spectral_arrow" => {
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
                self.add_entity(kind, at, [0.0; 3])
            }
            "snowball" | "ice_ball" | "egg" | "blue_egg" | "brown_egg" | "experience_bottle" | "splash_potion"
            | "lingering_potion" => {
                let what = match item.as_str() {
                    "snowball" => Throwable::Snowball,
                    "ice_ball" => Throwable::IceBall,
                    "experience_bottle" => Throwable::ExperienceBottle,
                    "splash_potion" => Throwable::SplashPotion,
                    "lingering_potion" => Throwable::LingeringPotion,
                    _ => Throwable::Egg,
                };
                self.add_entity(EntityKind::Thrown { what, stack: one }, at, [0.0; 3])
            }
            "fire_charge" | "wind_charge" => {
                // `shoot` replaces the drawn direction, but the draws count.
                let dir = [
                    self.random.triangle(s[0], 0.11485000000000001),
                    self.random.triangle(s[1], 0.11485000000000001),
                    self.random.triangle(s[2], 0.11485000000000001),
                ];
                let vel = scale(normalize(dir), 0.1);
                let kind = if item == "fire_charge" {
                    EntityKind::SmallFireball { stack: one, acceleration: 0.1 }
                } else {
                    EntityKind::WindCharge { acceleration: 0.0, no_deflect: 5, breeze: false }
                };
                // `WindChargeItem` sets the drawn direction as the speed.
                let vel = if item == "wind_charge" { dir } else { vel };
                self.add_entity(kind, at, vel)
            }
            "firework_rocket" => {
                let i = self.new_firework(one, at);
                self.chance(pos, "fires a firework rocket whose flight time is drawn by chance");
                i
            }
            "trident" => {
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
                let i = self.add_entity(kind, at, [0.0; 3]);
                // `getLoyaltyFromItem`.
                let back = self.ench_trident_return(&weapon, i).clamp(0, 127);
                if let EntityKind::Arrow { trident: Some(t), .. } = &mut self.entities[i].kind {
                    t.loyalty = back;
                }
                i
            }
            _ => return None,
        })
    }

    /// With `shotAtAngle`, as dispensers and crossbows make them.
    pub(crate) fn new_firework(&mut self, one: Stack, at: [f64; 3]) -> usize {
        let flight = 1 + fireworks_of(&one).map_or(0, |f| f.0);
        let kind = EntityKind::Firework { stack: one, life: 0, lifetime: 0, at_angle: true, attached: None };
        let i = self.add_entity(kind, at, [0.0; 3]);
        let r = &mut self.entities[i].random;
        let vx = r.triangle(0.0, 0.002297);
        let vz = r.triangle(0.0, 0.002297);
        let a = r.next_int(6);
        let b = r.next_int(7);
        self.entities[i].vel = [vx, 0.05, vz];
        if let EntityKind::Firework { lifetime, .. } = &mut self.entities[i].kind {
            *lifetime = 10 * flight + a + b;
        }
        i
    }

    /// `AbstractArrow.shoot` also restarts `life`.
    pub(crate) fn shoot(&mut self, i: usize, d: [f64; 3], power: f32, uncertainty: f32) {
        let n = normalize(d);
        let spread = 0.0172275 * uncertainty as f64;
        let r = &mut self.entities[i].random;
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

    /// `findOwnerIncludingDeadPlayer`: a dead player still counts as the owner here.
    fn pearl_vanishes(&self, i: usize) -> bool {
        let Some(owner) = self.entities[i].owner.and_then(|u| self.entity_in_levels(u)) else { return false };
        let dead =
            matches!(&owner.kind, EntityKind::Living(l) if l.player.is_some() && (!owner.alive || l.health <= 0.0));
        dead && self.rule_on("ender_pearls_vanish_on_death", true)
    }

    /// `Projectile.tick`.
    pub(crate) fn projectile_base_tick(&mut self, i: usize) {
        if !std::mem::replace(&mut self.entities[i].has_been_shot, true) {
            let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
            let at = self.entities[i].pos;
            self.game_event(GameEvent::ProjectileShoot, at, Context::source(owner));
        }
        self.check_left_owner(i);
        self.base_tick(i);
        self.entities[i].left_owner_checked = false;
    }

    /// A shulker bullet is affected even while it passes through blocks.
    pub(crate) fn affected_by_blocks(&self, i: usize) -> bool {
        let e = &self.entities[i];
        // `Vex.isAffectedByBlocks` ignores the `noPhysics` its tick sets.
        e.alive
            && (!e.no_physics
                || matches!(e.kind, EntityKind::ShulkerBullet(_))
                || matches!(&e.kind, EntityKind::Living(l) if l.id == "minecraft:vex"))
    }

    fn in_ground(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { in_ground: true, .. })
    }

    fn set_in_ground(&mut self, i: usize, v: bool) {
        if let EntityKind::Arrow { in_ground, .. } = &mut self.entities[i].kind {
            *in_ground = v;
        }
    }

    /// `AbstractArrow.tick`, then `Arrow.tick`. A trident stuck for over four ticks counts as
    /// having dealt its damage (`ThrownTrident.tick`).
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
            // The game reads this shape with the empty context.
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
                // `tickDespawn`, which `ThrownTrident` skips for a loyal trident that anyone may
                // take.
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
                self.apply_block_effects(i);
            }
        } else {
            if let EntityKind::Arrow { in_ground_time, .. } = &mut self.entities[i].kind {
                *in_ground_time = 0;
            }
            let origin = self.entities[i].pos;
            if self.is_in_water(i) {
                // `getWaterInertia`.
                let inertia = if trident { 0.99f32 } else { 0.6f32 };
                self.entities[i].vel = scale(self.entities[i].vel, inertia as f64);
            }
            // It turns to the movement that the tick began with, or backwards when it returns.
            let sign = if physics { 1.0 } else { -1.0 };
            let to = movement_rotation([movement[0] * sign, movement[1], movement[2] * sign]);
            self.turn_to(i, to, 0.2);
            // `Projectile.tick` does not repeat this after the move.
            self.check_left_owner(i);
            if physics {
                let ctx = self.coll_ctx(i);
                let hit = self.clip_including_border(origin, add(origin, movement), &ctx);
                self.arrow_step(i, hit);
            } else {
                self.set_entity_pos(i, add(origin, movement));
                self.apply_block_effects(i);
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

    /// The loyalty part of `ThrownTrident.tick`. Returns false when the trident is gone.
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
                self.mob_spawn_at_location(i, stack, 0.1);
            }
            self.entities[i].alive = false;
            return false;
        }
        let eye = [
            self.entities[o].pos[0],
            self.entities[o].pos[1] + self.entities[o].eye_height() as f64,
            self.entities[o].pos[2],
        ];
        let p = self.entities[i].pos;
        if !self.is_player(o) && dist_sqr(p, eye).sqrt() < self.entities[o].size().0 as f64 + 1.0 {
            self.entities[i].alive = false;
            return false;
        }
        self.entities[i].no_physics = true;
        let vec = sub(eye, p);
        // `setPosRaw` changes only the height.
        let y = p[1] + vec[1] * 0.015 * loyalty as f64;
        self.set_entity_pos(i, [p[0], y, p[2]]);
        let accel = 0.05 * loyalty as f64;
        self.entities[i].vel = add(scale(self.entities[i].vel, 0.95), scale(normalize(vec), accel));
        // The return sound has a fixed pitch, so it draws nothing.
        true
    }

    fn arrow_should_fall(&self, i: usize) -> bool {
        let p = self.entities[i].pos;
        let area = inflate(&[p[0], p[1], p[2], p[0], p[1], p[2]], 0.06);
        self.in_ground(i) && self.no_collision(&area, &empty_ctx())
    }

    fn arrow_start_falling(&mut self, i: usize) {
        self.set_in_ground(i, false);
        let r = &mut self.entities[i].random;
        let f = [r.next_float() * 0.2f32, r.next_float() * 0.2f32, r.next_float() * 0.2f32];
        let v = self.entities[i].vel;
        self.entities[i].vel = [v[0] * f[0] as f64, v[1] * f[1] as f64, v[2] * f[2] as f64];
        if let EntityKind::Arrow { life, .. } = &mut self.entities[i].kind {
            *life = 0;
        }
        let at = self.entities[i].block_pos();
        self.chance(at, "an arrow loses its hold and falls at a speed drawn by chance");
    }

    /// As in `AbstractArrow.move` after a piston moved the arrow.
    pub(crate) fn projectile_pushed(&mut self, i: usize) {
        if matches!(self.entities[i].kind, EntityKind::Arrow { .. }) && self.arrow_should_fall(i) {
            self.arrow_start_falling(i);
        }
    }

    /// `AbstractArrow.stepMoveAndHit`.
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
                        self.entity_hit_result(i, initial, block.loc, &area, compute_margin(e.ticks))
                            .into_iter()
                            .collect()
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
            self.apply_effects_between(i, initial, next);
            if self.inside_portal_this_tick(i) {
                self.handle_portal(i);
            }
            if hits.is_empty() {
                if self.entities[i].alive && !block.miss {
                    self.hit_target_or_deflect(i, Hit::Block(block));
                }
                break;
            } else if self.entities[i].alive && !self.entities[i].no_physics {
                // `hitTargetsOrDeflectSelf`. A piercing arrow that was not deflected looks again
                // from where it is.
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

    pub(crate) fn update_rotation(&mut self, i: usize) {
        self.turn_to(i, movement_rotation(self.entities[i].vel), 0.2);
    }

    fn turn_to(&mut self, i: usize, to: [f32; 2], speed: f32) {
        for (rot, to) in self.entities[i].rot.iter_mut().zip(to) {
            let from = nearest_turn(*rot, to);
            *rot = from + speed * (to - from);
        }
    }

    pub(crate) fn rotate_towards_movement(&mut self, i: usize, speed: f32) {
        let v = self.entities[i].vel;
        if v[0] * v[0] + v[1] * v[1] + v[2] * v[2] != 0.0 {
            let degrees = |y: f64, x: f64| (crate::minecart::atan2(y, x) * 180.0 / std::f32::consts::PI as f64) as f32;
            let across = (v[0] * v[0] + v[2] * v[2]).sqrt();
            self.turn_to(i, [degrees(v[2], v[0]) + 90.0, degrees(across, v[1]) - 90.0], speed);
        }
    }

    fn throwable_tick(&mut self, i: usize) {
        if self.entities[i].first_tick {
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
        self.apply_block_effects(i);
        self.projectile_base_tick(i);
        if !hit.miss() && self.entities[i].alive {
            self.hit_target_or_deflect(i, hit);
        }
    }

    /// `AbstractHurtingProjectile.tick`, with `AbstractWindCharge.tick` and `WindCharge.tick`
    /// around it.
    fn hurting_tick(&mut self, i: usize) {
        // `getInertia`, `getLiquidInertia` and `shouldBurn`.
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
        // A removed owner is no owner, so `owner.isRemoved()` never discards it here.
        let f = if self.is_in_water(i) { liquid } else { inertia } as f64;
        let v = self.entities[i].vel;
        let n = scale(normalize(v), accel);
        self.entities[i].vel = scale(add(v, n), f);
        if !self.has_chunk_at(self.entities[i].block_pos()) {
            self.entities[i].alive = false;
            return;
        }
        if self.entities[i].block_pos().y > self.max_y() + 30 {
            self.hurting_burst(i);
            self.entities[i].alive = false;
            return;
        }
        let hit = self.hit_on_move_vector(i);
        let to = if hit.miss() { add(self.entities[i].pos, self.entities[i].vel) } else { hit.loc() };
        self.rotate_towards_movement(i, 0.2);
        self.set_entity_pos(i, to);
        self.apply_block_effects(i);
        self.projectile_base_tick(i);
        if burns {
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

    /// `killFromHeight`, and the end of `onHit`.
    fn hurting_burst(&mut self, i: usize) {
        use crate::explosion::Interaction;
        let at = self.entities[i].pos;
        match self.entities[i].kind {
            EntityKind::LargeFireball { power, .. } => {
                let grief = self.rule_on("mob_griefing", true);
                self.explode(Some(i), None, None, at, power as f32, grief, Interaction::Mob);
            }
            EntityKind::WitherSkull { .. } => self.explode(Some(i), None, None, at, 1.0, false, Interaction::Mob),
            EntityKind::WindCharge { .. } => self.wind_charge_explode(i, at),
            _ => {}
        }
    }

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
            self.apply_block_effects(i);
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

    fn firework_explode(&mut self, i: usize) {
        let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
        let at = self.entities[i].pos;
        self.game_event(GameEvent::Explode, at, Context::source(owner));
        self.firework_damage(i);
        self.entities[i].alive = false;
    }

    /// `FireworkRocketEntity.dealExplosionDamage`. The entity it is stuck to takes the damage in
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
            if !self.entities[t].alive
                || attached == Some(self.entities[t].uid)
                || dist_sqr(rocket, self.entities[t].pos) > 25.0
            {
                continue;
            }
            let p = self.entities[t].pos;
            let h = self.entities[t].size().1 as f64;
            let sees = (0..2).any(|k| self.clip_hit(rocket, [p[0], p[1] + h * (0.5 * k as f64), p[2]], &ctx).miss);
            if sees {
                let damage = amount * ((5.0 - self.distance_to(i, t) as f64) / 5.0).sqrt() as f32;
                let src = self.source_from(i, "minecraft:fireworks", owner);
                self.hurt_with(t, &src, damage);
            }
        }
    }

    /// `CollisionGetter.clipIncludingBorder`: a ray from inside the world border ends there.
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

    /// `BlockGetter.traverseBlocks`.
    pub(crate) fn clip_with(&self, from: [f64; 3], to: [f64; 3], cell: impl Fn(Pos) -> Option<BlockHit>) -> BlockHit {
        let miss = BlockHit {
            miss: true,
            loc: to,
            dir: approximate_nearest(sub(from, to)),
            pos: containing(to),
            border: false,
        };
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
        let sign = d.map(|v| {
            if v == 0.0 {
                0
            } else if v > 0.0 {
                1
            } else {
                -1
            }
        });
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

    /// `BlockGetter.clipWithInteractionOverride`.
    pub(crate) fn clip_shape(
        &self,
        s: StateId,
        boxes: &[Aabb],
        from: [f64; 3],
        to: [f64; 3],
        p: Pos,
    ) -> Option<BlockHit> {
        shape_hit(boxes, &self.interaction_boxes(s), from, to, p)
    }

    /// Empty for a block without an interaction shape.
    pub(crate) fn interaction_boxes(&self, s: StateId) -> Vec<Aabb> {
        let px = |v: [f64; 6]| v.map(|c| c / 16.0);
        match self.p.info(s).declarer("getInteractionShape") {
            Some("ComposterBlock" | "ScaffoldingBlock") => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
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

    /// `Entity.isPickable`. The parts of the ender dragon are picked instead of it. Apart from
    /// shulker bullets, only projectiles in `minecraft:redirectable_projectile` are pickable, which
    /// leaves out arrows.
    pub(crate) fn pickable(&self, j: usize) -> bool {
        let e = &self.entities[j];
        match &e.kind {
            EntityKind::Living(l) => {
                e.alive
                    && !l.is_marker()
                    && !self.is_spectator(j)
                    && (!self.is_mob(j) || self.mob_kind(j).is_pickable(self, j))
            }
            EntityKind::FallingBlock { .. }
            | EntityKind::PrimedTnt { .. }
            | EntityKind::Minecart(_)
            | EntityKind::Boat(_) => e.alive,
            EntityKind::ShulkerBullet(_)
            | EntityKind::WindCharge { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::Attached(_)
            | EntityKind::EndCrystal { .. }
            | EntityKind::Interaction { .. } => true,
            _ => false,
        }
    }

    /// `Entity.canBeHitByProjectile`.
    pub(crate) fn hittable(&self, j: usize) -> bool {
        let e = &self.entities[j];
        let alive = match &e.kind {
            EntityKind::Living(l) => e.alive && l.health > 0.0,
            EntityKind::Interaction { .. } => false,
            _ => e.alive,
        };
        alive && self.pickable(j)
    }

    /// `canHitEntity`: what rides with the owner cannot be hit until the projectile has left it.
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
            // `AbstractWindCharge.canHitEntity`.
            EntityKind::WindCharge { .. } => {
                !matches!(other.kind, EntityKind::WindCharge { .. } | EntityKind::EndCrystal { .. })
                    && base
                    && !other.no_physics
            }
            EntityKind::FishingBobber(_) => base || other.alive && matches!(other.kind, EntityKind::Item { .. }),
            // `AbstractArrow.canHitEntity`.
            EntityKind::Arrow { extra, .. } => {
                base && self.projectile_owner(i).is_none_or(|o| self.player_may_harm(o, j))
                    && extra.pierce_ignore.as_ref().is_none_or(|ids| !ids.contains(&other.uid))
            }
            _ => base,
        }
    }

    pub(crate) fn projectile_owner(&self, i: usize) -> Option<usize> {
        self.entities[i].owner.and_then(|u| self.met(u))
    }

    pub(crate) fn set_owner_ref(&mut self, i: usize, owner: Option<u64>) {
        self.entities[i].owner = owner;
    }

    /// `Projectile.setOwner(Entity)`, with the pickup rule of `AbstractArrow.setOwner`.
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

    /// Sets the owner of a projectile, with the pickup rule of an arrow, or the thrower of a
    /// dropped item.
    pub fn set_owner(&mut self, entity: u64, owner: Option<u64>) -> bool {
        let Some(i) = self.index_of(entity) else { return false };
        let o = owner.and_then(|u| self.index_of(u));
        self.set_projectile_owner(i, o);
        if o.is_none() {
            self.set_owner_ref(i, owner);
        }
        true
    }

    pub fn owner_of(&self, entity: u64) -> Option<u64> {
        self.index_of(entity).and_then(|i| self.entities[i].owner)
    }

    /// `None` if there is no such entity.
    pub fn left_owner(&self, projectile: u64) -> Option<bool> {
        self.index_of(projectile).map(|i| self.entities[i].left_owner)
    }

    fn check_left_owner(&mut self, i: usize) {
        if !self.entities[i].left_owner && !self.entities[i].left_owner_checked {
            self.entities[i].left_owner = self.outside_owner_collision_range(i);
            self.entities[i].left_owner_checked = true;
        }
    }

    /// `Projectile.isOutsideOwnerCollisionRange`, which also asks about everything that rides with
    /// the owner.
    fn outside_owner_collision_range(&self, i: usize) -> bool {
        let Some(o) = self.projectile_owner(i) else { return true };
        let e = &self.entities[i];
        let area = inflate(&expand_towards(&e.aabb(), e.vel), 1.0);
        let root = self.root_vehicle(&self.entities[o]);
        !self.entities.iter().any(|x| x.alive && self.root_vehicle(x) == root && intersects(&area, &x.aabb()))
    }

    /// `level.getEntities(source, area, canHitEntity)`.
    fn hit_candidates(&self, i: usize, area: &Aabb) -> Vec<Target> {
        let found = self.entities_in(area, |_| true);
        let mut out: Vec<Target> =
            found.into_iter().filter(|&j| self.can_hit_entity(i, j)).map(|j| (j, None)).collect();
        for (j, k) in self.dragon_parts_in(area, None) {
            // `EnderDragonPart.getGraphRoot` is the dragon's.
            let own = !self.entities[i].left_owner
                && self.projectile_owner(i).is_some_and(|o| self.same_vehicle_e(&self.entities[o], &self.entities[j]));
            let hittable = !own
                && match &self.entities[i].kind {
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

    /// `ProjectileUtil.getEntityHitResult`.
    fn entity_hit_result(
        &self,
        i: usize,
        from: [f64; 3],
        to: [f64; 3],
        area: &Aabb,
        margin: f32,
    ) -> Option<(Target, [f64; 3])> {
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

    /// `Projectile.hitTargetOrDeflectSelf`. The same entity deflects a projectile only once in a
    /// row, and a block hit on what has become air is no hit.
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
                    if self.entities[i].last_deflected_by != Some(by)
                        && self.deflect(i, d, Some(j), owner, false, [1.0; 3])
                    {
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

    /// `Entity.deflection`.
    pub(crate) fn entity_deflection(&self, j: usize, i: usize) -> Deflection {
        if self.is_mob(j) {
            return self.mob_kind(j).deflection(self, j, i);
        }
        if self.entity_type_is(j, "minecraft:deflects_projectiles") { Deflection::Reverse } else { Deflection::None }
    }

    /// Returns false for a wind charge shot less than five ticks ago (`WindCharge.deflect`).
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
                // `170.0F + random.nextFloat() * 20.0F` of `ProjectileDeflection.REVERSE`.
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

    pub(crate) fn look_angle(&self, e: usize) -> [f64; 3] {
        let (y_rot, x_rot) = self.entity_rot(e);
        crate::shooter::view_vector(x_rot, y_rot)
    }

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
                self.on_hit_entity(i, j);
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
            EntityKind::LargeFireball { .. } | EntityKind::WitherSkull { .. } => {
                self.hurting_burst(i);
                self.entities[i].alive = false;
                None
            }
            EntityKind::DragonFireball { .. } => {
                self.dragon_breath_cloud(i);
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
            Some(Throwable::IceBall) => {
                if !self.entities[i].silent {
                    // `0.4F / (level.getRandom().nextFloat() * 0.4F + 0.8F)`, the pitch of
                    // `IceBall.getHitSound`. A snowball has no sound.
                    self.random.next_float();
                }
            }
            Some(Throwable::Egg) => self.egg_hatch(i),
            Some(Throwable::ExperienceBottle) => {
                let r = &mut self.entities[i].random;
                // `3 + this.random.nextInt(5) + this.random.nextInt(5)`.
                let mut amount = 3 + r.next_int(5);
                amount += r.next_int(5);
                self.chance(at, "a bottle o' enchanting gives an amount of experience drawn by chance");
                // `awardWithDirection`.
                let (loc, dir) = match hit {
                    Hit::Block(b) => (b.loc, step(b.dir)),
                    Hit::Entity(..) | Hit::Part(..) => (hit.loc(), scale(self.entities[i].vel, -1.0)),
                };
                self.award_experience_toward(loc, dir, amount);
            }
            Some(Throwable::SplashPotion | Throwable::LingeringPotion) => {
                // `AbstractThrownPotion.onHit` treats every potion as water first.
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
                        let owner =
                            self.projectile_owner(i).filter(|&o| self.is_living(o)).map(|o| self.entities[o].uid);
                        self.lingering_cloud(cloud_at, &stack, owner);
                    } else {
                        self.splash_potion(i, &stack, hit.loc());
                    }
                }
            }
            Some(Throwable::EnderPearl) => {
                // `ThrownEnderpearl.onHit` draws the places and speeds of its particles on the
                // server too.
                let r = &mut self.entities[i].random;
                for _ in 0..32 {
                    // `this.getY() + this.random.nextDouble() * 2.0`, then
                    // `this.random.nextGaussian()` twice.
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

    /// `Projectile.onRedirectProjectile`, by projectile `i` on the projectile `j` it hit.
    fn redirected(&mut self, i: usize, j: usize) {
        let owner = self.entities[i].owner;
        if matches!(self.entities[i].kind, EntityKind::ShulkerBullet(_)) {
            self.deflect(j, Deflection::MomentumDeflect, Some(i), owner, true, [1.0; 3]);
        } else {
            let by = self.projectile_owner(i);
            self.deflect(j, Deflection::AimDeflect, by, owner, true, [1.0; 3]);
        }
    }

    fn living_owner(&self, i: usize) -> Option<usize> {
        self.projectile_owner(i).filter(|&o| self.is_living(o))
    }

    fn source_from(&self, i: usize, kind: &'static str, causing: Option<usize>) -> DamageSource {
        DamageSource {
            kind,
            direct: Some(self.entities[i].uid),
            causing: causing.map(|c| self.entities[c].uid),
            at: None,
        }
    }

    /// `Entity.isAlive`.
    pub(crate) fn entity_is_alive(&self, j: usize) -> bool {
        match &self.entities[j].kind {
            EntityKind::Living(l) => self.entities[j].is_there() && l.health > 0.0,
            _ => self.entities[j].is_there(),
        }
    }

    /// `Entity.projectileReceivesSideEffectsOnHit`.
    fn receives_side_effects(&self, j: usize, was_hurt: bool) -> bool {
        !self.is_mob(j) || self.mob_kind(j).projectile_receives_side_effects_on_hit(self, j, was_hurt)
    }

    /// `onHitEntity` of each kind.
    fn on_hit_entity(&mut self, i: usize, j: usize) {
        let owner = self.projectile_owner(i);
        match self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), .. } => self.trident_hit_entity(i, j),
            EntityKind::Arrow { .. } => self.arrow_hit_entity(i, j),
            // `ThrowableBallProjectile.onHitEntity`. The damage of an ice ball goes by its speed.
            EntityKind::Thrown { what: what @ (Throwable::Snowball | Throwable::IceBall), ref stack } => {
                let ball = stack.clone();
                let v = self.entities[i].vel;
                let damage = if what == Throwable::IceBall {
                    (len_sqr(v).sqrt() as f32 * 1.3).ceil()
                } else if self.entity_type_id(j) == "minecraft:blaze" {
                    3.0
                } else {
                    0.0
                };
                let src = self.source_from(i, "minecraft:thrown", owner);
                if self.hurt_with(j, &src, damage) && damage > 0.0 && self.is_living(j) {
                    self.ench_post_attack(j, &src, Some(ball), false);
                }
            }
            // `ThrownEgg.onHitEntity` and `ThrownEnderpearl.onHitEntity`.
            EntityKind::Thrown { what: Throwable::Egg | Throwable::EnderPearl, .. } => {
                let src = self.source_from(i, "minecraft:thrown", owner);
                self.hurt_with(j, &src, 0.0);
            }
            // `SmallFireball.onHitEntity` takes the fire back when the hurt fails.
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
            // `LargeFireball.onHitEntity` runs the enchantment effects even when the hurt fails.
            EntityKind::LargeFireball { .. } => {
                let src = self.fireball_source(i);
                self.hurt_with(j, &src, 6.0);
                self.ench_post_attack_effects(j, &src);
            }
            // `WitherSkull.onHitEntity`.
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
            // `ShulkerBullet.onHitEntity`.
            EntityKind::ShulkerBullet(_) => {
                let src = self.source_from(i, "minecraft:mob_projectile", self.living_owner(i));
                if self.hurt_with(j, &src, 4.0) {
                    self.ench_post_attack_effects(j, &src);
                    if self.is_living(j) && self.entities[j].alive {
                        self.add_effect_from(j, "minecraft:levitation", 200, 0);
                    }
                }
            }
            // `AbstractWindCharge.onHitEntity`.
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
            // `LlamaSpit.onHitEntity` does nothing without a living owner.
            EntityKind::LlamaSpit => {
                if let Some(o) = self.living_owner(i) {
                    let src = self.source_from(i, "minecraft:spit", Some(o));
                    if self.hurt_with(j, &src, 1.0) {
                        self.ench_post_attack_effects(j, &src);
                    }
                }
            }
            EntityKind::Firework { .. } => self.firework_explode(i),
            EntityKind::FishingBobber(_) => self.hook_entity(i, j),
            // `DragonFireball` does nothing to what it hits; potions and bottles o' enchanting act
            // in `onHit`.
            _ => {}
        }
    }

    /// `DamageSources.fireball`.
    fn fireball_source(&self, i: usize) -> DamageSource {
        match self.projectile_owner(i) {
            Some(o) => self.source_from(i, "minecraft:fireball", Some(o)),
            None => self.source_from(i, "minecraft:unattributed_fireball", Some(i)),
        }
    }

    /// `LivingEntity.setLastHurtMob`.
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

    /// `AbstractArrow.getWeaponItem`, which is the trident itself for a trident.
    pub(crate) fn arrow_weapon(&self, i: usize) -> Option<Stack> {
        match &self.entities[i].kind {
            EntityKind::Arrow { trident: Some(_), stack, .. } => Some(stack.clone()),
            EntityKind::Arrow { extra, .. } => extra.weapon.clone(),
            _ => None,
        }
    }

    /// Puts back the weapon as its enchantments left it.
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
        // Without an owner, the arrow itself is the causing entity.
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
            // `this.random.nextInt(damage / 2 + 2)`.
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
            self.ignite(j, 100);
        }
        if self.hurt_with(j, &src, damage as f32) {
            if self.strikes_living(j) {
                if pierce == 0 {
                    self.living_mut(j).arrows += 1;
                }
                self.arrow_knockback(i, j, &src);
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
            // `1.2F / (this.random.nextFloat() * 0.2F + 0.9F)`, the pitch of the hit sound.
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
                    let stack = stack.clone();
                    self.mob_spawn_at_location(i, stack, 0.1);
                }
                self.entities[i].alive = false;
            }
        }
    }

    /// `AbstractArrow.doKnockback`.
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

    /// `doPostHurtEffects` of `SpectralArrow` and `Arrow`.
    fn arrow_post_hurt_effects(&mut self, i: usize, j: usize) {
        let (spectral, stack, glow) = match &self.entities[i].kind {
            EntityKind::Arrow { spectral, trident: None, stack, extra, .. } => {
                (*spectral, stack.clone(), extra.glow_duration)
            }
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

    /// `ThrownTrident.onHitEntity`.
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
            // `doPostAttackEffectsWithItemSourceOnBreak`: a weapon that breaks with no living
            // thrower takes the trident with it.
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

    /// `onHitBlock` of each kind.
    fn on_hit_block(&mut self, i: usize, b: &BlockHit) {
        match self.entities[i].kind {
            EntityKind::Arrow { .. } => {
                let s = self.get(b.pos);
                if let EntityKind::Arrow { last_state, .. } = &mut self.entities[i].kind {
                    *last_state = Some(s);
                }
                self.projectile_hit_block(i, b);
                // `hitBlockEnchantmentEffects` at the hit clamped into the block. A weapon that
                // breaks is dropped by an arrow and takes a trident with it.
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
                let off = scale(
                    v.map(|c| {
                        if c > 0.0 {
                            1.0
                        } else if c < 0.0 {
                            -1.0
                        } else {
                            c
                        }
                    }),
                    0.05f32 as f64,
                );
                let p = self.entities[i].pos;
                self.set_entity_pos(i, sub(p, off));
                self.entities[i].vel = [0.0; 3];
                // `1.2F / (this.random.nextFloat() * 0.2F + 0.9F)`, the pitch of the hit
                // sound.
                self.entities[i].random.next_float();
                if let EntityKind::Arrow { in_ground, shake, extra, .. } = &mut self.entities[i].kind {
                    *in_ground = true;
                    *shake = 7;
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
                // `FishingHook.onHitBlock` scales by `HitResult.distanceTo`, which is the square of
                // the distance.
                self.projectile_hit_block(i, b);
                let dist = len_sqr(sub(b.loc, self.entities[i].pos));
                self.entities[i].vel = scale(normalize(self.entities[i].vel), dist);
            }
            EntityKind::SmallFireball { .. } => {
                self.projectile_hit_block(i, b);
                // Without an owner, `mobGriefing` is not asked.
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
                // The game passes `InsideBlockEffectApplier.NOOP`, so the effects are dropped.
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

    fn douse_fire(&mut self, i: usize, pos: Pos) {
        let s = self.get(pos);
        let info = self.p.info(s);
        let lit = self.p.data.get(s, "lit") == Some("true");
        if info.has_tag("minecraft:fire") {
            let potion = Source::Entity(self.entities[i].uid);
            self.destroy_block_by(pos, false, Some(potion), crate::level::UPDATE_LIMIT);
        } else if lit && (info.has_tag("minecraft:candles") || info.has_tag("minecraft:candle_cakes")) {
            self.extinguish(pos, s);
            self.game_event_at(GameEvent::BlockChange, pos, Context::default());
        } else if lit && info.has_tag("minecraft:campfires") {
            // `CampfireBlock.douse` sends its event before the block changes.
            let owner = self.projectile_owner(i).map(|o| Source::Entity(self.entities[o].uid));
            self.game_event_at(GameEvent::BlockChange, pos, Context::source(owner));
            self.set_block(pos, self.p.data.with(s, "lit", "false"), crate::level::flag::ALL);
        }
    }

    /// `WindCharge.explode` and `BreezeWindCharge.explode`.
    pub(crate) fn wind_charge_explode(&mut self, i: usize, at: [f64; 3]) {
        let breeze = matches!(self.entities[i].kind, EntityKind::WindCharge { breeze: true, .. });
        let radius = if breeze { 3.0 } else { 1.2 };
        let calc = Some(crate::explosion::Calculator::WindCharge);
        self.explode(Some(i), None, calc, at, radius, false, crate::explosion::Interaction::Trigger);
    }

    pub(crate) fn projectile_on_fire(&self, i: usize) -> bool {
        self.on_fire(i)
    }

    /// `Projectile.mayBreak` and `ownerCanBreakBlock`. Without an owner the default game mode of
    /// the server decides, which is taken to be survival.
    pub(crate) fn projectile_may_break(&mut self, i: usize, pos: Pos) -> bool {
        let impact = matches!(
            self.entities[i].kind,
            EntityKind::Arrow { .. }
                | EntityKind::Firework { .. }
                | EntityKind::Thrown { what: Throwable::Snowball | Throwable::IceBall | Throwable::Egg, .. }
                | EntityKind::SmallFireball { .. }
                | EntityKind::LargeFireball { .. }
                | EntityKind::DragonFireball { .. }
                | EntityKind::WitherSkull { .. }
                | EntityKind::WindCharge { .. }
        );
        if !impact || self.game_rule("projectiles_can_break_blocks") == Some("false") {
            return false;
        }
        self.arrow_can_break(i, pos)
            || match self.projectile_owner(i) {
                None => true,
                Some(o) => match self.player_state(o) {
                    Some(p) => p.game_mode() != "adventure",
                    None => self.rule_on("mob_griefing", true),
                },
            }
    }

    pub(crate) fn arrow_can_break(&mut self, i: usize, pos: Pos) -> bool {
        let EntityKind::Arrow { stack, .. } = &self.entities[i].kind else { return false };
        let stack = stack.clone();
        self.adventure_allows(&stack, "minecraft:can_break", pos)
    }

    pub(crate) fn is_arrow(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { .. })
    }

    pub(crate) fn is_trident(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Arrow { trident: Some(_), .. })
    }

    /// `None` for an entity that is pushed as any other is, an ender pearl among them. Otherwise,
    /// whether it was pushed; there is no limit on the speed.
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

    /// `getEntitiesOfClass(AbstractArrow.class, area)` is not empty.
    pub(crate) fn arrows_in(&self, area: &Aabb) -> bool {
        self.entities
            .iter()
            .any(|e| e.alive && matches!(e.kind, EntityKind::Arrow { .. }) && intersects(&e.aabb(), area))
    }
}

#[cfg(test)]
mod tests {
    use super::approximate_nearest;
    use rdk_core::Dir;

    #[test]
    fn nowhere_is_nearest_to_down() {
        assert_eq!(approximate_nearest([0.0; 3]), Dir::Down);
        assert_eq!(approximate_nearest([0.0, 0.1, 0.2]), Dir::South);
        assert_eq!(approximate_nearest([0.2, 0.2, 0.0]), Dir::Up);
    }
}

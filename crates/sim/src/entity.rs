//! Entities and how they move, shared by every kind the simulator copies: `Entity.move` with
//! `Shapes.collide`, bouncing, block speed and friction, fluid currents, the supporting block, and
//! the section order `getEntitiesOfClass` returns them in.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::causes::{Ctx, Via, What};
use crate::meter::Work;
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};

pub(crate) type Aabb = [f64; 6];
pub(crate) const EPS: f64 = 1.0e-7;

/// What an entity is.
#[derive(Clone, Debug)]
pub enum EntityKind {
    /// `FallingBlockEntity`: the block, `time`, `cancelDrop`, and the damage per block fallen
    /// and its cap when it `hurtEntities`.
    FallingBlock { state: StateId, time: i32, cancel_drop: bool, hurts: Option<(f32, i32)> },
    /// `ItemEntity`.
    Item { stack: Stack, age: i32, pickup_delay: i32 },
    /// `AbstractMinecart` and its subclasses.
    Minecart(Box<crate::minecart::Cart>),
    /// `AbstractArrow`: an `Arrow`, plain or tipped, with `spectral` a `SpectralArrow`, or with
    /// `trident` a `ThrownTrident`; its pickup item, `inGround`, `inGroundTime`, `life`,
    /// `shakeTime`, `pickup` and `lastState`.
    Arrow {
        spectral: bool,
        trident: Option<crate::shot::Trident>,
        stack: Stack,
        in_ground: bool,
        in_ground_time: i32,
        life: i32,
        shake: i32,
        pickup: crate::projectile::Pickup,
        last_state: Option<StateId>,
        /// The rest of what an arrow keeps (`baseDamage`, crit, piercing, the weapon).
        extra: Box<crate::projectile::ArrowState>,
    },
    /// A `ThrowableItemProjectile` and its item.
    Thrown { what: crate::projectile::Throwable, stack: Stack },
    /// `SmallFireball`, with its item and `accelerationPower`.
    SmallFireball { stack: Stack, acceleration: f64 },
    /// `WindCharge`, or with `breeze` a `BreezeWindCharge`, with `accelerationPower` and
    /// `noDeflectTicks` (which a breeze's never has).
    WindCharge { acceleration: f64, no_deflect: i32, breeze: bool },
    /// `LargeFireball`, a ghast's, with `accelerationPower` and `explosionPower`.
    LargeFireball { acceleration: f64, power: i32 },
    /// `DragonFireball`, with `accelerationPower`.
    DragonFireball { acceleration: f64 },
    /// `WitherSkull`, with `accelerationPower` and whether it is the dangerous (blue) kind.
    WitherSkull { acceleration: f64, dangerous: bool },
    /// `ShulkerBullet`.
    ShulkerBullet(Box<crate::shot::Bullet>),
    /// `LlamaSpit`.
    LlamaSpit,
    /// `EyeOfEnder`: its item, the place it flies to, `life` and `surviveAfterDeath`.
    EyeOfEnder { stack: Stack, target: Option<[f64; 3]>, life: i32, survive: bool },
    /// `FishingHook`, a fishing bobber.
    FishingBobber(crate::fishing::Hook),
    /// `FireworkRocketEntity`: its item, `life`, `lifetime`, whether it was shot at an angle and
    /// the entity it is stuck to.
    Firework { stack: Stack, life: i32, lifetime: i32, at_angle: bool, attached: Option<u64> },
    /// `PrimedTnt`: the fuse, `explosionPower`, and whether its owner (the indirect source of its
    /// explosion) is a player.
    PrimedTnt { fuse: i32, power: f32, by_player: bool },
    /// `AbstractBoat` and its subclasses, rafts and chest boats among them.
    Boat(Box<crate::boat::Boat>),
    /// A `BlockAttachedEntity`: an item frame, painting, leash knot or cushion.
    Attached(Box<crate::attached::Attached>),
    /// `ExperienceOrb`: its `value`, how many orbs it stands for (`count`) and its `age`; its
    /// `health` is the entity's.
    ExperienceOrb {
        value: i32,
        count: i32,
        age: i32,
        /// `followingPlayer`, by entity id.
        following: Option<u64>,
    },
    /// `AreaEffectCloud`.
    AreaEffectCloud(Box<crate::still::Cloud>),
    /// `LightningBolt`: `life`, `seed`, `flashes`, `visualOnly`, `blocksSetOnFire` and
    /// `hitEntities`.
    LightningBolt { life: i32, seed: i64, flashes: i32, visual_only: bool, fires: i32, struck: Vec<u64> },
    /// `EndCrystal`: `time`, whether it `showsBottom`, where its beam points, and whether it is
    /// permanently invulnerable.
    EndCrystal { time: i32, show_bottom: bool, beam_target: Option<Pos>, invulnerable: bool },
    /// `EvokerFangs`: `warmupDelayTicks`, `lifeTicks`, `sentSpikeEvent` and the owner's id.
    EvokerFangs { warmup: i32, life: i32, sent_spike: bool, owner: Option<u64> },
    /// `OminousItemSpawner`: its item and `spawnItemAfterTicks`.
    OminousItemSpawner { stack: Option<Stack>, spawn_after: i64 },
    /// `Marker`.
    Marker,
    /// `Interaction`: its `width`, `height` and `response`, and the last player to hit it
    /// (`attack`) and to use it (`interaction`), with the game time.
    Interaction { width: f32, height: f32, response: bool, attack: Option<(u64, i64)>, interaction: Option<(u64, i64)> },
    /// `Display.BlockDisplay`, `Display.ItemDisplay` or `Display.TextDisplay`.
    Display(crate::still::Shown),
    /// `LivingEntity` and its subclasses: see the `living` module.
    Living(Box<crate::living::Living>),
}

/// An entity the simulator moves.
#[derive(Clone, Debug)]
pub struct Entity {
    pub uid: u64,
    /// `Entity.getId`, when `uid` is the one its UUID was already known by.
    pub(crate) number: Option<u64>,
    pub kind: EntityKind,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub on_ground: bool,
    pub alive: bool,
    /// `tickCount`.
    pub ticks: u32,
    pub(crate) cause: Ctx,
    /// `Entity.random`, its own generator.
    pub(crate) random: crate::random::LegacyRandom,
    pub(crate) no_physics: bool,
    /// `stuckSpeedMultiplier`, set by cobwebs and powder snow for the next move.
    pub(crate) stuck: [f64; 3],
    /// `remainingFireTicks`, and an item's `health`.
    pub(crate) fire: i32,
    pub(crate) health: i32,
    /// `fallDistance`.
    pub fall_distance: f64,
    /// `pistonDeltas` and the game time they were for.
    piston_deltas: [f64; 3],
    piston_time: u64,
    pub(crate) vertical_collision: bool,
    pub(crate) horizontal_collision: bool,
    pub(crate) support: Option<Pos>,
    pub(crate) on_ground_no_blocks: bool,
    pub(crate) first_tick: bool,
    /// `wasTouchingWater`: whether the last fluid update found it in water.
    pub(crate) was_touching_water: bool,
    /// Whether the last fluid update found its eyes in water (`isEyeInFluid(FluidTags.WATER)`).
    pub(crate) eye_in_water: bool,
    /// The same for lava (`isEyeInFluid(FluidTags.LAVA)`).
    pub(crate) eye_in_lava: bool,
    /// How deep the entity stands in water and in lava, from the last fluid update.
    pub(crate) in_water: f64,
    pub(crate) in_lava: f64,
    /// Where it was when its tick began (`Entity.oldPosition`).
    pub(crate) old_pos: [f64; 3],
    /// `lastKnownSpeed` and `lastKnownPosition` (`computeSpeed`): how far it went over the last
    /// tick.
    pub(crate) last_known_speed: [f64; 3],
    pub(crate) last_known_pos: Option<[f64; 3]>,
    /// `movementThisTick` and `finalMovementsThisTick`.
    pub(crate) moves: Vec<crate::inside::Movement>,
    pub(crate) last_moves: Vec<crate::inside::Movement>,
    /// `portalCooldown` and `portalProcess`.
    pub(crate) portal_cooldown: i32,
    pub(crate) portal: Option<crate::portal::Process>,
    /// The dimension it went to, once it has left this level for another (`CHANGED_DIMENSION`).
    pub(crate) moved_to: Option<crate::Dimension>,
    /// Whether it only stands for the entity itself, which is in the level `moved_to`: see
    /// [`Sim::stand_in`].
    pub(crate) stand_in: bool,
    /// `yRot` and `xRot` as they were set, but for what a living entity, a boat and a minecart keep
    /// themselves. Projectiles in flight turn with their movement.
    pub(crate) rot: [f32; 2],
    /// `ItemEntity.target`: the only player who may pick the item up, if any.
    pub(crate) target: Option<u64>,
    /// `PrimedTnt.usedPortal` selects the explosion's damage calculator.
    pub(crate) used_portal: bool,
    /// `vehicle` and `passengers`, by entity id, the passengers in order.
    pub(crate) vehicle: Option<u64>,
    pub(crate) passengers: Vec<u64>,
    /// `moveDist` and `nextStep`, for step sounds and vibrations.
    pub(crate) move_dist: f32,
    pub(crate) next_step: f32,
    /// `crystalSoundIntensity` and `lastCrystalSoundPlayTick`.
    pub(crate) crystal_intensity: f32,
    pub(crate) last_crystal_tick: i32,
    /// `LeashData.angularMomentum` of a mob or boat on a leash.
    pub(crate) leash_momentum: f64,
    /// `LeashData.delayedLeashInfo`: a saved leash whose holder is not found yet.
    pub(crate) saved_leash: Option<crate::leash::SavedLeash>,
    /// `boardingCooldown` and `invulnerableTime`.
    pub(crate) boarding_cooldown: i32,
    pub(crate) invulnerable_time: i32,
    /// `permanentlyInvulnerable`, `isNoGravity` and `isSilent` of what is not living. An attached
    /// entity and an end crystal keep the first themselves.
    pub(crate) invulnerable: bool,
    pub(crate) no_gravity: bool,
    pub(crate) silent: bool,
    /// `Projectile.owner` or an item's thrower, resolved while the owner is in the level.
    pub(crate) owner: Option<u64>,
    /// `Projectile.leftOwner`, `leftOwnerChecked` and `lastDeflectedBy`.
    pub(crate) left_owner: bool,
    /// `Projectile.hasBeenShot`.
    pub(crate) has_been_shot: bool,
    pub(crate) left_owner_checked: bool,
    pub(crate) last_deflected_by: Option<u64>,
    /// `tags`, the scoreboard tags, in the order they were added.
    pub tags: Vec<String>,
    /// Saved keys the simulator does not act on, kept to be saved again. See the `load` module.
    pub(crate) rest: crate::load::Map,
    /// The entity section it is in and when it arrived there, for query order.
    pub(crate) section: (i32, i32, i32),
    pub(crate) arrived: u64,
}

/// `Entity.isIgnoringBlockTriggers`: markers, interactions, displays and ominous item spawners
/// press no plate and trip no wire.
pub(crate) fn ignores_block_triggers(e: &Entity) -> bool {
    matches!(
        e.kind,
        EntityKind::Marker | EntityKind::Interaction { .. } | EntityKind::Display(_) | EntityKind::OminousItemSpawner { .. }
    ) || crate::living::ignores_block_triggers(e)
}

/// `getPistonPushReaction() == PushReaction.IGNORE_ENTITY`: pistons pass these by.
pub(crate) fn ignores_pistons(e: &Entity) -> bool {
    ignores_block_triggers(e) && !matches!(e.kind, EntityKind::OminousItemSpawner { .. })
        || matches!(e.kind, EntityKind::AreaEffectCloud(_))
        || crate::living::piston_ignores(e)
}

/// `Entity.canBeCollidedWith(other)`: a boat stands solid, and some mobs do.
pub(crate) fn can_be_collided_with(e: &Entity, other: Option<&Entity>) -> bool {
    match &e.kind {
        EntityKind::Boat(_) => true,
        // Every mob that is solid is so only while alive.
        EntityKind::Living(l) => {
            e.alive && l.health > 0.0 && l.mob.as_ref().is_some_and(|m| m.kind.solid(m, !e.passengers.is_empty(), other))
        }
        _ => false,
    }
}

/// `Entity.isPushable` of the vehicles; living entities ask `Sim::pushable`.
pub(crate) fn is_pushable(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Boat(_) | EntityKind::Minecart(_))
}


pub(crate) fn cell(v: f64) -> i32 {
    v.floor() as i32
}

pub(crate) fn intersects(a: &Aabb, b: &Aabb) -> bool {
    a[0] < b[3] && a[3] > b[0] && a[1] < b[4] && a[4] > b[1] && a[2] < b[5] && a[5] > b[2]
}

pub(crate) fn section_of(p: [f64; 3]) -> (i32, i32, i32) {
    (cell(p[0]) >> 4, cell(p[1]) >> 4, cell(p[2]) >> 4)
}

/// `SectionPos.asLong`, which orders the section set.
fn section_key(s: (i32, i32, i32)) -> i64 {
    (((s.0 as i64) & 0x3f_ffff) << 42) | ((s.1 as i64) & 0xf_ffff) | (((s.2 as i64) & 0x3f_ffff) << 20)
}

impl Entity {
    /// Not `Entity.isRemoved`, in this level or, for a stand-in, in its own.
    pub(crate) fn is_there(&self) -> bool {
        self.alive || self.stand_in
    }

    /// Whether its tick is over: it is removed, and not for having gone to another level. What is
    /// left behind of a vehicle that went (`Entity.removeAfterChangingDimensions`) still moves and
    /// pushes what it touches to the end of that tick.
    pub(crate) fn is_gone(&self) -> bool {
        !self.alive && self.moved_to.is_none()
    }

    /// Its chunk and, for its place among the chunk's saved entities, its section's key and when
    /// it arrived there.
    pub(crate) fn stored_at(&self) -> ((i32, i32), i64, u64) {
        ((self.section.0, self.section.2), section_key(self.section), self.arrived)
    }

    /// `stuckSpeedMultiplier`: what a cobweb or powder snow holds its next move to.
    pub fn stuck_speed_multiplier(&self) -> [f64; 3] {
        self.stuck
    }

    /// Width and height, as the entity type's dimensions give them, in the game's floats.
    pub fn size(&self) -> (f32, f32) {
        match self.kind {
            EntityKind::FallingBlock { .. } => (0.98, 0.98),
            EntityKind::Item { .. } => (0.25, 0.25),
            EntityKind::Minecart(_) => (0.98, 0.7),
            EntityKind::Arrow { .. } => (0.5, 0.5),
            EntityKind::Thrown { .. } | EntityKind::Firework { .. } => (0.25, 0.25),
            EntityKind::SmallFireball { .. } | EntityKind::WindCharge { .. } => (0.3125, 0.3125),
            EntityKind::PrimedTnt { .. } => (0.98, 0.98),
            EntityKind::Boat(_) => (crate::boat::WIDTH, crate::boat::HEIGHT),
            EntityKind::LargeFireball { .. } | EntityKind::DragonFireball { .. } => (1.0, 1.0),
            EntityKind::WitherSkull { .. } | EntityKind::ShulkerBullet(_) => (0.3125, 0.3125),
            EntityKind::LlamaSpit | EntityKind::EyeOfEnder { .. } | EntityKind::FishingBobber(_) => (0.25, 0.25),
            EntityKind::Attached(ref a) => match a.kind {
                crate::attached::AttachedKind::LeashKnot => (0.375, 0.5),
                crate::attached::AttachedKind::Cushion { .. } => (1.0, 0.25),
                _ => (0.5, 0.5),
            },
            EntityKind::ExperienceOrb { .. } => (0.5, 0.5),
            // `AreaEffectCloud.getDimensions`: as wide as the cloud.
            EntityKind::AreaEffectCloud(ref c) => (c.radius * 2.0f32, 0.5),
            EntityKind::EndCrystal { .. } => (2.0, 2.0),
            EntityKind::EvokerFangs { .. } => (0.5, 0.8),
            EntityKind::OminousItemSpawner { .. } => (0.25, 0.25),
            EntityKind::Interaction { width, height, .. } => (width, height),
            EntityKind::LightningBolt { .. } | EntityKind::Marker | EntityKind::Display(_) => (0.0, 0.0),
            EntityKind::Living(ref l) => l.size(),
        }
    }

    /// `getEyeHeight`: the entity type's eye height, or 0.85 of its height by default.
    pub(crate) fn eye_height(&self) -> f32 {
        match self.kind {
            EntityKind::FallingBlock { .. } => 0.98f32 * 0.85f32,
            EntityKind::Item { .. } => 0.2125,
            EntityKind::PrimedTnt { .. } => 0.15,
            EntityKind::Arrow { .. } => 0.13,
            EntityKind::WindCharge { .. } => 0.0,
            EntityKind::Boat(_) => crate::boat::HEIGHT,
            EntityKind::Attached(ref a) => match a.kind {
                crate::attached::AttachedKind::ItemFrame { .. } => 0.0,
                crate::attached::AttachedKind::LeashKnot => 0.0625,
                _ => self.size().1 * 0.85f32,
            },
            EntityKind::Living(ref l) => l.eye_height(),
            EntityKind::Minecart(_)
            | EntityKind::Thrown { .. }
            | EntityKind::Firework { .. }
            | EntityKind::SmallFireball { .. }
            | EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::ShulkerBullet(_)
            | EntityKind::LlamaSpit
            | EntityKind::EyeOfEnder { .. }
            | EntityKind::FishingBobber(_) => self.size().1 * 0.85f32,
            | EntityKind::ExperienceOrb { .. }
            | EntityKind::AreaEffectCloud(_)
            | EntityKind::LightningBolt { .. }
            | EntityKind::EndCrystal { .. }
            | EntityKind::EvokerFangs { .. }
            | EntityKind::OminousItemSpawner { .. }
            | EntityKind::Marker
            | EntityKind::Interaction { .. }
            | EntityKind::Display(_) => self.size().1 * 0.85f32,
        }
    }

    /// The bounding box: where the entity is, by its size, or the box an attached entity's
    /// `recalculateBoundingBox` set.
    /// `Entity.blocksBuilding`: living entities, boats, minecarts, primed TNT, falling blocks
    /// and end crystals.
    pub(crate) fn blocks_building(&self) -> bool {
        matches!(
            self.kind,
            EntityKind::Living(_)
                | EntityKind::Boat(_)
                | EntityKind::Minecart(_)
                | EntityKind::PrimedTnt { .. }
                | EntityKind::FallingBlock { .. }
                | EntityKind::EndCrystal { .. }
        )
    }

    pub fn aabb(&self) -> Aabb {
        if let EntityKind::Attached(a) = &self.kind {
            return a.bb;
        }
        self.box_at(self.pos)
    }

    /// `EntityDimensions.makeBoundingBox`: half the width is taken in floats.
    pub(crate) fn box_at(&self, at: [f64; 3]) -> Aabb {
        if let EntityKind::Living(l) = &self.kind
            && let Some(m) = &l.mob
            && let Some(b) = m.kind.make_box(m, l.scale, at)
        {
            return b;
        }
        let (w, h) = self.size();
        let [x, y, z] = at;
        let r = (w / 2.0) as f64;
        if let EntityKind::WindCharge { .. } = self.kind {
            // `AbstractWindCharge.makeBoundingBox`: 0.15 lower.
            let y = y - 0.15f32 as f64;
            return [x - r, y, z - r, x + r, y + h as f64, z + r];
        }
        let h = h as f64;
        [x - r, y, z - r, x + r, y + h, z + r]
    }

    /// `blockPosition`.
    pub fn block_pos(&self) -> Pos {
        Pos::new(cell(self.pos[0]), cell(self.pos[1]), cell(self.pos[2]))
    }

    /// `getGravity`.
    pub(crate) fn gravity(&self) -> f64 {
        use crate::projectile::Throwable;
        if self.no_gravity {
            return 0.0;
        }
        match self.kind {
            EntityKind::Minecart(_) if self.in_water > 0.0 => 0.005,
            EntityKind::FallingBlock { .. }
            | EntityKind::Item { .. }
            | EntityKind::Minecart(_)
            | EntityKind::PrimedTnt { .. }
            | EntityKind::Boat(_) => {
                0.04
            }
            EntityKind::Arrow { .. } => 0.05,
            EntityKind::Thrown { what: Throwable::SplashPotion | Throwable::LingeringPotion, .. } => 0.05,
            EntityKind::Thrown { what: Throwable::ExperienceBottle, .. } => 0.07,
            EntityKind::Thrown { .. } => 0.03,
            EntityKind::ExperienceOrb { .. } => 0.03,
            EntityKind::SmallFireball { .. }
            | EntityKind::WindCharge { .. }
            | EntityKind::Firework { .. }
            | EntityKind::Attached(_)
            | EntityKind::AreaEffectCloud(_)
            | EntityKind::LightningBolt { .. }
            | EntityKind::EndCrystal { .. }
            | EntityKind::EvokerFangs { .. }
            | EntityKind::OminousItemSpawner { .. }
            | EntityKind::Marker
            | EntityKind::Interaction { .. }
            | EntityKind::Display(_) => 0.0,
            EntityKind::LargeFireball { .. }
            | EntityKind::DragonFireball { .. }
            | EntityKind::WitherSkull { .. }
            | EntityKind::EyeOfEnder { .. } => 0.0,
            EntityKind::ShulkerBullet(_) => 0.04,
            EntityKind::LlamaSpit => 0.06,
            // `FishingHook.getDefaultGravity` returns the float 0.03.
            EntityKind::FishingBobber(_) => 0.03f32 as f64,
            // `LivingEntity.getDefaultGravity`: the `gravity` attribute.
            EntityKind::Living(ref l) => {
                if l.no_gravity {
                    0.0
                } else {
                    l.attributes.value("minecraft:gravity")
                }
            }
        }
    }
}

/// What `EntityCollisionContext` knows of the entity that some blocks' collision shapes read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CollCtx {
    /// `entityBottom`: the entity's y when the context was made.
    pub(crate) bottom: f64,
    pub(crate) falling_block: bool,
    pub(crate) fall_distance: f64,
    /// The entity itself, whose own box it never collides with; `None` for no entity.
    pub(crate) who: Option<usize>,
    /// `PowderSnowBlock.canEntityWalkOnPowderSnow` for the entity.
    pub(crate) walks_on_snow: bool,
    /// A living entity that stands on lava (`canStandOnFluid`) with a liquid collision shape
    /// half a block high (`getLiquidCollisionShape`): a strider.
    pub(crate) stands_on_lava: bool,
    /// `MinecartCollisionContext`: the blocks under and ahead of the rail a minecart is on, which
    /// it passes through when it moves.
    pub(crate) ignored: [Option<Pos>; 2],
}

impl CollCtx {
    /// `CollisionContext.empty()`, which is above everything (`isAbove` gives its default, true
    /// where scaffolding asks).
    pub(crate) const EMPTY: CollCtx = CollCtx {
        bottom: f64::INFINITY,
        falling_block: false,
        fall_distance: 0.0,
        who: None,
        walks_on_snow: false,
        stands_on_lava: false,
        ignored: [None; 2],
    };
}

/// `ClipContext.Block`: the shape a ray meets in each block.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ClipBlock {
    Collider,
    FallDamageResetting,
    /// `VISUAL`: `getVisualShape`.
    Visual,
}

/// `ClipContext.Fluid`: the fluids a ray meets.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ClipFluid {
    SourceOnly,
    Water,
    /// `ClipContext.Fluid.NONE`.
    None,
}

/// `VoxelShape.clip` for a shape of `boxes` in block `p`: whether the segment meets it.
pub(crate) fn shape_clip(boxes: &[Aabb], p: Pos, from: [f64; 3], to: [f64; 3]) -> bool {
    if boxes.is_empty() {
        return false;
    }
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    if len_sqr(d) < 1.0e-7 {
        return false;
    }
    let o = [p.x as f64, p.y as f64, p.z as f64];
    let test = [0, 1, 2].map(|k| from[k] + d[k] * 0.001 - o[k]);
    if boxes.iter().any(|b| (0..3).all(|k| b[k] <= test[k] && test[k] < b[k + 3])) {
        return true;
    }
    boxes.iter().any(|b| {
        let w = [b[0] + o[0], b[1] + o[1], b[2] + o[2], b[3] + o[0], b[4] + o[1], b[5] + o[2]];
        crate::inside::clip(&w, from, to).is_some()
    })
}

/// `BlockGetter.traverseBlocks`: the first cell, walking the cells from `from` to `to`, that
/// `hit` accepts; `None` is a miss.
pub(crate) fn traverse_blocks(from: [f64; 3], to: [f64; 3], mut hit: impl FnMut(Pos) -> bool) -> Option<Pos> {
    if from == to {
        return None;
    }
    let lerp = |d: f64, a: f64, b: f64| a + d * (b - a);
    let t = [0, 1, 2].map(|k| lerp(-1.0e-7, to[k], from[k]));
    let f = [0, 1, 2].map(|k| lerp(-1.0e-7, from[k], to[k]));
    let mut cur = f.map(|v| v.floor() as i32);
    let at = |c: [i32; 3]| Pos::new(c[0], c[1], c[2]);
    if hit(at(cur)) {
        return Some(at(cur));
    }
    let d = [0, 1, 2].map(|k| t[k] - f[k]);
    let sign = d.map(|v| if v == 0.0 { 0 } else if v > 0.0 { 1 } else { -1 });
    let step = [0, 1, 2].map(|k| if sign[k] == 0 { f64::MAX } else { sign[k] as f64 / d[k] });
    let frac = |v: f64| v - v.floor();
    let mut tt = [0, 1, 2].map(|k| step[k] * if sign[k] > 0 { 1.0 - frac(f[k]) } else { frac(f[k]) });
    while tt[0] <= 1.0 || tt[1] <= 1.0 || tt[2] <= 1.0 {
        let k = if tt[0] < tt[1] {
            if tt[0] < tt[2] { 0 } else { 2 }
        } else if tt[1] < tt[2] {
            1
        } else {
            2
        };
        cur[k] += sign[k];
        tt[k] += step[k];
        if hit(at(cur)) {
            return Some(at(cur));
        }
    }
    None
}

pub(crate) fn len_sqr(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// `Vec3.normalize`.
pub(crate) fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = len_sqr(v).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

impl Sim {
    /// Adds an entity at the end of the tick list, as `addFreshEntity` does.
    pub(crate) fn add_entity(&mut self, kind: EntityKind, pos: [f64; 3], vel: [f64; 3]) -> usize {
        let uid = self.new_entity_id();
        self.add_entity_as(uid, kind, pos, vel)
    }

    /// `Entity.getId` of entity `i`, which times what it does.
    pub(crate) fn entity_number(&self, i: usize) -> i32 {
        let e = &self.entities[i];
        e.number.unwrap_or(e.uid) as i32
    }

    /// The next `Entity.ENTITY_COUNTER` id, which an entity takes when it is made.
    pub(crate) fn new_entity_id(&mut self) -> u64 {
        let uid = self.next_entity;
        self.next_entity += 1;
        uid
    }

    /// Makes the next entity take `id`, as `Entity.ENTITY_COUNTER` would, unless that is given out
    /// already. Items at rest and mobs' goals act on ticks that depend on it.
    pub fn next_entity_id(&mut self, id: u64) {
        self.next_entity = self.next_entity.max(id);
    }

    /// The ids that the next entities to come out in another level take, in turn, each as
    /// [`Sim::next_entity_id`] has it: whatever else the server makes draws from the same counter.
    pub fn crossing_ids(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.crossing_ids = ids.into_iter().collect();
    }

    /// `addFreshEntity` for an entity made earlier, holding the id it took then.
    pub(crate) fn add_entity_as(&mut self, uid: u64, kind: EntityKind, pos: [f64; 3], vel: [f64; 3]) -> usize {
        let random = self.new_entity_random();
        self.add_made_entity(uid, random, kind, pos, vel)
    }

    /// `Entity.random` for an entity being made: seeded uniquely in the game, then
    /// `Mth.createInsecureUUID` draws twice.
    pub(crate) fn new_entity_random(&mut self) -> crate::random::LegacyRandom {
        let mut random = crate::random::LegacyRandom::new(self.entity_seeds.next_long());
        random.next_long();
        random.next_long();
        random
    }

    /// `addFreshEntity` for an entity made earlier with its id and generator.
    pub(crate) fn add_made_entity(
        &mut self,
        uid: u64,
        random: crate::random::LegacyRandom,
        kind: EntityKind,
        pos: [f64; 3],
        vel: [f64; 3],
    ) -> usize {
        let section = section_of(pos);
        let arrived = self.next_arrival();
        let cause = self.cause();
        self.entities.push(Entity {
            uid,
            number: None,
            kind,
            pos,
            vel,
            on_ground: false,
            alive: true,
            ticks: 0,
            cause,
            random,
            no_physics: false,
            stuck: [0.0; 3],
            fire: 0,
            health: 5,
            fall_distance: 0.0,
            piston_deltas: [0.0; 3],
            piston_time: 0,
            vertical_collision: false,
            horizontal_collision: false,
            support: None,
            on_ground_no_blocks: false,
            first_tick: true,
            was_touching_water: false,
            eye_in_water: false,
            eye_in_lava: false,
            in_water: 0.0,
            move_dist: 0.0,
            leash_momentum: 0.0,
            saved_leash: None,
            next_step: 1.0,
            crystal_intensity: 0.0,
            last_crystal_tick: 0,
            in_lava: 0.0,
            old_pos: pos,
            last_known_speed: [0.0; 3],
            last_known_pos: None,
            moves: Vec::new(),
            last_moves: Vec::new(),
            portal_cooldown: 0,
            portal: None,
            used_portal: false,
            moved_to: None,
            stand_in: false,
            rot: [0.0; 2],
            target: None,
            vehicle: None,
            passengers: Vec::new(),
            boarding_cooldown: 0,
            invulnerable_time: 0,
            invulnerable: false,
            no_gravity: false,
            silent: false,
            owner: None,
            left_owner: false,
            has_been_shot: false,
            left_owner_checked: false,
            last_deflected_by: None,
            tags: Vec::new(),
            rest: Default::default(),
            section,
            arrived,
        });
        self.entities.len() - 1
    }

    /// `addDuringTeleport` for an entity taken from another level; returns its index.
    pub(crate) fn add_moved_entity(&mut self, mut e: Entity) -> usize {
        e.section = section_of(e.pos);
        e.arrived = self.next_arrival();
        self.entities.push(e);
        self.entities.len() - 1
    }

    fn next_arrival(&mut self) -> u64 {
        self.arrivals += 1;
        self.arrivals
    }

    /// `Entity.setPos`: moving into another section puts it last there.
    pub(crate) fn set_entity_pos(&mut self, i: usize, pos: [f64; 3]) {
        let pos = if self.is_mob(i) {
            let kind = self.mob_kind(i);
            kind.set_pos(self, i, pos)
        } else {
            pos
        };
        self.entities[i].pos = pos;
        let s = section_of(pos);
        self.entities.moved(i, s);
        if s != self.entities[i].section {
            self.entities[i].section = s;
            self.entities[i].arrived = self.next_arrival();
        }
    }

    /// `Level.getEntities` over a box: the entities whose box meets it, in the game's order.
    /// `EntitySectionStorage.forEachAccessibleNonEmptySection` looks in the sections up to 2
    /// blocks across and 4 below it, so a large entity that stands further off is not found.
    pub(crate) fn entities_in(&self, area: &Aabb, keep: impl Fn(&Entity) -> bool) -> Vec<usize> {
        self.entities_of(area, |_| true, keep)
    }

    /// `getEntitiesOfClass(ItemEntity.class, ...)`, which passes only the items of a section.
    pub(crate) fn items_in(&self, area: &Aabb) -> Vec<usize> {
        self.entities_of(area, |e| matches!(e.kind, EntityKind::Item { .. }), |_| true)
    }

    fn entities_of(
        &self,
        area: &Aabb,
        class: impl Fn(&Entity) -> bool,
        keep: impl Fn(&Entity) -> bool,
    ) -> Vec<usize> {
        let low = section_of([area[0] - 2.0, area[1] - 4.0, area[2] - 2.0]);
        let high = section_of([area[3] + 2.0, area[4], area[5] + 2.0]);
        let within = |&i: &usize| {
            let e = &self.entities[i];
            e.alive && class(e) && intersects(&e.aabb(), area) && keep(e)
        };
        if self.meter.is_some() {
            let looked = |&i: &usize| self.entities[i].alive && class(&self.entities[i]);
            let passed = self.entities.in_sections(low, high).filter(looked).count();
            self.count_doing(Work::EntityLook, passed as u64);
        }
        let mut out: Vec<usize> = self.entities.in_sections(low, high).filter(within).collect();
        out.sort_by_key(|&i| {
            let e = &self.entities[i];
            (e.section.0, section_key((0, e.section.1, e.section.2)) as u64, e.arrived)
        });
        out
    }

    /// `CollisionContext.of(entity)` for entity `i`, as it stands now.
    pub(crate) fn coll_ctx(&self, i: usize) -> CollCtx {
        let e = &self.entities[i];
        CollCtx {
            bottom: e.pos[1],
            falling_block: matches!(e.kind, EntityKind::FallingBlock { .. }),
            fall_distance: e.fall_distance,
            who: Some(i),
            walks_on_snow: self.walks_on_powder_snow(i),
            stands_on_lava: self.stands_on_lava(i),
            ignored: self.minecart_ignores(i),
        }
    }

    /// `BlockState.getCollisionShape(level, pos, context)` for an entity's context, relative to
    /// the block: the game data holds each shape for the empty context, so only the blocks whose
    /// shape depends on the entity are worked out here.
    pub(crate) fn collision_boxes(&self, s: StateId, p: Pos, ctx: &CollCtx) -> Vec<Aabb> {
        let kind = self.p.kind(s);
        if kind == Kind::MovingPiston {
            return self.bes.moving(p).map_or(Vec::new(), |m| self.moving_boxes(m));
        }
        let above = |max_y: f64| ctx.bottom > p.y as f64 + max_y - 1.0e-5f32 as f64;
        if kind == Kind::Scaffolding {
            // `ScaffoldingBlock.getCollisionShape`: an entity is never descending nor placing.
            if above(1.0) {
                return self.p.data.boxes(s).to_vec();
            }
            let low = self.p.index(s, P::Distance) != 0 && self.p.flag(s, P::Bottom) && above(0.0);
            return if low { vec![[0.0, 0.0, 0.0, 1.0, 0.125, 1.0]] } else { Vec::new() };
        }
        if self.p.info(s).is_a("PowderSnowBlock") {
            // `PowderSnowBlock.getCollisionShape`: solid for a falling block, and for an entity in
            // leather boots (or of a type that walks on it) standing above it, which is never
            // descending here.
            if ctx.fall_distance > 2.5 {
                return vec![[0.0, 0.0, 0.0, 1.0, 0.9f32 as f64, 1.0]];
            }
            let solid = ctx.falling_block || ctx.walks_on_snow && above(1.0);
            return if solid { vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] } else { Vec::new() };
        }
        if ctx.stands_on_lava && self.p.info(s).is_a("LiquidBlock") {
            // `LiquidBlock.getCollisionShape`: a lava source bears a strider standing above its
            // liquid collision shape, unless lava is above it too.
            let stands = self.p.data.get(s, "level") == Some("0")
                && self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Lava)
                && above(0.5)
                && self.fluid_at(p.above()).is_none_or(|a| a.kind != crate::fluids::FluidKind::Lava);
            return if stands { vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]] } else { Vec::new() };
        }
        if let Some(b) = self.open_shulker_shape(p) {
            return vec![b];
        }
        self.offset_boxes(s, p, self.p.data.boxes(s).to_vec())
    }

    /// The collision boxes of the blocks a moving box may touch, in world coordinates, with the
    /// block each belongs to.
    pub(crate) fn colliders_at(&self, area: &Aabb, ctx: &CollCtx) -> Vec<(Pos, Aabb)> {
        let mut out = Vec::new();
        self.touched_blocks(area, ctx, |p, _, boxes| {
            // A whole block meets `area` however little of it is in.
            let whole = boxes.len() == 1;
            let deep = |w: &Aabb| (0..3).all(|k| w[k + 3].min(area[k + 3]) - w[k].max(area[k]) > EPS);
            let at = [p.x as f64, p.y as f64, p.z as f64];
            let world = boxes.iter().map(|b| crate::living::moved_box(b, at));
            out.extend(world.filter(|w| whole || deep(w)).map(|w| (p, w)));
        });
        out
    }

    pub(crate) fn colliders(&self, area: &Aabb, ctx: &CollCtx) -> Vec<Aabb> {
        self.colliders_at(area, ctx).into_iter().map(|c| c.1).collect()
    }

    /// `Level.noCollision(entity, box)`: no block, no entity the entity collides with and no world
    /// border.
    pub(crate) fn no_collision(&self, b: &Aabb, ctx: &CollCtx) -> bool {
        self.colliders(b, ctx).is_empty()
            && self.entity_colliders(ctx.who, b).is_empty()
            && self.no_border_collision(ctx.who.map(|i| self.entities[i].pos), b)
    }

    /// `EntityGetter.getEntityCollisions`: the boxes of the entities `source` collides with that
    /// meet `area`, or with no source those that anything collides with.
    pub(crate) fn entity_colliders(&self, source: Option<usize>, area: &Aabb) -> Vec<Aabb> {
        let size = ((area[3] - area[0]) + (area[4] - area[1]) + (area[5] - area[2])) / 3.0;
        if size < 1.0e-7 {
            return Vec::new();
        }
        let e = 1.0e-7;
        let test = [area[0] - e, area[1] - e, area[2] - e, area[3] + e, area[4] + e, area[5] + e];
        let me = source.map(|i| &self.entities[i]);
        self.entities_in(&test, |o| match me {
            None => can_be_collided_with(o, None),
            Some(me) => !std::ptr::eq(me, o) && self.can_collide_with(me, o),
        })
        .into_iter()
        .map(|j| self.entities[j].aabb())
        .collect()
    }

    /// `Entity.isPushable`, for any entity: a living one while alive, not a spectator and not
    /// climbing, unless its type says otherwise; never an armor stand.
    pub(crate) fn pushable(&self, e: &Entity) -> bool {
        match &e.kind {
            EntityKind::Living(l) => {
                let climbs = l.mob.as_ref().and_then(|m| m.kind.on_climbable(m));
                // `Player.onClimbable`, and `LivingEntity`'s for a glider.
                let passes = l.player.as_ref().is_some_and(|p| {
                    let through = || self.p.info(self.get(e.block_pos())).has_tag("minecraft:can_glide_through");
                    p.flying && p.creative || p.gliding.is_some() && through()
                });
                let base = l.health > 0.0
                    && (l.player.is_some() || self.entities_tick_at(e.block_pos()))
                    && l.player.as_ref().is_none_or(|p| !p.spectator)
                    && !climbs.unwrap_or_else(|| !passes && self.climbable_at(e.block_pos()));
                l.armor_stand.is_none()
                    && e.alive
                    && l.mob.as_ref().map_or(base, |m| m.kind.pushable(m, !e.passengers.is_empty(), base))
            }
            _ => is_pushable(e),
        }
    }

    /// The vehicle at the bottom of what `e` rides.
    pub(crate) fn root_vehicle(&self, e: &Entity) -> u64 {
        let mut uid = e.uid;
        let mut up = e.vehicle;
        while let Some(v) = up {
            uid = v;
            up = self.entities.iter().find(|o| o.uid == v).and_then(|o| o.vehicle);
        }
        uid
    }

    /// `isPassengerOfSameVehicle`: whether both have the same root vehicle (themselves when
    /// riding nothing).
    pub(crate) fn same_vehicle_e(&self, a: &Entity, b: &Entity) -> bool {
        self.root_vehicle(a) == self.root_vehicle(b)
    }

    /// `Entity.canCollideWith`: vehicles also bump into what can be pushed, unless it rides
    /// with them (`canVehicleCollide`), and a wind charge passes through other wind charges.
    pub(crate) fn can_collide_with(&self, me: &Entity, other: &Entity) -> bool {
        match me.kind {
            EntityKind::Boat(_) | EntityKind::Minecart(_) => {
                (can_be_collided_with(other, Some(me)) || self.pushable(other)) && !self.same_vehicle_e(me, other)
            }
            EntityKind::WindCharge { .. } => {
                !matches!(other.kind, EntityKind::WindCharge { .. })
                    && can_be_collided_with(other, Some(me))
                    && !self.same_vehicle_e(me, other)
            }
            _ => can_be_collided_with(other, Some(me)) && !self.same_vehicle_e(me, other),
        }
    }

    /// `entity.push(this)`: entity `j`'s own `push(Entity)` for entity `i`.
    pub(crate) fn entity_pushed_by(&mut self, j: usize, i: usize) {
        self.count_entity(Work::EntityPush, i);
        match self.entities[j].kind {
            EntityKind::Minecart(_) => self.minecart_push(j, i),
            EntityKind::Boat(_) => {
                // `AbstractBoat.push`.
                let (mine, theirs) = (self.entities[j].aabb(), self.entities[i].aabb());
                let ok = if matches!(self.entities[i].kind, EntityKind::Boat(_)) {
                    theirs[1] < mine[4]
                } else {
                    theirs[1] <= mine[1]
                };
                if ok {
                    self.entity_push(j, i);
                }
            }
            // `Shulker.push(Entity)` does nothing.
            EntityKind::Living(ref l) if l.mob.as_ref().is_some_and(|m| !m.kind.accepts_push()) => {}
            _ => {
                self.entity_push(j, i);
                // A mob's own `push(Entity)` after `Entity.push` (cube mobs hurt iron golems).
                if self.is_mob(j) && self.entities[j].alive {
                    let kind = self.mob_kind(j);
                    kind.after_pushed_by(self, j, i);
                }
            }
        }
    }

    /// `Entity.push(Entity)`: entities `i` and `j` shove each other apart.
    pub(crate) fn entity_push(&mut self, i: usize, j: usize) {
        // `LivingEntity.push`: a sleeper is not pushed.
        if self.is_living(i) && self.is_sleeping(i) {
            return;
        }
        if self.same_vehicle_e(&self.entities[i], &self.entities[j]) {
            return;
        }
        if self.entities[i].no_physics || self.entities[j].no_physics {
            return;
        }
        let (a, b) = (self.entities[i].pos, self.entities[j].pos);
        let (mut xa, mut za) = (b[0] - a[0], b[2] - a[2]);
        let mut dd = xa.abs().max(za.abs());
        if dd < 0.01f32 as f64 {
            return;
        }
        dd = dd.sqrt();
        xa /= dd;
        za /= dd;
        let pow = (1.0 / dd).min(1.0);
        xa *= pow;
        za *= pow;
        xa *= 0.05f32 as f64;
        za *= 0.05f32 as f64;
        if self.entities[i].passengers.is_empty() && self.pushable(&self.entities[i]) {
            self.entity_push_by(i, [-xa, 0.0, -za]);
        }
        if self.entities[j].passengers.is_empty() && self.pushable(&self.entities[j]) {
            self.entity_push_by(j, [xa, 0.0, za]);
        }
    }

    /// `Entity.push(xa, ya, za)`: a finite push adds to the speed. An arrow in the ground, a wind
    /// charge and a creaking that may not move ignore it, and it breaks what hangs on a block.
    pub(crate) fn entity_push_by(&mut self, j: usize, d: [f64; 3]) {
        match self.entities[j].kind {
            EntityKind::WindCharge { .. } | EntityKind::Arrow { in_ground: true, .. } => return,
            EntityKind::Attached(_) => return self.attached_moved(j, d),
            _ if self.is_mob(j) && !self.mob_kind(j).accepts_impulse(self, j) => return,
            _ => {}
        }
        if d.iter().all(|v| v.is_finite()) {
            let v = &mut self.entities[j].vel;
            *v = [v[0] + d[0], v[1] + d[1], v[2] + d[2]];
        }
    }

    /// `BlockGetter.clip`: the first block, walking the cells from `from` to `to`, whose shape
    /// or picked fluid the segment meets; `None` is a miss.
    pub(crate) fn clip(
        &self,
        from: [f64; 3],
        to: [f64; 3],
        block: ClipBlock,
        fluid: ClipFluid,
        ctx: &CollCtx,
    ) -> Option<Pos> {
        traverse_blocks(from, to, |p| self.clip_cell(p, from, to, block, fluid, ctx))
    }

    /// `getVisualShape`: the collision shape, but for the blocks that see through (glass, bars
    /// and panes, powder snow), the blocks that sink (mud, soul sand, whole), snow (its layers)
    /// and fences (their outline, a block tall).
    fn visual_boxes(&self, s: StateId, p: Pos, ctx: &CollCtx) -> Vec<Aabb> {
        let info = self.p.info(s);
        if info.is_a("TransparentBlock") || info.is_a("IronBarsBlock") || info.is_a("PowderSnowBlock") {
            Vec::new()
        } else if info.is_a("MudBlock") || info.is_a("SoulSandBlock") {
            vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
        } else if info.is_a("SnowLayerBlock") {
            let layers = self.p.data.get(s, "layers").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
            vec![[0.0, 0.0, 0.0, 1.0, (layers * 2) as f64 / 16.0, 1.0]]
        } else if info.is_a("FenceBlock") {
            let mut boxes = self.collision_boxes(s, p, ctx);
            for b in &mut boxes {
                b[4] = b[4].min(1.0);
            }
            boxes
        } else {
            self.collision_boxes(s, p, ctx)
        }
    }

    /// One cell of `BlockGetter.clip`: whether the block's or the fluid's shape is hit.
    fn clip_cell(&self, p: Pos, from: [f64; 3], to: [f64; 3], block: ClipBlock, fluid: ClipFluid, ctx: &CollCtx) -> bool {
        let s = self.get(p);
        let boxes = match block {
            ClipBlock::Collider => self.collision_boxes(s, p, ctx),
            ClipBlock::FallDamageResetting if self.resets_fall(s, ctx) => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            ClipBlock::FallDamageResetting => Vec::new(),
            ClipBlock::Visual => self.visual_boxes(s, p, ctx),
        };
        if shape_clip(&boxes, p, from, to) {
            return true;
        }
        let picked = match (fluid, self.fluid(s)) {
            (ClipFluid::SourceOnly, Some(f)) => f.source,
            (ClipFluid::Water, Some(f)) => f.kind == crate::fluids::FluidKind::Water,
            _ => false,
        };
        // `FlowingFluid.getShape` caches each fluid state's box at the height it had wherever it
        // was first asked for; the simulator takes the height here.
        picked && shape_clip(&[[0.0, 0.0, 0.0, 1.0, self.fluid_height(p) as f64, 1.0]], p, from, to)
    }

    /// `ClipContext.Block.FALLDAMAGE_RESETTING`: the tag, and for a player the portals that take
    /// it away at once.
    fn resets_fall(&self, s: StateId, ctx: &CollCtx) -> bool {
        let info = self.p.info(s);
        info.has_tag("minecraft:fall_damage_resetting")
            || ctx.who.is_some_and(|i| self.is_player(i))
                && match info.id.as_str() {
                    "minecraft:end_gateway" | "minecraft:end_portal" => true,
                    "minecraft:nether_portal" => {
                        self.game_rule("players_nether_portal_default_delay") == Some("0")
                    },
                    _ => false,
                }
    }

    /// `Entity.collide` for an entity that does not step up: the movement it can make.
    pub(crate) fn move_box(&self, b: &Aabb, delta: [f64; 3], ctx: &CollCtx) -> [f64; 3] {
        if delta == [0.0; 3] {
            return delta;
        }
        let swept = [
            b[0] + delta[0].min(0.0),
            b[1] + delta[1].min(0.0),
            b[2] + delta[2].min(0.0),
            b[3] + delta[0].max(0.0),
            b[4] + delta[1].max(0.0),
            b[5] + delta[2].max(0.0),
        ];
        crate::solid::collide_with(delta, b, &self.all_solids(&swept, ctx))
    }

    /// `CollisionGetter.findSupportingBlock`: the colliding block nearest the entity's feet.
    fn find_support(&self, i: usize, area: &Aabb) -> Option<Pos> {
        let e = &self.entities[i];
        let mut best: Option<(Pos, f64)> = None;
        let mut seen = Vec::new();
        for (p, _) in self.colliders_at(area, &self.coll_ctx(i)) {
            if seen.contains(&p) {
                continue;
            }
            seen.push(p);
            let d = (p.x as f64 + 0.5 - e.pos[0]).powi(2)
                + (p.y as f64 + 0.5 - e.pos[1]).powi(2)
                + (p.z as f64 + 0.5 - e.pos[2]).powi(2);
            let later = |a: Pos, b: Pos| (a.y, a.z, a.x) < (b.y, b.z, b.x);
            if best.is_none_or(|(bp, bd)| d < bd || d == bd && later(bp, p)) {
                best = Some((p, d));
            }
        }
        best.map(|b| b.0)
    }

    /// `Entity.checkSupportingBlock`.
    pub(crate) fn check_support(&mut self, i: usize, on_ground: bool, movement: [f64; 3]) {
        if !on_ground {
            let e = &mut self.entities[i];
            e.on_ground_no_blocks = false;
            e.support = None;
            return;
        }
        let b = self.entities[i].aabb();
        let test = [b[0], b[1] - 1.0e-6, b[2], b[3], b[1], b[5]];
        let mut found = self.find_support(i, &test);
        if found.is_some() || self.entities[i].on_ground_no_blocks {
            self.entities[i].support = found;
        } else {
            let moved = [
                test[0] - movement[0],
                test[1],
                test[2] - movement[2],
                test[3] - movement[0],
                test[4],
                test[5] - movement[2],
            ];
            found = self.find_support(i, &moved);
            self.entities[i].support = found;
        }
        self.entities[i].on_ground_no_blocks = found.is_none();
    }

    /// `Entity.getOnPos(offset)`.
    pub(crate) fn on_pos(&self, i: usize, offset: f64) -> Pos {
        let e = &self.entities[i];
        if let Some(p) = e.support {
            if offset <= 1.0e-5f32 as f64 {
                return p;
            }
            let below = self.get(p);
            let info = self.p.info(below);
            let keep = (offset <= 0.5 && info.has_tag("minecraft:fences"))
                || info.has_tag("minecraft:walls")
                || self.p.kind(below) == Kind::FenceGate;
            return if keep { p } else { Pos::new(p.x, cell(e.pos[1] - offset), p.z) };
        }
        Pos::new(cell(e.pos[0]), cell(e.pos[1] - offset), cell(e.pos[2]))
    }

    /// `getBlockPosBelowThatAffectsMyMovement`: items and experience orbs look almost a whole block down, so one
    /// still falls slower once it is less than a block above soul sand.
    pub(crate) fn below_affecting(&self, i: usize) -> Pos {
        let offset = match self.entities[i].kind {
            EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. } => 0.999999f32,
            _ => 0.500001f32,
        };
        self.on_pos(i, offset as f64)
    }

    fn motion(&self, at: Pos) -> [f32; 4] {
        self.p.data.blocks[self.block(self.get(at)) as usize].motion
    }

    /// `Entity.limitPistonMovement`: pistons move an entity at most 0.51 along each axis a tick.
    fn limit_piston_movement(&mut self, i: usize, v: [f64; 3]) -> [f64; 3] {
        if len_sqr(v) <= EPS {
            return v;
        }
        let time = self.time;
        let e = &mut self.entities[i];
        if time != e.piston_time {
            e.piston_deltas = [0.0; 3];
            e.piston_time = time;
        }
        let Some(k) = (0..3).find(|&k| v[k] != 0.0) else { return [0.0; 3] };
        let min = (v[k] + e.piston_deltas[k]).clamp(-0.51, 0.51);
        let amount = min - e.piston_deltas[k];
        e.piston_deltas[k] = min;
        if amount.abs() <= 1.0e-5f32 as f64 {
            return [0.0; 3];
        }
        let mut out = [0.0; 3];
        out[k] = amount;
        out
    }

    /// `Entity.move(MoverType.SELF, delta)` for an entity that does not step up.
    pub(crate) fn entity_move(&mut self, i: usize, delta: [f64; 3]) {
        self.entity_move_by(i, delta, false);
    }

    /// `Entity.move`, by its own speed or, with `piston`, pushed by a moving block.
    pub(crate) fn entity_move_by(&mut self, i: usize, delta: [f64; 3], piston: bool) {
        self.count_entity(Work::EntityMove, i);
        if self.entities[i].no_physics {
            let p = self.entities[i].pos;
            self.set_entity_pos(i, [p[0] + delta[0], p[1] + delta[1], p[2] + delta[2]]);
            let e = &mut self.entities[i];
            e.horizontal_collision = false;
            e.vertical_collision = false;
            return;
        }
        let mut delta = delta;
        if piston {
            delta = self.limit_piston_movement(i, delta);
            if delta == [0.0; 3] {
                return;
            }
        }
        let stuck = self.entities[i].stuck;
        if len_sqr(stuck) > EPS {
            if !piston {
                delta = [delta[0] * stuck[0], delta[1] * stuck[1], delta[2] * stuck[2]];
            }
            self.entities[i].stuck = [0.0; 3];
            self.entities[i].vel = [0.0; 3];
        }
        if !piston {
            delta = self.back_off_from_edge(i, delta);
        }
        let movement = self.collide_entity(i, delta);
        let len = len_sqr(movement);
        if len > EPS || len_sqr(delta) - len < EPS {
            if self.entities[i].fall_distance != 0.0 && len >= 1.0 {
                let reach = len.sqrt().min(8.0);
                let n = normalize(movement);
                let from = self.entities[i].pos;
                let to = [from[0] + n[0] * reach, from[1] + n[1] * reach, from[2] + n[2] * reach];
                let ctx = self.coll_ctx(i);
                if self.clip(from, to, ClipBlock::FallDamageResetting, ClipFluid::Water, &ctx).is_some() {
                    self.entities[i].fall_distance = 0.0;
                }
            }
            let p = self.entities[i].pos;
            let to = [p[0] + movement[0], p[1] + movement[1], p[2] + movement[2]];
            self.record_move(i, crate::inside::Movement { from: p, to, asked: Some(delta) });
            self.set_entity_pos(i, to);
        }
        // `Mth.equal`, which compares within a float's 1e-5, and finds nothing equal to NaN.
        let equal = |k: usize| (delta[k] - movement[k]).abs() < 1.0e-5f32 as f64;
        let (x_hit, z_hit) = (!equal(0), !equal(2));
        let moved_vertically = delta[1].abs() > 0.0;
        self.entities[i].horizontal_collision = x_hit || z_hit;
        // `isLocalInstanceAuthoritative`: the server is the authority for every entity but a
        // player and what one steers, so this runs even when the move was flat: a sideways push lifts an item
        // off the ground for that tick.
        let steered = self.is_player(i) || self.controlling_player(i).is_some();
        if moved_vertically || !steered {
            let vertical = delta[1] != movement[1];
            let below = vertical && delta[1] < 0.0;
            self.entities[i].vertical_collision = vertical;
            self.entities[i].on_ground = below;
            self.check_support(i, below, movement);
        }
        let effect_pos = self.on_pos(i, 0.2f32 as f64);
        let effect = self.get(effect_pos);
        if !steered {
            self.check_fall_damage(i, movement[1], effect, effect_pos);
        }
        if !self.entities[i].alive {
            return;
        }
        if self.can_simulate_movement(i)
            && (moved_vertically && self.entities[i].vertical_collision || self.entities[i].horizontal_collision)
        {
            self.restitute(i, effect, x_hit, z_hit, movement);
        }
        let (sounds, events) = self.movement_emission(i);
        if (sounds || events) && self.entities[i].vehicle.is_none() {
            self.emit_movement(i, movement, effect_pos, sounds, events);
        }
        let speed = self.speed_factor(i) as f64;
        let v = &mut self.entities[i].vel;
        v[0] *= speed;
        v[2] *= speed;
    }

    /// `setOnGroundWithMovement` and `doCheckFallDamage` as `handleMoveVehicle` runs them: the
    /// client says whether the entity it moved by `went` stands on the ground.
    pub(crate) fn client_fall(&mut self, i: usize, went: [f64; 3], on_ground: bool) {
        self.entities[i].on_ground = on_ground;
        self.check_support(i, on_ground, went);
        let at = self.on_pos(i, 0.2f32 as f64);
        if !self.touching_unloaded_chunk(i) {
            self.check_fall_damage(i, went[1], self.get(at), at);
        }
    }

    /// `Entity.touchingUnloadedChunk`.
    pub(crate) fn touching_unloaded_chunk(&self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let low = Pos::new((b[0] - 1.0).floor() as i32, 0, (b[2] - 1.0).floor() as i32);
        let high = Pos::new((b[3] + 1.0).ceil() as i32, 0, (b[5] + 1.0).ceil() as i32);
        !self.has_chunks_at(low, high)
    }

    /// `Entity.isInWater`: whether the last fluid update found it touching water. A falling
    /// block never runs `baseTick`, so it never finds out.
    pub(crate) fn is_in_water(&self, i: usize) -> bool {
        let e = &self.entities[i];
        match e.kind {
            EntityKind::FallingBlock { .. } => false,
            _ => e.in_water > 0.0,
        }
    }

    /// `Entity.checkFallDamage`: falling adds up until the entity lands on `on`, which then
    /// feels the fall.
    pub(crate) fn check_fall_damage(&mut self, i: usize, dy: f64, on: StateId, at: Pos) {
        // A mob type that overrides `checkFallDamage` with nothing (ghasts) never falls; a
        // strider in lava forgets its fall.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if !kind.checks_fall_damage() || kind.check_fall_damage(self, i) {
                return;
            }
        }
        if let EntityKind::Boat(_) = self.entities[i].kind {
            self.boat_fall(i, dy);
            return;
        }
        let living = self.is_living(i);
        if living {
            // `LivingEntity.checkFallDamage`: the fluids again unless in water, and the boots'
            // enchantments where it lands; the landing dust draws nothing.
            if !self.is_in_water(i) {
                self.fluid_interaction(i);
            }
            if self.entities[i].on_ground && self.entities[i].fall_distance > 0.0 {
                self.location_changed(i);
            }
        }
        if !self.is_in_water(i) && dy < 0.0 {
            self.entities[i].fall_distance -= dy as f32 as f64;
        }
        if self.entities[i].on_ground {
            let fall = self.entities[i].fall_distance;
            if fall > 0.0 {
                self.fall_on(i, on, at, fall);
                if !self.entities[i].alive {
                    return;
                }
                let state = self.entities[i].support.map_or(on, |p| self.get(p));
                self.entity_event(i, GameEvent::HitGround, Some(state));
            }
            self.entities[i].fall_distance = 0.0;
        }
        if living && self.entities[i].on_ground {
            self.living_mut(i).last_climbable = None;
        }
    }

    /// `Block.fallOn` and its overrides, each ending in `causeFallDamage` with its own damage
    /// modifier and source.
    fn fall_on(&mut self, i: usize, on: StateId, at: Pos, fall: f64) {
        use crate::living::DamageSource;
        let living = self.is_living(i);
        if self.p.info(on).is_a("FarmlandBlock") {
            // `level.getRandom().nextFloat() < fallDistance - 0.5`, drawn for any entity; only a
            // big enough living one tramples it, when mobs may grief.
            // A player tramples it whatever `mobGriefing` says; spawn protection is not copied.
            let roll = self.random.next_float();
            if (roll as f64) < fall - 0.5 && living {
                self.chance(at, "whether a landing entity tramples farmland is drawn by chance");
                let (w, h) = self.entities[i].size();
                let may = self.is_player(i) || self.rule_on("mob_griefing", true);
                if may && w * w * h > 0.512f32 {
                    let uid = self.entities[i].uid;
                    self.farmland_to_dirt(on, at, Some(Source::Entity(uid)));
                }
            }
        }
        if self.p.info(on).id == "minecraft:turtle_egg" && !self.entity_is_class(i, "Zombie") {
            self.destroy_egg(i, on, at, 3);
            if !self.entities[i].alive {
                return;
            }
        }
        let info = self.p.info(on);
        let fall_src = DamageSource::of("minecraft:fall");
        let (fall, modifier, src) = if info.is_a("PowderSnowBlock") {
            // Only a fall sound, for a living entity.
            return;
        } else if info.is_a("SlimeBlock") {
            // `SlimeBlock.fallOn`: a fall of no damage, and nothing at all when the bounce is held
            // back.
            if self.suppressing_bounce(i) {
                return;
            }
            (fall, 0.0f32, fall_src)
        } else if info.is_a("HayBlock") || info.is_a("HoneyBlock") {
            (fall, 0.2, fall_src)
        } else if (info.is_a("PointedDripstoneBlock") || info.is_a("IcicleBlock"))
            && self.p.data.get(on, "vertical_direction") == Some("up")
            && self.p.data.get(on, "thickness") == Some("tip")
        {
            (fall + 2.5, 2.0, DamageSource::of("minecraft:stalagmite"))
        } else {
            // `getFallDistanceReduction`: beds and shelf mushrooms halve the fall.
            let reduction = if info.is_a("BedBlock") || info.is_a("ShelfMushroomBlock") { 0.5f32 } else { 0.0 };
            (fall * (1.0f32 - reduction) as f64, 1.0, fall_src)
        };
        self.cause_fall_damage(i, fall, modifier, &src);
    }

    /// `TurtleEggBlock.destroyEgg`: a player, or another living entity than a turtle or bat
    /// when mobs may grief, may crack an egg one time in `randomness`; spawn protection is not
    /// copied.
    pub(crate) fn destroy_egg(&mut self, i: usize, s: StateId, at: Pos, randomness: i32) {
        let id = self.entity_type_id(i);
        let can = self.is_player(i)
            || self.is_living(i) && id != "minecraft:turtle" && id != "minecraft:bat" && self.rule_on("mob_griefing", true);
        if !can {
            return;
        }
        // `level.getRandom().nextInt(randomness) == 0`.
        let roll = self.random.next_int(randomness);
        self.chance(at, "whether an entity on turtle eggs cracks one is drawn by chance");
        if roll != 0 {
            return;
        }
        // `decreaseEggs`: `0.9F + level.getRandom().nextFloat() * 0.2F` for the sound first.
        self.random.next_float();
        let eggs = self.p.data.get(s, "eggs").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
        if eggs <= 1 {
            self.destroy_block(at, false, crate::level::UPDATE_LIMIT);
        } else {
            let new = self.p.data.with(s, "eggs", &(eggs - 1).to_string());
            self.set_block(at, new, 2);
            let c = [at.x as f64 + 0.5, at.y as f64 + 0.5, at.z as f64 + 0.5];
            self.game_event(GameEvent::BlockDestroy, c, Context::of(None, Some(s)));
        }
    }

    /// `Entity.isSuppressingBounce`: `isShiftKeyDown`, which only a player crouching has.
    fn suppressing_bounce(&self, i: usize) -> bool {
        self.player_state(i).is_some_and(|p| p.crouching)
    }

    /// `Entity.restituteMovementAfterCollisions`: what is left of the speed after hitting
    /// something, with bouncy blocks bouncing non-living entities at four fifths.
    fn restitute(&mut self, i: usize, effect: StateId, x_hit: bool, z_hit: bool, movement: [f64; 3]) {
        let (after, bounced) = self.restituted(i, effect, x_hit, z_hit, movement);
        if bounced {
            // `bounceOn` only sounds.
            self.entity_event(i, GameEvent::Bounce, None);
        }
        self.entities[i].vel = after;
    }

    /// The speed a collision leaves entity `i`, and whether it bounced.
    pub(crate) fn restituted(
        &self,
        i: usize,
        effect: StateId,
        x_hit: bool,
        z_hit: bool,
        movement: [f64; 3],
    ) -> ([f64; 3], bool) {
        let living = self.is_living(i);
        let gravity = self.effective_gravity(i);
        let air_drag = self.air_drag(i);
        let e = &self.entities[i];
        let cur = e.vel;
        let mut after = cur;
        // `getEntityBounciness`: the `bounciness` attribute of a living entity.
        // `isSuppressingBounce`: a crouching player holds back every bounce.
        let suppressed = self.suppressing_bounce(i);
        let mut r = if living && !suppressed { self.living(i).attributes.value("minecraft:bounciness") } else { 0.0f64 };
        if x_hit {
            after[0] = -cur[0] * r;
        }
        if z_hit {
            after[2] = -cur[2] * r;
        }
        let mut bounced = r > 0.0 && (x_hit || z_hit);
        if e.vertical_collision {
            if e.on_ground {
                let info = self.p.info(effect);
                // `getBlockBounciness`: four fifths for what is not living.
                let bounce = if living { info.motion[3] as f64 } else { (info.motion[3] * 0.8f32) as f64 };
                r = if -cur[1] > gravity && !suppressed && !info.has_tag("minecraft:suppresses_bounce") {
                    r.max(bounce)
                } else {
                    0.0
                };
            }
            let (comp, drag) = if r > 0.0 {
                let portion = movement[1] / cur[1];
                bounced = true;
                (portion * gravity, 1.0 + portion * (air_drag - 1.0))
            } else {
                (0.0, 1.0)
            };
            after[1] = (comp - cur[1]) * drag * r;
        }
        (after, bounced)
    }

    /// `Entity.gameEvent` and the like: a game event where entity `i` is, sent by it.
    pub(crate) fn entity_event(&mut self, i: usize, event: GameEvent, state: Option<StateId>) {
        let source = Some(Source::Entity(self.entities[i].uid));
        let at = self.entities[i].pos;
        self.game_event(event, at, Context::of(source, state));
    }

    /// `Entity.getBlockSpeedFactor`, which a minecart on a rail ignores
    /// (`AbstractMinecart.getBlockSpeedFactor`).
    pub(crate) fn speed_factor(&self, i: usize) -> f32 {
        // `Player.getBlockSpeedFactor`.
        if self.is_gliding(i) || self.is_flying(i) {
            return 1.0;
        }
        let here = self.get(self.entities[i].block_pos());
        if matches!(self.entities[i].kind, EntityKind::Minecart(_)) && self.p.info(here).has_tag("minecraft:rails") {
            return 1.0;
        }
        let f = self.p.data.blocks[self.block(here) as usize].motion[1];
        let id = &self.p.info(here).id;
        let base = if id == "minecraft:water" || id == "minecraft:bubble_column" || f != 1.0 {
            f
        } else {
            self.motion(self.below_affecting(i))[1]
        };
        if self.is_living(i) {
            // `LivingEntity.getBlockSpeedFactor`: `Mth.lerp(movement_efficiency, base, 1.0F)`.
            let eff = self.living(i).attributes.value("minecraft:movement_efficiency") as f32;
            return base + eff * (1.0 - base);
        }
        base
    }

    /// The friction of the block under the entity.
    pub(crate) fn friction_below(&self, i: usize) -> f32 {
        self.motion(self.below_affecting(i))[0]
    }

    /// `Entity.updateFluidInteraction`: how deep it stands in water and lava, and the push of
    /// their currents.
    pub(crate) fn fluid_interaction(&mut self, i: usize) {
        let b = self.entities[i].aabb();
        let mut bx = [b[0] + 0.001, b[1] + 0.001, b[2] + 0.001, b[3] - 0.001, b[4] - 0.001, b[5] - 0.001];
        // `getFluidInteractionBox`: a boat not under water keeps its riders dry below its rim
        // (`AbstractBoat.modifyPassengerFluidInteractionBox`).
        if let Some(v) = self.entities[i].vehicle.and_then(|u| self.entities.iter().position(|e| e.uid == u))
            && matches!(self.entities[v].kind, EntityKind::Boat(_))
            && !(self.entities[v].eye_in_water && self.entities[v].in_water > 0.0)
        {
            let boat = self.entities[v].aabb();
            if boat[4] >= bx[4] {
                self.entities[i].in_water = 0.0;
                self.entities[i].in_lava = 0.0;
                self.entities[i].eye_in_water = false;
                self.entities[i].eye_in_lava = false;
                self.entities[i].was_touching_water = false;
                return;
            }
            bx[1] = bx[1].max(boat[4]);
        }
        // `hasFluidAndLoaded`: nothing where a chunk of the box is not loaded.
        let (x0, x1) = ((cell(bx[0]) - 1) >> 4, (bx[3].ceil() as i32) >> 4);
        let (z0, z1) = ((cell(bx[2]) - 1) >> 4, (bx[5].ceil() as i32) >> 4);
        if !(z0..=z1).all(|z| (x0..=x1).all(|x| self.chunks.now((x, z)))) {
            let e = &mut self.entities[i];
            (e.in_water, e.in_lava) = (0.0, 0.0);
            (e.eye_in_water, e.eye_in_lava, e.was_touching_water) = (false, false, false);
            return;
        }
        let e = &self.entities[i];
        // `isEyeInFluid`: the eyes are in the column the entity stands in.
        let eye = (cell(e.pos[0]), e.pos[1] + e.eye_height() as f64, cell(e.pos[2]));
        let mut eye_in = [false; 2];
        let (x0, y0, z0) = (cell(bx[0]), cell(bx[1]), cell(bx[2]));
        let (x1, y1, z1) = (bx[3].ceil() as i32 - 1, bx[4].ceil() as i32 - 1, bx[5].ceil() as i32 - 1);
        let feet = b[1];
        let mut height = [0.0f64; 2];
        let mut cur_height = [0.0f64; 2];
        let mut flow = [[0.0f64; 3]; 2];
        let mut count = [0u32; 2];
        for x in x0..=x1 {
            for y in y0..=y1 {
                for z in z0..=z1 {
                    let p = Pos::new(x, y, z);
                    let Some(f) = self.fluid_at(p) else { continue };
                    let k = (f.kind == crate::fluids::FluidKind::Lava) as usize;
                    let top = y as f64 + self.fluid_height(p) as f64;
                    if top < bx[1] {
                        continue;
                    }
                    if x == eye.0 && z == eye.2 && eye.1 >= y as f64 {
                        // `FluidState.getHeightForCamera`.
                        let cover =
                            f.source && self.sturdy_at(p.above(), Dir::Down);
                        let cam = if cover { 1.0 } else { self.fluid_height(p) as f64 };
                        if eye.1 <= y as f64 + cam {
                            eye_in[k] = true;
                        }
                    }
                    height[k] = height[k].max(top - feet);
                    let mut fl = self.fluid_flow(p);
                    cur_height[k] = cur_height[k].max(height[k]);
                    if cur_height[k] < 0.4 {
                        fl = [fl[0] * cur_height[k], fl[1] * cur_height[k], fl[2] * cur_height[k]];
                    }
                    for a in 0..3 {
                        flow[k][a] += fl[a];
                    }
                    count[k] += 1;
                }
            }
        }
        self.entities[i].in_water = height[0];
        self.entities[i].in_lava = height[1];
        self.entities[i].eye_in_water = eye_in[0];
        self.entities[i].eye_in_lava = eye_in[1];
        if count[0] > 0 {
            self.entities[i].fall_distance = 0.0;
        }
        let in_water = height[0] > 0.0;
        // `doWaterSplashEffect` of an experience orb or a spectator does nothing.
        let splashes = !matches!(self.entities[i].kind, EntityKind::ExperienceOrb { .. }) && !self.is_spectator(i);
        if in_water && !self.entities[i].was_touching_water && !self.entities[i].first_tick && splashes {
            self.water_splash(i);
        }
        self.entities[i].was_touching_water = in_water;
        // `isPushedByFluid`: a water animal's own swimming is all that moves it.
        if self.is_mob(i) {
            let kind = self.mob_kind(i);
            if !kind.pushed_by_fluid(self, i) {
                return;
            }
        }
        if self.is_flying(i) {
            return;
        }
        // `FAST_LAVA`: the Nether's lava pushes harder.
        let lava = if self.dimension_type().fast_lava { 0.007 } else { 0.0023333333333333335 };
        for (k, scale) in [(0, 0.014), (1, lava)] {
            if height[k] <= 0.0 || count[k] == 0 || len_sqr(flow[k]) < 1.0e-5f32 as f64 {
                continue;
            }
            // `CurrentAccumulator.applyTo`: a player feels the mean of the currents.
            let mean = 1.0 / count[k] as f64;
            let n = if self.is_player(i) { flow[k].map(|c| c * mean) } else { normalize(flow[k]) };
            let mut imp = [n[0] * scale, n[1] * scale, n[2] * scale];
            let v = self.entities[i].vel;
            if v[0].abs() < 0.003 && v[2].abs() < 0.003 && len_sqr(imp).sqrt() < 0.0045000000000000005 {
                let m = normalize(imp);
                imp = [m[0] * 0.0045000000000000005, m[1] * 0.0045000000000000005, m[2] * 0.0045000000000000005];
            }
            for a in 0..3 {
                self.entities[i].vel[a] += imp[a];
            }
        }
    }

    /// `Entity.doWaterSplashEffect`: the sound's pitch and the bubbles and splashes, which the
    /// server sends nowhere, still draw from the entity's own generator (which a TNT minecart's
    /// explosion power, for one, comes from later).
    pub(crate) fn water_splash(&mut self, i: usize) {
        let width = self.entities[i].size().0;
        let r = &mut self.entities[i].random;
        r.next_float();
        r.next_float();
        let mut n = 0;
        while (n as f32) < 1.0 + width * 20.0 {
            n += 1;
        }
        for _ in 0..n {
            r.next_double();
            r.next_double();
            r.next_double();
        }
        for _ in 0..n {
            r.next_double();
            r.next_double();
        }
        self.entity_event(i, GameEvent::Splash, None);
    }

    /// `FluidState.getHeight`: full when the same fluid is above, else its amount in ninths.
    pub(crate) fn fluid_height(&self, p: Pos) -> f32 {
        let Some(f) = self.fluid_at(p) else { return 0.0 };
        if self.fluid_at(p.above()).is_some_and(|a| a.kind == f.kind) { 1.0 } else { f.amount as f32 / 9.0 }
    }

    fn own_height(&self, p: Pos) -> f32 {
        self.fluid_at(p).map_or(0.0, |f| f.amount as f32 / 9.0)
    }

    /// `FlowingFluid.getFlow`.
    pub(crate) fn fluid_flow(&self, p: Pos) -> [f64; 3] {
        let Some(f) = self.fluid_at(p) else { return [0.0; 3] };
        let affects = |q: Pos| self.fluid_at(q).is_none_or(|n| n.kind == f.kind);
        let mine = self.own_height(p);
        let (mut fx, mut fz) = (0.0f64, 0.0f64);
        for d in Dir::HORIZONTAL {
            let n = p.offset(d);
            if !affects(n) {
                continue;
            }
            let mut nh = self.own_height(n);
            let mut dist = 0.0f32;
            if nh == 0.0 {
                if !self.p.info(self.get(n)).has_tag("minecraft:blocks_fluid_flow") && affects(n.below()) {
                    nh = self.own_height(n.below());
                    if nh > 0.0 {
                        dist = mine - (nh - 0.8888889f32);
                    }
                }
            } else if nh > 0.0 {
                dist = mine - nh;
            }
            if dist != 0.0 {
                let step = Pos::new(0, 0, 0).offset(d);
                fx += step.x as f64 * dist as f64;
                fz += step.z as f64 * dist as f64;
            }
        }
        let mut flow = [fx, 0.0, fz];
        if f.falling {
            for d in Dir::HORIZONTAL {
                let n = p.offset(d);
                if self.solid_face_for_flow(n, d, f.kind) || self.solid_face_for_flow(n.above(), d, f.kind) {
                    let m = normalize(flow);
                    flow = [m[0], m[1] - 6.0, m[2]];
                    break;
                }
            }
        }
        normalize(flow)
    }

    /// `FlowingFluid.isSolidFace`.
    fn solid_face_for_flow(&self, p: Pos, d: Dir, kind: crate::fluids::FluidKind) -> bool {
        if self.fluid_at(p).is_some_and(|f| f.kind == kind) {
            return false;
        }
        if d == Dir::Up {
            return true;
        }
        let s = self.get(p);
        !self.p.info(s).is_a("IceBlock") && self.sturdy_at(p, d)
    }

    /// Ticks the entities in the order they were added, as `ServerLevel.entityTickList`; those
    /// added during the pass wait for the next tick. Passengers tick right after their vehicle,
    /// never on their own turn (`ServerLevel.tickNonPassenger` and `tickPassenger`).
    pub(crate) fn tick_entities(&mut self) {
        // The player the simulator acts as is not an entity: its warden warnings are kept
        // first.
        self.player.warden_tracker.tick();
        if self.chunks.on {
            self.sync_entities();
            for uid in self.chunks.tick_list() {
                let Some(i) = self.index_of(uid) else { continue };
                let n = self.entities.len();
                self.tick_non_passenger(i);
                // What moved to another chunk or was added joins or leaves the list at once.
                if self.entities.len() != n || self.index_of(uid).is_some_and(|i| self.entity_out_of_place(i)) {
                    self.sync_entities();
                }
            }
        } else {
            for i in 0..self.entities.len() {
                self.tick_non_passenger(i);
            }
        }
        // Riders of what is gone get off before it leaves the list.
        for i in 0..self.entities.len() {
            if !self.entities[i].alive && !self.entities[i].passengers.is_empty() {
                self.eject_passengers(i);
            }
        }
        self.menus_keep_gone_entities();
        self.forget_scores_of_the_dead();
        self.entities.retain(|e| e.alive);
        debug_assert!(self.entities.in_step());
        self.scoreboard.forgotten.clear();
    }

    /// The turn of entity `i` in the tick list, with its riders.
    fn tick_non_passenger(&mut self, i: usize) {
        if !self.entities[i].alive {
            return;
        }
        // `checkDespawn`, which only a mob does anything in.
        if self.is_mob(i) {
            self.mob_check_despawn(i);
            if !self.entities[i].alive {
                return;
            }
        }
        if !self.entity_runs(i) {
            return;
        }
        // `ServerLevel.tick` leaves even players to their vehicle's passenger tick.
        if let Some(v) = self.entities[i].vehicle {
            let uid = self.entities[i].uid;
            let held = self.entities.iter().any(|e| e.uid == v && e.alive && e.passengers.contains(&uid));
            if held {
                return;
            }
            self.entity_stop_riding(i);
        }
        let cause = self.entities[i].cause;
        let pos = self.entities[i].block_pos();
        let id = if self.tracing {
            let kind = self.entity_type_id(i).into_boxed_str();
            self.queued_node(cause, Via::Entity, pos, What::EntityTicked { kind })
        } else {
            None
        };
        let left = self.enter((id, Via::Direct));
        if self.has_other_levels() {
            self.meet_from_afar(i);
        }
        self.common_tick(i);
        self.tick_one(i);
        self.tick_passengers(i);
        self.leave(left);
        self.drop_unused(id);
    }

    /// `Entity.tick` of whatever kind entity `i` is.
    pub(crate) fn tick_one(&mut self, i: usize) {
        self.count_entity(Work::EntityTick, i);
        match self.entities[i].kind {
            EntityKind::FallingBlock { .. } => self.falling_entity_tick(i),
            EntityKind::Item { .. } => self.item_tick(i),
            EntityKind::Minecart(_) => self.minecart_tick(i),
            EntityKind::PrimedTnt { .. } => self.tnt_tick(i),
            EntityKind::Boat(_) => self.boat_tick(i),
            // A player's own `Player.tick` comes after the level's (`tick_players`).
            EntityKind::Living(_) if self.is_player(i) => self.server_player_tick(i),
            EntityKind::Living(_) => self.living_tick(i),
            EntityKind::Attached(_) => self.attached_tick(i),
            EntityKind::ExperienceOrb { .. } => self.orb_tick(i),
            EntityKind::AreaEffectCloud(_) => self.cloud_tick(i),
            EntityKind::LightningBolt { .. } => self.lightning_tick(i),
            EntityKind::EndCrystal { .. } => self.crystal_tick(i),
            EntityKind::EvokerFangs { .. } => self.fangs_tick(i),
            EntityKind::OminousItemSpawner { .. } => self.ominous_spawner_tick(i),
            // `Marker.tick`, `Interaction.tick` and `Display.tick` do nothing on the server.
            EntityKind::Marker | EntityKind::Interaction { .. } | EntityKind::Display(_) => {}
            _ => self.projectile_tick(i),
        }
    }

    /// The entities alive now.
    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    /// The entities, to set up checks with.
    #[doc(hidden)]
    pub fn entities_mut_for_tests(&mut self) -> &mut [Entity] {
        self.entities.untracked()
    }
}

//! Explosions, as `ServerLevel.explode` and `ServerExplosion`: the rays that pick the blocks to
//! blow, the push and damage dealt to the entities the simulator has, each block's
//! `onExplosionHit` in a shuffled order, and the fire some explosions leave. Also the explosion of
//! a respawn anchor used outside the Nether or a bed used outside the overworld.
//!
//! The positions an explosion picks are kept in a `HashSet<BlockPos>` and then shuffled; their
//! order before the shuffle is the set's, so [`PosSet`](crate::jhash::PosSet) keeps them as `java.util.HashMap` does.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::entity::{Aabb, ClipBlock, ClipFluid, CollCtx, EntityKind};
use crate::fluids::FluidKind;
use crate::level::flag;
use crate::loot::{Collected, LootParams, add_or_append};
use crate::jhash::PosSet;
use crate::random::LegacyRandom;
use crate::ticks::priority;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::data::{StateId, flags};
use rdk_core::{Dir, Pos};

/// `Level.ExplosionInteraction`: what the caller of `explode` asks of the blocks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub(crate) enum Interaction {
    None,
    Block,
    Mob,
    Tnt,
    Trigger,
}

/// `Explosion.BlockInteraction`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BlockInteraction {
    Keep,
    Destroy,
    DestroyWithDecay,
    TriggerBlock,
}

impl BlockInteraction {
    /// `BlockInteraction.shouldAffectBlocklikeEntities`.
    fn affects_blocklike(self) -> bool {
        matches!(self, BlockInteraction::Destroy | BlockInteraction::DestroyWithDecay)
    }
}

/// An `ExplosionDamageCalculator` a caller hands to `explode`. Without one, an explosion with a
/// source entity asks that entity (`EntityBasedExplosionDamageCalculator`), and one without asks
/// the plain `ExplosionDamageCalculator`.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)]
pub(crate) enum Calculator {
    /// `PrimedTnt.USED_PORTAL_DAMAGE_CALCULATOR`: nether portal blocks neither resist nor break.
    UsedPortal,
    /// `RespawnAnchorBlock.explode`'s: with water by it, the anchor's own place resists as water.
    Anchor { pos: Pos, in_water: bool },
    /// `WindCharge.EXPLOSION_DAMAGE_CALCULATOR`: it breaks nothing but the blocks tagged against
    /// it resist; it hurts no one and pushes 1.22 times as hard.
    WindCharge,
    /// `SimpleExplosionDamageCalculator`, as an enchantment's `explode` effect makes it: whether
    /// blocks break and entities are hurt, the knockback multiplier if it has one, and the
    /// blocks immune to it (a `#tag`, or ids joined by commas), which alone resist when given.
    Simple { blocks: bool, damages: bool, knockback: Option<f32>, immune: Option<&'static str> },
}

/// One explosion, as `ServerExplosion` holds it.
struct Boom {
    /// The direct source entity, by index into the entities.
    source: Option<usize>,
    /// Whether `getIndirectSourceEntity` is a player.
    by_player: bool,
    /// `getIndirectSourceEntity` when it is an entity: the living owner of a projectile or of
    /// primed TNT. The bench player is none.
    indirect: Option<u64>,
    /// The damage source's type and its `getEntity`, the indirect source unless the caller named
    /// another.
    damage: &'static str,
    causing: Option<u64>,
    calc: Option<Calculator>,
    center: [f64; 3],
    radius: f32,
    fire: bool,
    interaction: BlockInteraction,
}

impl Boom {
    /// `getIndirectSourceEntity`: the damage source's `getEntity`, and the owner of TNT it lights.
    fn indirect_source(&self) -> Option<Source> {
        self.indirect.map(Source::Entity).or(self.by_player.then_some(Source::Player))
    }
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

/// `Level.isInWorldBounds`, in a dimension of these heights.
fn in_world_bounds(p: Pos, heights: std::ops::RangeInclusive<i32>) -> bool {
    heights.contains(&p.y)
        && p.x >= -30_000_000
        && p.z >= -30_000_000
        && p.x < 30_000_000
        && p.z < 30_000_000
}

/// `Util.shuffle`: from the end, each element swaps with one drawn at or before it.
pub(crate) fn shuffle<T>(list: &mut [T], random: &mut LegacyRandom) {
    for i in (2..=list.len()).rev() {
        // RANDOM: `random.nextInt(i)` in `Util.shuffle`, once for each element but the first.
        let j = random.next_int(i as i32) as usize;
        list.swap(i - 1, j);
    }
}

impl Sim {
    pub(crate) fn rule_on(&self, rule: &str, default: bool) -> bool {
        self.game_rule(rule).map_or(default, |v| v == "true")
    }

    /// `ServerLevel.getDestroyType`.
    fn destroy_type(&self, rule: &str, default: bool) -> BlockInteraction {
        if self.rule_on(rule, default) { BlockInteraction::DestroyWithDecay } else { BlockInteraction::Destroy }
    }

    /// `ServerLevel.explode`: an explosion of `radius` at `at`, as `Level.explode(source,
    /// damageSource, damageCalculator, x, y, z, r, fire, interactionType)`. `source` is the index of
    /// the entity that explodes, if any; `damage` the damage type when the caller names one, else
    /// `Explosion.getDefaultDamageSource`'s.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explode(
        &mut self,
        source: Option<usize>,
        damage: Option<&'static str>,
        calc: Option<Calculator>,
        at: [f64; 3],
        radius: f32,
        fire: bool,
        interaction: Interaction,
    ) {
        self.explode_caused(source, damage, None, calc, at, radius, fire, interaction);
    }

    /// [`Sim::explode`] with a damage source whose `getEntity` is `causing`, by entity id, though
    /// the explosion's own indirect source is another or none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn explode_caused(
        &mut self,
        source: Option<usize>,
        damage: Option<&'static str>,
        causing: Option<u64>,
        calc: Option<Calculator>,
        at: [f64; 3],
        radius: f32,
        fire: bool,
        interaction: Interaction,
    ) {
        let interaction = match interaction {
            Interaction::None => BlockInteraction::Keep,
            Interaction::Block => self.destroy_type("block_explosion_drop_decay", true),
            Interaction::Mob => {
                if self.rule_on("mob_griefing", true) {
                    self.destroy_type("mob_explosion_drop_decay", true)
                } else {
                    BlockInteraction::Keep
                }
            }
            Interaction::Tnt => self.destroy_type("tnt_explosion_drop_decay", false),
            Interaction::Trigger => BlockInteraction::TriggerBlock,
        };
        // `Explosion.getIndirectSourceEntity`: primed TNT's owner, a living source itself, or a
        // projectile's living owner (a ghast's fireball).
        let by_player =
            source.is_some_and(|i| matches!(self.entities[i].kind, EntityKind::PrimedTnt { by_player: true, .. }));
        let indirect = source.and_then(|i| {
            if self.is_living(i) {
                Some(self.entities[i].uid)
            } else if matches!(self.entities[i].kind, EntityKind::PrimedTnt { .. }) {
                self.entities[i].owner.filter(|&u| self.met(u).is_some_and(|j| self.is_living(j)))
            } else {
                self.projectile_owner(i).filter(|&j| self.is_living(j)).map(|j| self.entities[j].uid)
            }
        });
        // `DamageSources.explosion(source, indirect)`: `player_explosion` whenever both are
        // there, whoever the indirect source is.
        let damage = damage.unwrap_or(if (by_player || indirect.is_some() || causing.is_some()) && source.is_some() {
            "minecraft:player_explosion"
        } else {
            "minecraft:explosion"
        });
        let by_player = by_player || indirect.and_then(|u| self.met(u)).is_some_and(|j| self.is_player(j));
        let causing = causing.or(indirect);
        let b = Boom { source, by_player, indirect, damage, causing, calc, center: at, radius, fire, interaction };
        self.explode_now(&b);
        // The packets that tell players of the explosion, and its sound and particles, only show.
    }

    /// `ServerExplosion.explode`.
    fn explode_now(&mut self, b: &Boom) {
        let center = Pos::new(b.center[0].floor() as i32, b.center[1].floor() as i32, b.center[2].floor() as i32);
        self.count_current(crate::meter::Work::Explosion, center, 1);
        let source = b.source.map(|i| Source::Entity(self.entities[i].uid));
        self.game_event(GameEvent::Explode, b.center, Context::source(source));
        if self.p.data.block_index("minecraft:stone").is_some_and(|s| self.p.data.blocks[s as usize].resistance == 0.0)
        {
            self.note(
                center,
                "the game data predates explosion resistance, so every block resists nothing; dump the game data again",
            );
        }
        let mut to_blow = self.exploded_positions(b);
        self.hurt_entities(b);
        if b.interaction != BlockInteraction::Keep {
            self.interact_with_blocks(b, &mut to_blow);
        }
        if b.fire {
            self.create_fire(&to_blow);
        }
        let shuffled = if b.interaction != BlockInteraction::Keep { " and the order it breaks them in" } else { "" };
        self.chance(center, format!("an explosion: how far each of its rays reaches{shuffled} are drawn by chance"));
    }

    /// `FluidState.getExplosionResistance`.
    fn fluid_resistance(&self, s: StateId) -> f32 {
        match self.fluid(s) {
            Some(f) if matches!(f.kind, FluidKind::Water | FluidKind::Lava) => 100.0,
            _ => 0.0,
        }
    }

    /// `ExplosionDamageCalculator.getBlockExplosionResistance`: none for air without a fluid.
    fn base_resistance(&self, s: StateId) -> Option<f32> {
        if self.is_air(s) && self.fluid(s).is_none() {
            return None;
        }
        Some(self.p.info(s).resistance.max(self.fluid_resistance(s)))
    }

    /// `getBlockExplosionResistance` of the explosion's calculator.
    fn block_resistance(&self, b: &Boom, pos: Pos, s: StateId) -> Option<f32> {
        match b.calc {
            Some(Calculator::UsedPortal) => {
                if self.p.info(s).id == "minecraft:nether_portal" {
                    None
                } else {
                    self.base_resistance(s)
                }
            }
            Some(Calculator::Anchor { pos: at, in_water }) => {
                if pos == at && in_water {
                    let water = self.p.data.block_index("minecraft:water");
                    Some(water.map_or(100.0, |w| self.p.data.blocks[w as usize].resistance))
                } else {
                    self.base_resistance(s)
                }
            }
            Some(Calculator::WindCharge) => {
                self.p.info(s).has_tag("minecraft:blocks_wind_charge_explosions").then_some(3_600_000.0)
            }
            Some(Calculator::Simple { immune: Some(set), .. }) => {
                let info = self.p.info(s);
                let is = match set.strip_prefix('#') {
                    Some(tag) => info.has_tag(tag),
                    None => set.split(',').any(|id| info.id == id),
                };
                is.then_some(3_600_000.0)
            }
            Some(Calculator::Simple { immune: None, .. }) => self.base_resistance(s),
            None => {
                let r = self.base_resistance(s)?;
                Some(match b.source {
                    Some(i) => self.entity_block_resistance(i, pos, s, r),
                    None => r,
                })
            }
        }
    }

    /// `Entity.getBlockExplosionResistance`, which `EntityBasedExplosionDamageCalculator` asks the
    /// exploding entity: the resistance as it is for the simulator's entities. A TNT minecart
    /// has its own rule, and a dangerous wither skull (`WitherSkull.getBlockExplosionResistance`)
    /// meets at most 0.8 in any block a wither can break (`WitherBoss.canDestroy`).
    fn entity_block_resistance(&self, i: usize, pos: Pos, s: StateId, resistance: f32) -> f32 {
        if matches!(self.entities[i].kind, EntityKind::WitherSkull { dangerous: true, .. }) {
            let can_destroy = !self.is_air(s) && !self.p.info(s).has_tag("minecraft:wither_immune");
            return if can_destroy { 0.8f32.min(resistance) } else { resistance };
        }
        if self.primed_cart_by_rail(i, pos, s) { 0.0 } else { resistance }
    }

    /// `MinecartTNT`'s own rule: a lit TNT minecart neither meets resistance in nor breaks a rail
    /// or the block under one.
    fn primed_cart_by_rail(&self, i: usize, pos: Pos, s: StateId) -> bool {
        let primed = matches!(&self.entities[i].kind,
            EntityKind::Minecart(c) if c.kind == crate::minecart::CartKind::Tnt && c.fuse > -1);
        primed
            && (self.p.info(s).has_tag("minecraft:rails") || self.p.info(self.get(pos.above())).has_tag("minecraft:rails"))
    }

    /// `shouldBlockExplode` of the explosion's calculator.
    fn should_block_explode(&self, b: &Boom, pos: Pos, s: StateId, _power: f32) -> bool {
        match b.calc {
            Some(Calculator::UsedPortal) => self.p.info(s).id != "minecraft:nether_portal",
            Some(Calculator::Anchor { .. } | Calculator::WindCharge) => true,
            Some(Calculator::Simple { blocks, .. }) => blocks,
            // `Entity.shouldBlockExplode`, true for the simulator's entities but a lit TNT
            // minecart by a rail.
            None => !b.source.is_some_and(|i| self.primed_cart_by_rail(i, pos, s)),
        }
    }

    /// `ServerExplosion.calculateExplodedPositions`: 1352 rays from the centre, each with a power
    /// drawn by chance, which the blocks they pass resist.
    fn exploded_positions(&mut self, b: &Boom) -> Vec<Pos> {
        let mut set = PosSet::default();
        for xx in 0..16 {
            for yy in 0..16 {
                for zz in 0..16 {
                    if !(xx == 0 || xx == 15 || yy == 0 || yy == 15 || zz == 0 || zz == 15) {
                        continue;
                    }
                    let mut xd = (xx as f32 / 15.0f32 * 2.0f32 - 1.0f32) as f64;
                    let mut yd = (yy as f32 / 15.0f32 * 2.0f32 - 1.0f32) as f64;
                    let mut zd = (zz as f32 / 15.0f32 * 2.0f32 - 1.0f32) as f64;
                    let d = (xd * xd + yd * yd + zd * zd).sqrt();
                    xd /= d;
                    yd /= d;
                    zd /= d;
                    // RANDOM: `this.radius * (0.7F + this.level.random.nextFloat() * 0.6F)`, the
                    // power of this ray.
                    let mut power = b.radius * (0.7f32 + self.random.next_float() * 0.6f32);
                    let [mut xp, mut yp, mut zp] = b.center;
                    while power > 0.0f32 {
                        let pos = Pos::new(xp.floor() as i32, yp.floor() as i32, zp.floor() as i32);
                        if !in_world_bounds(pos, self.min_y()..=self.max_y()) {
                            break;
                        }
                        let s = self.get(pos);
                        if let Some(r) = self.block_resistance(b, pos, s) {
                            power -= (r + 0.3f32) * 0.3f32;
                        }
                        if power > 0.0f32 && self.should_block_explode(b, pos, s, power) {
                            set.add(pos);
                        }
                        xp += xd * 0.3f32 as f64;
                        yp += yd * 0.3f32 as f64;
                        zp += zd * 0.3f32 as f64;
                        power -= 0.22500001f32;
                    }
                }
            }
        }
        if set.tied {
            let at = Pos::new(b.center[0].floor() as i32, b.center[1].floor() as i32, b.center[2].floor() as i32);
            self.chance(at, "an explosion so large that the game orders some of its blocks by identity hash codes");
        }
        set.list()
    }

    /// `ServerExplosion.shouldAffectBlocklikeEntities`: never a wind charge's burst; otherwise
    /// with `mobGriefing` on, or when the explosion destroys blocks.
    fn affects_blocklike(&self, b: &Boom) -> bool {
        let not_wind = b.source.is_none_or(|s| !matches!(self.entities[s].kind, EntityKind::WindCharge { .. }));
        if self.rule_on("mob_griefing", true) { not_wind } else { b.interaction.affects_blocklike() && not_wind }
    }

    /// `ServerExplosion.canTriggerBlocks`: only a wind charge's burst triggers blocks, a breeze's
    /// only with `mob_griefing` on.
    fn can_trigger_blocks(&self, b: &Boom) -> bool {
        let breeze =
            b.source.is_some_and(|s| matches!(self.entities[s].kind, EntityKind::WindCharge { breeze: true, .. }));
        b.interaction == BlockInteraction::TriggerBlock && (!breeze || self.rule_on("mob_griefing", true))
    }

    /// `ServerExplosion.hurtEntities`: every entity near enough is hurt and pushed by how much of
    /// it the centre sees; living entities resist the push by their explosion knockback
    /// resistance.
    fn hurt_entities(&mut self, b: &Boom) {
        if b.radius < 1.0e-5f32 {
            return;
        }
        let double_radius = b.radius * 2.0f32;
        let dr = double_radius as f64;
        let [cx, cy, cz] = b.center;
        let x0 = (cx - dr - 1.0).floor() as i32;
        let x1 = (cx + dr + 1.0).floor() as i32;
        let y0 = (cy - dr - 1.0).floor() as i32;
        let y1 = (cy + dr + 1.0).floor() as i32;
        let z0 = (cz - dr - 1.0).floor() as i32;
        let z1 = (cz + dr + 1.0).floor() as i32;
        let area = [x0 as f64, y0 as f64, z0 as f64, x1 as f64, y1 as f64, z1 as f64];
        let mut found = self.entities_in(&area, |_| true);
        // `Level.getEntities(source, box)` passes spectators by.
        found.retain(|&i| Some(i) != b.source && !self.is_spectator(i));
        let blocklike = self.affects_blocklike(b);
        for i in found {
            // `ignoreExplosion`: items stay out of explosions that leave blocks be, attached
            // entities too or when what exploded is in water, and armor stands by their own rule.
            match self.entities[i].kind {
                EntityKind::Item { .. } if !blocklike => continue,
                EntityKind::Attached(_) if self.attached_ignores_explosion(b.source, blocklike) => continue,
                EntityKind::Living(_) if self.ignores_explosion(i, blocklike) => continue,
                // `VehicleEntity.ignoreExplosion`.
                EntityKind::Minecart(_) | EntityKind::Boat(_)
                    if b.indirect.and_then(|u| self.met(u)).is_some_and(|m| self.is_mob(m))
                        && !self.rule_on("mob_griefing", true) =>
                {
                    continue;
                }
                _ => {}
            }
            let p = self.entities[i].pos;
            let dist_sqr = |p: [f64; 3]| {
                let (dx, dy, dz) = (p[0] - cx, p[1] - cy, p[2] - cz);
                dx * dx + dy * dy + dz * dz
            };
            let dist = dist_sqr(p).sqrt() / dr;
            if dist > 1.0 {
                continue;
            }
            let origin = match self.entities[i].kind {
                EntityKind::PrimedTnt { .. } => p,
                _ => [p[0], p[1] + self.entities[i].eye_height() as f64, p[2]],
            };
            let direction = normalize([origin[0] - cx, origin[1] - cy, origin[2] - cz]);
            // `shouldDamageEntity` and `getKnockbackMultiplier`: only a wind charge's differ; a
            // breeze's keeps `AbstractWindCharge`'s calculator, which pushes as hard as any.
            let wind = matches!(b.calc, Some(Calculator::WindCharge));
            let breeze =
                b.source.is_some_and(|s| matches!(self.entities[s].kind, EntityKind::WindCharge { breeze: true, .. }));
            let mut knockback_multiplier = if wind && !breeze { 1.22f32 } else { 1.0f32 };
            let mut damages = !wind;
            if let Some(Calculator::Simple { damages: d, knockback, .. }) = b.calc {
                damages = d;
                knockback_multiplier = knockback.unwrap_or(1.0);
            }
            // `SimpleExplosionDamageCalculator.getKnockbackMultiplier`, which wind charges use too.
            if self.is_flying(i) && (wind || matches!(b.calc, Some(Calculator::Simple { .. }))) {
                knockback_multiplier = 0.0;
            }
            let exposure = self.seen_percent(b.center, self.entities[i].aabb(), &self.coll_ctx(i));
            // `getEntityDamageAmount`, then `hurtServer`: items lose health, falling blocks and
            // primed TNT take no damage.
            let d = dist_sqr(self.entities[i].pos).sqrt() / dr;
            let pow = (1.0 - d) * exposure as f64;
            let amount = ((pow * pow + pow) / 2.0 * 7.0 * dr + 1.0) as f32;
            if damages && b.source.is_none_or(|s| self.teams_allow_damage(s, i)) {
                if self.is_living(i) {
                    // `explosion(source, indirect)`: the direct entity is what exploded; the
                    // simulator's player is not an entity, so only a mob owner causes it.
                    let src = crate::living::DamageSource {
                        kind: b.damage,
                        direct: b.source.map(|s| self.entities[s].uid),
                        causing: b.causing,
                        at: None,
                    };
                    self.hurt_with(i, &src, amount);
                } else {
                    let by = if b.by_player { b.indirect_source() } else { b.causing.map(Source::Entity) };
                    self.hurt_by(i, b.damage, amount, by);
                }
            }
            // `isPushedByExplosions`: neither a passenger nor a player flying in creative mode.
            if self.entities[i].vehicle.is_none() && !self.is_flying(i) {
                let resistance = if self.is_living(i) {
                    self.living(i).attributes.value("minecraft:explosion_knockback_resistance")
                } else {
                    0.0
                };
                let knockback_power = (1.0 - dist) * exposure as f64 * knockback_multiplier as f64 * (1.0 - resistance);
                let knockback = direction.map(|v| v * knockback_power);
                // `pushFromExplosion`.
                self.entity_push_by(i, knockback);
            }
            // A redirectable projectile takes the damage source's causing entity as its owner.
            if self.entity_type_is(i, "minecraft:redirectable_projectile") {
                self.set_owner_ref(i, b.causing);
            }
            // `ServerPlayer.onExplosionHit`: after a wind charge's, falls count from here.
            if self.is_player(i) {
                let wind = b.source.is_some_and(|j| matches!(self.entities[j].kind, EntityKind::WindCharge { breeze: false, .. }));
                let at = self.entities[i].pos;
                self.set_impulse(i, wind.then_some(at));
            }
        }
        self.hurt_dragon_parts(b, &area, dr);
    }

    /// What an explosion does to the dragon parts near it: they are hurt as any entity is, and
    /// the push does nothing to them.
    fn hurt_dragon_parts(&mut self, b: &Boom, area: &Aabb, dr: f64) {
        let damages = match b.calc {
            Some(Calculator::WindCharge) => false,
            Some(Calculator::Simple { damages, .. }) => damages,
            _ => true,
        };
        if !damages {
            return;
        }
        for (i, k) in self.dragon_parts_in(area, b.source) {
            let p = self.spot_of(i, Some(k));
            let dist = (0..3).map(|a| (p[a] - b.center[a]) * (p[a] - b.center[a])).fold(0.0, |s, d| s + d).sqrt() / dr;
            if dist > 1.0 {
                continue;
            }
            let ctx = CollCtx { bottom: p[1], ..self.coll_ctx(i) };
            let exposure = self.seen_percent(b.center, self.box_of(i, Some(k)), &ctx);
            let pow = (1.0 - dist) * exposure as f64;
            let amount = ((pow * pow + pow) / 2.0 * 7.0 * dr + 1.0) as f32;
            let src = crate::living::DamageSource {
                kind: b.damage,
                direct: b.source.map(|s| self.entities[s].uid),
                causing: b.causing,
                at: None,
            };
            self.striking(i, Some(k), |s| s.hurt_with(i, &src, amount));
        }
    }

    /// `ServerExplosion.getSeenPercent`: the share of points spread over an entity's box `bb`
    /// from which a straight line to the centre meets no block.
    fn seen_percent(&self, center: [f64; 3], bb: Aabb, ctx: &CollCtx) -> f32 {
        let xs = 1.0 / ((bb[3] - bb[0]) * 2.0 + 1.0);
        let ys = 1.0 / ((bb[4] - bb[1]) * 2.0 + 1.0);
        let zs = 1.0 / ((bb[5] - bb[2]) * 2.0 + 1.0);
        let x_offset = (1.0 - (1.0 / xs).floor() * xs) / 2.0;
        let z_offset = (1.0 - (1.0 / zs).floor() * zs) / 2.0;
        if xs < 0.0 || ys < 0.0 || zs < 0.0 {
            return 0.0;
        }
        let lerp = |d: f64, a: f64, b: f64| a + d * (b - a);
        let (mut hits, mut count) = (0i32, 0i32);
        let mut xx = 0.0;
        while xx <= 1.0 {
            let mut yy = 0.0;
            while yy <= 1.0 {
                let mut zz = 0.0;
                while zz <= 1.0 {
                    let x = lerp(xx, bb[0], bb[3]);
                    let y = lerp(yy, bb[1], bb[4]);
                    let z = lerp(zz, bb[2], bb[5]);
                    let from = [x + x_offset, y, z + z_offset];
                    if self.clip(from, center, ClipBlock::Collider, ClipFluid::None, ctx).is_none() {
                        hits += 1;
                    }
                    count += 1;
                    zz += zs;
                }
                yy += ys;
            }
            xx += xs;
        }
        hits as f32 / count as f32
    }

    /// `ServerExplosion.interactWithBlocks`: the blocks are shuffled and each is hit in turn.
    fn interact_with_blocks(&mut self, b: &Boom, targets: &mut [Pos]) {
        // RANDOM: `Util.shuffle(targetBlocks, this.level.random)`, the order the blocks break in.
        shuffle(targets, &mut self.random);
        let mut stacks = Vec::new();
        for &pos in targets.iter() {
            let s = self.get(pos);
            self.on_explosion_hit(b, pos, s, &mut stacks);
        }
        for c in stacks {
            self.pop_stack(c.pos, c.stack);
        }
    }

    /// `BlockBehaviour.onExplosionHit` and the classes that override it, gathering the drops.
    fn on_explosion_hit(&mut self, b: &Boom, pos: Pos, s: StateId, stacks: &mut Vec<Collected>) {
        let trigger = self.can_trigger_blocks(b);
        let info = self.p.info(s);
        let class = info.declarer("onExplosionHit").unwrap_or("").to_string();
        let by_wind = || {
            info.fields.get("type").and_then(|t| t.get("canOpenByWindCharge")).and_then(|v| v.as_bool()).unwrap_or(true)
        };
        let by_wind = by_wind();
        match class.as_str() {
            // `AbstractCandleBlock.onExplosionHit`.
            "AbstractCandleBlock" => {
                if trigger && self.p.flag(s, P::Lit) {
                    self.extinguish(pos, s);
                }
            }
            // `BellBlock.onExplosionHit`: `attemptToRing` with no direction rings toward its facing.
            "BellBlock" => {
                if trigger {
                    self.ring_bell(pos, None, None);
                }
            }
            // `ButtonBlock.onExplosionHit`: `press`.
            "ButtonBlock" => {
                if trigger && !self.p.flag(s, P::Powered) {
                    self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::ALL);
                    self.attached_notify(s, pos);
                    let ticks = self.p.info(s).field_i64("ticksToStayPressed").unwrap_or(20) as i32;
                    self.schedule(pos, self.block(s), ticks, priority::NORMAL);
                    self.game_event_at(GameEvent::BlockActivate, pos, Context::default());
                }
            }
            // `CreakingHeartBlock.onExplosionHit`: the creaking it protects dies of the explosion.
            "CreakingHeartBlock" => {
                if self.bes.get(pos).is_some() && b.interaction.affects_blocklike() {
                    let src = crate::living::DamageSource {
                        kind: b.damage,
                        direct: b.source.map(|s| self.entities[s].uid),
                        causing: b.causing,
                        at: None,
                    };
                    self.heart_remove_protector(pos, Some(src));
                }
                if self.bes.get(pos).is_some() && b.interaction.affects_blocklike() && b.by_player {
                    // `tryAwardExperience`.
                    if self.p.data.get(s, "natural") == Some("true") {
                        // RANDOM: `level.getRandom().nextIntBetweenInclusive(20, 24)`, the experience
                        // a natural creaking heart gives a player.
                        let n = self.random.next_int_between(20, 24);
                        self.chance(pos, "a creaking heart gives an amount of experience drawn by chance");
                        self.pop_experience(pos, n);
                    }
                }
            }
            // `DoorBlock.onExplosionHit`: `setOpen` on the lower half.
            "DoorBlock" => {
                if trigger && self.p.text(s, P::Half) == "lower" && by_wind && !self.p.flag(s, P::Powered) {
                    let open = !self.p.flag(s, P::Open);
                    self.set_block(pos, self.p.with_flag(s, P::Open, open), flag::CLIENTS | flag::IMMEDIATE);
                    self.open_sound(pos, open, None);
                }
            }
            // `FenceGateBlock.onExplosionHit`.
            "FenceGateBlock" => {
                if trigger && !self.p.flag(s, P::Powered) {
                    let open = self.p.flag(s, P::Open);
                    self.set_block(pos, self.p.with_flag(s, P::Open, !open), flag::ALL);
                    // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the sound's pitch.
                    self.random.next_float();
                    let event = if open { GameEvent::BlockClose } else { GameEvent::BlockOpen };
                    self.game_event_at(event, pos, Context::state(s));
                }
            }
            // `LeverBlock.onExplosionHit`: `pull`.
            "LeverBlock" => {
                if trigger {
                    let n = self.p.cycle(s, P::Powered);
                    self.set_block(pos, n, flag::ALL);
                    self.attached_notify(n, pos);
                    let on = self.p.flag(n, P::Powered);
                    self.game_event_at(if on { GameEvent::BlockActivate } else { GameEvent::BlockDeactivate }, pos, Context::default());
                }
            }
            // `TrapDoorBlock.onExplosionHit`: `toggle`.
            "TrapDoorBlock" if trigger && by_wind && !self.p.flag(s, P::Powered) => {
                let n = self.p.cycle(s, P::Open);
                self.set_block(pos, n, flag::CLIENTS);
                if self.p.flag(n, P::Waterlogged) {
                    self.schedule_water(pos);
                }
                self.open_sound(pos, self.p.flag(n, P::Open), None);
            }
            _ => {}
        }
        self.block_explosion_hit(b, pos, s, stacks);
        // `BeehiveBlock.onExplosionHit`: after the block breaks, the bees near by get angry.
        if self.p.info(s).is_a("BeehiveBlock") {
            self.beehive_anger_nearby_bees(pos);
        }
    }

    /// `BlockBehaviour.onExplosionHit`: the block drops, unless it is TNT, and leaves air.
    fn block_explosion_hit(&mut self, b: &Boom, pos: Pos, s: StateId, stacks: &mut Vec<Collected>) {
        if self.is_air(s) || b.interaction == BlockInteraction::TriggerBlock {
            return;
        }
        let tnt = self.p.kind(s) == Kind::Tnt;
        // `Block.dropFromExplosion`: TNT does not drop.
        if !tnt {
            let explosive_source = b.source.is_some_and(|i| match &self.entities[i].kind {
                EntityKind::PrimedTnt { .. } => true,
                EntityKind::Minecart(c) => c.kind == crate::minecart::CartKind::Tnt,
                _ => false,
            });
            let params = LootParams {
                entity: b.source.is_some(),
                this: b.source,
                be: self.bes.get(pos).cloned(),
                explosion_radius: (b.interaction == BlockInteraction::DestroyWithDecay).then_some(b.radius),
                explosive_source,
                ..LootParams::block(pos, s)
            };
            // `spawnAfterBreak`, with experience only for a player's explosion, then the drops.
            self.spawn_after_break(s, pos, b.by_player);
            let drops = self.block_drops(s, params);
            self.record_drop(pos, s, &drops);
            for st in drops {
                add_or_append(stacks, st, pos);
            }
        }
        self.set_block(pos, self.air(), flag::ALL);
        if tnt {
            self.tnt_was_exploded(pos, b.indirect_source());
        }
    }

    /// `ServerExplosion.createFire`: each place blown may catch fire.
    fn create_fire(&mut self, targets: &[Pos]) {
        if !self.p.data.states.iter().any(|s| s.has(flags::SOLID_RENDER))
            && let Some(&at) = targets.first()
        {
            self.note(at, "the game data predates `isSolidRender`, so no fire is lit; dump the game data again");
        }
        for &pos in targets {
            // RANDOM: `this.level.random.nextInt(3) == 0`, whether fire starts here.
            if self.random.next_int(3) == 0
                && self.is_air(self.get(pos))
                && self.p.has_flag(self.get(pos.below()), flags::SOLID_RENDER)
                && let Some(fire) = self.fire_state(pos)
            {
                self.set_block(pos, fire, flag::ALL);
            }
        }
    }

    /// `RespawnAnchorBlock.explode`: the anchor goes and blows up with fire, its own place
    /// resisting as water when water would flow into it.
    pub(crate) fn respawn_anchor_explode(&mut self, pos: Pos) {
        self.remove_block(pos, false);
        let any_water =
            [Dir::North, Dir::East, Dir::South, Dir::West].iter().any(|&d| self.water_that_would_flow(pos.offset(d)));
        let in_water = any_water || self.fluid_at(pos.above()).is_some_and(|f| f.kind == FluidKind::Water);
        let center = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let calc = Calculator::Anchor { pos, in_water };
        self.explode(None, Some("minecraft:bad_respawn_point"), Some(calc), center, 5.0, true, Interaction::Block);
    }

    /// `RespawnAnchorBlock.isWaterThatWouldFlow`.
    fn water_that_would_flow(&self, pos: Pos) -> bool {
        match self.fluid_at(pos) {
            Some(f) if f.kind == FluidKind::Water => {
                f.source
                    || f.amount as f32 >= 2.0 && self.fluid_at(pos.below()).is_none_or(|b| b.kind != FluidKind::Water)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions put into a `HashSet<BlockPos>`, the order it lists them in, and that order after
    /// `Util.shuffle` with `new LegacyRandomSource(42)`, from the game's own classes. Bins that
    /// grow into trees and split again are among them.
    #[test]
    fn the_set_lists_and_shuffles_positions_as_the_game_does() {
        let text = include_str!("../tests/data/explosion_hashset.txt");
        let mut parts: Vec<Vec<Pos>> = Vec::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() == 2 {
                parts.push(Vec::new());
                continue;
            }
            let n: Vec<i32> = f.iter().map(|v| v.parse().unwrap()).collect();
            parts.last_mut().unwrap().push(Pos::new(n[0], n[1], n[2]));
        }
        let [input, order, shuffled] = [&parts[0], &parts[1], &parts[2]];
        let mut set = PosSet::default();
        for &p in input {
            set.add(p);
        }
        let mut list = set.list();
        assert_eq!(&list, order);
        assert!(!set.tied);
        assert!(set.treed(), "a bin grew into a tree");
        shuffle(&mut list, &mut LegacyRandom::new(42));
        assert_eq!(&list, shuffled);
    }
}

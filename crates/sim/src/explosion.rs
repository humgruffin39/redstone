//! Explosions, as `ServerLevel.explode` and `ServerExplosion`: the rays that pick the blocks to
//! blow, the push and damage dealt to the entities the simulator has, each block's
//! `onExplosionHit` in a shuffled order, and the fire some explosions leave. Also the explosion of
//! a respawn anchor used outside the Nether.
//!
//! The positions an explosion picks are kept in a `HashSet<BlockPos>` and then shuffled; their
//! order before the shuffle is the set's, so [`PosSet`] keeps them as `java.util.HashMap` does.

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::entity::{ClipBlock, ClipFluid, EntityKind};
use crate::fluids::FluidKind;
use crate::level::flag;
use crate::random::LegacyRandom;
use crate::ticks::priority;
use crate::world;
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub(crate) enum Calculator {
    /// `PrimedTnt.USED_PORTAL_DAMAGE_CALCULATOR`: nether portal blocks neither resist nor break.
    UsedPortal,
    /// `RespawnAnchorBlock.explode`'s: with water by it, the anchor's own place resists as water.
    Anchor { pos: Pos, in_water: bool },
    /// `WindCharge.EXPLOSION_DAMAGE_CALCULATOR`: it breaks nothing but the blocks tagged against
    /// it resist; it hurts no one and pushes 1.22 times as hard.
    WindCharge,
}

/// One explosion, as `ServerExplosion` holds it.
struct Boom {
    /// The direct source entity, by index into the entities.
    source: Option<usize>,
    /// Whether `getIndirectSourceEntity` is a player.
    by_player: bool,
    /// The damage source's type.
    damage: &'static str,
    calc: Option<Calculator>,
    center: [f64; 3],
    radius: f32,
    fire: bool,
    interaction: BlockInteraction,
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if d < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / d, v[1] / d, v[2] / d] }
}

/// `Level.isInWorldBounds`.
fn in_world_bounds(p: Pos) -> bool {
    (world::MIN_Y..=world::MAX_Y).contains(&p.y)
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
    fn rule_on(&self, rule: &str, default: bool) -> bool {
        self.p.data.settings.game_rule(rule).map_or(default, |v| v == "true")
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
        // `Explosion.getIndirectSourceEntity`: primed TNT's owner; the simulator's other entities
        // have none.
        let by_player =
            source.is_some_and(|i| matches!(self.entities[i].kind, EntityKind::PrimedTnt { by_player: true, .. }));
        // `DamageSources.explosion(source, indirect)`.
        let damage = damage.unwrap_or(if by_player && source.is_some() {
            "minecraft:player_explosion"
        } else {
            "minecraft:explosion"
        });
        let b = Boom { source, by_player, damage, calc, center: at, radius, fire, interaction };
        self.explode_now(&b);
        // The packets that tell players of the explosion, and its sound and particles, only show.
    }

    /// `ServerExplosion.explode`.
    fn explode_now(&mut self, b: &Boom) {
        let center = Pos::new(b.center[0].floor() as i32, b.center[1].floor() as i32, b.center[2].floor() as i32);
        // `gameEvent(EXPLODE)`: sculk sensors would hear it.
        self.note_listeners(center);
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

    /// Notes sculk sensors that may hear an explosion at `pos`, which the simulator does not copy.
    fn note_listeners(&mut self, pos: Pos) {
        for x in -16..=16 {
            for y in -16..=16 {
                for z in -16..=16 {
                    let at = Pos::new(pos.x + x, pos.y + y, pos.z + z);
                    let s = self.get(at);
                    if self.p.has_flag(s, flags::SIGNAL_SOURCE) && self.p.info(s).is_a("SculkSensorBlock") {
                        self.note(at, "a sculk sensor may hear an explosion; vibrations are not simulated");
                    }
                }
            }
        }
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
    /// has its own rule.
    fn entity_block_resistance(&self, i: usize, pos: Pos, s: StateId, resistance: f32) -> f32 {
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
                        if !in_world_bounds(pos) {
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

    /// `ServerExplosion.shouldAffectBlocklikeEntities`: no wind charges explode in the simulator.
    fn affects_blocklike(&self, b: &Boom) -> bool {
        self.rule_on("mob_griefing", true) || b.interaction.affects_blocklike()
    }

    /// `ServerExplosion.canTriggerBlocks`: only a wind charge's burst triggers blocks.
    fn can_trigger_blocks(&self, b: &Boom) -> bool {
        b.interaction == BlockInteraction::TriggerBlock
    }

    /// `ServerExplosion.hurtEntities`: every entity near enough is hurt and pushed by how much of
    /// it the centre sees. Damage to mobs and players is not simulated; items take it.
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
        found.retain(|&i| Some(i) != b.source);
        let blocklike = self.affects_blocklike(b);
        for i in found {
            // `ignoreExplosion`: items stay out of explosions that leave blocks be.
            if matches!(self.entities[i].kind, EntityKind::Item { .. }) && !blocklike {
                continue;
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
            // `shouldDamageEntity` and `getKnockbackMultiplier`: only a wind charge's differ.
            let wind = matches!(b.calc, Some(Calculator::WindCharge));
            let knockback_multiplier = if wind { 1.22f32 } else { 1.0f32 };
            let exposure = self.seen_percent(b.center, i);
            // `getEntityDamageAmount`, then `hurtServer`: items lose health, falling blocks and
            // primed TNT take no damage.
            let d = dist_sqr(self.entities[i].pos).sqrt() / dr;
            let pow = (1.0 - d) * exposure as f64;
            let amount = ((pow * pow + pow) / 2.0 * 7.0 * dr + 1.0) as f32;
            if !wind {
                self.hurt(i, b.damage, amount);
            }
            let knockback_power = (1.0 - dist) * exposure as f64 * knockback_multiplier as f64 * (1.0 - 0.0);
            let knockback = direction.map(|v| v * knockback_power);
            // `pushFromExplosion`.
            if knockback.iter().all(|v| v.is_finite()) {
                let v = &mut self.entities[i].vel;
                *v = [v[0] + knockback[0], v[1] + knockback[1], v[2] + knockback[2]];
            }
            // `Entity.onExplosionHit` does nothing for these entities.
        }
    }

    /// `ServerExplosion.getSeenPercent`: the share of points spread over the entity's box from
    /// which a straight line to the centre meets no block.
    pub(crate) fn seen_percent(&self, center: [f64; 3], i: usize) -> f32 {
        let bb = self.entities[i].aabb();
        let xs = 1.0 / ((bb[3] - bb[0]) * 2.0 + 1.0);
        let ys = 1.0 / ((bb[4] - bb[1]) * 2.0 + 1.0);
        let zs = 1.0 / ((bb[5] - bb[2]) * 2.0 + 1.0);
        let x_offset = (1.0 - (1.0 / xs).floor() * xs) / 2.0;
        let z_offset = (1.0 - (1.0 / zs).floor() * zs) / 2.0;
        if xs < 0.0 || ys < 0.0 || zs < 0.0 {
            return 0.0;
        }
        let ctx = self.coll_ctx(i);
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
                    if self.clip(from, center, ClipBlock::Collider, ClipFluid::None, &ctx).is_none() {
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
        let mut dropped = false;
        for &pos in targets.iter() {
            let s = self.get(pos);
            dropped |= self.on_explosion_hit(b, pos, s);
        }
        if dropped {
            let at = Pos::new(b.center[0].floor() as i32, b.center[1].floor() as i32, b.center[2].floor() as i32);
            // `Block.popResource` for each merged stack draws where it appears from the level's
            // generator; the simulator records the drops by block and throws no items.
            self.note(at, "an explosion's drops are recorded, not thrown as items, so the game's draws for where they land are not made");
            if b.interaction == BlockInteraction::DestroyWithDecay {
                self.note(at, "an explosion's drops decay by chance in the game (explosion decay), which the simulator does not copy");
            }
        }
    }

    /// `BlockBehaviour.onExplosionHit` and the classes that override it. Returns whether the
    /// block dropped.
    fn on_explosion_hit(&mut self, b: &Boom, pos: Pos, s: StateId) -> bool {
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
                if trigger && self.bes.get(pos).is_some() {
                    let facing = self.p.dir(self.get(pos), P::Facing);
                    self.block_event(pos, self.block(self.get(pos)), 1, facing as i32);
                }
            }
            // `ButtonBlock.onExplosionHit`: `press`.
            "ButtonBlock" => {
                if trigger && !self.p.flag(s, P::Powered) {
                    self.set_block(pos, self.p.with_flag(s, P::Powered, true), flag::ALL);
                    self.attached_notify(s, pos);
                    let ticks = self.p.info(s).field_i64("ticksToStayPressed").unwrap_or(20) as i32;
                    self.schedule(pos, self.block(s), ticks, priority::NORMAL);
                }
            }
            // `CreakingHeartBlock.onExplosionHit`: the creaking it protects is not simulated.
            "CreakingHeartBlock" => {
                if self.bes.get(pos).is_some() && b.interaction.affects_blocklike() && b.by_player {
                    // `tryAwardExperience`.
                    if self.p.data.get(s, "natural") == Some("true") {
                        // RANDOM: `level.getRandom().nextIntBetweenInclusive(20, 24)`, the experience
                        // a natural creaking heart gives a player.
                        self.random.next_int_between(20, 24);
                        self.note(pos, "a creaking heart gives experience orbs, which are not simulated");
                    }
                }
            }
            // `DoorBlock.onExplosionHit`: `setOpen` on the lower half.
            "DoorBlock" => {
                if trigger && self.p.text(s, P::Half) == "lower" && by_wind && !self.p.flag(s, P::Powered) {
                    let open = !self.p.flag(s, P::Open);
                    self.set_block(pos, self.p.with_flag(s, P::Open, open), flag::CLIENTS | flag::IMMEDIATE);
                }
            }
            // `FenceGateBlock.onExplosionHit`.
            "FenceGateBlock" => {
                if trigger && !self.p.flag(s, P::Powered) {
                    let open = self.p.flag(s, P::Open);
                    self.set_block(pos, self.p.with_flag(s, P::Open, !open), flag::ALL);
                    // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the sound's pitch.
                    self.random.next_float();
                }
            }
            // `LeverBlock.onExplosionHit`: `pull`.
            "LeverBlock" => {
                if trigger {
                    let n = self.p.cycle(s, P::Powered);
                    self.set_block(pos, n, flag::ALL);
                    self.attached_notify(n, pos);
                }
            }
            // `TrapDoorBlock.onExplosionHit`: `toggle`.
            "TrapDoorBlock" if trigger && by_wind && !self.p.flag(s, P::Powered) => {
                let n = self.p.cycle(s, P::Open);
                self.set_block(pos, n, flag::CLIENTS);
                if self.p.flag(n, P::Waterlogged) {
                    self.schedule_water(pos);
                }
                // RANDOM: `level.getRandom().nextFloat() * 0.1F + 0.9F`, the sound's pitch.
                self.random.next_float();
            }
            // `BeehiveBlock.onExplosionHit` angers the bees near by after the block breaks; there
            // are none in the simulator.
            _ => {}
        }
        self.block_explosion_hit(b, pos, s)
    }

    /// `BlockBehaviour.onExplosionHit`: the block drops, unless it is TNT, and leaves air.
    /// Returns whether it dropped.
    fn block_explosion_hit(&mut self, b: &Boom, pos: Pos, s: StateId) -> bool {
        if self.is_air(s) || b.interaction == BlockInteraction::TriggerBlock {
            return false;
        }
        let tnt = self.p.kind(s) == Kind::Tnt;
        // `Block.dropFromExplosion`: TNT does not drop.
        let drops = !tnt;
        if drops {
            // `spawnAfterBreak`, then the loot table's drops, recorded as `destroyBlock` does.
            let info = self.p.info(s);
            let (infested, xp) = (info.is_a("InfestedBlock"), XP_BLOCKS.iter().any(|c| info.is_a(c)));
            if infested {
                self.note(pos, "an infested block lets out a silverfish, which is not simulated");
            }
            if b.by_player && xp {
                self.note(pos, "a player's explosion breaks a block that drops experience, whose amount the game draws and the simulator does not");
            }
            self.drop_at(pos, s);
        }
        self.set_block(pos, self.air(), flag::ALL);
        if tnt {
            self.tnt_was_exploded(pos, b.by_player);
        }
        drops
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

/// Block classes whose `spawnAfterBreak` draws experience for a player's explosion.
const XP_BLOCKS: &[&str] = &[
    "DropExperienceBlock",
    "RedStoneOreBlock",
    "SculkBlock",
    "SculkCatalystBlock",
    "SculkSensorBlock",
    "SculkShriekerBlock",
    "SpawnerBlock",
];

/// `HashMap.TREEIFY_THRESHOLD`, `UNTREEIFY_THRESHOLD` and `MIN_TREEIFY_CAPACITY`.
const TREEIFY: usize = 8;
const UNTREEIFY: usize = 6;
const MIN_TREEIFY_CAPACITY: usize = 64;

/// A node of `HashMap`: a plain `Node`, or a `TreeNode` when `tree` is set.
#[derive(Clone, Debug)]
struct Node {
    pos: Pos,
    hash: i32,
    next: Option<usize>,
    prev: Option<usize>,
    parent: Option<usize>,
    left: Option<usize>,
    right: Option<usize>,
    red: bool,
    tree: bool,
}

/// `HashSet<BlockPos>` as `java.util.HashMap` keeps it, so that it lists its positions in the
/// game's order: buckets by spread hash, bins of nine or more grown into red-black trees, and
/// the bins split on each doubling.
#[derive(Default)]
pub(crate) struct PosSet {
    table: Vec<Option<usize>>,
    nodes: Vec<Node>,
    size: usize,
    threshold: usize,
    /// Two positions with the same hash met in a tree bin, where the game orders them by
    /// `System.identityHashCode`.
    pub(crate) tied: bool,
}

/// `HashMap.hash` of `Vec3i.hashCode`.
fn spread(p: Pos) -> i32 {
    let h = (p.y.wrapping_add(p.z.wrapping_mul(31))).wrapping_mul(31).wrapping_add(p.x);
    h ^ ((h as u32) >> 16) as i32
}

impl PosSet {
    fn index(&self, hash: i32) -> usize {
        (hash as u32 as usize) & (self.table.len() - 1)
    }

    fn new_node(&mut self, pos: Pos, hash: i32, next: Option<usize>, tree: bool) -> usize {
        self.nodes.push(Node { pos, hash, next, prev: None, parent: None, left: None, right: None, red: false, tree });
        self.nodes.len() - 1
    }

    /// `HashSet.add`, as `HashMap.putVal`.
    pub(crate) fn add(&mut self, pos: Pos) -> bool {
        let hash = spread(pos);
        if self.table.is_empty() {
            self.resize();
        }
        let i = self.index(hash);
        match self.table[i] {
            None => {
                let n = self.new_node(pos, hash, None, false);
                self.table[i] = Some(n);
            }
            Some(first) => {
                if self.nodes[first].hash == hash && self.nodes[first].pos == pos {
                    return false;
                }
                if self.nodes[first].tree {
                    if self.put_tree_val(first, hash, pos) {
                        return false;
                    }
                } else {
                    let mut p = first;
                    let mut bin_count = 0;
                    loop {
                        match self.nodes[p].next {
                            None => {
                                let n = self.new_node(pos, hash, None, false);
                                self.nodes[p].next = Some(n);
                                if bin_count >= TREEIFY - 1 {
                                    self.treeify_bin(hash);
                                }
                                break;
                            }
                            Some(e) => {
                                if self.nodes[e].hash == hash && self.nodes[e].pos == pos {
                                    return false;
                                }
                                p = e;
                            }
                        }
                        bin_count += 1;
                    }
                }
            }
        }
        self.size += 1;
        if self.size > self.threshold {
            self.resize();
        }
        true
    }

    /// The positions in iteration order, as `new ObjectArrayList<>(set)` lists them.
    pub(crate) fn list(&self) -> Vec<Pos> {
        let mut out = Vec::with_capacity(self.size);
        for &head in &self.table {
            let mut e = head;
            while let Some(n) = e {
                out.push(self.nodes[n].pos);
                e = self.nodes[n].next;
            }
        }
        out
    }

    /// `HashMap.resize`.
    fn resize(&mut self) {
        let old_cap = self.table.len();
        let (new_cap, new_thr) = if old_cap > 0 { (old_cap * 2, self.threshold * 2) } else { (16, 12) };
        self.threshold = new_thr;
        let old = std::mem::replace(&mut self.table, vec![None; new_cap]);
        for (j, head) in old.into_iter().enumerate() {
            let Some(e) = head else { continue };
            if self.nodes[e].next.is_none() {
                let i = self.index(self.nodes[e].hash);
                self.table[i] = Some(e);
            } else if self.nodes[e].tree {
                self.split(e, j, old_cap);
            } else {
                let (mut lo, mut hi) = (Vec::new(), Vec::new());
                let mut c = Some(e);
                while let Some(n) = c {
                    c = self.nodes[n].next;
                    if (self.nodes[n].hash as u32 as usize) & old_cap == 0 { lo.push(n) } else { hi.push(n) }
                }
                self.table[j] = self.link(&lo);
                self.table[j + old_cap] = self.link(&hi);
            }
        }
    }

    /// Chains `nodes` by `next`, in order; the head.
    fn link(&mut self, nodes: &[usize]) -> Option<usize> {
        for w in nodes.windows(2) {
            self.nodes[w[0]].next = Some(w[1]);
        }
        if let Some(&last) = nodes.last() {
            self.nodes[last].next = None;
        }
        nodes.first().copied()
    }

    /// `HashMap.treeifyBin`: a small table grows instead.
    fn treeify_bin(&mut self, hash: i32) {
        if self.table.len() < MIN_TREEIFY_CAPACITY {
            self.resize();
            return;
        }
        let i = self.index(hash);
        let Some(head) = self.table[i] else { return };
        let mut prev = None;
        let mut e = Some(head);
        while let Some(n) = e {
            let node = &mut self.nodes[n];
            node.tree = true;
            node.prev = prev;
            node.parent = None;
            node.left = None;
            node.right = None;
            prev = Some(n);
            e = node.next;
        }
        self.treeify(head);
    }

    /// `TreeNode.treeify`, from the bin's head along `next`.
    fn treeify(&mut self, head: usize) {
        let mut root: Option<usize> = None;
        let mut x = Some(head);
        while let Some(xn) = x {
            let next = self.nodes[xn].next;
            self.nodes[xn].left = None;
            self.nodes[xn].right = None;
            match root {
                None => {
                    self.nodes[xn].parent = None;
                    self.nodes[xn].red = false;
                    root = Some(xn);
                }
                Some(r) => {
                    let h = self.nodes[xn].hash;
                    let mut p = r;
                    loop {
                        let ph = self.nodes[p].hash;
                        let dir = if ph > h {
                            -1
                        } else if ph < h {
                            1
                        } else {
                            self.tie_break()
                        };
                        let child = if dir <= 0 { self.nodes[p].left } else { self.nodes[p].right };
                        match child {
                            Some(c) => p = c,
                            None => {
                                self.nodes[xn].parent = Some(p);
                                if dir <= 0 {
                                    self.nodes[p].left = Some(xn);
                                } else {
                                    self.nodes[p].right = Some(xn);
                                }
                                root = Some(self.balance_insertion(r, xn));
                                break;
                            }
                        }
                    }
                }
            }
            x = next;
        }
        if let Some(r) = root {
            self.move_root_to_front(r);
        }
    }

    /// `HashMap.tieBreakOrder` for two positions with the same hash: the game compares identity
    /// hash codes, which no copy can follow.
    fn tie_break(&mut self) -> i32 {
        self.tied = true;
        -1
    }

    /// Whether the subtree at `p` holds `pos` (`TreeNode.find`).
    fn find(&self, p: Option<usize>, hash: i32, pos: Pos) -> bool {
        let Some(n) = p else { return false };
        let node = &self.nodes[n];
        node.hash == hash && node.pos == pos || self.find(node.left, hash, pos) || self.find(node.right, hash, pos)
    }

    /// `TreeNode.putTreeVal`: true when the position was there already. The new node follows its
    /// parent in the bin's `next` order.
    fn put_tree_val(&mut self, root: usize, h: i32, pos: Pos) -> bool {
        let mut searched = false;
        let mut p = root;
        loop {
            let ph = self.nodes[p].hash;
            let dir = if ph > h {
                -1
            } else if ph < h {
                1
            } else if self.nodes[p].pos == pos {
                return true;
            } else {
                if !searched {
                    searched = true;
                    if self.find(self.nodes[p].left, h, pos) || self.find(self.nodes[p].right, h, pos) {
                        return true;
                    }
                }
                self.tie_break()
            };
            let xp = p;
            let child = if dir <= 0 { self.nodes[p].left } else { self.nodes[p].right };
            match child {
                Some(c) => p = c,
                None => {
                    let xpn = self.nodes[xp].next;
                    let x = self.new_node(pos, h, xpn, true);
                    if dir <= 0 {
                        self.nodes[xp].left = Some(x);
                    } else {
                        self.nodes[xp].right = Some(x);
                    }
                    self.nodes[xp].next = Some(x);
                    self.nodes[x].parent = Some(xp);
                    self.nodes[x].prev = Some(xp);
                    if let Some(n) = xpn {
                        self.nodes[n].prev = Some(x);
                    }
                    let r = self.balance_insertion(root, x);
                    self.move_root_to_front(r);
                    return false;
                }
            }
        }
    }

    /// `TreeNode.moveRootToFront`.
    fn move_root_to_front(&mut self, root: usize) {
        let index = self.index(self.nodes[root].hash);
        let first = self.table[index];
        if first != Some(root) {
            self.table[index] = Some(root);
            let rp = self.nodes[root].prev;
            let rn = self.nodes[root].next;
            if let Some(n) = rn {
                self.nodes[n].prev = rp;
            }
            if let Some(p) = rp {
                self.nodes[p].next = rn;
            }
            if let Some(f) = first {
                self.nodes[f].prev = Some(root);
            }
            self.nodes[root].next = first;
            self.nodes[root].prev = None;
        }
    }

    /// `TreeNode.split` on a resize: the bin's nodes go to the low or high bin in order; a bin of
    /// six or fewer becomes a list again, and a part that lost nodes is grown into a tree anew.
    fn split(&mut self, head: usize, index: usize, bit: usize) {
        let (mut lo, mut hi) = (Vec::new(), Vec::new());
        let mut e = Some(head);
        while let Some(n) = e {
            e = self.nodes[n].next;
            if (self.nodes[n].hash as u32 as usize) & bit == 0 { lo.push(n) } else { hi.push(n) }
        }
        for (part, at, other) in [(&lo, index, !hi.is_empty()), (&hi, index + bit, !lo.is_empty())] {
            if part.is_empty() {
                continue;
            }
            let head = self.link(part);
            let mut prev = None;
            for &n in part.iter() {
                self.nodes[n].prev = prev;
                prev = Some(n);
            }
            self.table[at] = head;
            if part.len() <= UNTREEIFY {
                // `untreeify`: plain nodes in the same order.
                for &n in part.iter() {
                    self.nodes[n].tree = false;
                }
            } else if other {
                self.treeify(part[0]);
            }
        }
    }

    /// `TreeNode.balanceInsertion`.
    fn balance_insertion(&mut self, mut root: usize, mut x: usize) -> usize {
        self.nodes[x].red = true;
        loop {
            let Some(mut xp) = self.nodes[x].parent else {
                self.nodes[x].red = false;
                return x;
            };
            let xpp = match self.nodes[xp].parent {
                Some(g) if self.nodes[xp].red => g,
                _ => return root,
            };
            let mut xpp = Some(xpp);
            let g = xpp.expect("grandparent");
            let xppl = self.nodes[g].left;
            if Some(xp) == xppl {
                let xppr = self.nodes[g].right;
                if let Some(u) = xppr.filter(|&u| self.nodes[u].red) {
                    self.nodes[u].red = false;
                    self.nodes[xp].red = false;
                    self.nodes[g].red = true;
                    x = g;
                } else {
                    if Some(x) == self.nodes[xp].right {
                        x = xp;
                        root = self.rotate_left(root, x);
                        let p = self.nodes[x].parent;
                        xpp = p.and_then(|p| self.nodes[p].parent);
                        if let Some(p) = p {
                            xp = p;
                        }
                        if p.is_none() {
                            continue;
                        }
                    }
                    self.nodes[xp].red = false;
                    if let Some(g) = xpp {
                        self.nodes[g].red = true;
                        root = self.rotate_right(root, g);
                    }
                }
            } else {
                if let Some(u) = xppl.filter(|&u| self.nodes[u].red) {
                    self.nodes[u].red = false;
                    self.nodes[xp].red = false;
                    self.nodes[g].red = true;
                    x = g;
                } else {
                    if Some(x) == self.nodes[xp].left {
                        x = xp;
                        root = self.rotate_right(root, x);
                        let p = self.nodes[x].parent;
                        xpp = p.and_then(|p| self.nodes[p].parent);
                        if let Some(p) = p {
                            xp = p;
                        }
                        if p.is_none() {
                            continue;
                        }
                    }
                    self.nodes[xp].red = false;
                    if let Some(g) = xpp {
                        self.nodes[g].red = true;
                        root = self.rotate_left(root, g);
                    }
                }
            }
        }
    }

    /// `TreeNode.rotateLeft`.
    fn rotate_left(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(r) = self.nodes[p].right {
            let rl = self.nodes[r].left;
            self.nodes[p].right = rl;
            if let Some(rl) = rl {
                self.nodes[rl].parent = Some(p);
            }
            let pp = self.nodes[p].parent;
            self.nodes[r].parent = pp;
            match pp {
                None => {
                    root = r;
                    self.nodes[r].red = false;
                }
                Some(pp) if self.nodes[pp].left == Some(p) => self.nodes[pp].left = Some(r),
                Some(pp) => self.nodes[pp].right = Some(r),
            }
            self.nodes[r].left = Some(p);
            self.nodes[p].parent = Some(r);
        }
        root
    }

    /// `TreeNode.rotateRight`.
    fn rotate_right(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(l) = self.nodes[p].left {
            let lr = self.nodes[l].right;
            self.nodes[p].left = lr;
            if let Some(lr) = lr {
                self.nodes[lr].parent = Some(p);
            }
            let pp = self.nodes[p].parent;
            self.nodes[l].parent = pp;
            match pp {
                None => {
                    root = l;
                    self.nodes[l].red = false;
                }
                Some(pp) if self.nodes[pp].right == Some(p) => self.nodes[pp].right = Some(l),
                Some(pp) => self.nodes[pp].left = Some(l),
            }
            self.nodes[l].right = Some(p);
            self.nodes[p].parent = Some(l);
        }
        root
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
        assert!(set.nodes.iter().any(|n| n.tree), "a bin grew into a tree");
        shuffle(&mut list, &mut LegacyRandom::new(42));
        assert_eq!(&list, shuffled);
    }
}

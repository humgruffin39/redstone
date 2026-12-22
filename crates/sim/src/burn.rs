//! What blocks and fluids do to an entity besides moving it: fire and lava set it alight and
//! burn it, water puts it out, cactus pricks it. Items have five health and are gone when it runs
//! out; items whose `DAMAGE_RESISTANT` component covers fire, as netherite's does, never burn.
//! Effects found while walking the touched blocks are gathered by step and applied after the walk
//! in a fixed order, as `InsideBlockEffectApplier.StepBasedCollector` does.

use crate::Sim;
use crate::entity::EntityKind;
use crate::vibration::{Context, GameEvent, Source};
use rdk_core::Pos;

/// `InsideBlockEffectType`, in its apply order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Freeze,
    ClearFreeze,
    FireIgnite,
    LavaIgnite,
    Extinguish,
}

const ORDER: [Effect; 5] = [Effect::Freeze, Effect::ClearFreeze, Effect::FireIgnite, Effect::LavaIgnite, Effect::Extinguish];

/// Something done to the entity once the walk is over.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Act {
    Effect(Effect),
    Hurt(&'static str, f32),
    LavaHurt,
    /// `LayeredCauldronBlock.handleEntityOnFireInside` for the cauldron as the entity found it.
    Douse(Pos, rdk_core::data::StateId),
    /// `PowderSnowBlock.entityInside`'s melting by a burning entity.
    Melt(Pos),
}

/// `InsideBlockEffectApplier.StepBasedCollector`.
#[derive(Default)]
pub(crate) struct Effects {
    step: Option<i32>,
    now: Vec<Effect>,
    before: Vec<(Effect, Act)>,
    after: Vec<(Effect, Act)>,
    done: Vec<Act>,
}

impl Effects {
    pub(crate) fn advance(&mut self, step: i32) {
        if self.step != Some(step) {
            self.step = Some(step);
            self.flush();
        }
    }

    pub(crate) fn apply(&mut self, e: Effect) {
        if !self.now.contains(&e) {
            self.now.push(e);
        }
    }

    pub(crate) fn run_before(&mut self, e: Effect, act: Act) {
        self.before.push((e, act));
    }

    pub(crate) fn run_after(&mut self, e: Effect, act: Act) {
        self.after.push((e, act));
    }

    fn flush(&mut self) {
        for e in ORDER {
            let mut k = 0;
            while k < self.before.len() {
                if self.before[k].0 == e {
                    let (_, act) = self.before.remove(k);
                    self.done.push(act);
                } else {
                    k += 1;
                }
            }
            if let Some(k) = self.now.iter().position(|&x| x == e) {
                self.now.remove(k);
                self.done.push(Act::Effect(e));
            }
            let mut k = 0;
            while k < self.after.len() {
                if self.after[k].0 == e {
                    let (_, act) = self.after.remove(k);
                    self.done.push(act);
                } else {
                    k += 1;
                }
            }
        }
    }

    /// `applyAndClear`.
    pub(crate) fn finish(mut self) -> Vec<Act> {
        self.flush();
        self.done
    }
}

/// Damage types in `minecraft:is_fire` among those the simulator deals (`DamageTypeTagsProvider`).
pub(crate) fn is_fire(source: &str) -> bool {
    matches!(
        source,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:campfire"
            | "minecraft:hot_floor"
            | "minecraft:fireball"
            | "minecraft:unattributed_fireball"
    )
}

impl Sim {
    fn resists(&self, i: usize, source: &str) -> bool {
        match &self.entities[i].kind {
            EntityKind::Item { stack, .. } => {
                self.p.data.item(&stack.item).is_some_and(|it| it.resists.iter().any(|r| r == source))
            }
            _ => false,
        }
    }

    /// `ItemEntity.fireImmune`: an item resisting `in_fire` never catches fire. Primed TNT's
    /// entity type is `fireImmune`.
    pub(crate) fn fire_immune(&self, i: usize) -> bool {
        if let EntityKind::Living(l) = &self.entities[i].kind {
            return l.info.fire_immune || self.is_mob(i) && self.mob_kind(i).fire_immune(self, i);
        }
        matches!(
            self.entities[i].kind,
            EntityKind::PrimedTnt { .. } | EntityKind::AreaEffectCloud(_) | EntityKind::EndCrystal { .. }
        ) || self.resists(i, "minecraft:in_fire")
    }

    /// `Entity.isOnFire` on the server; a wither skull and a shulker bullet never say they burn.
    pub(crate) fn on_fire(&self, i: usize) -> bool {
        if matches!(self.entities[i].kind, EntityKind::WitherSkull { .. } | EntityKind::ShulkerBullet(_)) {
            return false;
        }
        !self.fire_immune(i) && self.entities[i].fire > 0
    }

    /// Sets an entity's `Fire` ticks, as `/data` would, for checks.
    #[doc(hidden)]
    pub fn set_entity_fire(&mut self, uid: u64, ticks: i32) {
        if let Some(e) = self.entities.iter_mut().find(|e| e.uid == uid) {
            e.fire = ticks;
        }
    }

    /// `setRemainingFireTicks`: at most 1 for a player whose abilities make it invulnerable.
    pub(crate) fn set_fire_ticks(&mut self, i: usize, ticks: i32) {
        self.entities[i].fire = if self.abilities_invulnerable(i) { ticks.min(1) } else { ticks };
    }

    /// `Entity.igniteForTicks`, and `LivingEntity`'s, scaled by `burning_time`.
    pub(crate) fn ignite(&mut self, i: usize, ticks: i32) {
        if self.is_living(i) {
            self.ignite_living(i, ticks);
            return;
        }
        if self.entities[i].fire < ticks {
            self.entities[i].fire = ticks;
        }
    }

    /// `Entity.hurtServer`: items, boats and shulker bullets take damage among the entities the
    /// simulator moves, and attached entities break; a minecart takes it too, though the
    /// simulator does not count it.
    pub(crate) fn hurt(&mut self, i: usize, source: &'static str, amount: f32) -> bool {
        self.hurt_by(i, source, amount, None)
    }

    /// `Entity.hurt` with a full damage source: a living entity reads all of it, the others only
    /// what `getEntity` is.
    pub(crate) fn hurt_with(&mut self, i: usize, src: &crate::living::DamageSource, amount: f32) -> bool {
        if self.entities[i].stand_in {
            return self.with_original(i, |s, j| s.hurt_with(j, src, amount)).unwrap_or(false);
        }
        if self.has_other_levels() {
            // A `DamageSource` holds the entities themselves, whichever level they are in.
            for uid in [src.causing, src.direct].into_iter().flatten() {
                self.meet(uid);
            }
        }
        if self.is_living(i) {
            return self.living_hurt(i, src, amount);
        }
        if matches!(self.entities[i].kind, EntityKind::Minecart(_)) {
            return self.minecart_hurt(i, src, amount);
        }
        self.hurt_by(i, src.kind, amount, src.causing.map(Source::Entity))
    }

    /// `Item.onDestroyed` of item entity `i`: a block's item spills its `container` and a bundle
    /// its contents where it was (`ItemUtils.onContainerDestroyed`).
    fn item_destroyed(&mut self, i: usize) {
        let at = self.entities[i].pos;
        let EntityKind::Item { stack, .. } = &self.entities[i].kind else { return };
        let mut st = stack.clone();
        let info = self.p.data.item(&st.item);
        let key = if st.item.ends_with("bundle") {
            "minecraft:bundle_contents"
        } else if info.is_some_and(|it| it.block.is_some()) {
            "minecraft:container"
        } else {
            return;
        };
        let held = self.contents_of(&st, key);
        if held.is_empty() {
            return;
        }
        crate::loot::remove_component(&mut st, key);
        if let EntityKind::Item { stack, .. } = &mut self.entities[i].kind {
            *stack = st;
        }
        for s in held.into_iter().flatten().filter(|s| s.count > 0) {
            // No default pickup delay: it can be picked up at once.
            self.spawn_item(at, s, 0);
        }
    }

    /// A hurt from a damage source of `kind` whose direct entity is `direct` and whose
    /// `getEntity` is `causing`.
    pub(crate) fn hurt_from(
        &mut self,
        i: usize,
        kind: &'static str,
        amount: f32,
        direct: Option<u64>,
        causing: Option<u64>,
    ) -> bool {
        self.hurt_with(i, &crate::living::DamageSource { kind, direct, causing, at: None }, amount)
    }

    /// `hurtServer` from a damage source whose `getEntity` is `by`.
    pub(crate) fn hurt_by(&mut self, i: usize, source: &'static str, amount: f32, by: Option<Source>) -> bool {
        if self.is_living(i) {
            let uid = match by {
                Some(Source::Entity(u)) => Some(u),
                _ => None,
            };
            return self.living_hurt(i, &crate::living::DamageSource { kind: source, direct: uid, causing: uid, at: None }, amount);
        }
        if matches!(self.entities[i].kind, EntityKind::Attached(_)) {
            return self.attached_hurt(i, source, by);
        }
        if self.entities[i].alive && matches!(self.entities[i].kind, EntityKind::Boat(_)) {
            let uid = match by {
                Some(Source::Entity(u)) => Some(u),
                _ => None,
            };
            return self.boat_hurt(i, source, uid, amount);
        }
        match self.entities[i].kind {
            // `ExperienceOrb.hurtServer`; it is not fire immune.
            EntityKind::ExperienceOrb { .. } => return !self.kept_from_harm(i, source, by) && self.orb_hurt(i, amount),
            EntityKind::EndCrystal { .. } => {
                let by = match by {
                    Some(Source::Entity(u)) => Some(u),
                    _ => None,
                };
                return self.crystal_hurt(i, source, by);
            }
            // `LightningBolt`, `AreaEffectCloud`, `EvokerFangs`, `OminousItemSpawner`, `Marker`,
            // `Interaction` and `Display` take no damage.
            _ => {}
        }
        if matches!(self.entities[i].kind, EntityKind::Minecart(_)) {
            let uid = match by {
                Some(Source::Entity(u)) => Some(u),
                _ => None,
            };
            let src = crate::living::DamageSource { kind: source, direct: uid, causing: uid, at: None };
            return self.minecart_hurt(i, &src, amount);
        }
        if matches!(self.entities[i].kind, EntityKind::ShulkerBullet(_)) {
            // `ShulkerBullet.hurtServer`: any damage destroys it, even once it is gone.
            self.bullet_destroy(i);
            return true;
        }
        if !self.entities[i].alive || !matches!(self.entities[i].kind, EntityKind::Item { .. }) {
            return false;
        }
        if self.kept_from_harm(i, source, by) || is_fire(source) && self.fire_immune(i) || self.resists(i, source) {
            return false;
        }
        // `MOB_GRIEFING` off keeps mobs from hurting items.
        if let Some(Source::Entity(u)) = by
            && self.index_of(u).is_some_and(|j| self.is_mob(j))
            && !self.rule_on("mob_griefing", true)
        {
            return false;
        }
        // `ItemEntity.hurtServer`: the damage, its game event, then `Item.onDestroyed`.
        let e = &mut self.entities[i];
        e.health = (e.health as f32 - amount) as i32;
        let (at, gone) = (e.pos, e.health <= 0);
        self.game_event(GameEvent::EntityDamage, at, Context::of(by, None));
        if gone {
            self.item_destroyed(i);
            self.entities[i].alive = false;
        }
        true
    }

    /// `shouldPlayLavaHurtSound` and not `isSilent`: an item that lasts hisses every ten ticks.
    fn lava_hisses(&self, i: usize) -> bool {
        let e = &self.entities[i];
        match &e.kind {
            EntityKind::Living(l) => !l.silent,
            EntityKind::Item { .. } => !e.silent && (e.health <= 0 || e.ticks.is_multiple_of(10)),
            _ => !e.silent,
        }
    }

    /// The `isInvulnerable` part of `Entity.isInvulnerableToBase`, for an item, an orb or a
    /// vehicle.
    pub(crate) fn kept_from_harm(&self, i: usize, source: &'static str, by: Option<Source>) -> bool {
        let src = crate::living::DamageSource { kind: source, direct: None, causing: None, at: None };
        (self.entities[i].invulnerable || self.entities[i].invulnerable_time > 0) && !src.is("minecraft:bypasses_invulnerability") && !self.creative(by)
    }

    /// The burning part of `Entity.baseTick`.
    pub(crate) fn burn_tick(&mut self, i: usize) {
        if self.entities[i].fire <= 0 {
            return;
        }
        if self.fire_immune(i) {
            self.entities[i].fire = self.entities[i].fire.min(0);
            return;
        }
        let in_lava = !self.entities[i].first_tick && self.entities[i].in_lava > 0.0;
        if self.entities[i].fire % 20 == 0 && !in_lava {
            self.hurt(i, "minecraft:on_fire", 1.0);
        }
        self.entities[i].fire -= 1;
    }

    /// `StepBasedCollector.applyAndClear` and the fire bookkeeping after it: rain puts the
    /// entity out (`isInRain`, `clearFire`).
    pub(crate) fn apply_effects(&mut self, i: usize, fx: Effects, fire_before: i32) {
        self.run_effects(i, fx);
        if self.is_in_rain(i) {
            self.entities[i].fire = self.entities[i].fire.min(0);
        }
        let lit_now = self.entities[i].fire > fire_before;
        if !self.on_fire(i) && !lit_now {
            // `getFireImmuneTicks`: a player stands in fire for 20 ticks before it burns.
            self.entities[i].fire = if self.is_player(i) { -20 } else { 0 };
        }
    }

    /// `StepBasedCollector.applyAndClear`.
    pub(crate) fn run_effects(&mut self, i: usize, fx: Effects) {
        for act in fx.finish() {
            if !self.is_alive(i) {
                break;
            }
            match act {
                // `InsideBlockEffectType.FREEZE`: in powder snow, freezing up to 140 ticks if it can.
                Act::Effect(Effect::Freeze) => {
                    if self.is_living(i) {
                        let can = self.can_freeze(i);
                        let l = self.living_mut(i);
                        l.in_powder_snow = true;
                        if can {
                            l.ticks_frozen = (l.ticks_frozen + 1).min(140);
                        }
                    }
                }
                Act::Effect(Effect::ClearFreeze) => {
                    if self.is_living(i) {
                        self.living_mut(i).ticks_frozen = 0;
                    }
                }
                Act::Effect(Effect::FireIgnite) => {
                    // `BaseFireBlock.fireIgnite`.
                    if !self.fire_immune(i) {
                        if self.entities[i].fire < 0 {
                            self.entities[i].fire += 1;
                        } else if self.is_player(i) {
                            // RANDOM: `level.getRandom().nextInt(1, 3)`, the fire ticks a player
                            // gains.
                            let add = self.random.next_int_range(1, 3);
                            self.set_fire_ticks(i, self.entities[i].fire + add);
                            let p = self.entities[i].block_pos();
                            self.chance(p, "how long a player in fire burns is drawn by chance");
                        }
                        if self.entities[i].fire >= 0 {
                            self.ignite(i, 160);
                        }
                    }
                }
                Act::Effect(Effect::LavaIgnite) => {
                    if !self.fire_immune(i) {
                        self.ignite(i, 300);
                    }
                }
                Act::Effect(Effect::Extinguish) => self.entities[i].fire = self.entities[i].fire.min(0),
                Act::Hurt(source, amount) => {
                    self.hurt(i, source, amount);
                }
                // `Entity.lavaHurt`: the burn sound's pitch is drawn when it hurts.
                Act::LavaHurt => {
                    // `lavaHurt`: what is hurt and not silent hisses, its pitch drawn
                    // (`2.0F + random.nextFloat() * 0.4F`).
                    if !self.fire_immune(i) && self.hurt(i, "minecraft:lava", 4.0) && self.lava_hisses(i) {
                        self.entities[i].random.next_float();
                    }
                }
                Act::Douse(p, s) => {
                    if self.on_fire(i) && self.may_interact(i, p) {
                        self.cauldron_douse(p, s);
                    }
                }
                Act::Melt(p) => {
                    if self.on_fire(i)
                        && (self.is_player(i) || self.rule_on("mob_griefing", true))
                        && self.may_interact(i, p)
                    {
                        self.destroy_block(p, false, crate::level::UPDATE_LIMIT);
                    }
                }
            }
        }
    }

    /// `Entity.mayInteract`, with `Projectile.mayInteract`: a projectile acts for its owner, and
    /// one a mob owns only when mobs may grief; a player only inside the world border. Spawn
    /// protection is not copied.
    pub(crate) fn may_interact(&self, i: usize, pos: Pos) -> bool {
        if !crate::projectile::is_projectile(&self.entities[i]) {
            return !self.is_player(i) || self.border.contains_block(pos);
        }
        match self.projectile_owner(i) {
            None => true,
            Some(o) if self.is_player(o) => self.border.contains_block(pos),
            Some(_) => self.rule_on("mob_griefing", true),
        }
    }

    /// `HoneyBlock.entityInside`: an entity falling past a honey block's side slows to a slide.
    pub(crate) fn honey_inside(&mut self, i: usize, p: Pos) {
        let e = &self.entities[i];
        let old = |dy: f64| dy / 0.98f32 as f64 + 0.08;
        if e.on_ground || e.pos[1] > p.y as f64 + 0.9375 - 1.0e-7 || old(e.vel[1]) >= -0.08 {
            return;
        }
        let dx = (p.x as f64 + 0.5 - e.pos[0]).abs();
        let dz = (p.z as f64 + 0.5 - e.pos[2]).abs();
        let overlap = 0.4375 + (e.size().0 / 2.0) as f64;
        if !(dx + 1.0e-7 > overlap || dz + 1.0e-7 > overlap) {
            return;
        }
        let new_dy = (-0.05 - 0.08) * 0.98f32 as f64;
        let oy = old(e.vel[1]);
        let v = &mut self.entities[i].vel;
        if oy < -0.13 {
            let f = -0.05 / oy;
            *v = [v[0] * f, new_dy, v[2] * f];
        } else {
            v[1] = new_dy;
        }
        self.entities[i].fall_distance = 0.0;
        // `maybeDoSlideEffects`: a living entity, minecart, primed TNT or boat may sound and
        // show particles.
        let slides = self.is_living(i)
            || matches!(
                self.entities[i].kind,
                EntityKind::Minecart(_) | EntityKind::PrimedTnt { .. } | EntityKind::Boat(_)
            );
        if slides {
            // RANDOM: `random.nextInt(5)` twice on the level's generator, for the slide sound and
            // its particles.
            self.random.next_int(5);
            self.random.next_int(5);
            self.chance(p, "whether sliding down honey sounds and shows particles is drawn by chance");
        }
    }
}

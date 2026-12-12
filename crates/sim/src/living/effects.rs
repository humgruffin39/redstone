//! Mob effects: `MobEffectInstance` counting down, and what each `MobEffect` class does when it
//! ticks (`applyEffectTick`), starts, or adds attribute modifiers. The game keeps active effects in
//! a hash map keyed by the effect's identity, so the order several tick in is not fixed; the
//! simulator ticks them in registry order and notes it.

use super::damage::DamageSource;
use super::tables::EFFECTS;
use super::{Modifier, Operation};
use crate::Sim;

/// `MobEffectInstance`.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectInstance {
    pub id: &'static str,
    /// Ticks left, or -1 for ever.
    pub duration: i32,
    pub amplifier: i32,
    pub ambient: bool,
    pub visible: bool,
    pub show_icon: bool,
    /// `hiddenEffect`: a weaker, longer effect that takes over when this one ends.
    pub hidden: Option<Box<EffectInstance>>,
}

impl EffectInstance {
    pub fn new(id: &'static str, duration: i32, amplifier: i32) -> EffectInstance {
        EffectInstance {
            id,
            duration,
            amplifier: amplifier.clamp(0, 255),
            ambient: false,
            visible: true,
            show_icon: true,
            hidden: None,
        }
    }

    fn infinite(&self) -> bool {
        self.duration == -1
    }

    fn shorter_than(&self, o: &EffectInstance) -> bool {
        !self.infinite() && (self.duration < o.duration || o.infinite())
    }

    fn set_details_from(&mut self, o: &EffectInstance) {
        self.duration = o.duration;
        self.amplifier = o.amplifier;
        self.ambient = o.ambient;
        self.visible = o.visible;
        self.show_icon = o.show_icon;
    }

    /// `MobEffectInstance.update`.
    fn update(&mut self, take: &EffectInstance) -> bool {
        let mut changed = false;
        if take.amplifier > self.amplifier {
            if take.shorter_than(self) {
                let prev = self.hidden.take();
                let mut h = self.clone();
                h.hidden = prev;
                self.hidden = Some(Box::new(h));
            }
            self.amplifier = take.amplifier;
            self.duration = take.duration;
            changed = true;
        } else if self.shorter_than(take) {
            if take.amplifier == self.amplifier {
                self.duration = take.duration;
                changed = true;
            } else if let Some(h) = &mut self.hidden {
                h.update(take);
            } else {
                let mut h = take.clone();
                h.hidden = None;
                self.hidden = Some(Box::new(h));
            }
        }
        if !take.ambient && self.ambient || changed {
            self.ambient = take.ambient;
            changed = true;
        }
        if take.visible != self.visible {
            self.visible = take.visible;
            changed = true;
        }
        if take.show_icon != self.show_icon {
            self.show_icon = take.show_icon;
            changed = true;
        }
        changed
    }

    fn remaining(&self) -> bool {
        self.infinite() || self.duration > 0
    }

    /// `tickDownDuration`.
    fn tick_down(&mut self) {
        if let Some(h) = &mut self.hidden {
            h.tick_down();
        }
        if !self.infinite() && self.duration != 0 {
            self.duration -= 1;
        }
    }

    /// `downgradeToHiddenEffect`.
    fn downgrade(&mut self) -> bool {
        if self.duration == 0
            && let Some(h) = self.hidden.take()
        {
            self.set_details_from(&h);
            self.hidden = h.hidden;
            return true;
        }
        false
    }
}

/// The registry index of an effect, which orders the active effects.
fn rank(id: &str) -> usize {
    EFFECTS.iter().position(|e| e.id == id).unwrap_or(usize::MAX)
}

fn class(id: &str) -> &'static str {
    EFFECTS.iter().find(|e| e.id == id).map_or("MobEffect", |e| e.class)
}

/// `MobEffect.shouldApplyEffectTickThisTick` of each class. Java's shifts take the count modulo 32.
fn should_apply(id: &str, tick: i32, amp: i32) -> bool {
    let every = |n: i32| {
        let interval = n.wrapping_shr(amp as u32);
        if interval > 0 { tick % interval == 0 } else { true }
    };
    match class(id) {
        "RegenerationMobEffect" => every(50),
        "PoisonMobEffect" => every(25),
        "WitherMobEffect" => every(40),
        "AbsorptionMobEffect" | "HungerMobEffect" | "BadOmenMobEffect" => true,
        "RaidOmenMobEffect" => tick == 1,
        c if c.starts_with("HealOrHarmMobEffect") || c == "SaturationMobEffect" => tick >= 1,
        _ => false,
    }
}

impl Sim {
    /// `MobEffect.addAttributeModifiers`: each template's modifier, its amount times the level.
    fn effect_add_modifiers(&mut self, i: usize, id: &str, amp: i32) {
        let Some(info) = EFFECTS.iter().find(|e| e.id == id) else { return };
        let l = self.living_mut(i);
        for (attr, mid, amount, op) in info.modifiers {
            if l.attributes.has(attr) {
                l.attributes.remove_modifier(attr, mid);
                let m = Modifier { id: mid.to_string(), amount: amount * (amp + 1) as f64, op: Operation::parse(op) };
                l.attributes.add_modifier(attr, m);
            }
        }
    }

    /// `MobEffect.removeAttributeModifiers`.
    fn effect_remove_modifiers(&mut self, i: usize, id: &str) {
        let Some(info) = EFFECTS.iter().find(|e| e.id == id) else { return };
        let l = self.living_mut(i);
        for (attr, mid, _, _) in info.modifiers {
            l.attributes.remove_modifier(attr, mid);
        }
    }

    /// `LivingEntity.canBeAffected`.
    fn can_be_affected(&self, i: usize, id: &str) -> bool {
        // The type's own `canBeAffected` first (spiders take no poison).
        if self.is_mob(i) && !self.mob_kind(i).can_be_affected(self, i, id) {
            return false;
        }
        let t = &self.living(i).id;
        let tagged = |tag: &str| super::type_in_tag(t, tag);
        if tagged("minecraft:immune_to_infested") {
            id != "minecraft:infested"
        } else if tagged("minecraft:immune_to_oozing") {
            id != "minecraft:oozing"
        } else if tagged("minecraft:ignores_poison_and_regen") {
            id != "minecraft:regeneration" && id != "minecraft:poison"
        } else {
            true
        }
    }

    /// `LivingEntity.addEffect`.
    pub(crate) fn living_add_effect(&mut self, i: usize, new: EffectInstance) -> bool {
        // `EnderDragon.addEffect` takes nothing.
        if self.is_mob(i) && !self.mob_kind(i).accepts_effects() {
            return false;
        }
        if !self.can_be_affected(i, new.id) {
            return false;
        }
        let id = new.id;
        let amp = new.amplifier;
        let l = self.living_mut(i);
        let changed = match l.effects.iter_mut().find(|e| e.id == id) {
            None => {
                let k = l.effects.iter().position(|e| rank(e.id) > rank(id)).unwrap_or(l.effects.len());
                l.effects.insert(k, new);
                // `onEffectAdded`, then `MobEffect.onEffectAdded`, whose sound draws nothing.
                self.effect_add_modifiers(i, id, amp);
                true
            }
            Some(e) => {
                if e.update(&new) {
                    let amp = e.amplifier;
                    self.effect_updated(i, id, amp);
                    true
                } else {
                    false
                }
            }
        };
        // `onEffectStarted`: absorption fills up.
        if class(id) == "AbsorptionMobEffect" {
            let l = self.living_mut(i);
            let v = l.absorption.max((4 * (1 + amp)) as f32);
            l.set_absorption(v);
        }
        changed
    }

    /// `onEffectUpdated(effect, true, source)`: the modifiers again at the new level.
    fn effect_updated(&mut self, i: usize, id: &str, amp: i32) {
        self.effect_remove_modifiers(i, id);
        self.effect_add_modifiers(i, id, amp);
        self.refresh_dirty_attributes(i);
    }

    /// `LivingEntity.removeEffect`.
    pub(crate) fn living_remove_effect(&mut self, i: usize, id: &str) -> bool {
        let l = self.living_mut(i);
        let Some(k) = l.effects.iter().position(|e| e.id == id) else { return false };
        l.effects.remove(k);
        self.effect_remove_modifiers(i, id);
        self.refresh_dirty_attributes(i);
        true
    }

    /// `LivingEntity.removeAllEffects`.
    pub(crate) fn living_remove_all_effects(&mut self, i: usize) -> bool {
        let ids: Vec<&'static str> = self.living(i).effects.iter().map(|e| e.id).collect();
        if ids.is_empty() {
            return false;
        }
        self.living_mut(i).effects.clear();
        for id in &ids {
            self.effect_remove_modifiers(i, id);
        }
        self.refresh_dirty_attributes(i);
        true
    }

    /// `LivingEntity.tickEffects` on the server.
    pub(crate) fn tick_effects(&mut self, i: usize) {
        let ids: Vec<&'static str> = self.living(i).effects.iter().map(|e| e.id).collect();
        if ids.len() > 1 {
            let p = self.entities[i].block_pos();
            self.note(p, "several mob effects tick in an order the game leaves to object identity; the simulator takes registry order");
        }
        for id in ids {
            if !self.entities[i].alive {
                return;
            }
            // An effect applying itself can clear the others (a totem); the game's iterator then
            // stops with `ConcurrentModificationException`.
            let Some(e) = self.living(i).effects.iter().find(|e| e.id == id).cloned() else { return };
            let keep = self.effect_tick_server(i, e);
            if !keep {
                let l = self.living_mut(i);
                if let Some(k) = l.effects.iter().position(|x| x.id == id) {
                    l.effects.remove(k);
                }
                // `onEffectsRemoved`.
                self.effect_remove_modifiers(i, id);
                self.refresh_dirty_attributes(i);
            }
        }
    }

    /// `MobEffectInstance.tickServer`: false once the effect is over.
    fn effect_tick_server(&mut self, i: usize, e: EffectInstance) -> bool {
        if !e.remaining() {
            return false;
        }
        let tick = if e.infinite() { self.entities[i].ticks as i32 } else { e.duration };
        if should_apply(e.id, tick, e.amplifier) && !self.apply_effect_tick(i, e.id, e.amplifier) {
            return false;
        }
        if !self.is_living(i) {
            return false;
        }
        let l = self.living_mut(i);
        let Some(cur) = l.effects.iter_mut().find(|x| x.id == e.id) else { return true };
        cur.tick_down();
        if cur.downgrade() {
            let amp = cur.amplifier;
            self.effect_updated(i, e.id, amp);
        }
        let l = self.living(i);
        l.effects.iter().find(|x| x.id == e.id).is_none_or(EffectInstance::remaining)
    }

    /// `MobEffect.applyEffectTick` of each class.
    fn apply_effect_tick(&mut self, i: usize, id: &str, amp: i32) -> bool {
        match class(id) {
            "RegenerationMobEffect" => {
                let l = self.living(i);
                if l.health < l.max_health() {
                    self.living_heal(i, 1.0);
                }
                true
            }
            "PoisonMobEffect" => {
                if self.living(i).health > 1.0 {
                    self.living_hurt(i, &DamageSource::of("minecraft:magic"), 1.0);
                }
                true
            }
            "WitherMobEffect" => {
                self.living_hurt(i, &DamageSource::of("minecraft:wither"), 1.0);
                true
            }
            "AbsorptionMobEffect" => self.living(i).absorption > 0.0,
            c if c.starts_with("HealOrHarmMobEffect") => {
                let harm = c.ends_with(":harm");
                let inverted = super::type_in_tag(&self.living(i).id, "minecraft:inverted_healing_and_harm");
                if harm == inverted {
                    self.living_heal(i, (4i32.wrapping_shl(amp as u32)).max(0) as f32);
                } else {
                    self.living_hurt(i, &DamageSource::of("minecraft:magic"), 6i32.wrapping_shl(amp as u32) as f32);
                }
                true
            }
            // Hunger, saturation and the omens act on players only.
            _ => true,
        }
    }

    /// `MobEffectUtil.addEffectToPlayersAround(level, source, position, radius, effect,
    /// displayEffectLimit)`: the survival players nearer than `radius` that lack as strong an
    /// effect lasting past the limit get a copy. Teams are not modelled, so no player is the
    /// source's ally. Returns them.
    pub(crate) fn add_effect_to_players_around(
        &mut self,
        at: [f64; 3],
        radius: f64,
        effect: &EffectInstance,
        display_limit: i32,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        for j in self.player_indices() {
            if self.is_creative(j) || self.is_spectator(j) {
                continue;
            }
            let p = self.entities[j].pos;
            let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
            if d >= radius * radius {
                continue;
            }
            let ok = match self.living(j).effect(effect.id) {
                None => true,
                // `getAmplifier() < amplifier || endsWithin(displayEffectLimit - 1)`.
                Some(e) => e.amplifier < effect.amplifier || e.duration != -1 && e.duration < display_limit,
            };
            if ok {
                out.push(j);
            }
        }
        for &j in &out {
            self.living_add_effect(j, effect.clone());
        }
        out
    }

    /// `LivingEntity.heal`.
    pub(crate) fn living_heal(&mut self, i: usize, amount: f32) {
        let l = self.living_mut(i);
        if l.health > 0.0 {
            let h = l.health + amount;
            l.set_health(h);
        }
    }

    /// `refreshDirtyAttributes` and `onAttributeUpdated`: health and absorption over a lowered
    /// maximum come down to it.
    pub(crate) fn refresh_dirty_attributes(&mut self, i: usize) {
        let l = self.living_mut(i);
        let dirty = std::mem::take(&mut l.attributes.dirty);
        for id in dirty {
            match id {
                "minecraft:max_health" => {
                    let max = l.max_health();
                    if l.health > max {
                        l.set_health(max);
                    }
                }
                "minecraft:max_absorption" => {
                    let max = l.max_absorption();
                    if l.absorption > max {
                        l.set_absorption(max);
                    }
                }
                "minecraft:scale" => {
                    let p = self.entities[i].block_pos();
                    self.note(p, "a living entity's scale changes its size, which the simulator does not copy");
                    return;
                }
                _ => {}
            }
        }
    }
}

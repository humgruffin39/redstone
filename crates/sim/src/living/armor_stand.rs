//! `ArmorStand`: its own `hurtServer`, which breaks it by explosions, fire and repeated hits
//! rather than by health; `brokenByAnything` dropping its equipment; `kill`; and what it ignores
//! (`ignoreExplosion`, a marker's `PushReaction.IGNORE`).

use super::Slot;
use super::damage::DamageSource;
use crate::Sim;
use crate::actor::UseResult;
use crate::entity::{Entity, EntityKind};
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;

impl Sim {
    /// `ArmorStand.interact` by player `p`: an empty hand takes what is at the `height` clicked, or
    /// else what the hand holds; anything else goes where it is worn, or in the hands of a
    /// stand that shows its arms.
    pub(crate) fn armor_stand_interact(&mut self, i: usize, p: usize, hand: Slot, height: f64) -> UseResult {
        let a = self.living(i).armor_stand.clone().unwrap_or_default();
        let held = self.living(p).item(hand).cloned().filter(|s| s.count > 0);
        if a.marker || held.as_ref().is_some_and(|s| s.item == "minecraft:name_tag") {
            return UseResult::Pass;
        }
        // `EquipmentSlot.getFilterBit(0)`.
        let bit = |s: Slot| match s {
            Slot::MainHand => 0,
            Slot::Feet => 1,
            Slot::Legs => 2,
            Slot::Chest => 3,
            Slot::Head => 4,
            Slot::OffHand => 5,
            Slot::Body => 6,
            Slot::Saddle => 7,
        };
        let is_hand = |s: Slot| matches!(s, Slot::MainHand | Slot::OffHand);
        let disabled = |s: Slot| a.disabled_slots & 1 << bit(s) != 0 || is_hand(s) && !a.show_arms;
        let own = held.as_ref().map_or(Slot::MainHand, |st| self.equipment_slot_for_item(i, st));
        let slot = if held.is_some() {
            if disabled(own) {
                return UseResult::Fail;
            }
            own
        } else {
            let clicked = self.armor_stand_clicked_slot(i, a.small, height);
            let slot = if disabled(clicked) { own } else { clicked };
            if self.living(i).item(slot).is_none() {
                return UseResult::Pass;
            }
            slot
        };
        // `swapItem`: bits 8 up forbid taking, bits 16 up putting.
        let worn = self.living(i).item(slot).cloned();
        let forbidden = a.disabled_slots & 1 << (bit(slot) + if worn.is_some() { 8 } else { 16 }) != 0;
        if forbidden {
            return UseResult::Pass;
        }
        match held {
            Some(st) if self.is_creative(p) && worn.is_none() => {
                self.living_set_item_slot(i, slot, Some(Stack { count: 1, ..st }));
            }
            Some(st) if st.count > 1 => {
                if worn.is_some() {
                    return UseResult::Pass;
                }
                self.living_set_item_slot(i, slot, Some(Stack { count: 1, ..st.clone() }));
                self.living_set_item_slot(p, hand, Some(Stack { count: st.count - 1, ..st }));
            }
            held => {
                self.living_set_item_slot(i, slot, held);
                self.living_set_item_slot(p, hand, worn);
            }
        }
        UseResult::Success
    }

    /// `ArmorStand.getClickedSlot`: the slot at the `height` clicked, if it holds something.
    fn armor_stand_clicked_slot(&self, i: usize, small: bool, height: f64) -> Slot {
        let l = self.living(i);
        // `getScale() * getAgeScale()`.
        let y = height / (l.attributes.value("minecraft:scale") * if small { 0.5 } else { 1.0 });
        let has = |s: Slot| l.item(s).is_some();
        let within = |from: f64, by: f64| y >= from && y < from + by;
        if within(0.1, if small { 0.8 } else { 0.45 }) && has(Slot::Feet) {
            Slot::Feet
        } else if (if small { within(1.2, 0.7) } else { within(0.9, 0.7) }) && has(Slot::Chest) {
            Slot::Chest
        } else if within(0.4, if small { 1.0 } else { 0.8 }) && has(Slot::Legs) {
            Slot::Legs
        } else if y >= 1.6 && has(Slot::Head) {
            Slot::Head
        } else if !has(Slot::MainHand) && has(Slot::OffHand) {
            Slot::OffHand
        } else {
            Slot::MainHand
        }
    }

    /// `ArmorStand.hurtServer`.
    pub(crate) fn armor_stand_hurt(&mut self, i: usize, src: &DamageSource, amount: f32) -> bool {
        let _ = amount;
        if !self.entities[i].alive {
            return false;
        }
        if !self.rule_on("mob_griefing", true)
            && src
                .causing
                .and_then(|u| self.index_of(u))
                .is_some_and(|j| self.is_living(j) && self.living(j).mob.is_some())
        {
            return false;
        }
        if src.is("minecraft:bypasses_invulnerability") {
            self.armor_stand_kill(i, src);
            return false;
        }
        let a = self.living(i).armor_stand.clone().unwrap_or_default();
        if self.living_invulnerable_to(i, src) || a.invisible || a.marker {
            return false;
        }
        if src.is("minecraft:is_explosion") {
            self.armor_stand_broken(i, src);
            self.armor_stand_kill(i, src);
            return false;
        }
        if src.is("minecraft:ignites_armor_stands") {
            if self.on_fire(i) {
                self.armor_stand_damage(i, src, 0.15);
            } else {
                // `igniteForSeconds(5.0F)`.
                self.ignite_living(i, 100);
            }
            return false;
        }
        if src.is("minecraft:burns_armor_stands") && self.living(i).health > 0.5 {
            self.armor_stand_damage(i, src, 4.0);
            return false;
        }
        let incremental = src.is("minecraft:can_break_armor_stand");
        let kill = src.is("minecraft:always_kills_armor_stands");
        if !incremental && !kill {
            return false;
        }
        if src.causing.and_then(|u| self.met(u)).is_some_and(|p| !self.may_build(p)) {
            return false;
        }
        // `isCreativePlayer`: a creative player's hit takes it away, without its drops.
        if src.causing.and_then(|u| self.met(u)).is_some_and(|p| self.is_player(p) && self.is_creative(p)) {
            self.armor_stand_kill(i, src);
            return true;
        }
        let time = self.time as i64;
        if time - a.last_hit > 5 && !kill {
            // Entity event 32, then `ENTITY_DAMAGE` with the attacker as the source.
            let at = self.entities[i].pos;
            self.game_event(GameEvent::EntityDamage, at, Context::of(self.source_of(src), None));
            if let Some(s) = &mut self.living_mut(i).armor_stand {
                s.last_hit = time;
            }
        } else {
            // `brokenByPlayer`: the armor stand item first.
            let p = self.entities[i].block_pos();
            let st = self.with_entity_name(i, self.stack_of("minecraft:armor_stand"));
            self.pop_stack(p, st);
            self.armor_stand_broken(i, src);
            self.armor_stand_kill(i, src);
        }
        true
    }

    /// The vibration source for a damage source's entity.
    fn source_of(&self, src: &DamageSource) -> Option<crate::vibration::Source> {
        src.causing.map(crate::vibration::Source::Entity)
    }

    /// `ArmorStand.causeDamage`.
    fn armor_stand_damage(&mut self, i: usize, src: &DamageSource, dmg: f32) {
        let health = self.living(i).health - dmg;
        if health <= 0.5 {
            self.armor_stand_broken(i, src);
            self.armor_stand_kill(i, src);
        } else {
            self.living_mut(i).set_health(health);
            let at = self.entities[i].pos;
            self.game_event(GameEvent::EntityDamage, at, Context::of(self.source_of(src), None));
        }
    }

    /// `ArmorStand.brokenByAnything`: its loot table, then each piece of equipment a block up.
    fn armor_stand_broken(&mut self, i: usize, src: &DamageSource) {
        self.drop_all_death_loot(i, src);
        let p = self.entities[i].block_pos().above();
        for slot in Slot::ALL {
            let Some(st) = self.living_mut(i).equipment[slot as usize].take() else { continue };
            if st.count > 0 && !self.ench_has(&st, "minecraft:prevent_equipment_drop") {
                self.pop_stack(p, st);
            }
        }
    }

    /// `ArmorStand.kill(level, source)`: removed, then its `ENTITY_DIE`, which a shrieker and a
    /// warden put down to the last to damage it (`getLastDamagingEntity`).
    fn armor_stand_kill(&mut self, i: usize, src: &DamageSource) {
        self.remove_entity(i);
        let at = self.entities[i].pos;
        let uid = self.entities[i].uid;
        let by = self.source_of(src).unwrap_or(crate::vibration::Source::Entity(uid));
        self.post_to_listeners(GameEvent::EntityDie, at, Context::of(Some(by), None));
        self.catalysts_hear_death(uid, at);
    }

    /// `ArmorStand.ignoreExplosion`: an invisible one when explosions affect block-like
    /// entities, and every one otherwise.
    pub(crate) fn ignores_explosion(&self, i: usize, blocklike: bool) -> bool {
        match &self.entities[i].kind {
            EntityKind::Living(l) => match &l.armor_stand {
                Some(a) => !blocklike || a.invisible,
                None => self.is_mob(i) && self.mob_kind(i).ignores_explosion(self, i),
            },
            _ => false,
        }
    }

    /// `LivingEntity.igniteForTicks`: scaled by the `burning_time` attribute, rounded up, and
    /// `clearFreeze`.
    pub(crate) fn ignite_living(&mut self, i: usize, ticks: i32) {
        let scaled = (ticks as f64 * self.living(i).attributes.value("minecraft:burning_time")).ceil() as i32;
        if self.entities[i].fire < scaled {
            self.set_fire_ticks(i, scaled);
        }
        self.living_mut(i).ticks_frozen = 0;
    }
}

/// `getPistonPushReaction` is `IGNORE_ENTITY` for a marker: pistons do not move it.
pub(crate) fn piston_ignores(e: &Entity) -> bool {
    matches!(&e.kind, EntityKind::Living(l) if l.is_marker())
}

/// `isIgnoringBlockTriggers`: a marker sets off no pressure plate or tripwire.
pub(crate) fn ignores_block_triggers(e: &Entity) -> bool {
    // `Bat.isIgnoringBlockTriggers` too.
    matches!(&e.kind, EntityKind::Living(l) if l.is_marker() || l.mob.as_ref().is_some_and(|m| m.kind.ignores_block_triggers()))
}

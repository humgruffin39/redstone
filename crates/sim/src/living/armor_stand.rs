//! `ArmorStand`: its own `hurtServer`, which breaks it by explosions, fire and repeated hits
//! rather than by health; `brokenByAnything` dropping its equipment; `kill`; and what it ignores
//! (`ignoreExplosion`, a marker's `PushReaction.IGNORE`).

use super::Slot;
use super::damage::DamageSource;
use crate::Sim;
use crate::entity::{Entity, EntityKind};
use crate::vibration::{Context, GameEvent};

impl Sim {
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
            self.armor_stand_kill(i);
            return false;
        }
        let a = self.living(i).armor_stand.clone().unwrap_or_default();
        if self.living_invulnerable_to(i, src) || a.invisible || a.marker {
            return false;
        }
        if src.is("minecraft:is_explosion") {
            self.armor_stand_broken(i, src);
            self.armor_stand_kill(i);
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
        // Adventure mode is not modelled, so every player may build. `isCreativePlayer`: a
        // creative player's hit takes it away, without its drops.
        if src.causing.and_then(|u| self.index_of(u)).is_some_and(|p| self.is_player(p) && self.is_creative(p)) {
            self.armor_stand_kill(i);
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
            let st = self.stack_of("minecraft:armor_stand");
            self.pop_stack(p, st);
            self.armor_stand_broken(i, src);
            self.armor_stand_kill(i);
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
            self.armor_stand_kill(i);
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

    /// `ArmorStand.kill`: removed, then `ENTITY_DIE` with the killer as the source.
    fn armor_stand_kill(&mut self, i: usize) {
        self.remove_entity(i);
        let at = self.entities[i].pos;
        self.game_event(GameEvent::EntityDie, at, Context::of(None, None));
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
            self.entities[i].fire = scaled;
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

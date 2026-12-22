//! `Witch`: a raider that throws harmful splash potions at players and drinks potions to save
//! itself.

use super::raider::{raider_finalize_spawn, raider_ai_step, raider_hurt, raider_loot_data, raider_pick_up_item,
    raider_removes_when_far_away, raider_requires_custom_persistence, register_raider_goals};
use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, EffectInstance, Modifier, Operation, Slot, damage_in_tag};
use crate::mob::goals::{
    FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, NearestAttackableWitchTargetGoal, NearestHealableRaiderTargetGoal,
    RandomLookAroundGoal, RandomStrollGoal, RangedAttackGoal,
};
use crate::mob::{EntityFilter, MobExt, MobKind, SpawnReason};
use crate::projectile::Throwable;
use crate::vibration::GameEvent;
use crate::world::Stack;

/// `minecraft:witch`.
#[derive(Debug)]
pub struct Witch;

/// `Witch.SPEED_MODIFIER_DRINKING`.
const DRINKING: &str = "minecraft:drinking";

/// A potion item (`PotionContents.createItemStack`) of `potion`.
fn potion_stack(sim: &Sim, item: &str, potion: &str) -> Stack {
    let mut st = sim.stack_of(item);
    st.components = Some(format!("{{\"minecraft:potion_contents\":{{potion:\"{potion}\"}}}}"));
    st
}

/// The effects of the potions a witch drinks (`Potions`), hard-coded from the game's registry:
/// `(effect, duration)`, all at amplifier 0.
fn drink_effects(potion: &str) -> Option<(&'static str, i32)> {
    Some(match potion {
        "minecraft:water_breathing" => ("minecraft:water_breathing", 3600),
        "minecraft:fire_resistance" => ("minecraft:fire_resistance", 3600),
        "minecraft:healing" => ("minecraft:instant_health", 1),
        "minecraft:swiftness" => ("minecraft:speed", 3600),
        _ => return None,
    })
}

/// The `potion` id of a stack's `potion_contents`, as [`potion_stack`] writes it.
fn potion_id(st: &Stack) -> Option<String> {
    let c = st.components.as_deref()?;
    let k = c.find("potion:\"")? + 8;
    let end = c[k..].find('"')?;
    Some(c[k..k + end].to_string())
}

/// `LivingEntity.getLastDamageSource`: kept for 40 ticks.
fn last_damage_kind(sim: &Sim, i: usize) -> Option<String> {
    let (kind, at) = sim.living(i).last_damage.clone()?;
    (sim.time.saturating_sub(at) <= 40).then_some(kind)
}

/// `Witch.aiStep` of a living witch, before `Raider`'s.
fn witch_ai_step(sim: &mut Sim, i: usize) {
    let cooldown = {
        let t = &mut sim.mob_mut(i).targets;
        let heal = t.find_mut::<NearestHealableRaiderTargetGoal>();
        heal.map(|h| {
            h.decrement_cooldown();
            h.cooldown()
        })
    };
    if let Some(c) = cooldown
        && let Some(a) = sim.mob_mut(i).targets.find_mut::<NearestAttackableWitchTargetGoal>()
    {
        a.set_can_attack(c <= 0);
    }
    if sim.raider(i).is_some_and(|r| r.drinking) {
        let Some(r) = sim.raider_mut(i) else { return };
        let t = r.using_time;
        r.using_time -= 1;
        if t <= 0 {
            r.drinking = false;
            let st = sim.living(i).equipment[Slot::MainHand as usize].clone();
            sim.mob_set_item_slot(i, Slot::MainHand, None);
            if let Some(st) = st
                && st.item == "minecraft:potion"
                && let Some((effect, duration)) = potion_id(&st).as_deref().and_then(drink_effects)
            {
                sim.living_add_effect(i, EffectInstance::new(effect, duration, 0));
            }
            sim.entity_event(i, GameEvent::Drink, None);
            sim.living_mut(i).attributes.remove_modifier("minecraft:movement_speed", DRINKING);
        }
    } else {
        let l = sim.living(i);
        let eye_in_water = sim.entities[i].eye_in_water;
        let fire = sim.on_fire(i)
            || last_damage_kind(sim, i).is_some_and(|k| damage_in_tag(&k, "minecraft:is_fire"));
        let hurt = l.health < l.max_health();
        let target_far = sim.mob_target(i).is_some_and(|t| sim.dist_sqr_between(t, i) > 121.0);
        let (no_breathing, no_fire_res, no_speed) = (
            !l.has_effect("minecraft:water_breathing"),
            !l.has_effect("minecraft:fire_resistance"),
            !l.has_effect("minecraft:speed"),
        );
        let r = &mut sim.entities[i].random;
        // RANDOM: the chain of `this.random.nextFloat()`s, each drawn only when the ones
        // before failed: `< 0.15F` water breathing (eyes in water), `< 0.15F` fire
        // resistance (burning), `< 0.05F` healing (hurt), `< 0.5F` swiftness (target far).
        let potion = if r.next_float() < 0.15 && eye_in_water && no_breathing {
            Some("minecraft:water_breathing")
        } else if r.next_float() < 0.15 && fire && no_fire_res {
            Some("minecraft:fire_resistance")
        } else if r.next_float() < 0.05 && hurt {
            Some("minecraft:healing")
        } else if r.next_float() < 0.5 && target_far && no_speed {
            Some("minecraft:swiftness")
        } else {
            None
        };
        if let Some(potion) = potion {
            let st = potion_stack(sim, "minecraft:potion", potion);
            sim.mob_set_item_slot(i, Slot::MainHand, Some(st));
            if let Some(r) = sim.raider_mut(i) {
                // `getUseDuration` of a potion: 32 ticks.
                r.using_time = 32;
                r.drinking = true;
            }
            if !sim.living(i).silent {
                // RANDOM: `0.8F + this.random.nextFloat() * 0.4F`, the drink sound's pitch.
                sim.entities[i].random.next_float();
            }
            let m = Modifier { id: DRINKING.to_string(), amount: -0.25, op: Operation::AddValue };
            sim.living_mut(i).attributes.add_modifier("minecraft:movement_speed", m);
        }
    }
    // RANDOM: `this.random.nextFloat() < 7.5E-4F`, the witch particles' entity event.
    sim.entities[i].random.next_float();
}

impl MobKind for Witch {
    /// `Witch.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        register_raider_goals(sim, i);
        let heal: crate::mob::sensing::TargetSelector = |sim, me, t| {
            me.is_some_and(|m| sim.mob_kind(m).has_active_raid(sim, m)) && sim.living(t).id != "minecraft:witch"
        };
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(1, float);
        m.goals.add(2, RangedAttackGoal::new(1.0, 60, 10.0));
        m.goals.add(2, RandomStrollGoal::water_avoiding(1.0));
        m.goals.add(3, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        m.goals.add(3, RandomLookAroundGoal::new());
        m.targets.add(1, HurtByTargetGoal::new(vec!["Raider"]));
        m.targets.add(2, NearestHealableRaiderTargetGoal::new(EntityFilter::Class("Raider"), true, Some(heal)));
        m.targets.add(3, NearestAttackableWitchTargetGoal::new(EntityFilter::Player, 10, true, false, None));
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        super::raider::new_raider_ext()
    }

    /// `Raider.finalizeSpawn`: a witch never leads, and only joins raids unless it spawned
    /// naturally.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        raider_finalize_spawn(sim, i, reason, false);
    }

    /// `Witch.aiStep` before `Raider`'s: the heal goal's cooldown, finishing or starting a
    /// drink, and the rare particles.
    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        if sim.is_alive(i) {
            witch_ai_step(sim, i);
        }
        raider_ai_step(sim, i);
    }

    /// `Witch.getDamageAfterMagicAbsorb`: nothing from itself, 15% of `#witch_resistant_to`.
    fn damage_after_magic_absorb(&self, sim: &Sim, i: usize, src: &DamageSource, damage: f32) -> f32 {
        let mut damage = damage;
        if src.causing == Some(sim.entities[i].uid) {
            damage = 0.0;
        }
        if src.is("minecraft:witch_resistant_to") {
            damage *= 0.15;
        }
        damage
    }

    /// `Witch.performRangedAttack`: a splash potion picked for the target, thrown where it is
    /// headed.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, target: usize, _power: f32) {
        if sim.raider(i).is_some_and(|r| r.drinking) {
            return;
        }
        let (tp, tv, mp) = (sim.entities[target].pos, sim.entities[target].vel, sim.entities[i].pos);
        let xd = tp[0] + tv[0] - mp[0];
        let yd = sim.eye_y(target) - 1.1f32 as f64 - mp[1];
        let zd = tp[2] + tv[2] - mp[2];
        let dist = (xd * xd + zd * zd).sqrt();
        let t = sim.living(target);
        let mut potion = "minecraft:harming";
        if sim.entity_is_class(target, "Raider") {
            potion = if t.health <= 4.0 { "minecraft:healing" } else { "minecraft:regeneration" };
            sim.mob_set_target(i, None);
        } else if dist >= 8.0 && !t.has_effect("minecraft:slowness") {
            potion = "minecraft:slowness";
        } else if t.health >= 8.0 && !t.has_effect("minecraft:poison") {
            potion = "minecraft:poison";
        } else if dist <= 3.0 && !t.has_effect("minecraft:weakness") {
            // RANDOM: `this.random.nextFloat() < 0.25F`, asked last.
            if sim.entities[i].random.next_float() < 0.25 {
                potion = "minecraft:weakness";
            }
        }
        let stack = potion_stack(sim, "minecraft:splash_potion", potion);
        // `new ThrownSplashPotion(level, witch, stack)`: at its eyes less 0.1.
        let at = [mp[0], sim.eye_y(i) - 0.1f32 as f64, mp[2]];
        let j = sim.add_entity(EntityKind::Thrown { what: Throwable::SplashPotion, stack }, at, [0.0; 3]);
        sim.set_projectile_owner(j, Some(i));
        let power = if dist <= 2.0 { 0.45 } else { 0.75 };
        // `Witch.rangedAttackUncertainty` is 8.
        sim.shoot(j, [xd, yd + dist * 0.2, zd], power, 8.0);
        if !sim.living(i).silent {
            // RANDOM: `0.8F + this.random.nextFloat() * 0.4F`, the throw sound's pitch.
            sim.entities[i].random.next_float();
        }
    }

    /// `Raider.die`, before `LivingEntity`'s.
    fn died(&self, sim: &mut Sim, i: usize, src: &DamageSource) {
        sim.raid_raider_died(i, src.causing);
    }

    fn requires_custom_persistence(&self, sim: &Sim, i: usize) -> bool {
        raider_requires_custom_persistence(sim, i)
    }

    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        raider_pick_up_item(sim, i, item);
    }

    fn loot_entity_data(&self, sim: &Sim, i: usize) -> Option<serde_json::Value> {
        raider_loot_data(sim, i)
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, dist_sqr: f64) -> bool {
        raider_removes_when_far_away(sim, i, dist_sqr)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        raider_hurt(sim, i, src, amount)
    }
}

impl Sim {
    /// Whether the witch is drinking (`isDrinkingPotion`), and what it holds.
    pub fn witch_drinking(&self, uid: u64) -> Option<(bool, Option<Stack>)> {
        let i = self.index_of(uid)?;
        let r = self.raider(i)?;
        Some((r.drinking, self.living(i).item(Slot::MainHand).cloned()))
    }
}

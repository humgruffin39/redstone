//! A player's client flies it. The server keeps whether it glides, wears the glider, tells sculk
//! and lets a rocket carry it.

use crate::Sim;
use crate::actor::UseResult;
use crate::entity::EntityKind;
use crate::living::{Slot, component_removed};
use crate::projectile::{add, scale};
use crate::vibration::GameEvent;
use crate::world::Stack;

impl Sim {
    pub(crate) fn is_gliding(&self, i: usize) -> bool {
        self.player_state(i).is_some_and(|p| p.gliding.is_some())
    }

    /// A player that glides already, or may not, stops. Returns whether it glides now.
    pub fn player_start_gliding(&mut self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_player(i) && self.entities[i].alive) else { return false };
        let e = &self.entities[i];
        let starts = !self.is_gliding(i) && self.can_glide(i) && e.in_water <= 0.0 && e.in_lava <= 0.0;
        self.set_gliding(i, starts.then_some(0));
        starts
    }

    pub(crate) fn set_gliding(&mut self, i: usize, ticks: Option<i32>) {
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.gliding = ticks;
        }
    }

    /// `LivingEntity.canGlideUsing`.
    fn glider_slots(&self, i: usize) -> Vec<Slot> {
        let worn = |&slot: &Slot| {
            self.living(i).item(slot).filter(|s| s.count > 0).is_some_and(|s| {
                // The game data leaves out the components the elytra has by default.
                let glider = self.item_component(s, "minecraft:glider").is_some()
                    || s.item == "minecraft:elytra" && !component_removed(s, "minecraft:glider");
                let fits = match self.item_component(s, "minecraft:equippable") {
                    Some(c) => c.get("slot").and_then(|v| Slot::parse(v.as_str()?)),
                    None if component_removed(s, "minecraft:equippable") => None,
                    None => crate::mob::equipment::equippable_slot(&s.item),
                };
                glider && fits == Some(slot) && !self.next_damage_will_break(s)
            })
        };
        Slot::ALL.into_iter().filter(worn).collect()
    }

    fn can_glide(&self, i: usize) -> bool {
        let e = &self.entities[i];
        !self.is_flying(i)
            && !e.on_ground
            && e.vehicle.is_none()
            && !self.living(i).has_effect("minecraft:levitation")
            && !self.glider_slots(i).is_empty()
    }

    /// `LivingEntity.updateFallFlying`.
    pub(crate) fn player_glide_tick(&mut self, i: usize) {
        let Some(ticks) = self.player_state(i).and_then(|p| p.gliding) else { return };
        // `checkFallDistanceAccumulation`.
        let e = &mut self.entities[i];
        if e.vel[1] > -0.5 && e.fall_distance > 1.0 {
            e.fall_distance = 1.0;
        }
        if !self.can_glide(i) {
            self.set_gliding(i, None);
            return;
        }
        let ticks = ticks + 1;
        self.set_gliding(i, Some(ticks));
        if ticks % 10 != 0 {
            return;
        }
        if ticks % 20 == 0 {
            let slots = self.glider_slots(i);
            let slot = slots[self.entities[i].random.next_int(slots.len() as i32) as usize];
            if !self.is_creative(i) {
                self.mob_hurt_equipment(i, slot, 1);
            }
        }
        self.entity_event(i, GameEvent::ElytraGlide, None);
    }

    pub(crate) fn use_firework_gliding(&mut self, i: usize, held: &Stack) -> UseResult {
        if !self.is_gliding(i) {
            return UseResult::Pass;
        }
        self.shear_off_all_leash_connections(i, None);
        let (at, uid) = (self.entities[i].pos, self.entities[i].uid);
        let k = self.new_firework(held.clone(), at);
        if let EntityKind::Firework { at_angle, attached, .. } = &mut self.entities[k].kind {
            (*at_angle, *attached) = (false, Some(uid));
        }
        self.set_projectile_owner(k, Some(i));
        self.ench_projectile_spawned(held, k);
        self.hand_consume(1);
        UseResult::Success
    }

    /// `FireworkRocketEntity.tick` of a rocket stuck to entity `j`.
    pub(crate) fn firework_carries(&mut self, i: usize, j: usize) {
        let mut at = self.entities[j].pos;
        if self.is_gliding(j) {
            let l = self.living(j);
            let look = crate::shooter::view_vector(l.x_rot, l.y_rot);
            // `getHandHoldingItemAngle` of a right-handed player.
            let rocket = |s: Slot| l.item(s).is_some_and(|s| s.item == "minecraft:firework_rocket");
            let turn = if rocket(Slot::OffHand) && !rocket(Slot::MainHand) { -80.0 } else { 80.0 };
            at = add(at, scale(crate::shooter::view_vector(0.0, l.y_rot + turn), 0.5));
            let v = self.entities[j].vel;
            self.entities[j].vel = std::array::from_fn(|k| v[k] + (look[k] * 0.1 + (look[k] * 1.5 - v[k]) * 0.5));
        }
        self.set_entity_pos(i, at);
        self.entities[i].vel = self.entities[j].vel;
    }
}

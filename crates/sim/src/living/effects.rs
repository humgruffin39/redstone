//! The game keeps active effects in a hash map keyed by identity, so the order in which several
//! tick is not fixed. The simulator ticks them in registry order and notes it.

use super::damage::DamageSource;
use super::tables::EFFECTS;
use super::{Modifier, Operation};
use crate::Sim;
use crate::entity::EntityKind;
use rdk_core::Pos;

#[derive(Clone, Debug, PartialEq)]
pub struct EffectInstance {
    pub id: &'static str,
    /// Ticks left, or -1 for an infinite effect.
    pub duration: i32,
    pub amplifier: i32,
    pub ambient: bool,
    pub visible: bool,
    pub show_icon: bool,
    /// A weaker, longer effect that takes over when this one ends.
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

    fn tick_down(&mut self) {
        if let Some(h) = &mut self.hidden {
            h.tick_down();
        }
        if !self.infinite() && self.duration != 0 {
            self.duration -= 1;
        }
    }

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

pub(crate) fn rank(id: &str) -> usize {
    EFFECTS.iter().position(|e| e.id == id).unwrap_or(usize::MAX)
}

fn class(id: &str) -> &'static str {
    EFFECTS.iter().find(|e| e.id == id).map_or("MobEffect", |e| e.class)
}

/// Java's shifts take the count modulo 32, hence `wrapping_shr`.
fn should_apply(id: &str, tick: i32, amp: i32) -> bool {
    let every = |n: i32| {
        let interval = n.wrapping_shr(amp as u32);
        if interval > 0 { tick % interval == 0 } else { true }
    };
    match class(id) {
        "RegenerationMobEffect" => every(50),
        "PoisonMobEffect" => every(25),
        "WitherMobEffect" => every(40),
        "AbsorptionMobEffect" | "HungerMobEffect" | "BadOmenMobEffect" | "FreezingMobEffect" => true,
        "RaidOmenMobEffect" => tick == 1,
        c if c.starts_with("HealOrHarmMobEffect") || c == "SaturationMobEffect" => tick >= 1,
        _ => false,
    }
}

impl Sim {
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

    fn effect_remove_modifiers(&mut self, i: usize, id: &str) {
        let Some(info) = EFFECTS.iter().find(|e| e.id == id) else { return };
        let l = self.living_mut(i);
        for (attr, mid, _, _) in info.modifiers {
            l.attributes.remove_modifier(attr, mid);
        }
    }

    pub(crate) fn can_be_affected(&self, i: usize, id: &str) -> bool {
        if self.is_mob(i) && !self.mob_kind(i).can_be_affected(self, i, id) {
            return false;
        }
        let t = &self.living(i).id;
        let tagged = |tag: &str| super::type_in_tag(t, tag);
        match id {
            "minecraft:infested" => !tagged("minecraft:immune_to_infested"),
            "minecraft:freezing" => !tagged("minecraft:immune_to_freezing"),
            "minecraft:oozing" => !tagged("minecraft:immune_to_oozing"),
            "minecraft:regeneration" => !tagged("minecraft:immune_to_regeneration"),
            "minecraft:poison" => !tagged("minecraft:immune_to_poison"),
            "minecraft:wither" => !tagged("minecraft:immune_to_wither"),
            "minecraft:weakness" => !tagged("minecraft:immune_to_weakness"),
            _ => true,
        }
    }

    pub(crate) fn living_add_effect(&mut self, i: usize, new: EffectInstance) -> bool {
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
        if class(id) == "AbsorptionMobEffect" {
            let l = self.living_mut(i);
            let v = l.absorption.max((4 * (1 + amp)) as f32);
            l.set_absorption(v);
        }
        changed
    }

    fn effect_updated(&mut self, i: usize, id: &str, amp: i32) {
        self.effect_remove_modifiers(i, id);
        self.effect_add_modifiers(i, id, amp);
        self.refresh_dirty_attributes(i);
    }

    pub(crate) fn living_remove_effect(&mut self, i: usize, id: &str) -> bool {
        let l = self.living_mut(i);
        let Some(k) = l.effects.iter().position(|e| e.id == id) else { return false };
        l.effects.remove(k);
        self.effect_remove_modifiers(i, id);
        self.refresh_dirty_attributes(i);
        true
    }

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

    /// `ChunkMap.sendEntityChanges`, whose `updateDirtyEffects` has a server-side effect.
    pub(crate) fn update_invisibility(&mut self) {
        for i in 0..self.entities.len() {
            let EntityKind::Living(l) = &self.entities[i].kind else { continue };
            let now = l.has_effect("minecraft:invisibility") || l.player.as_ref().is_some_and(|p| p.spectator);
            if now != l.invisible && self.entity_runs(i) {
                self.living_mut(i).invisible = now;
            }
        }
    }

    pub(crate) fn tick_effects(&mut self, i: usize) {
        let ids: Vec<&'static str> = self.living(i).effects.iter().map(|e| e.id).collect();
        if ids.len() > 1 {
            let p = self.entities[i].block_pos();
            self.note(p, "several mob effects tick in an order the game leaves to object identity; the simulator takes registry order");
        }
        for &id in &ids {
            if !self.entities[i].alive {
                return;
            }
            // An effect can clear the others (a totem). The game's iterator then throws
            // `ConcurrentModificationException`, which ends the pass.
            let Some(e) = self.living(i).effects.iter().find(|e| e.id == id).cloned() else { return };
            let keep = self.effect_tick_server(i, e);
            // An effect that adds another (bad omen adds raid omen) also makes the iterator throw,
            // before the old effect is removed.
            if self.is_living(i) && self.living(i).effects.iter().any(|e| !ids.contains(&e.id)) {
                return;
            }
            if !keep {
                let l = self.living_mut(i);
                if let Some(k) = l.effects.iter().position(|x| x.id == id) {
                    l.effects.remove(k);
                }
                self.effect_remove_modifiers(i, id);
                self.refresh_dirty_attributes(i);
            }
        }
    }

    /// Returns false once the effect is over.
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
            "FreezingMobEffect" => {
                self.freeze_for_a_tick(i);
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
            "BadOmenMobEffect" => self.bad_omen_tick(i, amp),
            "RaidOmenMobEffect" => self.raid_omen_tick(i),
            "HungerMobEffect" => {
                if self.is_player(i) {
                    self.player_exhaust(i, 0.005 * (amp + 1) as f32);
                }
                true
            }
            "SaturationMobEffect" => {
                if self.is_player(i) {
                    self.player_eat(i, amp + 1, 1.0);
                }
                true
            }
            _ => true,
        }
    }

    fn bad_omen_tick(&mut self, i: usize, amp: i32) -> bool {
        let at = self.entities[i].block_pos();
        if self.is_player(i)
            && !self.is_spectator(i)
            && self.difficulty_id() != 0
            && self.poi_is_village(at)
            && self.raid_at(at).is_none_or(|r| r.raid_omen_level < crate::raid::MAX_RAID_OMEN_LEVEL)
        {
            self.living_add_effect(i, EffectInstance::new("minecraft:raid_omen", 600, amp));
            if let Some(p) = self.living_mut(i).player.as_mut() {
                p.raid_omen_position = Some(at);
            }
            return false;
        }
        true
    }

    fn raid_omen_tick(&mut self, i: usize) -> bool {
        if !self.is_player(i) || self.is_spectator(i) {
            return true;
        }
        let Some(at) = self.living_mut(i).player.as_mut().and_then(|p| p.raid_omen_position.take()) else {
            return true;
        };
        self.create_or_extend_raid(i, at);
        false
    }

    /// Returns the players that get the effect.
    pub(crate) fn add_effect_to_players_around(
        &mut self,
        source: Option<usize>,
        at: [f64; 3],
        radius: f64,
        effect: &EffectInstance,
        display_limit: i32,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        for j in self.player_indices() {
            if self.is_creative(j) || self.is_spectator(j) || source.is_some_and(|s| self.is_allied_to(s, j)) {
                continue;
            }
            let p = self.entities[j].pos;
            let d = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
            if d >= radius * radius {
                continue;
            }
            let ok = match self.living(j).effect(effect.id) {
                None => true,
                // `endsWithin(displayEffectLimit - 1)`.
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

    pub(crate) fn living_heal(&mut self, i: usize, amount: f32) {
        let l = self.living_mut(i);
        if l.health > 0.0 {
            let h = l.health + amount;
            l.set_health(h);
        }
    }

    pub(crate) fn refresh_dirty_attributes(&mut self, i: usize) {
        let l = self.living_mut(i);
        let dirty = std::mem::take(&mut l.attributes.dirty);
        let mut rescale = false;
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
                    rescale = true;
                }
                // `untrackWaypoint` also overrides tracking set by a command.
                "minecraft:waypoint_transmit_range" => {
                    l.waypoint_tracked &= l.attributes.value(id) > 0.0;
                }
                _ => {}
            }
        }
        if rescale {
            let old = self.entities[i].size();
            self.living_mut(i).scale = self.living_scale(i);
            crate::mob::kinds::fish::refresh_dimensions(self, i, old);
        }
    }

    pub(crate) fn living_scale(&self, i: usize) -> f32 {
        let scale = self.living(i).attributes.value("minecraft:scale") as f32;
        if self.is_mob(i) { self.mob_kind(i).sanitize_scale(scale) } else { scale }
    }
}

/// The iteration order of a `HashSet<BlockPos>` of at most 12 elements: by its 16 buckets, then by
/// insertion.
fn java_hash_set_order(list: &[Pos]) -> Vec<Pos> {
    let bucket = |p: &Pos| {
        let h = (p.y.wrapping_add(p.z.wrapping_mul(31))).wrapping_mul(31).wrapping_add(p.x);
        ((h ^ ((h as u32) >> 16) as i32) & 15) as u32
    };
    let mut v = list.to_vec();
    v.sort_by_key(bucket);
    v
}

impl Sim {
    pub(crate) fn living_death_mob_effects(&mut self, i: usize) {
        let effects: Vec<&'static str> = self.living(i).effects.iter().map(|e| e.id).collect();
        let acting = effects
            .iter()
            .filter(|id| matches!(**id, "minecraft:wind_charged" | "minecraft:weaving" | "minecraft:oozing"))
            .count();
        if acting > 1 {
            let p = self.entities[i].block_pos();
            self.chance(p, "a dying entity's effects act in the order of an identity hash, which is not fixed");
        }
        for id in effects {
            match id {
                "minecraft:wind_charged" => self.wind_charged_burst(i),
                "minecraft:weaving" => self.weaving_cobwebs(i),
                "minecraft:oozing" => self.oozing_slimes(i),
                _ => {}
            }
        }
        // The game clears the map without calling `onEffectsRemoved`.
        self.living_mut(i).effects.clear();
    }

    pub(crate) fn infested_mob_hurt(&mut self, i: usize) {
        let p = self.entities[i].block_pos();
        self.chance(p, "whether a hurt infested entity lets out silverfish is drawn by chance");
        if self.entities[i].random.next_float() > 0.1 {
            return;
        }
        let n = self.entities[i].random.next_int(2) + 1;
        let [x, y, z] = self.entities[i].pos;
        let at = [x, y + self.entities[i].size().1 as f64 / 2.0, z];
        for _ in 0..n {
            let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
            let Some(uid) = self.summon_mob("minecraft:silverfish", at, &opts) else { continue };
            let Some(j) = self.index_of(uid) else { continue };
            let half = std::f32::consts::FRAC_PI_2;
            let angle = self.entities[i].random.next_float() * (half - -half) + -half;
            let v = self.look_angle(i).map(|v| v as f32 * 0.3f32);
            let v = crate::joml::rotate_axis([v[0], v[1] * 1.5f32, v[2]], angle, 0.0, 1.0, 0.0);
            let yaw = self.random.next_float() * 360.0;
            self.entities[j].vel = v.map(|v| v as f64);
            let l = self.living_mut(j);
            l.y_rot = yaw;
            l.y_rot_o = yaw;
            l.x_rot = 0.0;
            l.x_rot_o = 0.0;
        }
    }

    fn wind_charged_burst(&mut self, i: usize) {
        let [x, y, z] = self.entities[i].pos;
        let h = self.entities[i].size().1;
        let at = [x, y + (h / 2.0f32) as f64, z];
        let gust = 3.0f32 + self.entities[i].random.next_float() * 2.0f32;
        let calc = Some(crate::explosion::Calculator::WindCharge);
        self.explode(Some(i), None, calc, at, gust, false, crate::explosion::Interaction::Trigger);
    }

    fn weaving_cobwebs(&mut self, i: usize) {
        if !(self.living(i).player.is_some() || self.rule_on("mob_griefing", true)) {
            return;
        }
        let center = self.entities[i].block_pos();
        let count = 2 + self.entities[i].random.next_int(2);
        let mut chosen: Vec<Pos> = Vec::new();
        // `BlockPos.randomInCube` is lazy: each place is drawn only when the loop asks for it.
        for _ in 0..15 {
            let r = &mut self.entities[i].random;
            let x = center.x - 1 + r.next_int(3);
            let y = center.y - 1 + r.next_int(3);
            let z = center.z - 1 + r.next_int(3);
            let p = Pos::new(x, y, z);
            let below = p.below();
            if !chosen.contains(&p)
                && self.p.has_flag(self.get(p), rdk_core::data::flags::REPLACEABLE)
                && self.sturdy_at(below, rdk_core::Dir::Up)
            {
                chosen.push(p);
                if chosen.len() as i32 >= count {
                    break;
                }
            }
        }
        let cobweb = self.p.data.block("minecraft:cobweb").map(|b| b.default_state);
        let Some(cobweb) = cobweb else { return };
        for p in java_hash_set_order(&chosen) {
            self.set_block(p, cobweb, crate::level::flag::ALL);
        }
    }

    fn oozing_slimes(&mut self, i: usize) {
        let requested = 2;
        let cramming = self.game_rule("max_entity_cramming").and_then(|v| v.parse::<i32>().ok()).unwrap_or(24);
        let n = if cramming < 1 {
            requested
        } else {
            let b = self.entities[i].aabb();
            let area = [b[0] - 2.0, b[1] - 2.0, b[2] - 2.0, b[3] + 2.0, b[4] + 2.0, b[5] + 2.0];
            let near = (0..self.entities.len())
                .filter(|&j| {
                    j != i
                        && self.entities[j].alive
                        && self.is_living(j)
                        && self.living(j).id == "minecraft:slime"
                        && crate::entity::intersects(&self.entities[j].aabb(), &area)
                })
                .take(cramming as usize)
                .count() as i32;
            0.max(cramming - near).min(requested)
        };
        let [x, y, z] = self.entities[i].pos;
        let at = [x, y + 0.5, z];
        for _ in 0..n {
            let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
            let Some(uid) = self.summon_mob("minecraft:slime", at, &opts) else { continue };
            let Some(j) = self.index_of(uid) else { continue };
            self.cube_set_size(j, 2, true);
            let yaw = self.random.next_float() * 360.0;
            self.set_entity_pos(j, at);
            self.entities[j].old_pos = at;
            let l = self.living_mut(j);
            l.y_rot = yaw;
            l.y_rot_o = yaw;
            l.x_rot = 0.0;
            l.x_rot_o = 0.0;
        }
    }
}

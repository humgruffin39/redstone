use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::world::Stack;
use serde_json::{Value, json};

/// Each cooldown is a group with its start and end tick, by the player's own `tick_count`.
#[derive(Clone, Debug, Default)]
pub struct ItemCooldowns {
    pub tick_count: i32,
    pub cooldowns: Vec<(String, i32, i32)>,
}

impl ItemCooldowns {
    pub fn tick(&mut self) {
        self.tick_count += 1;
        let now = self.tick_count;
        self.cooldowns.retain(|c| c.2 > now);
    }

    pub fn is_on_cooldown(&self, group: &str) -> bool {
        self.cooldowns.iter().any(|c| c.0 == group && c.2 > self.tick_count)
    }

    pub fn add(&mut self, group: &str, time: i32) {
        self.cooldowns.retain(|c| c.0 != group);
        self.cooldowns.push((group.to_string(), self.tick_count, self.tick_count + time));
    }
}

/// `Math.round(float)`.
fn java_round(f: f32) -> i32 {
    if f.is_nan() { 0 } else { (f + 0.5).floor() as i32 }
}

fn num(v: &Value, k: &str, default: f32) -> f32 {
    v.get(k).and_then(Value::as_f64).map_or(default, |n| n as f32)
}

/// NBT as the JSON its codec reads.
pub(crate) fn nbt_json(n: &rdk_core::nbt::Nbt) -> Value {
    use rdk_core::nbt::Nbt;
    match n {
        Nbt::Byte(b) => Value::from(*b),
        Nbt::Short(v) => Value::from(*v),
        Nbt::Int(v) => Value::from(*v),
        Nbt::Long(v) => Value::from(*v),
        Nbt::Float(v) => Value::from(*v),
        Nbt::Double(v) => Value::from(*v),
        Nbt::String(v) => Value::from(v.clone()),
        Nbt::List(l) => Value::Array(l.iter().map(nbt_json).collect()),
        Nbt::Compound(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), nbt_json(v))).collect()),
        _ => Value::Null,
    }
}

/// Whether the stack takes away a component its item has.
pub(crate) fn component_removed(st: &Stack, key: &str) -> bool {
    st.components.as_deref().is_some_and(|c| c.contains(&format!("\"!{key}\"")))
}

impl Sim {
    /// The stack's own, or else its item's.
    pub(crate) fn item_component(&self, st: &Stack, key: &str) -> Option<Value> {
        if let Some(c) = crate::loot::component(st, key) {
            return Some(nbt_json(&c));
        }
        if component_removed(st, key) {
            return None;
        }
        self.p.data.item(&st.item).and_then(|i| i.components.get(key).cloned())
    }

    /// `set` is a tag or ids.
    pub(crate) fn damage_type_in_set(&self, set: &Value, kind: &str) -> bool {
        self.holder_list(Some(set), "minecraft:damage_type").iter().any(|id| id == kind)
    }

    /// The item in use, once it has been up for its block delay, with its `BLOCKS_ATTACKS`.
    pub fn item_blocking_with(&self, i: usize) -> Option<(Stack, Slot, Value)> {
        let u = self.living(i).using.as_ref()?;
        let b = self.item_component(&u.item, "minecraft:blocks_attacks")?;
        let elapsed = crate::mob::using::use_duration(&u.item) - u.remaining;
        let delay = java_round(num(&b, "block_delay_seconds", 0.0) * 20.0);
        (elapsed >= delay).then(|| (u.item.clone(), u.hand, b))
    }

    pub fn is_blocking(&self, i: usize) -> bool {
        self.item_blocking_with(i).is_some()
    }

    pub fn is_blocking_uid(&self, uid: u64) -> bool {
        self.index_of(uid).is_some_and(|i| self.is_living(i) && self.is_blocking(i))
    }

    /// Returns how much of `damage` the item takes; `None` is no block. A hit of no damage is
    /// blocked only if its weapon would push a player all the same.
    pub(crate) fn apply_item_blocking(&mut self, i: usize, src: &DamageSource, damage: f32) -> Option<f32> {
        let (st, hand, b) = self.item_blocking_with(i)?;
        if b.get("bypassed_by").is_some_and(|set| self.damage_type_in_set(set, src.kind)) {
            return None;
        }
        let direct = src.direct.and_then(|u| self.met(u));
        if let Some(d) = direct
            && let EntityKind::Arrow { extra, .. } = &self.entities[d].kind
            && extra.pierce_level > 0
        {
            return None;
        }
        let angle = match self.source_position(src) {
            Some(at) => {
                let view = crate::shooter::view_vector(0.0, self.living(i).y_head_rot);
                let me = self.entities[i].pos;
                let (x, z) = (at[0] - me[0], at[2] - me[2]);
                // `Vec3.normalize`.
                let len = (x * x + z * z).sqrt();
                let (x, z) = if len < 1.0e-5 { (0.0, 0.0) } else { (x / len, z / len) };
                (x * view[0] + z * view[2]).acos()
            }
            None => std::f32::consts::PI as f64,
        };
        if damage <= 0.0 {
            let pushes = self.pushes_players_without_damage(src);
            return pushes.then(|| self.resolve_blocked_damage(&b, src, 1.0, angle)).flatten().map(|_| 0.0);
        }
        let blocked = self.resolve_blocked_damage(&b, src, damage, angle);
        self.hurt_blocking_item(i, &st, hand, &b, blocked.unwrap_or(0.0));
        if let Some(blocked) = blocked
            && !src.is("minecraft:is_projectile")
            && let Some(a) = direct.filter(|&a| self.is_living(a))
        {
            self.block_using_item(i, a, src, damage, blocked >= damage);
        }
        blocked
    }

    pub(crate) fn pushes_players_without_damage(&self, src: &DamageSource) -> bool {
        let weapon = self.source_weapon(src);
        self.held_tagged(weapon.as_ref(), "minecraft:knocks_back_players_even_with_zero_damage")
    }

    fn resolve_blocked_damage(&self, b: &Value, src: &DamageSource, dealt: f32, angle: f64) -> Option<f32> {
        let default = vec![json!({"horizontal_blocking_angle": 90.0, "base": 0.0, "factor": 1.0})];
        let reductions = b.get("damage_reductions").and_then(Value::as_array).cloned().unwrap_or(default);
        let mut total = 0.0f32;
        for r in &reductions {
            let within = (std::f32::consts::PI / 180.0) * num(r, "horizontal_blocking_angle", 90.0);
            if angle > within as f64 {
                continue;
            }
            if r.get("type").is_some_and(|t| !self.damage_type_in_set(t, src.kind)) {
                continue;
            }
            total += (num(r, "base", 0.0) + num(r, "factor", 0.0) * dealt).clamp(0.0, dealt);
        }
        (total > 0.0).then(|| total.min(dealt))
    }

    fn hurt_blocking_item(&mut self, i: usize, st: &Stack, hand: Slot, b: &Value, blocked: f32) {
        if !self.is_player(i) {
            return;
        }
        self.award_used(i, &st.item);
        let f = b.get("item_damage").cloned().unwrap_or(json!({"threshold": 1.0, "base": 0.0, "factor": 1.0}));
        let wear = if blocked < num(&f, "threshold", 1.0) {
            0
        } else {
            (num(&f, "base", 0.0) + num(&f, "factor", 1.0) * blocked).floor() as i32
        };
        // `hurtAndBreak` leaves a player with infinite materials alone.
        if wear > 0 && !self.is_creative(i) && self.living(i).item(hand).is_some_and(|h| h.item == st.item) {
            self.mob_hurt_equipment(i, hand, wear);
        }
    }

    /// `LivingEntity.blockUsingItem`, then `Player.blockUsingItem`.
    fn block_using_item(&mut self, i: usize, attacker: usize, src: &DamageSource, damage: f32, fully: bool) {
        self.blocked_by_item(attacker, i, src, damage, fully);
        if !self.is_player(i) || !self.is_living(i) {
            return;
        }
        let Some((st, _, b)) = self.item_blocking_with(i) else { return };
        let seconds = self.seconds_to_disable_blocking(attacker);
        if seconds > 0.0 {
            self.disable_blocking(i, &st, &b, seconds);
        }
    }

    /// `a` is the attacker and `d` the defender.
    fn blocked_by_item(&mut self, a: usize, d: usize, src: &DamageSource, damage: f32, fully: bool) {
        let (ua, ud) = (self.entities[a].uid, self.entities[d].uid);
        match self.living(a).info.id {
            "minecraft:ravager" => self.ravager_blocked_by_item(ua, ud),
            "minecraft:hoglin" | "minecraft:zoglin" => self.hoglin_blocked_by_item(ua, ud),
            _ => {
                if !fully {
                    let (xd, zd) = (
                        self.entities[d].pos[0] - self.entities[a].pos[0],
                        self.entities[d].pos[2] - self.entities[a].pos[2],
                    );
                    self.living_knockback(d, 0.5, xd, zd, src, damage, false);
                }
            }
        }
    }

    /// The weapon only counts while it is the attacker's active item.
    fn seconds_to_disable_blocking(&self, a: usize) -> f32 {
        let l = self.living(a);
        if l.info.id == "minecraft:warden" {
            return 5.0;
        }
        let Some(weapon) = l.item(Slot::MainHand) else { return 0.0 };
        // `getActiveItem`: the item in use, else the main hand; nothing for a spectator.
        let active = !self.is_spectator(a) && l.using.as_ref().is_none_or(|u| u.hand == Slot::MainHand);
        if !active {
            return 0.0;
        }
        self.item_component(weapon, "minecraft:weapon").map_or(0.0, |w| num(&w, "disable_blocking_for_seconds", 0.0))
    }

    fn disable_blocking(&mut self, i: usize, st: &Stack, b: &Value, seconds: f32) {
        let s = seconds * num(b, "disable_cooldown_scale", 1.0);
        let ticks = if s > 0.0 { java_round(s * 20.0) } else { 0 };
        if ticks <= 0 {
            return;
        }
        let group = self.cooldown_group(st);
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.cooldowns.add(&group, ticks);
        }
        self.mob_stop_using_item(i);
        if b.get("disabled_sound").is_some() {
            // The sound's pitch.
            self.random.next_float();
        }
    }

    /// The `USE_COOLDOWN` group, or else the item's id.
    pub(crate) fn cooldown_group(&self, st: &Stack) -> String {
        self.item_component(st, "minecraft:use_cooldown")
            .and_then(|c| c.get("cooldown_group").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| st.item.clone())
    }

    pub(crate) fn on_blocked(&mut self, b: &Value) {
        if b.get("block_sound").is_some() {
            // The sound's pitch.
            self.random.next_float();
        }
    }

    pub fn player_on_cooldown(&self, i: usize, st: &Stack) -> bool {
        let group = self.cooldown_group(st);
        self.living(i).player.as_ref().is_some_and(|p| p.cooldowns.is_on_cooldown(&group))
    }

    /// `ServerPlayerGameMode.useItem` for an item that blocks attacks. Returns whether it started.
    pub fn player_raise_item(&mut self, uid: u64, hand: Slot) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !self.is_player(i) || self.is_spectator(i) {
            return false;
        }
        let Some(st) = self.living(i).item(hand).cloned() else { return false };
        if self.player_on_cooldown(i, &st) || self.item_component(&st, "minecraft:blocks_attacks").is_none() {
            return false;
        }
        self.mob_start_using_item(i, hand);
        self.living(i).using.is_some()
    }
}

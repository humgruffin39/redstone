//! Enchantment effects as the game data defines them (`Enchantment.effects`, the
//! `EnchantmentEffectComponents`), run as `EnchantmentHelper` and `Enchantment` run them: the
//! value effects that change a number (damage, protection, durability, drop chances), the
//! entity effects that act (lightning, fire, damage, explosions, blocks), and the location
//! based ones that stay on while their conditions hold (attributes). Their requirements are
//! loot conditions with the enchanted contexts (`Enchantment.damageContext` and the rest),
//! which draw on the level's generator.
//!
//! An item's enchantments run in the order of its `ItemEnchantments`, an
//! `Object2IntOpenHashMap` keyed by registry holders that hash by identity: the order is not
//! fixed between runs. The simulator runs them in the order the item lists them, and says so
//! when two of them act on the same thing.

use crate::Sim;
use crate::level::flag;
use crate::living::{DamageSource, EffectInstance, Modifier, Operation, Slot};
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// A name kept for the life of the program, for the damage types the game data names.
pub(crate) fn intern(s: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Default::default).lock().expect("names");
    if let Some(n) = names.get(s) {
        return n;
    }
    let n: &'static str = Box::leak(s.to_string().into_boxed_str());
    names.insert(s.to_string(), n);
    n
}

/// `EquipmentSlot.getSerializedName`.
pub(crate) fn slot_name(slot: Slot) -> &'static str {
    match slot {
        Slot::MainHand => "mainhand",
        Slot::OffHand => "offhand",
        Slot::Feet => "feet",
        Slot::Legs => "legs",
        Slot::Chest => "chest",
        Slot::Head => "head",
        Slot::Body => "body",
        Slot::Saddle => "saddle",
    }
}

/// `EquipmentSlotGroup.test`: whether a group named in an enchantment's `slots` holds `slot`.
fn group_holds(group: &str, slot: Slot) -> bool {
    match group {
        "any" => true,
        "hand" => matches!(slot, Slot::MainHand | Slot::OffHand),
        // `EquipmentSlot.isArmor`: the humanoid armor slots and the body.
        "armor" => matches!(slot, Slot::Feet | Slot::Legs | Slot::Chest | Slot::Head | Slot::Body),
        g => g == slot_name(slot),
    }
}

/// `LevelBasedValue.calculate`.
pub(crate) fn level_value(v: &Value, level: i32) -> f32 {
    if let Some(n) = v.as_f64() {
        return n as f32;
    }
    let f = |k: &str| v.get(k).map_or(0.0, |x| level_value(x, level));
    let num = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "minecraft:linear" => num("base") + num("per_level_above_first") * (level - 1) as f32,
        "minecraft:clamped" => f("value").clamp(num("min"), num("max")),
        "minecraft:fraction" => {
            let d = f("denominator");
            if d == 0.0 { 0.0 } else { f("numerator") / d }
        }
        "minecraft:levels_squared" => (level * level) as f32 + num("added"),
        "minecraft:exponent" => f("base").powf(f("power")),
        "minecraft:lookup" => {
            let values = v.get("values").and_then(Value::as_array);
            match values.and_then(|a| a.get((level - 1).max(0) as usize).filter(|_| level >= 1)) {
                Some(x) => x.as_f64().unwrap_or(0.0) as f32,
                None => f("fallback"),
            }
        }
        _ => 0.0,
    }
}

/// `MinMaxBounds.Doubles.matches` (or the ints'): an exact number, or `min` and `max`.
pub(crate) fn in_range(want: &Value, have: f64) -> bool {
    if let Some(n) = want.as_f64() {
        return have == n;
    }
    want.get("min").and_then(Value::as_f64).is_none_or(|m| have >= m)
        && want.get("max").and_then(Value::as_f64).is_none_or(|m| have <= m)
}

/// `MinMaxBounds.Doubles.matchesSqr`: the bounds squared against a square.
fn in_range_sqr(want: &Value, have_sqr: f64) -> bool {
    if let Some(n) = want.as_f64() {
        return have_sqr == n * n;
    }
    let sq = |m: f64| if m < 0.0 { -(m * m) } else { m * m };
    want.get("min").and_then(Value::as_f64).is_none_or(|m| have_sqr >= sq(m))
        && want.get("max").and_then(Value::as_f64).is_none_or(|m| have_sqr <= sq(m))
}

/// The generator an effect draws from.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rng {
    Level,
    Entity(usize),
    /// A loot table's random sequence, by its key.
    Sequence(&'static str),
    /// The generator a loot table made from a seed of its own draws from (`Sim::loot_seeded`).
    Seeded,
}

/// The loot context of an enchanted check (`LootContextParamSets.ENCHANTED_*`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Cx {
    /// `ENCHANTMENT_LEVEL`.
    pub level: i32,
    /// `THIS_ENTITY`.
    pub this: Option<usize>,
    /// `ATTACKING_ENTITY` and `DIRECT_ATTACKING_ENTITY`.
    pub attacker: Option<usize>,
    pub direct: Option<usize>,
    /// `DAMAGE_SOURCE`.
    pub source: Option<DamageSource>,
    /// `ORIGIN`.
    pub origin: [f64; 3],
    /// `TOOL`.
    pub tool: Option<Stack>,
    /// `ENCHANTMENT_ACTIVE`.
    pub active: Option<bool>,
    /// `BLOCK_STATE`.
    pub block: Option<StateId>,
}

/// `EnchantedItemInUse`: the enchanted item and who holds it.
#[derive(Clone, Debug)]
pub(crate) struct InUse {
    pub held: Held,
    /// `owner`, by index.
    pub owner: Option<usize>,
}

/// Where an enchanted item is, for the effects that wear it.
#[derive(Clone, Debug)]
pub(crate) enum Held {
    /// In entity `i`'s slot.
    Slot(usize, Slot),
    /// A stack the caller keeps, which the effects change in place.
    Loose(Stack),
}

impl InUse {
    pub(crate) fn slot(i: usize, slot: Slot) -> InUse {
        InUse { held: Held::Slot(i, slot), owner: Some(i) }
    }

    pub(crate) fn loose(st: Stack, owner: Option<usize>) -> InUse {
        InUse { held: Held::Loose(st), owner }
    }

    fn in_slot(&self) -> Option<Slot> {
        match self.held {
            Held::Slot(_, s) => Some(s),
            Held::Loose(_) => None,
        }
    }
}

/// An item's enchantments and their levels, in the order the item lists them.
pub(crate) fn item_enchantments(st: Option<&Stack>) -> Vec<(String, i32)> {
    st.filter(|s| s.count > 0).map_or_else(Vec::new, |st| enchantments_in(st, "minecraft:enchantments"))
}

/// The enchantments in the component `key` of an item, `ENCHANTMENTS` or `STORED_ENCHANTMENTS`.
pub(crate) fn enchantments_in(st: &Stack, key: &str) -> Vec<(String, i32)> {
    let Some(c) = st.components.as_deref().and_then(|c| from_snbt(c).ok()) else { return Vec::new() };
    let Some(Nbt::Compound(m)) = rdk_core::nbt::path(&c, &[key]) else { return Vec::new() };
    let levels = match m.get("levels") {
        Some(Nbt::Compound(l)) => l,
        _ => m,
    };
    // The game's order is an identity hash's; the ids' order stands in, so that it is the same
    // on every run.
    let mut v: Vec<(String, i32)> = levels
        .iter()
        .filter_map(|(id, n)| {
            let n = match n {
                Nbt::Int(n) => *n,
                Nbt::Byte(n) => *n as i32,
                Nbt::Short(n) => *n as i32,
                _ => return None,
            };
            (n > 0).then(|| (id.clone(), n))
        })
        .collect();
    v.sort();
    v
}

/// The component an item keeps its enchantments in (`EnchantmentHelper.getComponentType`).
pub(crate) fn enchantments_component(st: &Stack) -> &'static str {
    if st.item == "minecraft:enchanted_book" { "minecraft:stored_enchantments" } else { "minecraft:enchantments" }
}

/// `ItemEnchantments.Mutable.set` for each of `levels`: a level of nothing takes it off.
pub(crate) fn set_enchantment_levels(st: &mut Stack, levels: &[(String, i32)]) {
    let key = enchantments_component(st);
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => HashMap::new(),
    };
    let mut have = match m.remove(key) {
        Some(Nbt::Compound(mut e)) => match e.remove("levels") {
            Some(Nbt::Compound(l)) => l,
            _ => e,
        },
        _ => HashMap::new(),
    };
    for (id, level) in levels {
        if *level <= 0 {
            have.remove(id);
        } else {
            have.insert(id.clone(), Nbt::Int((*level).min(255)));
        }
    }
    m.insert(key.to_string(), Nbt::Compound(have));
    st.components = Some(rdk_core::nbt::to_snbt(&Nbt::Compound(m)));
}

/// `stack.set(ENCHANTMENTS, ItemEnchantments.EMPTY)`.
pub(crate) fn clear_enchantments(st: &mut Stack) {
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => HashMap::new(),
    };
    m.insert("minecraft:enchantments".into(), Nbt::Compound(HashMap::new()));
    st.components = Some(rdk_core::nbt::to_snbt(&Nbt::Compound(m)));
}

/// `ItemEnchantments.Mutable.upgrade` for each of `adds` on the item's enchantments: the higher
/// level stays, at most 255; a level of nothing adds nothing.
pub(crate) fn upgrade_enchantments(st: &mut Stack, adds: &[(String, i32)]) {
    let key = enchantments_component(st);
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => HashMap::new(),
    };
    let mut levels = match m.remove(key) {
        Some(Nbt::Compound(mut e)) => match e.remove("levels") {
            Some(Nbt::Compound(l)) => l,
            Some(other) => {
                e.insert("levels".into(), other);
                e
            }
            None => e,
        },
        _ => HashMap::new(),
    };
    for (id, level) in adds {
        if *level > 0 {
            let old = match levels.get(id) {
                Some(Nbt::Int(n)) => *n,
                Some(Nbt::Byte(n)) => *n as i32,
                Some(Nbt::Short(n)) => *n as i32,
                _ => 0,
            };
            levels.insert(id.clone(), Nbt::Int(old.max((*level).min(255))));
        }
    }
    m.insert(key.to_string(), Nbt::Compound(levels));
    st.components = Some(rdk_core::nbt::to_snbt(&Nbt::Compound(m)));
}

impl Sim {
    /// The entries of `component` in enchantment `id`'s effects.
    pub(crate) fn ench_effects(&self, id: &str, component: &str) -> Vec<Value> {
        let Some(e) = self.p.data.enchantments.get(id) else { return Vec::new() };
        match e.effects.get(component) {
            Some(Value::Array(a)) => a.clone(),
            Some(v) => vec![v.clone()],
            None => Vec::new(),
        }
    }

    /// `Enchantment.matchingSlot`.
    pub(crate) fn ench_matches_slot(&self, id: &str, slot: Slot) -> bool {
        self.p.data.enchantments.get(id).is_some_and(|e| e.slots.iter().any(|g| group_holds(g, slot)))
    }

    /// `runIterationOnEquipment`: every slot's enchantments that match the slot, as
    /// `(slot, enchantment, level)`.
    fn ench_on_equipment(&self, i: usize) -> Vec<(Slot, String, i32)> {
        let mut out = Vec::new();
        if !self.is_living(i) {
            return out;
        }
        for slot in Slot::ALL {
            for (id, n) in item_enchantments(self.living(i).item(slot)) {
                if self.ench_matches_slot(&id, slot) {
                    out.push((slot, id, n));
                }
            }
        }
        out
    }

    /// Says that the game runs two or more enchantments of one item in an order that is not fixed.
    fn ench_order_note(&mut self, at: [f64; 3], acting: usize) {
        if acting > 1 {
            let p = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
            self.chance(p, "two enchantments of one item act in the order of an identity hash, which is not fixed");
        }
    }

    // Values and numbers.

    fn rng_float(&mut self, r: Rng) -> f32 {
        match r {
            Rng::Level => self.random.next_float(),
            Rng::Entity(i) => self.entities[i].random.next_float(),
            Rng::Sequence(k) => self.loot_random(k).next_float(),
            Rng::Seeded => self.loot_seeded.next_float(),
        }
    }

    fn rng_double(&mut self, r: Rng) -> f64 {
        match r {
            Rng::Level => self.random.next_double(),
            Rng::Entity(i) => self.entities[i].random.next_double(),
            Rng::Sequence(k) => self.loot_random(k).next_double(),
            Rng::Seeded => self.loot_seeded.next_double(),
        }
    }

    /// `nextInt(bound)` on `r`.
    pub(crate) fn rng_int_pub(&mut self, r: Rng, bound: i32) -> i32 {
        self.rng_int(r, bound)
    }

    fn rng_int(&mut self, r: Rng, bound: i32) -> i32 {
        match r {
            Rng::Level => self.random.next_int(bound),
            Rng::Entity(i) => self.entities[i].random.next_int(bound),
            Rng::Sequence(k) => self.loot_random(k).next_int(bound),
            Rng::Seeded => self.loot_seeded.next_int(bound),
        }
    }

    fn rng_gaussian(&mut self, r: Rng) -> f64 {
        match r {
            Rng::Level => self.random.next_gaussian(),
            Rng::Entity(i) => self.entities[i].random.next_gaussian(),
            Rng::Sequence(k) => self.loot_random(k).next_gaussian(),
            Rng::Seeded => self.loot_seeded.next_gaussian(),
        }
    }

    /// `FloatProvider.sample`.
    pub(crate) fn float_provider(&mut self, v: &Value, r: Rng) -> f32 {
        if let Some(n) = v.as_f64() {
            return n as f32;
        }
        let num = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:constant" => num("value"),
            // `Mth.randomBetween`.
            "minecraft:uniform" => {
                self.rng_float(r) * (num("max_exclusive") - num("min_inclusive")) + num("min_inclusive")
            }
            "minecraft:trapezoid" => {
                let range = num("max") - num("min");
                let start = (range - num("plateau")) / 2.0;
                let end = range - start;
                let a = self.rng_float(r);
                let b = self.rng_float(r);
                num("min") + a * end + b * start
            }
            "minecraft:clamped_normal" => {
                let g = self.rng_gaussian(r) as f32;
                (num("mean") + g * num("deviation")).clamp(num("min"), num("max"))
            }
            _ => 0.0,
        }
    }

    /// `EnchantmentValueEffect.process`.
    fn ench_value(&mut self, e: &Value, level: i32, r: Rng, v: f32) -> f32 {
        let val = |k: &str| e.get(k).map_or(0.0, |x| level_value(x, level));
        match e.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:add" => v + val("value"),
            "minecraft:set" => val("value"),
            "minecraft:multiply" => v * val("factor"),
            "minecraft:all_of" => {
                let mut v = v;
                for x in e.get("effects").and_then(Value::as_array).into_iter().flatten() {
                    v = self.ench_value(x, level, r, v);
                }
                v
            }
            "minecraft:remove_binomial" => {
                let p = val("chance");
                let mut drop = 0i64;
                if v > 128.0 && v * p >= 20.0 && v * (1.0 - p) >= 20.0 {
                    let miu = (v * p).floor() as f64;
                    let sigma = ((v * p * (1.0 - p)) as f64).sqrt();
                    drop = (miu + self.rng_gaussian(r) * sigma).round() as i64;
                    drop = drop.clamp(0, v as i64);
                } else {
                    let mut y = 0;
                    while (y as f32) < v {
                        // RANDOM: `random.nextFloat() < p` for each point.
                        if self.rng_float(r) < p {
                            drop += 1;
                        }
                        y += 1;
                    }
                }
                v - drop as f32
            }
            "minecraft:scale_exponentially" => v * val("base").powf(val("exponent")),
            other => {
                let p = Pos::new(0, 0, 0);
                self.note(p, format!("the enchantment value effect {other} is not copied"));
                v
            }
        }
    }

    /// `NumberProvider.getFloat` in an enchanted context.
    fn ench_number(&mut self, v: &Value, cx: &Cx) -> f32 {
        if let Some(n) = v.as_f64() {
            return n as f32;
        }
        let num = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:constant" => v.get("value").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            "minecraft:enchantment_level" => v.get("amount").map_or(0.0, |a| level_value(a, cx.level)),
            "minecraft:uniform" => {
                let lo = self.ench_number(&num("min"), cx);
                let hi = self.ench_number(&num("max"), cx);
                // `Mth.nextFloat`.
                if lo >= hi { lo } else { self.random.next_float() * (hi - lo) + lo }
            }
            "minecraft:binomial" => {
                let n = self.ench_number(&num("n"), cx) as i32;
                let p = self.ench_number(&num("p"), cx);
                let mut k = 0;
                for _ in 0..n {
                    if self.random.next_float() < p {
                        k += 1;
                    }
                }
                k as f32
            }
            _ => self.ench_loot(cx, |sim, c| sim.context_float(v, c)),
        }
    }

    // Conditions.

    /// Runs `f` in a loot context with what the enchantment's has, drawing from the level's
    /// generator (`Enchantment.damageContext` and the like build one with no random sequence).
    fn ench_loot<T>(&mut self, cx: &Cx, f: impl FnOnce(&mut Sim, &mut crate::loot::Ctx) -> T) -> T {
        let at = Self::cx_pos(cx);
        let params = crate::loot::LootParams {
            state: cx.block,
            tool: cx.tool.clone(),
            entity: cx.this.is_some(),
            this: cx.this,
            source: cx.source.clone(),
            attacker: cx.attacker,
            direct: cx.direct,
            at: Some(cx.origin),
            level: cx.level,
            active: cx.active,
            ..crate::loot::LootParams::origin(at)
        };
        let mut c = Sim::loot_context(&params, None);
        let out = f(self, &mut c);
        self.loot_context_done(c, at, "what an enchantment does");
        out
    }

    fn cx_pos(cx: &Cx) -> Pos {
        Pos::new(cx.origin[0].floor() as i32, cx.origin[1].floor() as i32, cx.origin[2].floor() as i32)
    }

    /// `LootItemCondition.test` with an enchanted context; a name is a registered predicate.
    pub(crate) fn ench_test(&mut self, c: &Value, cx: &Cx) -> bool {
        match c {
            Value::String(id) => {
                let p = self.p.clone();
                match p.data.predicates.get(id.as_str()) {
                    Some(c) => self.ench_test(c, cx),
                    None => false,
                }
            }
            Value::Array(cs) => cs.iter().all(|c| self.ench_test(c, cx)),
            _ => self.ench_condition(c, cx),
        }
    }

    fn ench_condition(&mut self, c: &Value, cx: &Cx) -> bool {
        let kind = c.get("condition").or_else(|| c.get("type")).and_then(Value::as_str).unwrap_or("");
        match kind {
            "minecraft:all_of" => {
                c.get("terms").and_then(Value::as_array).into_iter().flatten().all(|t| self.ench_test(t, cx))
            }
            "minecraft:any_of" => {
                c.get("terms").and_then(Value::as_array).into_iter().flatten().any(|t| self.ench_test(t, cx))
            }
            "minecraft:inverted" => c.get("term").is_some_and(|t| !self.ench_test(t, cx)),
            "minecraft:random_chance" => {
                let p = c.get("chance").map_or(0.0, |p| self.ench_number(p, cx));
                // RANDOM: `context.getRandom().nextFloat() < probability`, the level's generator.
                self.random.next_float() < p
            }
            "minecraft:enchantment_active_check" => {
                cx.active.is_some_and(|a| Some(a) == c.get("active").and_then(Value::as_bool))
            }
            "minecraft:weather_check" => {
                let want = |k: &str| c.get(k).and_then(Value::as_bool);
                want("raining").is_none_or(|w| w == self.is_raining())
                    && want("thundering").is_none_or(|w| w == self.is_thundering())
            }
            "minecraft:time_check" => {
                // `TimeCheck`: the clock's total ticks, modulo the period.
                let mut t = self.clock();
                if let Some(period) = c.get("period").and_then(Value::as_i64).filter(|p| *p != 0) {
                    t %= period;
                }
                c.get("value").is_none_or(|v| in_range(v, t as f64))
            }
            "minecraft:entity_properties" => {
                let who = match c.get("entity").and_then(Value::as_str).unwrap_or("this") {
                    "this" => cx.this,
                    "attacker" => cx.attacker,
                    "direct_attacker" => cx.direct,
                    _ => None,
                };
                let Some(j) = who else { return false };
                match c.get("predicate") {
                    None => true,
                    Some(p) => self.entity_predicate(p, j, cx.origin),
                }
            }
            "minecraft:damage_source_properties" => {
                let Some(src) = cx.source.clone() else { return false };
                c.get("predicate").is_none_or(|p| self.damage_source_predicate(p, &src, cx.origin))
            }
            "minecraft:location_check" => {
                let off = |k: &str| c.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                let at = [cx.origin[0] + off("offsetX"), cx.origin[1] + off("offsetY"), cx.origin[2] + off("offsetZ")];
                c.get("predicate").is_none_or(|p| self.location_predicate(p, at))
            }
            "minecraft:match_tool" => match c.get("predicate") {
                None => cx.tool.is_some(),
                Some(p) => cx.tool.as_ref().is_some_and(|t| self.item_predicate(p, t)),
            },
            "minecraft:block_state_property" => {
                let Some(s) = cx.block else { return false };
                let id = c.get("block").and_then(Value::as_str).unwrap_or("");
                self.p.info(s).id == id
                    && c.get("properties").and_then(Value::as_object).is_none_or(|props| {
                        props.iter().all(|(k, v)| {
                            self.p.data.get(s, k).is_some_and(|have| {
                                v.as_str()
                                    .map_or_else(|| have.parse::<f64>().is_ok_and(|h| in_range(v, h)), |w| w == have)
                            })
                        })
                    })
            }
            "minecraft:environment_attribute_check" => {
                let id = c.get("attribute").and_then(Value::as_str).unwrap_or("");
                let at = Self::cx_pos(cx);
                match self.env_equals(id, c.get("value").unwrap_or(&Value::Null), at) {
                    Some(ok) => ok,
                    None => {
                        self.note(at, format!("a condition asks for the environment attribute {id}, which is not copied"));
                        false
                    }
                }
            }
            _ => self.ench_loot(cx, |sim, x| sim.context_test(c, x)),
        }
    }

    /// `DamageSourcePredicate.matches`: the tags, `is_direct`, and the source and direct entities.
    pub(crate) fn damage_source_predicate(&mut self, p: &Value, src: &DamageSource, origin: [f64; 3]) -> bool {
        for t in p.get("tags").and_then(Value::as_array).into_iter().flatten() {
            let id = t.get("id").and_then(Value::as_str).unwrap_or("").trim_start_matches('#');
            let expected = t.get("expected").and_then(Value::as_bool).unwrap_or(true);
            if self.damage_type_in(src.kind, id) != expected {
                return false;
            }
        }
        for (key, who) in [("direct_entity", src.direct), ("source_entity", src.causing)] {
            if let Some(ep) = p.get(key) {
                let Some(j) = who.and_then(|u| self.index_of(u)) else { return false };
                if !self.entity_predicate(ep, j, origin) {
                    return false;
                }
            }
        }
        if let Some(d) = p.get("is_direct").and_then(Value::as_bool) {
            // `DamageSource.isDirect`: the causing and direct entities are the same.
            return (src.causing == src.direct) == d;
        }
        true
    }

    /// `DamageSource.is(tag)`: the game data's damage type tags, else the simulator's own.
    pub(crate) fn damage_type_in(&self, kind: &str, tag: &str) -> bool {
        let ids = self.p.data.registry_tag("minecraft:damage_type", tag);
        if !ids.is_empty() || self.p.data.registry_tags.contains_key("minecraft:damage_type") {
            return ids.iter().any(|id| id == kind);
        }
        crate::living::damage_in_tag(kind, &format!("minecraft:{}", tag.trim_start_matches("minecraft:")))
            || crate::living::damage_in_tag(kind, tag)
    }

    /// Whether entity type `id` is in `tag`: the game data's entity type tags, else the
    /// simulator's own.
    pub(crate) fn entity_type_in(&self, id: &str, tag: &str) -> bool {
        if self.p.data.registry_tags.contains_key("minecraft:entity_type") {
            return self.p.data.registry_tag("minecraft:entity_type", tag).iter().any(|t| t == id);
        }
        crate::living::type_in_tag(id, tag)
    }

    /// Whether entity `j`'s type is in `want` (an id, a `#tag` or a list).
    fn entity_type_matches(&self, want: &Value, j: usize) -> bool {
        let id = self.entity_type_id(j);
        match want {
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => self.entity_type_in(&id, tag),
                None => *s == id,
            },
            Value::Array(a) => a.iter().any(|v| v.as_str() == Some(id.as_str())),
            _ => false,
        }
    }

    /// `EntityPredicate.matches` on entity `j`, its parts as the game checks them.
    pub(crate) fn entity_predicate(&mut self, p: &Value, j: usize, origin: [f64; 3]) -> bool {
        let Some(m) = p.as_object() else { return true };
        let at = self.entities[j].pos;
        let living = self.is_living(j);
        // `PREDICATE_TYPE_ORDER`: the type first, other entities late, the saved data last.
        let order = |k: &str| match k.trim_start_matches("minecraft:") {
            "entity_type" => -1,
            "vehicle" | "passenger" | "targeted_entity" | "type_specific/lightning" | "type_specific/player" => 1,
            "nbt" => 2,
            _ => 0,
        };
        let mut parts: Vec<(&String, &Value)> = m.iter().collect();
        parts.sort_by_key(|(k, _)| order(k));
        for (k, v) in parts {
            let ok = match k.trim_start_matches("minecraft:") {
                "entity_type" | "type" => self.entity_type_matches(v, j),
                // `Entity.getTags`: the simulator's entities carry none.
                "entity_tags" => {
                    let any = v.get("any_of").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                    let all = v.get("all_of").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                    !any && !all
                }
                "periodic_tick" => v.as_u64().is_some_and(|n| n != 0 && (self.entities[j].ticks as u64).is_multiple_of(n)),
                "flags" => self.flags_predicate(v, j),
                "location" => self.location_predicate(v, at),
                "stepping_on" => {
                    let p = self.entities[j].block_pos().below();
                    let c = [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
                    self.location_predicate(v, c)
                }
                "movement_affected_by" => {
                    let p = self.block_pos_below_that_affects_movement(j);
                    let c = [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
                    self.location_predicate(v, c)
                }
                "movement" => {
                    // `getKnownMovement` scaled to a second.
                    let d = self.known_movement(j).map(|c| c * 20.0);
                    let fall = self.entities[j].fall_distance;
                    let ax = |key: &str, val: f64| v.get(key).is_none_or(|w| in_range(w, val));
                    ax("x", d[0])
                        && ax("y", d[1])
                        && ax("z", d[2])
                        && v.get("speed").is_none_or(|w| in_range_sqr(w, d[0] * d[0] + d[1] * d[1] + d[2] * d[2]))
                        && v.get("horizontal_speed").is_none_or(|w| in_range_sqr(w, d[0] * d[0] + d[2] * d[2]))
                        && ax("vertical_speed", d[1].abs())
                        && ax("fall_distance", fall)
                }
                "distance" => {
                    let d = [at[0] - origin[0], at[1] - origin[1], at[2] - origin[2]];
                    let ax = |key: &str, val: f64| v.get(key).is_none_or(|w| in_range(w, val));
                    ax("x", d[0].abs())
                        && ax("y", d[1].abs())
                        && ax("z", d[2].abs())
                        && v.get("horizontal").is_none_or(|w| in_range_sqr(w, d[0] * d[0] + d[2] * d[2]))
                        && v.get("absolute").is_none_or(|w| in_range_sqr(w, d[0] * d[0] + d[1] * d[1] + d[2] * d[2]))
                }
                "vehicle" => match self.entities[j].vehicle.and_then(|u| self.index_of(u)) {
                    Some(r) => self.entity_predicate(v, r, origin),
                    None => false,
                },
                "passenger" => {
                    let riders: Vec<usize> =
                        self.entities[j].passengers.iter().filter_map(|&u| self.index_of(u)).collect();
                    riders.into_iter().any(|r| self.entity_predicate(v, r, origin))
                }
                "effects" => living && self.effects_predicate(v, j),
                "equipment" => living && self.equipment_predicate(v, j),
                "slots" => living && self.slots_predicate(v, j),
                "type_specific/player" => self.is_player(j) && self.player_predicate(v, j),
                "nbt" => self.entity_nbt_predicate(v, j),
                // `EntityExactDataComponentsPredicate` and `EntityPartialComponentsPredicate`.
                "components" | "predicates" => {
                    let mut unknown = Vec::new();
                    let want = serde_json::json!({ k.trim_start_matches("minecraft:"): v });
                    let have = self.entity_components(j);
                    let ok = self.components_match(&want, &have, crate::component_check::Holder::Entity, &mut unknown);
                    let p = self.entities[j].block_pos();
                    for u in unknown {
                        self.note(p, format!("a condition asks for {u}, which is not copied"));
                    }
                    ok
                }
                "targeted_entity" => match self.is_mob(j).then(|| self.mob_target(j)).flatten() {
                    Some(t) => self.entity_predicate(v, t, origin),
                    None => false,
                },
                "team" => self.team_of(j).is_some_and(|t| v.as_str() == Some(t.name.as_str())),
                "type_specific/sheep" => {
                    let data = if self.is_mob(j) { self.mob_kind(j).loot_entity_data(self, j) } else { None };
                    let sheared = data.as_ref().and_then(|d| d.get("minecraft:type_specific/sheep")?.get("sheared")?.as_bool());
                    sheared.is_some_and(|s| v.get("sheared").and_then(Value::as_bool).is_none_or(|w| w == s))
                }
                "type_specific/cube_mob" => {
                    let size = if self.is_mob(j) { self.mob_kind(j).cube_size(self, j) } else { None };
                    size.is_some_and(|s| v.get("size").is_none_or(|w| in_range(w, s as f64)))
                }
                "type_specific/raider" => {
                    let data = if self.is_mob(j) { self.mob_kind(j).loot_entity_data(self, j) } else { None };
                    data.as_ref().and_then(|d| d.get("minecraft:type_specific/raider")).is_some_and(|have| {
                        // A field left out asks for false.
                        let on = |v: &Value, f: &str| v.get(f).and_then(Value::as_bool).unwrap_or(false);
                        ["has_raid", "is_captain"].iter().all(|f| on(v, f) == on(have, f))
                    })
                }
                "type_specific/lightning" => {
                    let crate::entity::EntityKind::LightningBolt { fires, struck, .. } = &self.entities[j].kind else {
                        return false;
                    };
                    let (fires, struck) = (*fires, struck.clone());
                    // `getHitEntities`: those still alive.
                    v.get("blocks_set_on_fire").is_none_or(|w| in_range(w, fires as f64))
                        && v.get("entity_struck").is_none_or(|w| {
                            struck.iter().any(|&u| {
                                self.index_of(u).is_some_and(|k| self.is_alive(k) && self.entity_predicate(w, k, origin))
                            })
                        })
                }
                "type_specific/fishing_hook" => {
                    // Without `in_open_water` the condition passes for anything.
                    if v.get("in_open_water").is_none() {
                        true
                    } else if let crate::entity::EntityKind::FishingBobber(h) = &self.entities[j].kind {
                        v.get("in_open_water").and_then(Value::as_bool) == Some(h.open_water())
                    } else {
                        false
                    }
                }
                other => {
                    let p = self.entities[j].block_pos();
                    self.note(p, format!("the entity condition {other} is not copied"));
                    false
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// `EntityFlagsPredicate.matches`.
    fn flags_predicate(&self, v: &Value, j: usize) -> bool {
        let want = |k: &str| v.get(k).and_then(Value::as_bool);
        let e = &self.entities[j];
        let living = self.is_living(j);
        let player = living.then(|| self.living(j).player.as_ref()).flatten();
        // Mobs never sprint or fall-fly in the simulator.
        let fall_flying = self.is_gliding(j);
        let checks = [
            ("is_on_ground", e.on_ground),
            ("is_on_fire", self.on_fire(j)),
            ("is_sneaking", player.is_some_and(|p| p.crouching)),
            ("is_sprinting", player.is_some_and(|p| p.sprinting)),
            ("is_swimming", self.is_swimming(j)),
            ("is_flying", living && (fall_flying || self.is_flying(j))),
            ("is_in_water", e.in_water > 0.0 || e.was_touching_water),
        ];
        for (k, have) in checks {
            if want(k).is_some_and(|w| w != have) {
                return false;
            }
        }
        if living && want("is_fall_flying").is_some_and(|w| w != fall_flying) {
            return false;
        }
        !(living && want("is_baby").is_some_and(|w| w != self.living(j).is_baby()))
    }

    /// The villager data of a villager or a zombie villager.
    pub(crate) fn entity_villager_data(&self, j: usize) -> Option<crate::mob::kinds::villager::VillagerData> {
        if let Some(e) = self.villager_ext(j) {
            return Some(e.data);
        }
        if self.is_living(j) && self.living(j).info.id == "minecraft:zombie_villager" {
            return self.mob_ext::<crate::mob::kinds::ZombieExt>(j).map(|z| z.villager_data);
        }
        None
    }

    /// `NbtPredicate` on what `saveWithoutId` would write: the simulator judges the
    /// `VillagerData` a villager or zombie villager saves, and notes anything more.
    fn entity_nbt_predicate(&mut self, v: &Value, j: usize) -> bool {
        let want = match v {
            Value::String(s) => rdk_core::nbt::from_snbt(s).ok(),
            other => Some(rdk_core::brewing::json_to_nbt(other)),
        };
        let Some(rdk_core::nbt::Nbt::Compound(want)) = want else { return false };
        let mut have = match self.saved_entity(j) {
            rdk_core::nbt::Nbt::Compound(m) => m,
            _ => return false,
        };
        if let Some(st) = self.is_player(j).then(|| self.living(j).item(Slot::MainHand)).flatten().filter(|s| s.count > 0) {
            have.insert("SelectedItem".into(), crate::held::stack_to_nbt(st));
        }
        // What the simulator does not write out cannot be told from what the entity lacks.
        if let Some(k) = self.unsaved_keys(j, &have).into_iter().find(|k| want.contains_key(*k)) {
            let p = self.entities[j].block_pos();
            self.note(p, format!("a condition asks for an entity's saved {k}, which the simulator does not write"));
            return false;
        }
        crate::loot::nbt_subset(&rdk_core::nbt::Nbt::Compound(want), &rdk_core::nbt::Nbt::Compound(have))
    }

    /// `LocationPredicate.matches` at `at`: position, dimension, structures (the simulator's
    /// world has none), light, block, fluid and sky.
    pub(crate) fn location_predicate(&mut self, v: &Value, at: [f64; 3]) -> bool {
        if let Some(pos) = v.get("position") {
            let ax = |k: &str, val: f64| pos.get(k).is_none_or(|w| in_range(w, val));
            if !(ax("x", at[0]) && ax("y", at[1]) && ax("z", at[2])) {
                return false;
            }
        }
        if v.get("dimension").and_then(Value::as_str).is_some_and(|d| d != self.dimension().id()) {
            return false;
        }
        let p = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
        // `isLoaded`: all of these fail in a chunk that is not loaded.
        let asks = ["biomes", "structures", "smokey", "light", "block", "fluid"];
        if !self.has_chunk_at(p) && asks.iter().any(|k| v.get(k).is_some()) {
            return false;
        }
        if let Some(set) = v.get("biomes") {
            let is_tag = set.as_str().is_some_and(|s| s.starts_with('#'));
            let biomes = self.holder_list(Some(set), "minecraft:worldgen/biome");
            if is_tag && biomes.is_empty() {
                self.note(p, format!("a condition asks for the biome tag {}, which the game data does not have", set.as_str().unwrap_or("")));
            }
            if !biomes.contains(&self.rules.biome_id) {
                return false;
            }
        }
        // `structureManager().getStructureWithPieceAt(pos, structures).isValid()`.
        if let Some(set) = v.get("structures")
            && !self.in_structure_of(Some(set), p, "a condition")
        {
            return false;
        }
        if v.get("smokey").and_then(Value::as_bool).is_some_and(|w| w != self.smokey_pos(p)) {
            return false;
        }
        if let Some(l) = v.get("light").and_then(|l| l.get("light")) {
            let b = self.max_local_raw_brightness(p);
            if !in_range(l, b as f64) {
                return false;
            }
        }
        if let Some(b) = v.get("block")
            && !self.block_predicate_at(b, p)
        {
            return false;
        }
        if let Some(f) = v.get("fluid")
            && !self.fluid_predicate_at(f, p)
        {
            return false;
        }
        v.get("can_see_sky").and_then(Value::as_bool).is_none_or(|w| w == self.can_see_sky(p))
    }

    /// `BlockPredicate.matches` (the advancement one): blocks, properties.
    pub(crate) fn block_predicate_at(&mut self, b: &Value, p: Pos) -> bool {
        if !self.has_chunk_at(p) {
            return false;
        }
        let s = self.get(p);
        let mut unknown = Vec::new();
        let ok = self.loot_block_matches(b, s) && self.block_entity_matches(b, self.bes.get(p), s, p, &mut unknown);
        for u in unknown {
            self.note(p, format!("a condition asks for {u}, which is not copied"));
        }
        ok
    }

    /// The fluid id at `p`, the same for a source and for flowing fluid.
    fn fluid_id_at(&self, p: Pos) -> Option<&'static str> {
        Some(match self.fluid_at(p)?.kind {
            crate::fluids::FluidKind::Water => "minecraft:water",
            crate::fluids::FluidKind::Lava => "minecraft:lava",
        })
    }

    /// `FluidPredicate.matches`, and the block predicate `MatchingFluidsPredicate.test`: the fluid and
    /// its `source` and `level` (`StatePropertiesPredicate`).
    fn fluid_predicate_at(&self, f: &Value, p: Pos) -> bool {
        let Some(id) = self.fluid_id_at(p) else { return f.get("fluids").is_none() && f.get("state").is_none() };
        let kind = match f.get("fluids") {
            None => true,
            Some(Value::String(x)) => fluid_in(x, id),
            Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(id)),
            _ => false,
        };
        let Some(state) = f.get("state").and_then(Value::as_object).filter(|_| kind) else { return kind };
        let Some(fluid) = self.fluid_at(p) else { return false };
        state.iter().all(|(name, want)| {
            // The rank of a value among the property's: `BooleanProperty` lists true first.
            let rank = |v: &Value| match (name.as_str(), v) {
                ("source", Value::Bool(b)) => Some(!b as i64),
                ("source", v) => ["true", "false"].iter().position(|x| v.as_str() == Some(x)).map(|i| i as i64),
                (_, v) => v.as_i64().or_else(|| v.as_str()?.parse().ok()).filter(|l| (1..=8).contains(l)),
            };
            let have = match name.as_str() {
                "source" => !fluid.source as i64,
                "level" => fluid.amount as i64,
                _ => return false,
            };
            match want {
                Value::Object(r) => {
                    r.get("min").is_none_or(|m| rank(m).is_some_and(|m| have >= m))
                        && r.get("max").is_none_or(|m| rank(m).is_some_and(|m| have <= m))
                }
                v => rank(v) == Some(have),
            }
        })
    }

    /// `MobEffectsPredicate.matches`: each named effect present with its amplifier and
    /// duration in range.
    fn effects_predicate(&self, v: &Value, j: usize) -> bool {
        let Some(m) = v.as_object() else { return true };
        m.iter().all(|(id, want)| match self.living(j).effect(id) {
            None => false,
            Some(e) => crate::component_check::effect_matches(want, e),
        })
    }

    /// `EntityEquipmentPredicate.matches`.
    fn equipment_predicate(&mut self, v: &Value, j: usize) -> bool {
        let Some(m) = v.as_object() else { return true };
        for (k, p) in m {
            let slot = match k.as_str() {
                "head" => Slot::Head,
                "chest" => Slot::Chest,
                "legs" => Slot::Legs,
                "feet" => Slot::Feet,
                "mainhand" => Slot::MainHand,
                "offhand" => Slot::OffHand,
                "body" => Slot::Body,
                "saddle" => Slot::Saddle,
                _ => continue,
            };
            let st = self.living(j).item(slot).cloned().unwrap_or_else(crate::slot_access::empty);
            if !self.item_predicate(p, &st) {
                return false;
            }
        }
        true
    }

    /// `SlotsPredicate.matches`: any of the slots a name covers holds an item that matches.
    fn slots_predicate(&mut self, v: &Value, j: usize) -> bool {
        let Some(m) = v.as_object() else { return true };
        for (k, p) in m {
            let mut held: Vec<Stack> = Vec::new();
            for i in crate::loot_items::slot_range(k).unwrap_or_default() {
                match self.entity_slot(j, i) {
                    Ok(Some(st)) => held.push(st),
                    Ok(None) => {}
                    Err(()) => {
                        let p = self.entities[j].block_pos();
                        self.note(p, format!("a condition asks for the slot {k}, which is not copied"));
                        return false;
                    }
                }
            }
            if !held.iter().any(|st| self.item_predicate(p, st)) {
                return false;
            }
        }
        true
    }

    /// `ItemPredicate.test`: the items, the count, the components asked for exactly, and the
    /// damage sub-predicate.
    pub(crate) fn item_predicate(&mut self, p: &Value, st: &Stack) -> bool {
        let mut unknown = Vec::new();
        let ok = self.item_check(p, Some(st), &mut unknown);
        for u in unknown {
            self.note(Pos::new(0, 0, 0), format!("a condition uses {u}, which the simulator does not copy"));
        }
        ok
    }

    /// `EntitySubPredicates` for players: the game mode, food and input the simulator keeps.
    fn player_predicate(&mut self, v: &Value, j: usize) -> bool {
        let Some(pl) = self.living(j).player.as_ref() else { return false };
        if let Some(modes) = v.get("gamemode").and_then(Value::as_array) {
            let mode = pl.game_mode();
            if !modes.iter().any(|m| m.as_str() == Some(mode)) {
                return false;
            }
        }
        if v.get("level").is_some_and(|w| !in_range(w, pl.experience.level as f64)) {
            return false;
        }
        if let Some(f) = v.get("food")
            && !(f.get("level").is_none_or(|w| in_range(w, pl.food.food_level as f64))
                && f.get("saturation").is_none_or(|w| in_range(w, pl.food.saturation as f64)))
        {
            return false;
        }
        // `StatMatcher`: the type of statistic, what it is of, and the range of its value.
        for m in v.get("stats").and_then(Value::as_array).into_iter().flatten() {
            let of = |k: &str| crate::living::full_id(m.get(k).and_then(Value::as_str).unwrap_or("")).replace(':', ".");
            let name = format!("{}:{}", of("type"), of("stat"));
            let have = pl.stats.get(&name).copied().unwrap_or(0);
            if m.get("value").is_some_and(|w| !in_range(w, have as f64)) {
                return false;
            }
        }
        let known = |k: &str| matches!(k, "gamemode" | "level" | "food" | "stats");
        if v.as_object().is_some_and(|m| m.keys().any(|k| !known(k))) {
            let p = self.entities[j].block_pos();
            self.note(
                p,
                "a condition asks about a player's recipes, advancements, view or input, which the simulator does not keep",
            );
            return false;
        }
        true
    }

    /// `Entity.getBlockPosBelowThatAffectsMyMovement`: the supporting block half a block down.
    fn block_pos_below_that_affects_movement(&self, j: usize) -> Pos {
        let p = self.entities[j].pos;
        match self.entities[j].support.filter(|_| self.entities[j].on_ground) {
            Some(s) => {
                // `getOnPos(0.500001F)`: the support, or a fence's top below.
                let y = (p[1] - 0.500001).floor() as i32;
                if y < s.y { s } else { Pos::new(s.x, y, s.z) }
            }
            None => Pos::new(p[0].floor() as i32, (p[1] - 0.500001).floor() as i32, p[2].floor() as i32),
        }
    }

    // Block predicates of the world generation kind, for `replace_*`.

    /// `BlockPredicate.test(level, pos)` (`net.minecraft.world.level.levelgen.blockpredicates`).
    fn world_block_predicate(&self, v: &Value, pos: Pos) -> bool {
        let off = match v.get("offset").and_then(Value::as_array) {
            Some(a) if a.len() == 3 => Pos::new(
                a[0].as_i64().unwrap_or(0) as i32,
                a[1].as_i64().unwrap_or(0) as i32,
                a[2].as_i64().unwrap_or(0) as i32,
            ),
            _ => Pos::new(0, 0, 0),
        };
        let at = Pos::new(pos.x + off.x, pos.y + off.y, pos.z + off.z);
        let s = self.get(at);
        let info = self.p.info(s);
        let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:matching_blocks" => match v.get("blocks") {
                Some(Value::String(x)) => match x.strip_prefix('#') {
                    Some(tag) => info.has_tag(tag),
                    None => info.id == *x,
                },
                Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(info.id.as_str())),
                _ => false,
            },
            "minecraft:matching_block_tag" => {
                info.has_tag(v.get("tag").and_then(Value::as_str).unwrap_or("").trim_start_matches('#'))
            }
            "minecraft:matching_fluids" => self.fluid_id_at(at).is_some() && self.fluid_predicate_at(v, at),
            "minecraft:replaceable" => self.p.has_flag(s, rdk_core::data::flags::REPLACEABLE),
            // `BlockState.isSolid`.
            "minecraft:solid" => self.p.has_flag(s, rdk_core::data::flags::SOLID),
            "minecraft:inside_world_bounds" => self.in_bounds(at),
            "minecraft:not" => v.get("predicate").is_some_and(|q| !self.world_block_predicate(q, pos)),
            "minecraft:all_of" => list("predicates").iter().all(|q| self.world_block_predicate(q, pos)),
            "minecraft:any_of" => list("predicates").iter().any(|q| self.world_block_predicate(q, pos)),
            "minecraft:true" => true,
            // `UnobstructedPredicate`: `isUnobstructed(Blocks.AIR.defaultBlockState(), pos)`, no
            // entity that blocks building in the block's cube.
            "minecraft:unobstructed" => {
                let b =
                    [at.x as f64, at.y as f64, at.z as f64, at.x as f64 + 1.0, at.y as f64 + 1.0, at.z as f64 + 1.0];
                self.entities_in(&b, |e| e.alive && e.blocks_building()).is_empty()
            }
            _ => false,
        }
    }

    // Entity effects.

    /// `EnchantmentEntityEffect.apply` of `e` on entity `target` at `pos`, the enchantment being
    /// at `level` on `item`.
    pub(crate) fn ench_apply(&mut self, e: &Value, level: i32, item: &mut InUse, target: usize, pos: [f64; 3]) {
        let kind = e.get("type").and_then(Value::as_str).unwrap_or("");
        let at = Pos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
        let lv = |k: &str| e.get(k).map_or(0.0, |x| level_value(x, level));
        match kind {
            "minecraft:all_of" => {
                for x in e.get("effects").and_then(Value::as_array).cloned().unwrap_or_default() {
                    if self.index_of_alive_or_any(target) {
                        self.ench_apply(&x, level, item, target, pos);
                    }
                }
            }
            "minecraft:apply_mob_effect" => {
                if !self.is_living(target) {
                    return;
                }
                let r = Rng::Entity(target);
                let ids = self.holder_list(e.get("to_apply"), "minecraft:mob_effect");
                if ids.is_empty() {
                    return;
                }
                // RANDOM: `HolderSet.getRandomElement`: `nextInt(size)`.
                let k = self.rng_int(r, ids.len() as i32) as usize;
                let (lo, hi) = (lv("min_duration"), lv("max_duration"));
                // RANDOM: `Mth.randomBetween` for the duration, then the amplifier.
                let secs = self.rng_float(r) * (hi - lo) + lo;
                let ticks = (secs * 20.0).round() as i32;
                let (alo, ahi) = (lv("min_amplifier"), lv("max_amplifier"));
                let amp = (self.rng_float(r) * (ahi - alo) + alo).round().max(0.0) as i32;
                self.living_add_effect(target, EffectInstance::new(intern(&ids[k]), ticks, amp));
            }
            "minecraft:damage_entity" => {
                let r = Rng::Entity(target);
                let (lo, hi) = (lv("min_damage"), lv("max_damage"));
                // RANDOM: `Mth.randomBetween(entity.getRandom(), min, max)`.
                let dmg = self.rng_float(r) * (hi - lo) + lo;
                let dt = e.get("damage_type").and_then(Value::as_str).unwrap_or("minecraft:generic");
                let owner = item.owner.map(|o| self.entities[o].uid);
                let src = DamageSource { kind: intern(dt), direct: owner, causing: owner, at: None };
                self.hurt_with(target, &src, dmg);
            }
            "minecraft:change_item_damage" => {
                let change = lv("amount") as i32;
                self.ench_hurt_item(item, change, pos);
            }
            "minecraft:explode" => self.ench_explode(e, level, target, pos),
            "minecraft:ignite" => {
                // `igniteForSeconds`: `igniteForTicks(Mth.floor(seconds * 20.0F))`.
                let ticks = (lv("duration") * 20.0).floor() as i32;
                self.ignite(target, ticks);
            }
            "minecraft:play_sound" => {
                let silent = self.is_living(target) && self.living(target).silent;
                if !silent {
                    let r = Rng::Entity(target);
                    for k in ["volume", "pitch"] {
                        // RANDOM: the volume, then the pitch, on the entity's generator.
                        if let Some(v) = e.get(k) {
                            self.float_provider(v, r);
                        }
                    }
                }
            }
            "minecraft:spawn_particles" => self.ench_particles(e, target, pos),
            "minecraft:summon_entity" => self.ench_summon(e, item, target, pos),
            "minecraft:replace_block" => {
                let off = vec3i(e.get("offset"));
                let p = Pos::new(at.x + off.x, at.y + off.y, at.z + off.z);
                let ok = e.get("predicate").is_none_or(|q| self.world_block_predicate(q, p));
                if ok && let Some(s) = self.ench_provider_state(e.get("block_state"), p, Rng::Entity(target)) {
                    self.set_block(p, s, flag::ALL);
                    if let Some(ev) = e.get("trigger_game_event").and_then(Value::as_str) {
                        self.ench_game_event(ev, p, target);
                    }
                }
            }
            // `ReplaceDisk.apply`: a mob needs the rule `mob_griefing`.
            "minecraft:replace_disk" if self.is_mob(target) && !self.rule_on("mob_griefing", true) => {}
            "minecraft:replace_disk" => {
                let off = vec3i(e.get("offset"));
                let center = Pos::new(at.x + off.x, at.y + off.y, at.z + off.z);
                let dist = lv("radius") as i32;
                let height = lv("height") as i32;
                for y in center.y..=center.y + (height - 1).min(0) {
                    for x in center.x - dist..=center.x + dist {
                        for z in center.z - dist..=center.z + dist {
                            let p = Pos::new(x, y, z);
                            // `distToCenterSqr(position.x, pos.y + 0.5, position.z) < dist * dist`.
                            let (dx, dz) = (x as f64 + 0.5 - pos[0], z as f64 + 0.5 - pos[2]);
                            if dx * dx + dz * dz >= (dist * dist) as f64 {
                                continue;
                            }
                            if !e.get("predicate").is_none_or(|q| self.world_block_predicate(q, p)) {
                                continue;
                            }
                            let Some(s) = self.ench_provider_state(e.get("block_state"), p, Rng::Entity(target)) else {
                                continue;
                            };
                            if self.get(p) != s {
                                self.set_block(p, s, flag::ALL);
                                if let Some(ev) = e.get("trigger_game_event").and_then(Value::as_str) {
                                    self.ench_game_event(ev, p, target);
                                }
                            }
                        }
                    }
                }
            }
            "minecraft:set_block_properties" => {
                let off = vec3i(e.get("offset"));
                let p = Pos::new(at.x + off.x, at.y + off.y, at.z + off.z);
                let old = self.get(p);
                let mut s = old;
                for (k, v) in e.get("properties").and_then(Value::as_object).into_iter().flatten() {
                    if let Some(v) = v.as_str() {
                        s = self.p.data.with(s, k, v);
                    }
                }
                if s != old {
                    self.set_block(p, s, flag::ALL);
                    if let Some(ev) = e.get("trigger_game_event").and_then(Value::as_str) {
                        self.ench_game_event(ev, p, target);
                    }
                }
            }
            "minecraft:run_function" => {
                let f = e.get("function").and_then(Value::as_str).unwrap_or("");
                self.note(at, format!("an enchantment runs the function {f}, which the simulator does not run"));
            }
            "minecraft:apply_exhaustion" => {
                // `ApplyExhaustion`: `causeFoodExhaustion` of a player.
                if self.is_player(target) {
                    self.player_exhaust(target, lv("amount"));
                }
            }
            "minecraft:apply_impulse" => {
                let dir = vec3d(e.get("direction"));
                let scale = vec3d(e.get("coordinate_scale"));
                let mag = lv("magnitude") as f64;
                let (yaw, pitch) = self.entity_rot(target);
                let v = look_transform(pitch, yaw, dir);
                let d = [v[0] * scale[0] * mag, v[1] * scale[1] * mag, v[2] * scale[2] * mag];
                let vel = &mut self.entities[target].vel;
                *vel = [vel[0] + d[0], vel[1] + d[1], vel[2] + d[2]];
                // `applyPostImpulseGraceTime(10)`.
                if self.is_living(target) {
                    let l = self.living_mut(target);
                    l.impulse_grace = l.impulse_grace.max(10);
                }
            }
            other => self.note(at, format!("the enchantment effect {other} is not copied")),
        }
    }

    fn index_of_alive_or_any(&self, i: usize) -> bool {
        i < self.entities.len()
    }

    /// The ids a `HolderSet` names: one id, a list, or a `#tag` from the game data's registry tags.
    pub(crate) fn holder_list(&self, v: Option<&Value>, registry: &str) -> Vec<String> {
        match v {
            Some(Value::String(s)) => match s.strip_prefix('#') {
                Some(tag) => self.p.data.registry_tag(registry, tag).to_vec(),
                None => vec![s.clone()],
            },
            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }

    /// `BlockStateProvider.getState`, a plain state or a provider the simulator knows.
    fn ench_provider_state(&mut self, v: Option<&Value>, p: Pos, _r: Rng) -> Option<StateId> {
        let v = v?;
        match self.json_provider(v) {
            Some(prov) => Some(self.provide(&prov, p)),
            None => {
                self.note(p, "an enchantment places a block from a provider that is not copied");
                None
            }
        }
    }

    /// `level.gameEvent(entity, event, pos)`.
    fn ench_game_event(&mut self, ev: &str, p: Pos, by: usize) {
        if let Some(e) = crate::vibration::GameEvent::from_id(ev) {
            let uid = self.entities[by].uid;
            self.game_event_at(e, p, crate::vibration::Context::of(Some(crate::vibration::Source::Entity(uid)), None));
        }
    }

    /// The yaw and pitch of entity `i`.
    pub(crate) fn entity_rot(&self, i: usize) -> (f32, f32) {
        if self.is_living(i) {
            let l = self.living(i);
            (l.y_rot, l.x_rot)
        } else if let crate::EntityKind::Attached(a) = &self.entities[i].kind {
            a.rot()
        } else {
            (self.entity_y_rot(i), self.entities[i].rot[1])
        }
    }

    /// `ExplodeEffect.apply`.
    fn ench_explode(&mut self, e: &Value, level: i32, target: usize, pos: [f64; 3]) {
        let off = vec3d(e.get("offset"));
        let at = [pos[0] + off[0], pos[1] + off[1], pos[2] + off[2]];
        let attribute = e.get("attribute_to_user").and_then(Value::as_bool).unwrap_or(false);
        let damage = e.get("damage_type").and_then(Value::as_str).map(intern);
        let interaction = match e.get("block_interaction").and_then(Value::as_str).unwrap_or("none") {
            "block" => crate::explosion::Interaction::Block,
            "mob" => crate::explosion::Interaction::Mob,
            "tnt" => crate::explosion::Interaction::Tnt,
            "trigger" => crate::explosion::Interaction::Trigger,
            _ => crate::explosion::Interaction::None,
        };
        let immune = match e.get("immune_blocks") {
            Some(Value::String(s)) => Some(intern(s)),
            Some(Value::Array(a)) => Some(intern(&a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","))),
            _ => None,
        };
        let calc = crate::explosion::Calculator::Simple {
            blocks: !matches!(interaction, crate::explosion::Interaction::None),
            damages: damage.is_some(),
            knockback: e.get("knockback_multiplier").map(|k| level_value(k, level)),
            immune,
        };
        let radius = e.get("radius").map_or(0.0, |r| level_value(r, level)).max(0.0);
        let fire = e.get("create_fire").and_then(Value::as_bool).unwrap_or(false);
        self.explode(attribute.then_some(target), damage, Some(calc), at, radius, fire, interaction);
    }

    /// `SpawnParticlesEffect.apply`: only its draws, on the entity's generator.
    fn ench_particles(&mut self, e: &Value, target: usize, _pos: [f64; 3]) {
        let r = Rng::Entity(target);
        let in_box = |k: &str| e.get(k).and_then(|v| v.get("type")).and_then(Value::as_str) == Some("in_bounding_box");
        let (h, v) = (in_box("horizontal_position"), in_box("vertical_position"));
        // RANDOM: x, y and z within the box when so placed.
        for b in [h, v, h] {
            if b {
                self.rng_double(r);
            }
        }
        for k in ["horizontal_velocity", "vertical_velocity", "horizontal_velocity"] {
            if let Some(base) = e.get(k).and_then(|v| v.get("base")) {
                self.float_provider(base, r);
            }
        }
        if let Some(s) = e.get("speed") {
            self.float_provider(s, r);
        }
    }

    /// `SummonEntityEffect.apply`: one of the types, `spawn(level, pos, TRIGGERED)`, put at the
    /// exact place; a lightning bolt is caused by a player who holds the item.
    fn ench_summon(&mut self, e: &Value, item: &InUse, target: usize, pos: [f64; 3]) {
        let p = Pos::new(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
        if !crate::world::in_spawnable_bounds(p) {
            return;
        }
        let types = self.holder_list(e.get("entity"), "minecraft:entity_type");
        if types.is_empty() {
            return;
        }
        // RANDOM: `getRandomElement(serverLevel.getRandom())`.
        let k = self.random.next_int(types.len() as i32) as usize;
        let id = types[k].clone();
        if id == "minecraft:lightning_bolt" {
            // `EntityType.create` then `snapTo(x + 0.5, y, z + 0.5, wrapDegrees(nextFloat() * 360), 0)`.
            let uid = self.summon_lightning([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5], false);
            // RANDOM: the yaw `snapTo` draws on the level's generator.
            self.random.next_float();
            if let Some(i) = self.index_of(uid) {
                self.set_entity_pos(i, pos);
                if let Some(o) = item.owner.filter(|&o| self.is_player(o)) {
                    let ou = self.entities[o].uid;
                    self.lightning_set_cause(i, ou);
                }
            }
            return;
        }
        let made = self.spawn_mob_from_item(
            &id,
            p,
            crate::mob::SpawnReason::Triggered,
            false,
            false,
            crate::mob::item_spawn::FromItem::Nothing,
        );
        match made {
            Some(i) => {
                if e.get("join_team").and_then(Value::as_bool) == Some(true) {
                    self.share_team(target, i);
                }
                self.set_entity_pos(i, pos);
            }
            None => self.note(p, format!("an enchantment would summon {id}, which the simulator cannot")),
        }
    }

    /// `ItemStack.hurtAndBreak(amount, level, player, onBreak)` of an enchanted item in use: the
    /// change goes through `processDurabilityChange` unless it heals, and the item breaks at
    /// its most.
    fn ench_hurt_item(&mut self, item: &mut InUse, change: i32, pos: [f64; 3]) {
        let st = match &item.held {
            Held::Slot(i, s) => self.living(*i).item(*s).cloned(),
            Held::Loose(st) => Some(st.clone()),
        };
        let Some(mut st) = st.filter(|s| s.count > 0) else { return };
        let max = self.max_damage(&st);
        // `has(MAX_DAMAGE) && has(DAMAGE)`.
        if max <= 0 || !crate::mob::equipment::damageable(self, &st) {
            return;
        }
        let creative_owner =
            item.owner.is_some_and(|o| self.is_player(o) && self.living(o).player.as_ref().is_some_and(|p| p.creative));
        if creative_owner {
            return;
        }
        let amount = if change > 0 { self.ench_durability_change(&st, change, pos) } else { change };
        if amount == 0 {
            return;
        }
        let d = (self.damage_value(&st) + amount).clamp(0, max);
        self.set_damage_value(&mut st, d);
        let broken = (d >= max).then(|| st.clone());
        if broken.is_some() {
            st.count -= 1;
        }
        let left = (st.count > 0).then_some(st);
        match &mut item.held {
            Held::Slot(i, s) => {
                let (i, s) = (*i, *s);
                self.living_mut(i).equipment[s as usize] = left;
                if let Some(broken) = broken {
                    self.equipped_item_broken(i, s, &broken);
                }
            }
            Held::Loose(st) => match left {
                Some(l) => *st = l,
                None => st.count = 0,
            },
        }
    }

    // What `EnchantmentHelper` asks.

    /// `EnchantmentHelper.processDurabilityChange`: the `item_damage` effects (unbreaking), on
    /// the level's generator.
    pub(crate) fn ench_durability_change(&mut self, st: &Stack, amount: i32, at: [f64; 3]) -> i32 {
        self.ench_item_value(st, "minecraft:item_damage", amount as f32, at) as i32
    }

    /// `EnchantmentHelper.modifyDurabilityToRepairFromXp` (`repair_with_xp`): at least nothing.
    pub(crate) fn ench_repair_from_xp(&mut self, st: &Stack, amount: i32, at: [f64; 3]) -> i32 {
        (self.ench_item_value(st, "minecraft:repair_with_xp", amount as f32, at) as i32).max(0)
    }

    /// `EnchantmentHelper.processAmmoUse` (`ammo_use`), with the ammo as the tool.
    pub(crate) fn ench_ammo_use(&mut self, weapon: &Stack, ammo: &Stack, amount: i32, at: [f64; 3]) -> i32 {
        self.ench_item_value_with(weapon, Some(ammo.clone()), "minecraft:ammo_use", amount as f32, at) as i32
    }

    /// `EnchantmentHelper.processBlockExperience` (`block_experience`).
    pub(crate) fn ench_block_experience(&mut self, tool: &Stack, amount: i32, at: [f64; 3]) -> i32 {
        self.ench_item_value(tool, "minecraft:block_experience", amount as f32, at) as i32
    }

    /// `EnchantmentHelper.getPiercingCount` (`projectile_piercing`), with the ammo as the tool.
    pub(crate) fn ench_piercing(&mut self, weapon: &Stack, ammo: &Stack, at: [f64; 3]) -> i32 {
        self.ench_item_value_with(weapon, Some(ammo.clone()), "minecraft:projectile_piercing", 0.0, at).max(0.0) as i32
    }

    fn ench_item_value(&mut self, st: &Stack, component: &str, v: f32, at: [f64; 3]) -> f32 {
        self.ench_item_value_with(st, Some(st.clone()), component, v, at)
    }

    /// `modifyItemFilteredCount`: each enchantment of `st` with `component` changes `v` where its
    /// requirements hold with `tool` as the tool.
    fn ench_item_value_with(&mut self, st: &Stack, tool: Option<Stack>, component: &str, v: f32, at: [f64; 3]) -> f32 {
        let mut v = v;
        let mut acting = 0;
        for (id, level) in item_enchantments(Some(st)) {
            let effects = self.ench_effects(&id, component);
            if effects.is_empty() {
                continue;
            }
            acting += 1;
            let cx = Cx { level, tool: tool.clone(), origin: at, ..Default::default() };
            for ce in effects {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    v = self.ench_value(&ce["effect"], level, Rng::Level, v);
                }
            }
        }
        self.ench_order_note(at, acting);
        v
    }

    /// `modifyEntityFilteredValue` on `entity`'s generator, for a weapon held by or shot as it.
    fn ench_entity_value(&mut self, st: &Stack, component: &str, entity: usize, v: f32) -> f32 {
        let mut v = v;
        let at = self.entities[entity].pos;
        for (id, level) in item_enchantments(Some(st)) {
            let cx = Cx { level, this: Some(entity), origin: at, ..Default::default() };
            for ce in self.ench_effects(&id, component) {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    v = self.ench_value(&ce["effect"], level, Rng::Entity(entity), v);
                }
            }
        }
        v
    }

    /// `EnchantmentHelper.processProjectileCount` (`projectile_count`), at least 0.
    pub(crate) fn ench_projectile_count(&mut self, weapon: &Stack, shooter: usize, count: i32) -> i32 {
        (self.ench_entity_value(weapon, "minecraft:projectile_count", shooter, count as f32) as i32).max(0)
    }

    /// `EnchantmentHelper.processProjectileSpread` (`projectile_spread`), at least 0.
    pub(crate) fn ench_projectile_spread(&mut self, weapon: &Stack, shooter: usize, angle: f32) -> f32 {
        self.ench_entity_value(weapon, "minecraft:projectile_spread", shooter, angle).max(0.0)
    }

    /// `EnchantmentHelper.getTridentReturnToOwnerAcceleration` (`trident_return_acceleration`).
    pub(crate) fn ench_trident_return(&mut self, weapon: &Stack, trident: usize) -> i32 {
        (self.ench_entity_value(weapon, "minecraft:trident_return_acceleration", trident, 0.0) as i32).max(0)
    }

    /// `EnchantmentHelper.getFishingTimeReduction` and `getFishingLuckBonus`, by the component.
    pub(crate) fn ench_fishing(&mut self, rod: &Stack, component: &str, fisher: usize) -> f32 {
        self.ench_entity_value(rod, component, fisher, 0.0)
    }

    /// `EnchantmentHelper.processMobExperience` (`mob_experience`) of a living killer.
    pub(crate) fn ench_mob_experience(&mut self, killer: usize, killed: usize, amount: i32) -> i32 {
        if !self.is_living(killer) {
            return amount;
        }
        let mut v = amount as f32;
        for (slot, id, level) in self.ench_on_equipment(killer) {
            let _ = slot;
            let at = self.entities[killed].pos;
            let cx = Cx { level, this: Some(killed), origin: at, ..Default::default() };
            for ce in self.ench_effects(&id, "minecraft:mob_experience") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    v = self.ench_value(&ce["effect"], level, Rng::Entity(killed), v);
                }
            }
        }
        v as i32
    }

    /// An unfiltered value effect (`crossbow_charge_time`, `trident_spin_attack_strength`) of
    /// the highest... each enchantment of `st`, on the holder's generator.
    pub(crate) fn ench_unfiltered(&mut self, st: &Stack, component: &str, holder: usize, v: f32) -> f32 {
        let mut v = v;
        for (id, level) in item_enchantments(Some(st)) {
            for e in self.ench_effects(&id, component) {
                v = self.ench_value(&e, level, Rng::Entity(holder), v);
            }
        }
        v
    }

    /// `modifyDamageFilteredValue` over a weapon: `damage`, `knockback`, `armor_effectiveness`
    /// and `smash_damage_per_fallen_block`, on the victim's generator.
    pub(crate) fn ench_damage_value(
        &mut self,
        weapon: &Stack,
        component: &str,
        victim: usize,
        src: &DamageSource,
        v: f32,
    ) -> f32 {
        let mut v = v;
        let mut acting = 0;
        let at = self.entities[victim].pos;
        for (id, level) in item_enchantments(Some(weapon)) {
            let effects = self.ench_effects(&id, component);
            if effects.is_empty() {
                continue;
            }
            acting += 1;
            let cx = self.damage_cx(level, victim, src);
            for ce in effects {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    v = self.ench_value(&ce["effect"], level, Rng::Entity(victim), v);
                }
            }
        }
        let _ = (acting, at);
        v
    }

    /// `Enchantment.damageContext`.
    fn damage_cx(&self, level: i32, victim: usize, src: &DamageSource) -> Cx {
        Cx {
            level,
            this: Some(victim),
            attacker: src.causing.and_then(|u| self.met(u)),
            direct: src.direct.and_then(|u| self.met(u)),
            source: Some(src.clone()),
            origin: self.entities[victim].pos,
            ..Default::default()
        }
    }

    /// `EnchantmentHelper.getDamageProtection`: the `damage_protection` of everything worn.
    pub(crate) fn ench_damage_protection(&mut self, victim: usize, src: &DamageSource) -> f32 {
        let mut v = 0.0;
        for (_slot, id, level) in self.ench_on_equipment(victim) {
            let cx = self.damage_cx(level, victim, src);
            for ce in self.ench_effects(&id, "minecraft:damage_protection") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    v = self.ench_value(&ce["effect"], level, Rng::Entity(victim), v);
                }
            }
        }
        v
    }

    /// `EnchantmentHelper.isImmuneToDamage`: a `damage_immunity` whose requirements hold.
    pub(crate) fn ench_immune_to_damage(&mut self, victim: usize, src: &DamageSource) -> bool {
        let mut immune = false;
        for (_slot, id, level) in self.ench_on_equipment(victim) {
            if immune {
                break;
            }
            let cx = self.damage_cx(level, victim, src);
            for ce in self.ench_effects(&id, "minecraft:damage_immunity") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    immune = true;
                    break;
                }
            }
        }
        immune
    }

    /// `EnchantmentHelper.processEquipmentDropChance(level, entity, killingBlow, chance)`, which
    /// `Mob.dropCustomDeathLoot` calls with the living killer as `entity`: the killer's worn
    /// `equipment_drops` for victim on victim, then the killer's again for attacker on victim
    /// (looting), all in the damage context of the killer, on the killer's generator.
    pub(crate) fn ench_equipment_drop_chance(&mut self, entity: usize, src: &DamageSource, chance: f32) -> f32 {
        let mut v = chance;
        let run = |sim: &mut Sim, holder: usize, enchanted: &str, v: &mut f32| {
            for (_slot, id, level) in sim.ench_on_equipment(holder) {
                let cx = sim.damage_cx(level, entity, src);
                for ce in sim.ench_effects(&id, "minecraft:equipment_drops") {
                    let en = ce.get("enchanted").and_then(Value::as_str).unwrap_or("");
                    let af = ce.get("affected").and_then(Value::as_str).unwrap_or("victim");
                    if en == enchanted && af == "victim" && ce.get("requirements").is_none_or(|r| sim.ench_test(r, &cx))
                    {
                        *v = sim.ench_value(&ce["effect"], level, Rng::Entity(entity), *v);
                    }
                }
            }
        };
        run(self, entity, "victim", &mut v);
        if let Some(a) = src.causing.and_then(|u| self.met(u)).filter(|&a| self.is_living(a)) {
            run(self, a, "attacker", &mut v);
        }
        v
    }

    /// `EnchantmentHelper.doPostAttackEffects`: with a living attacker's weapon, its main hand
    /// (`getWeaponItem`).
    pub(crate) fn ench_post_attack_effects(&mut self, victim: usize, src: &DamageSource) {
        let weapon = src
            .causing
            .and_then(|u| self.met(u))
            .filter(|&a| self.is_living(a))
            .and_then(|a| self.living(a).item(Slot::MainHand).cloned())
            .filter(|s| s.count > 0);
        self.ench_post_attack(victim, src, weapon, false);
    }

    /// `EnchantmentHelper.doPostAttackEffectsWithItemSourceOnBreak`: the victim's worn
    /// enchantments for the victim, then the weapon's for a living attacker (as in its main
    /// hand); with no living attacker, the weapon's still act when it can break
    /// (`attackerless`). Gives the weapon back as the effects left it, empty when broken.
    pub(crate) fn ench_post_attack(
        &mut self,
        victim: usize,
        src: &DamageSource,
        weapon: Option<Stack>,
        attackerless: bool,
    ) -> Option<Stack> {
        let victim_uid = self.entities[victim].uid;
        if self.is_living(victim) {
            for (slot, id, level) in self.ench_on_equipment(victim) {
                let Some(v) = self.index_of(victim_uid) else { return weapon };
                let mut item = InUse::slot(v, slot);
                self.ench_post_attack_one(&id, level, &mut item, "victim", v, src);
            }
        }
        let weapon = weapon.filter(|w| w.count > 0)?;
        let attacker = src.causing.and_then(|u| self.met(u)).filter(|&a| self.is_living(a));
        if attacker.is_none() && !attackerless {
            return Some(weapon);
        }
        let mut item = match attacker {
            Some(a) if self.living(a).item(Slot::MainHand) == Some(&weapon) => InUse::slot(a, Slot::MainHand),
            Some(a) => InUse::loose(weapon.clone(), Some(a)),
            None => InUse::loose(weapon.clone(), None),
        };
        for (id, level) in item_enchantments(Some(&weapon)) {
            if attacker.is_some() && !self.ench_matches_slot(&id, Slot::MainHand) {
                continue;
            }
            let Some(v) = self.index_of(victim_uid) else { break };
            self.ench_post_attack_one(&id, level, &mut item, "attacker", v, src);
        }
        match item.held {
            Held::Loose(st) => Some(st),
            Held::Slot(a, s) => Some(self.living(a).item(s).cloned().unwrap_or(Stack { count: 0, ..weapon })),
        }
    }

    /// `Enchantment.doPostAttack` of one enchantment for one side.
    fn ench_post_attack_one(
        &mut self,
        id: &str,
        level: i32,
        item: &mut InUse,
        side: &str,
        victim: usize,
        src: &DamageSource,
    ) {
        for ce in self.ench_effects(id, "minecraft:post_attack") {
            if ce.get("enchanted").and_then(Value::as_str) != Some(side) {
                continue;
            }
            let Some(v) = (victim < self.entities.len()).then_some(victim) else { return };
            let cx = self.damage_cx(level, v, src);
            if !ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                continue;
            }
            let target = match ce.get("affected").and_then(Value::as_str).unwrap_or("victim") {
                "attacker" => src.causing.and_then(|u| self.met(u)),
                "damaging_entity" => src.direct.and_then(|u| self.met(u)),
                _ => Some(v),
            };
            if let Some(t) = target {
                let pos = self.entities[t].pos;
                self.ench_apply(&ce["effect"], level, item, t, pos);
            }
        }
    }

    /// `EnchantmentHelper.doPostPiercingAttackEffects`: the main hand's `post_piercing_attack`.
    pub(crate) fn ench_post_piercing_attack(&mut self, user: usize) {
        let Some(weapon) = self.living(user).item(Slot::MainHand).cloned() else { return };
        for (id, level) in item_enchantments(Some(&weapon)) {
            if !self.ench_matches_slot(&id, Slot::MainHand) {
                continue;
            }
            let pos = self.entities[user].pos;
            let cx = Cx { level, this: Some(user), origin: pos, ..Default::default() };
            for ce in self.ench_effects(&id, "minecraft:post_piercing_attack") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    let mut item = InUse::slot(user, Slot::MainHand);
                    self.ench_apply(&ce["effect"], level, &mut item, user, pos);
                }
            }
        }
    }

    /// `EnchantmentHelper.tickEffects`: each worn enchantment's `tick` effects.
    pub(crate) fn ench_tick(&mut self, i: usize) {
        let uid = self.entities[i].uid;
        for (slot, id, level) in self.ench_on_equipment(i) {
            let Some(i) = self.index_of(uid) else { return };
            let pos = self.entities[i].pos;
            let cx = Cx { level, this: Some(i), origin: pos, ..Default::default() };
            for ce in self.ench_effects(&id, "minecraft:tick") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    let mut item = InUse::slot(i, slot);
                    self.ench_apply(&ce["effect"], level, &mut item, i, pos);
                }
            }
        }
    }

    /// `EnchantmentHelper.onProjectileSpawned`: the weapon's `projectile_spawned` effects on the
    /// projectile (flame).
    pub(crate) fn ench_projectile_spawned(&mut self, weapon: &Stack, projectile: usize) {
        let owner = self.entities[projectile].owner.and_then(|u| self.index_of(u)).filter(|&o| self.is_living(o));
        let mut item = InUse::loose(weapon.clone(), owner);
        for (id, level) in item_enchantments(Some(weapon)) {
            let pos = self.entities[projectile].pos;
            let cx = Cx { level, this: Some(projectile), origin: pos, ..Default::default() };
            for ce in self.ench_effects(&id, "minecraft:projectile_spawned") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    self.ench_apply(&ce["effect"], level, &mut item, projectile, pos);
                }
            }
        }
    }

    /// `EnchantmentHelper.onHitBlock`: the weapon's `hit_block` effects where projectile `p`
    /// hit `state` at `at` (channeling on a lightning rod in a thunderstorm). Gives the weapon
    /// back as the effects left it, empty when broken.
    pub(crate) fn ench_hit_block(
        &mut self,
        weapon: &Stack,
        owner: Option<usize>,
        p: usize,
        at: [f64; 3],
        state: StateId,
    ) -> Stack {
        let mut item = InUse::loose(weapon.clone(), owner);
        let uid = self.entities[p].uid;
        for (id, level) in item_enchantments(Some(weapon)) {
            let Some(p) = self.index_of(uid) else { break };
            let cx = Cx { level, this: Some(p), origin: at, block: Some(state), ..Default::default() };
            for ce in self.ench_effects(&id, "minecraft:hit_block") {
                if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                    self.ench_apply(&ce["effect"], level, &mut item, p, at);
                }
            }
        }
        match item.held {
            Held::Loose(st) => st,
            Held::Slot(..) => weapon.clone(),
        }
    }

    /// `EnchantmentHelper.runLocationChangedEffects`: each worn enchantment's `location_changed`
    /// effects turn on (and act, an entity effect every time) while their requirements hold,
    /// and off when they stop holding.
    pub(crate) fn ench_location_changed(&mut self, i: usize) {
        let uid = self.entities[i].uid;
        for (slot, id, level) in self.ench_on_equipment(i) {
            let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return };
            self.ench_location_changed_one(i, slot, &id, level);
        }
    }

    /// `runLocationChangedEffects(level, stack, entity, slot)`: the item just put in `slot`.
    pub(crate) fn ench_location_changed_item(&mut self, i: usize, slot: Slot, st: &Stack) {
        let uid = self.entities[i].uid;
        for (id, level) in item_enchantments(Some(st)) {
            if !self.ench_matches_slot(&id, slot) {
                continue;
            }
            let Some(i) = self.index_of(uid).filter(|&i| self.is_living(i)) else { return };
            self.ench_location_changed_one(i, slot, &id, level);
        }
    }

    /// `Enchantment.runLocationChangedEffects`, for an enchantment that matches the slot.
    fn ench_location_changed_one(&mut self, i: usize, slot: Slot, id: &str, level: i32) {
        let effects = self.ench_effects(id, "minecraft:location_changed");
        for (k, ce) in effects.iter().enumerate() {
            let key = (slot, id.to_string(), k);
            let was = self.living(i).location_effects.contains(&key);
            let pos = self.entities[i].pos;
            let cx = Cx { level, this: Some(i), origin: pos, active: Some(was), ..Default::default() };
            if ce.get("requirements").is_none_or(|r| self.ench_test(r, &cx)) {
                if !was {
                    self.living_mut(i).location_effects.push(key);
                }
                let mut item = InUse::slot(i, slot);
                self.ench_location_on(&ce["effect"], level, &mut item, i, pos, !was);
                if !self.entities[i].alive || !self.is_living(i) {
                    return;
                }
            } else if was {
                self.living_mut(i).location_effects.retain(|e| *e != key);
                self.ench_location_off(&ce["effect"], level, slot, i);
            }
        }
    }

    /// `EnchantmentHelper.stopLocationBasedEffects(stack, entity, slot)`: the item that left
    /// `slot` turns its active effects off.
    pub(crate) fn ench_stop_item(&mut self, i: usize, slot: Slot, st: &Stack) {
        for (id, level) in item_enchantments(Some(st)) {
            if !self.ench_matches_slot(&id, slot) {
                continue;
            }
            let active: Vec<(Slot, String, usize)> =
                self.living(i).location_effects.iter().filter(|e| e.0 == slot && e.1 == id).cloned().collect();
            let effects = self.ench_effects(&id, "minecraft:location_changed");
            for key in active {
                self.living_mut(i).location_effects.retain(|e| *e != key);
                if let Some(ce) = effects.get(key.2) {
                    self.ench_location_off(&ce["effect"], level, slot, i);
                }
            }
        }
    }

    /// `EnchantmentLocationBasedEffect.onChangedBlock`.
    pub(crate) fn ench_location_on(
        &mut self,
        e: &Value,
        level: i32,
        item: &mut InUse,
        i: usize,
        pos: [f64; 3],
        became_active: bool,
    ) {
        match e.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:attribute" => {
                if became_active && let Some(slot) = item.in_slot() {
                    let (attr, m) = attribute_modifier(e, level, slot);
                    self.living_mut(i).attributes.add_modifier(&attr, m);
                }
            }
            "minecraft:all_of" => {
                for x in e.get("effects").and_then(Value::as_array).cloned().unwrap_or_default() {
                    self.ench_location_on(&x, level, item, i, pos, became_active);
                }
            }
            _ => self.ench_apply(e, level, item, i, pos),
        }
    }

    /// `EnchantmentLocationBasedEffect.onDeactivated`: an attribute comes off.
    pub(crate) fn ench_location_off(&mut self, e: &Value, level: i32, slot: Slot, i: usize) {
        match e.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:attribute" => {
                let (attr, m) = attribute_modifier(e, level, slot);
                self.living_mut(i).attributes.remove_modifier(&attr, &m.id);
            }
            "minecraft:all_of" => {
                for x in e.get("effects").and_then(Value::as_array).cloned().unwrap_or_default() {
                    self.ench_location_off(&x, level, slot, i);
                }
            }
            _ => {}
        }
    }

    /// `EnchantmentHelper.forEachModifier(stack, slot)`: the `attributes` of an item's
    /// enchantments that match the slot, as `(attribute, modifier)`.
    pub(crate) fn ench_attribute_modifiers(&self, st: &Stack, slot: Slot) -> Vec<(String, Modifier)> {
        let mut out = Vec::new();
        for (id, level) in item_enchantments(Some(st)) {
            if !self.ench_matches_slot(&id, slot) {
                continue;
            }
            for e in self.ench_effects(&id, "minecraft:attributes") {
                out.push(attribute_modifier(&e, level, slot));
            }
        }
        out
    }

    /// `EnchantmentHelper.getEnchantmentLevel(enchantment, entity)`: the highest level of it on
    /// what the entity wears where it counts.
    pub(crate) fn ench_level_on(&self, i: usize, id: &str) -> i32 {
        Slot::ALL
            .iter()
            .filter(|&&s| self.ench_matches_slot(id, s))
            .filter_map(|&s| self.living(i).item(s))
            .map(|st| item_enchantments(Some(st)).into_iter().find(|(e, _)| e == id).map_or(0, |e| e.1))
            .max()
            .unwrap_or(0)
    }

    // Choosing enchantments.

    /// Whether `item` is in an item `HolderSet` (a `#tag` or ids).
    fn item_in_holder_set(&self, set: &rdk_core::enchant::HolderSet, item: &str) -> bool {
        match set {
            rdk_core::enchant::HolderSet::Tag(t) => {
                let t = if t.contains(':') { t.clone() } else { format!("minecraft:{t}") };
                self.p.data.item(item).is_some_and(|i| i.has_tag(&t))
            }
            rdk_core::enchant::HolderSet::Direct(ids) => ids.iter().any(|x| x == item),
        }
    }

    /// `Enchantment.canEnchant` (`isSupportedItem`).
    pub(crate) fn ench_supported_item(&self, id: &str, item: &str) -> bool {
        self.p.data.enchantments.get(id).is_some_and(|e| self.item_in_holder_set(&e.supported_items, item))
    }

    /// `Enchantment.isPrimaryItem`: supported, and among the primary items if it names them.
    fn ench_primary_item(&self, e: &rdk_core::enchant::Enchantment, item: &str) -> bool {
        self.item_in_holder_set(&e.supported_items, item)
            && e.primary_items.as_ref().is_none_or(|p| self.item_in_holder_set(p, item))
    }

    /// `IntProvider.sample` for the providers an enchantment provider's data uses.
    pub(crate) fn ench_int_provider(&mut self, v: &Value, r: Rng, at: Pos) -> i32 {
        if let Some(n) = v.as_i64() {
            return n as i32;
        }
        let int = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0) as i32;
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:constant" => int("value"),
            // `Mth.randomBetweenInclusive`.
            "minecraft:uniform" => {
                self.rng_int(r, int("max_inclusive") - int("min_inclusive") + 1) + int("min_inclusive")
            }
            "minecraft:biased_to_bottom" => {
                // `min + random.nextInt(random.nextInt(max - min + 1) + 1)`.
                let lo = int("min_inclusive");
                let inner = self.rng_int(r, int("max_inclusive") - lo + 1);
                lo + self.rng_int(r, inner + 1)
            }
            "minecraft:clamped" => {
                let src = v.get("source").cloned().unwrap_or(Value::Null);
                self.ench_int_provider(&src, r, at).clamp(int("min_inclusive"), int("max_inclusive"))
            }
            other => {
                self.note(
                    at,
                    format!("an enchantment level drawn by the provider {other}, which the simulator does not copy"),
                );
                0
            }
        }
    }

    /// `EnchantmentHelper.getAvailableEnchantmentResults`: for each enchantment of `source` that
    /// suits the item (any, for a book), the highest level whose cost range holds `value`.
    fn ench_available(&self, value: i32, item: &str, source: &[String]) -> Vec<(String, i32, i32)> {
        let book = item == "minecraft:book";
        let mut out = Vec::new();
        for id in source {
            let Some(e) = self.p.data.enchantments.get(id) else { continue };
            if !(book || self.ench_primary_item(e, item)) {
                continue;
            }
            let mut level = e.max_level;
            while level >= e.min_level() {
                if value >= e.min_cost(level) && value <= e.max_cost(level) {
                    out.push((e.id.clone(), level, e.weight));
                    break;
                }
                level -= 1;
            }
        }
        out
    }

    /// `WeightedRandom.getRandomItem` by the enchantments' weights.
    fn ench_weighted_pick(&mut self, r: Rng, list: &[(String, i32, i32)]) -> Option<(String, i32)> {
        let total: i64 = list.iter().map(|e| e.2 as i64).sum();
        if total <= 0 {
            return None;
        }
        let mut index = self.rng_int(r, total as i32);
        for (id, level, w) in list {
            index -= w;
            if index < 0 {
                return Some((id.clone(), *level));
            }
        }
        None
    }

    /// `EnchantmentHelper.selectEnchantment`: the cost moved by the item's enchantability and a
    /// spread, then a weighted pick, then more picks while `nextInt(50) <= cost`, each from the
    /// ones that go with the last, the cost halving.
    pub(crate) fn ench_select(&mut self, r: Rng, st: &Stack, cost: i32, source: &[String]) -> Vec<(String, i32)> {
        let mut results = Vec::new();
        let enchantable = self.p.data.item(&st.item).map_or(0, |i| i.enchantable);
        if enchantable <= 0 {
            return results;
        }
        let mut cost = cost;
        cost += 1 + self.rng_int(r, enchantable / 4 + 1) + self.rng_int(r, enchantable / 4 + 1);
        let a = self.rng_float(r);
        let b = self.rng_float(r);
        let span = (a + b - 1.0f32) * 0.15f32;
        // `Math.round(float)`.
        let x = cost as f32 + cost as f32 * span;
        cost = ((x + 0.5f32).floor() as i64).clamp(1, i32::MAX as i64) as i32;
        let mut list = self.ench_available(cost, &st.item, source);
        if list.is_empty() {
            return results;
        }
        if let Some(e) = self.ench_weighted_pick(r, &list) {
            results.push(e);
        }
        while self.rng_int(r, 50) <= cost {
            if let Some((last, _)) = results.last() {
                let last = last.clone();
                // `filterCompatibleEnchantments`.
                list.retain(|e| self.p.data.enchantments.compatible(&last, &e.0));
            }
            if list.is_empty() {
                break;
            }
            if let Some(e) = self.ench_weighted_pick(r, &list) {
                results.push(e);
            }
            cost /= 2;
        }
        results
    }

    /// `EnchantmentHelper.enchantItemFromProvider`: the provider of that id in the game data
    /// (`single`, `by_cost`, `by_cost_with_difficulty`) adds its enchantments to the item.
    pub(crate) fn ench_from_provider(&mut self, st: &mut Stack, provider: &str, special: f32, r: Rng, at: Pos) {
        let Some(p) = self.p.data.enchantments.providers.get(provider).cloned() else {
            self.note(at, format!("the enchantment provider {provider} is not in the game data"));
            return;
        };
        let adds = match p.get("type").and_then(Value::as_str).unwrap_or("") {
            "minecraft:single" => {
                let id = p.get("enchantment").and_then(Value::as_str).unwrap_or("").to_string();
                let level = p.get("level").cloned().unwrap_or(Value::from(1));
                let n = self.ench_int_provider(&level, r, at);
                let Some(e) = self.p.data.enchantments.get(&id) else { return };
                vec![(id, n.clamp(e.min_level(), e.max_level))]
            }
            "minecraft:by_cost" => {
                let source = self.holder_list(p.get("enchantments"), "minecraft:enchantment");
                let cost = p.get("cost").cloned().unwrap_or(Value::Null);
                let cost = self.ench_int_provider(&cost, r, at);
                self.ench_select(r, st, cost, &source)
            }
            "minecraft:by_cost_with_difficulty" => {
                let source = self.holder_list(p.get("enchantments"), "minecraft:enchantment");
                let lo = p.get("min_cost").and_then(Value::as_i64).unwrap_or(1) as i32;
                let span = p.get("max_cost_span").and_then(Value::as_i64).unwrap_or(0) as i32;
                // `Mth.randomBetweenInclusive(random, min, min + (int)(special * span))`.
                let hi = lo + (special * span as f32) as i32;
                let cost = self.rng_int(r, hi - lo + 1) + lo;
                self.ench_select(r, st, cost, &source)
            }
            other => {
                self.note(at, format!("the enchantment provider type {other} is not copied"));
                return;
            }
        };
        upgrade_enchantments(st, &adds);
    }

    /// `EnchantmentHelper.hasTag(stack, tag)`: one of the item's enchantments is in the game
    /// data's enchantment tag.
    pub(crate) fn ench_has_tag(&self, st: &Stack, tag: &str) -> bool {
        let ids = self.p.data.registry_tag("minecraft:enchantment", tag);
        item_enchantments(Some(st)).iter().any(|(id, _)| ids.iter().any(|t| t == id))
    }

    /// `EnchantmentHelper.has(stack, component)`.
    pub(crate) fn ench_has(&self, st: &Stack, component: &str) -> bool {
        item_enchantments(Some(st)).iter().any(|(id, _)| !self.ench_effects(id, component).is_empty())
    }

    /// Whether entity `j` is a lightning bolt with no cause yet, and gives it `player`.
    fn lightning_set_cause(&mut self, j: usize, player: u64) {
        self.entities[j].owner = Some(player);
    }
}

/// `EnchantmentAttributeEffect.getModifier(level, slot)`: the id with `/` and the slot's name.
fn attribute_modifier(e: &Value, level: i32, slot: Slot) -> (String, Modifier) {
    let attr = e.get("attribute").and_then(Value::as_str).unwrap_or("").to_string();
    let id = format!("{}/{}", e.get("id").and_then(Value::as_str).unwrap_or(""), slot_name(slot));
    let amount = e.get("amount").map_or(0.0, |a| level_value(a, level)) as f64;
    let op = match e.get("operation").and_then(Value::as_str).unwrap_or("add_value") {
        "add_multiplied_base" => Operation::AddMultipliedBase,
        "add_multiplied_total" => Operation::AddMultipliedTotal,
        _ => Operation::AddValue,
    };
    (attr, Modifier { id, amount, op })
}

/// Whether fluid `id` is in `want`: a `#tag` of the fluid tags the game has, or an id.
fn fluid_in(want: &str, id: &str) -> bool {
    match want.strip_prefix('#') {
        Some("minecraft:water") => id.ends_with("water"),
        Some("minecraft:lava") => id.ends_with("lava"),
        Some(_) => false,
        None => want == id,
    }
}

fn vec3i(v: Option<&Value>) -> Pos {
    match v.and_then(Value::as_array) {
        Some(a) if a.len() == 3 => Pos::new(
            a[0].as_i64().unwrap_or(0) as i32,
            a[1].as_i64().unwrap_or(0) as i32,
            a[2].as_i64().unwrap_or(0) as i32,
        ),
        _ => Pos::new(0, 0, 0),
    }
}

fn vec3d(v: Option<&Value>) -> [f64; 3] {
    match v.and_then(Value::as_array) {
        Some(a) if a.len() == 3 => {
            [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0)]
        }
        _ => [0.0; 3],
    }
}

/// `Entity.getLookQuaternion().transform(v)`, as JOML turns a double vector by a float
/// quaternion.
fn look_transform(x_rot: f32, y_rot: f32, v: [f64; 3]) -> [f64; 3] {
    crate::joml::transform_d(crate::joml::look_quaternion(x_rot, y_rot), v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::LegacyRandom;

    fn data_with(rules: &[(&str, &str)]) -> rdk_core::data::GameData {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let mut d = rdk_core::data::GameData::from_json(&text).expect("game data");
        for (k, v) in rules {
            d.settings.game_rules.insert(k.to_string(), v.to_string());
        }
        d
    }

    fn sim_with(rules: &[(&str, &str)]) -> Sim {
        let data = std::sync::Arc::new(data_with(rules));
        let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        sim.seed(1);
        sim
    }

    fn new_sim() -> Sim {
        sim_with(&[])
    }

    fn stack(item: &str, components: Option<&str>) -> Stack {
        Stack { item: item.into(), count: 1, max: 1, components: components.map(str::to_string) }
    }

    #[test]
    fn upgrading_keeps_the_higher_level_up_to_255() {
        let mut st = stack("minecraft:iron_sword", Some(r#"{"minecraft:enchantments":{"minecraft:sharpness":3}}"#));
        upgrade_enchantments(&mut st, &[("minecraft:sharpness".into(), 2), ("minecraft:knockback".into(), 900)]);
        assert_eq!(
            item_enchantments(Some(&st)),
            vec![("minecraft:knockback".to_string(), 255), ("minecraft:sharpness".to_string(), 3)]
        );
        set_enchantment_levels(&mut st, &[("minecraft:knockback".into(), 0)]);
        assert_eq!(item_enchantments(Some(&st)), vec![("minecraft:sharpness".to_string(), 3)]);
    }

    /// `LocationPredicate.matches` compares `dimension` with the level's own.
    #[test]
    fn a_location_is_in_the_dimension_the_world_is() {
        let data = std::sync::Arc::new(data_with(&[]));
        for world in crate::Dimension::ALL {
            let mut rules = crate::Rules::detect(&data);
            rules.set_dimension(&data, world);
            let mut sim = Sim::new(data.clone(), rules);
            for asked in crate::Dimension::ALL {
                let v = serde_json::json!({ "dimension": asked.id() });
                assert_eq!(sim.location_predicate(&v, [0.5; 3]), world == asked, "{asked:?} in {world:?}");
            }
        }
    }

    /// `selectEnchantment` on an item with no `ENCHANTABLE` returns before it draws.
    #[test]
    fn an_item_that_takes_no_enchantments_draws_nothing() {
        let mut sim = new_sim();
        let before = sim.random.clone().next_long();
        let source = sim.p.data.enchantments.tag("minecraft:on_mob_spawn_equipment").to_vec();
        assert!(sim.ench_select(Rng::Level, &stack("minecraft:stick", None), 20, &source).is_empty());
        assert_eq!(sim.random.next_long(), before);
    }

    /// The draws of `selectEnchantment`, in the game's order: the enchantability twice, the
    /// spread's two floats, a weighted pick, then `nextInt(50)` before each further pick.
    #[test]
    fn selection_draws_in_the_games_order_and_picks_what_goes_together() {
        for seed in 0..40i64 {
            let mut sim = new_sim();
            sim.random = LegacyRandom::new(seed);
            let sword = stack("minecraft:iron_sword", None);
            let source = sim.p.data.enchantments.tag("minecraft:on_mob_spawn_equipment").to_vec();
            let got = sim.ench_select(Rng::Level, &sword, 12, &source);
            // The same steps on a copy of the generator.
            let mut r = LegacyRandom::new(seed);
            let e = 14;
            let mut cost = 12 + 1 + r.next_int(e / 4 + 1) + r.next_int(e / 4 + 1);
            let span = (r.next_float() + r.next_float() - 1.0) * 0.15;
            cost = ((cost as f32 + cost as f32 * span + 0.5).floor() as i32).max(1);
            let mut list = sim.ench_available(cost, &sword.item, &source);
            let mut want = Vec::new();
            let pick = |r: &mut LegacyRandom, list: &[(String, i32, i32)]| {
                let total: i32 = list.iter().map(|e| e.2).sum();
                let mut k = r.next_int(total);
                list.iter()
                    .find(|e| {
                        k -= e.2;
                        k < 0
                    })
                    .map(|e| (e.0.clone(), e.1))
            };
            want.extend(pick(&mut r, &list));
            while r.next_int(50) <= cost {
                let last: String = want.last().map(|w: &(String, i32)| w.0.clone()).unwrap();
                list.retain(|e| sim.p.data.enchantments.compatible(&last, &e.0));
                if list.is_empty() {
                    break;
                }
                want.extend(pick(&mut r, &list));
                cost /= 2;
            }
            assert_eq!(got, want, "seed {seed}");
            assert_eq!(sim.random.next_long(), r.next_long(), "seed {seed}");
            for (k, (a, _)) in got.iter().enumerate() {
                assert!(sim.ench_supported_item(a, "minecraft:iron_sword"), "{a}");
                for (b, _) in &got[k + 1..] {
                    assert!(sim.p.data.enchantments.compatible(a, b), "{a} {b}");
                }
            }
        }
    }

    /// `ENDERMAN_LOOT_DROP` is one enchantment at a constant level: silk touch, no draw.
    #[test]
    fn a_single_provider_adds_its_enchantment_without_drawing() {
        let mut sim = new_sim();
        let before = sim.random.clone().next_long();
        let mut axe = stack("minecraft:diamond_axe", None);
        sim.ench_from_provider(&mut axe, "minecraft:enderman_loot_drop", 1.0, Rng::Level, Pos::new(0, 0, 0));
        assert_eq!(item_enchantments(Some(&axe)), vec![("minecraft:silk_touch".to_string(), 1)]);
        assert_eq!(sim.random.next_long(), before);
    }

    /// `MOB_SPAWN_EQUIPMENT` at a special multiplier of nothing: a cost of exactly 5 (still one
    /// `nextInt(1)`), then the selection.
    #[test]
    fn spawn_equipment_draws_its_cost_then_selects() {
        let mut sim = new_sim();
        sim.random = LegacyRandom::new(7);
        let mut helmet = stack("minecraft:iron_helmet", None);
        sim.ench_from_provider(&mut helmet, "minecraft:mob_spawn_equipment", 0.0, Rng::Level, Pos::new(0, 0, 0));
        let mut copy = new_sim();
        copy.random = LegacyRandom::new(7);
        let cost = copy.random.next_int(1) + 5;
        let source = copy.p.data.enchantments.tag("minecraft:on_mob_spawn_equipment").to_vec();
        let want = copy.ench_select(Rng::Level, &stack("minecraft:iron_helmet", None), cost, &source);
        assert!(!want.is_empty());
        let mut sorted = want.clone();
        sorted.sort();
        assert_eq!(item_enchantments(Some(&helmet)), sorted);
        assert_eq!(sim.random.next_long(), copy.random.next_long());
    }

    /// Breach lowers how much the armor counts: 10 against 8 armor is 8.8 without it, all 10
    /// with breach IV (the fraction 0.12 less 0.6, kept at no less than nothing).
    #[test]
    fn breach_takes_the_armor_out_of_a_hit() {
        let mut sim = new_sim();
        let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        let mut health = Vec::new();
        for breach in [None, Some(r#"{"minecraft:enchantments":{"minecraft:breach":4}}"#)] {
            let a = sim.summon_mob("minecraft:zombie", [0.5, 1.0, 0.5], &opts).unwrap();
            let v = sim.summon_mob("minecraft:zombie", [2.5, 1.0, 0.5], &opts).unwrap();
            let (ai, vi) = (sim.index_of(a).unwrap(), sim.index_of(v).unwrap());
            sim.living_mut(ai).equipment[Slot::MainHand as usize] = Some(stack("minecraft:mace", breach));
            sim.living_mut(vi).attributes.set_base("minecraft:armor", 8.0);
            let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(a), causing: Some(a), at: None };
            assert!(sim.living_hurt(vi, &src, 10.0));
            health.push(sim.living(vi).health);
        }
        assert!((health[0] - (20.0 - 8.8)).abs() < 1e-4, "{health:?}");
        assert!((health[1] - 10.0).abs() < 1e-4, "{health:?}");
    }

    fn dying_zombie_with(effect: &str) -> (Sim, usize) {
        dying_zombie_in(new_sim(), effect)
    }

    fn dying_zombie_in(mut sim: Sim, effect: &str) -> (Sim, usize) {
        let stone = sim.p.data.block("minecraft:stone").unwrap().default_state;
        for x in -3..=3 {
            for z in -3..=3 {
                sim.put(Pos::new(x, 0, z), stone);
            }
        }
        let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:zombie", [0.5, 1.0, 0.5], &opts).unwrap();
        assert!(sim.add_effect(uid, effect, 200, 0));
        let i = sim.index_of(uid).unwrap();
        sim.living_mut(i).dead = true;
        (sim, i)
    }

    #[test]
    fn oozing_leaves_two_slimes_of_size_two() {
        let (mut sim, i) = dying_zombie_with("minecraft:oozing");
        sim.remove_entity(i);
        let slimes: Vec<usize> = (0..sim.entities.len())
            .filter(|&j| sim.entities[j].alive && sim.is_living(j) && sim.living(j).id == "minecraft:slime")
            .collect();
        assert_eq!(slimes.len(), 2);
        for j in slimes {
            assert_eq!(sim.cube(j).size, 2);
            assert_eq!(sim.entities[j].pos, [0.5, 1.5, 0.5]);
        }
        assert!(sim.living(i).effects.is_empty());
    }

    #[test]
    fn weaving_spins_two_or_three_cobwebs_over_the_floor() {
        let (mut sim, i) = dying_zombie_with("minecraft:weaving");
        sim.remove_entity(i);
        let cobweb = sim.p.data.block("minecraft:cobweb").unwrap().default_state;
        let mut webs = Vec::new();
        for x in -1..=1 {
            for y in 0..=2 {
                for z in -1..=1 {
                    if sim.get(Pos::new(x, y, z)) == cobweb {
                        webs.push((x, y, z));
                    }
                }
            }
        }
        assert!((2..=3).contains(&webs.len()), "{webs:?}");
        assert!(webs.iter().all(|w| w.1 == 1), "{webs:?}");
    }

    /// Without `mob_griefing` a mob spins none, and draws nothing for it.
    #[test]
    fn weaving_needs_mob_griefing_for_a_mob() {
        let (mut sim, i) = dying_zombie_in(sim_with(&[("mob_griefing", "false")]), "minecraft:weaving");
        let before = sim.entities[i].random.clone().next_long();
        sim.remove_entity(i);
        assert_eq!(sim.entities[i].random.next_long(), before);
    }

    #[test]
    fn wind_charged_bursts_from_the_middle_of_its_height() {
        let (mut sim, i) = dying_zombie_with("minecraft:wind_charged");
        let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        let near = sim.summon_mob("minecraft:pig", [2.0, 1.0, 0.5], &opts).unwrap();
        let j = sim.index_of(near).unwrap();
        sim.remove_entity(i);
        // The burst pushes the pig away along +x.
        assert!(sim.entities[j].vel[0] > 0.0, "{:?}", sim.entities[j].vel);
    }
}

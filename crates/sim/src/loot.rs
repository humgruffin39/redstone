//! Loot tables, as `LootTable.getRandomItems` reads them from the game data: what a broken block
//! drops, drawn from the table's own random sequence (`server.getRandomSequence`) or, for a table
//! with none, from the level's generator, in the game's order.

use crate::Sim;
use crate::world::{Data, Stack};
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use serde_json::Value;
use std::collections::HashMap;

/// `LootParams`: what the table may look at.
pub(crate) struct LootParams {
    /// `ORIGIN`, the middle of this block.
    pub origin: Pos,
    /// `BLOCK_STATE`.
    pub state: Option<StateId>,
    /// `TOOL`; `None` is `ItemStack.EMPTY`, which block drops always pass at least.
    pub tool: Option<Stack>,
    /// Whether `THIS_ENTITY` is given: the player, projectile or explosion source that broke it.
    pub entity: bool,
    /// `BLOCK_ENTITY`: the block entity as it was when the block broke, if it had one.
    pub be: Option<crate::world::BlockEntity>,
    /// `EXPLOSION_RADIUS`, for an explosion whose drops decay.
    pub explosion_radius: Option<f32>,
    /// Whether `THIS_ENTITY` is primed TNT, a creeper, a wither or its skull, or a TNT minecart.
    pub explosive_source: bool,
    /// `LootParams.withDynamicDrop`: the stacks a `dynamic` entry of that name gives.
    pub dynamic: Vec<(&'static str, Vec<Stack>)>,
    /// Whether `THIS_ENTITY` is on fire, for a dying entity's `entity_properties` flags.
    pub on_fire: bool,
    /// `THIS_ENTITY`'s size when it is a cube mob, for `type_specific/cube_mob`.
    pub cube_size: Option<i32>,
    /// What else `entity_properties` on `THIS_ENTITY` may ask of it: a predicate object it
    /// matches (its `minecraft:components` and `minecraft:type_specific/...`), from
    /// [`MobKind::loot_entity_data`](crate::mob::MobKind::loot_entity_data).
    pub entity_data: Option<Value>,
    /// `DAMAGE_SOURCE` of a death: the entity types of its causing (`getEntity`) and direct
    /// entities, if any.
    pub damage: Option<(Option<String>, Option<String>)>,
    /// `ATTACKING_ENTITY` of a death, when living: for the looting functions and conditions.
    pub attacker: Option<usize>,
}

impl LootParams {
    pub(crate) fn block(pos: Pos, state: StateId) -> LootParams {
        LootParams {
            origin: pos,
            state: Some(state),
            tool: None,
            entity: false,
            be: None,
            explosion_radius: None,
            explosive_source: false,
            dynamic: Vec::new(),
            on_fire: false,
            cube_size: None,
            entity_data: None,
            damage: None,
            attacker: None,
        }
    }
}

/// `EntityPredicate.matches` on `THIS_ENTITY` for what the simulator knows of it: a dying
/// entity's `flags.is_on_fire`, and the parts [`LootParams::entity_data`] gives. `None` for a
/// predicate on anything else.
fn entity_predicate(p: &Value, params: &LootParams) -> Option<bool> {
    let mut all = true;
    for (k, v) in p.as_object()? {
        let ok = match short(k) {
            "flags" => {
                let f = v.as_object()?;
                if f.len() != 1 {
                    return None;
                }
                f.get("is_on_fire")?.as_bool()? == params.on_fire
            }
            _ => json_subset(v, params.entity_data.as_ref()?.get(k)?),
        };
        all &= ok;
    }
    Some(all)
}

/// Whether every field `want` names has the same value in `have`.
fn json_subset(want: &Value, have: &Value) -> bool {
    match (want, have) {
        (Value::Object(w), Value::Object(h)) => w.iter().all(|(k, v)| h.get(k).is_some_and(|hv| json_subset(v, hv))),
        _ => want == have,
    }
}

/// The generator a table draws from.
#[derive(Clone)]
enum Src {
    Sequence(String),
    Level,
}

/// `LootContext` while a table runs: its generator, and whether it drew.
struct Ctx<'a> {
    params: &'a LootParams,
    src: Src,
    drew: bool,
    /// The kinds of loot the simulator does not copy, met on the way.
    unknown: Vec<String>,
}

/// The enchantment engine's name for the table's generator; using it counts as a draw.
fn loot_rng(cx: &mut Ctx) -> crate::enchant::Rng {
    cx.drew = true;
    match &cx.src {
        Src::Sequence(k) => crate::enchant::Rng::Sequence(crate::enchant::intern(k)),
        Src::Level => crate::enchant::Rng::Level,
    }
}

fn obj_type(v: &Value) -> &str {
    v.get("type").or_else(|| v.get("function")).and_then(Value::as_str).unwrap_or("")
}

fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// The text of a JSON value that names something, as a property matcher compares it.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// The component `key` of a stack, read from its text form.
pub(crate) fn component(st: &Stack, key: &str) -> Option<Nbt> {
    match from_snbt(st.components.as_deref()?).ok()? {
        Nbt::Compound(mut m) => m.remove(key),
        _ => None,
    }
}

/// Sets the component `key` of a stack.
fn set_component(st: &mut Stack, key: &str, v: Nbt) {
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => HashMap::new(),
    };
    m.insert(key.to_string(), v);
    st.components = Some(to_snbt(&Nbt::Compound(m)));
}

fn nbt_int(v: &Nbt) -> Option<i32> {
    match v {
        Nbt::Byte(n) => Some(*n as i32),
        Nbt::Short(n) => Some(*n as i32),
        Nbt::Int(n) => Some(*n),
        Nbt::Long(n) => Some(*n as i32),
        _ => None,
    }
}

/// The stack's `enchantments`, written as `{id: level}` or `{levels: {id: level}}`.
fn enchantments(st: Option<&Stack>) -> Vec<(String, i32)> {
    let Some(Nbt::Compound(m)) = st.and_then(|s| component(s, "minecraft:enchantments")) else { return Vec::new() };
    let m = match m.get("levels") {
        Some(Nbt::Compound(l)) => l.clone(),
        _ => m,
    };
    m.iter().filter_map(|(k, v)| Some((k.clone(), nbt_int(v)?))).filter(|(_, l)| *l > 0).collect()
}

/// `EnchantmentHelper.getItemEnchantmentLevel`.
pub(crate) fn enchantment_level(st: Option<&Stack>, id: &str) -> i32 {
    enchantments(st).into_iter().find(|(k, _)| short(k) == short(id)).map_or(0, |(_, l)| l)
}

impl Sim {
    fn loot_int(&mut self, cx: &mut Ctx, bound: i32) -> i32 {
        cx.drew = true;
        match &cx.src {
            Src::Sequence(k) => self.loot_random(&k.clone()).next_int(bound),
            Src::Level => self.random.next_int(bound),
        }
    }

    fn loot_float(&mut self, cx: &mut Ctx) -> f32 {
        cx.drew = true;
        match &cx.src {
            Src::Sequence(k) => self.loot_random(&k.clone()).next_float(),
            Src::Level => self.random.next_float(),
        }
    }

    /// `LootTable.getRandomItems`: the stacks the table `id` gives, split to their stack size.
    /// Stacks whose count fell to nothing are kept, as `popResource` still draws for them.
    pub(crate) fn loot_table(&mut self, id: &str, params: &LootParams) -> Vec<Stack> {
        self.loot_table_from(id, params, None)
    }

    /// `loot_table`, drawing from `src` when it is given: a nested table (`NestedLootTable`)
    /// draws from its parent's context, not from its own random sequence.
    fn loot_table_from(&mut self, id: &str, params: &LootParams, src: Option<Src>) -> Vec<Stack> {
        let p = self.p.clone();
        let Some(table) = p.data.loot_tables.get(id) else {
            self.note(params.origin, format!("drops by the loot table {id}, which the game data does not have; dump it again"));
            return Vec::new();
        };
        let src = src.unwrap_or_else(|| match table.get("random_sequence").and_then(Value::as_str) {
            Some(k) => Src::Sequence(k.to_string()),
            None => Src::Level,
        });
        let mut cx = Ctx { params, src, drew: false, unknown: Vec::new() };
        let mut out = Vec::new();
        let table_mods: Vec<&Value> = table.get("modifier").into_iter().collect();
        for pool in table.get("pools").and_then(Value::as_array).into_iter().flatten() {
            self.loot_pool(pool, &mut cx, &table_mods, &mut out);
        }
        if cx.drew {
            self.chance(params.origin, format!("what {} drops is drawn by chance", short(id)));
        }
        cx.unknown.sort();
        cx.unknown.dedup();
        for u in cx.unknown {
            self.note(params.origin, format!("the loot table {id} uses {u}, which the simulator does not copy"));
        }
        out
    }

    /// `LootPool.addRandomItems`.
    fn loot_pool(&mut self, pool: &Value, cx: &mut Ctx, outer: &[&Value], out: &mut Vec<Stack>) {
        if let Some(c) = pool.get("condition")
            && !self.loot_test(c, cx)
        {
            return;
        }
        let mut mods: Vec<&Value> = pool.get("modifier").into_iter().collect();
        mods.extend_from_slice(outer);
        let rolls = pool.get("rolls").map_or(1, |r| self.loot_number(r, cx));
        // The bonus rolls, times a luck of nothing.
        let bonus = pool.get("bonus_rolls").map_or(0.0, |r| self.loot_float_number(r, cx));
        let n = rolls + (bonus * 0.0f32).floor() as i32;
        for _ in 0..n {
            self.loot_add_random(pool, cx, &mods, out);
        }
    }

    /// `LootPool.addRandomItem`: the entries that pass, one drawn by weight.
    fn loot_add_random(&mut self, pool: &Value, cx: &mut Ctx, mods: &[&Value], out: &mut Vec<Stack>) {
        let mut valid: Vec<(&Value, Vec<&Value>)> = Vec::new();
        for e in pool.get("entries").and_then(Value::as_array).into_iter().flatten() {
            self.loot_expand(e, cx, &[], &mut valid);
        }
        let weight = |e: &Value| {
            let w = e.get("weight").and_then(Value::as_i64).unwrap_or(1) as i32;
            // `Mth.floor(weight + quality * luck)` with no luck.
            w.max(0)
        };
        valid.retain(|(e, _)| weight(e) > 0);
        let total: i32 = valid.iter().map(|(e, _)| weight(e)).sum();
        if total == 0 || valid.is_empty() {
            return;
        }
        let chosen = if valid.len() == 1 {
            0
        } else {
            let mut index = self.loot_int(cx, total);
            let mut chosen = valid.len() - 1;
            for (i, (e, _)) in valid.iter().enumerate() {
                index -= weight(e);
                if index < 0 {
                    chosen = i;
                    break;
                }
            }
            chosen
        };
        let (entry, entry_mods) = valid.swap_remove(chosen);
        let mut chain = entry_mods;
        chain.extend_from_slice(mods);
        self.loot_create(entry, cx, &chain, out);
    }

    /// `LootPoolEntryContainer.expand`: the single entries this one gives, each with the modifiers
    /// of the composites it sits in, innermost first. Returns whether it ran.
    fn loot_expand<'v>(&mut self, e: &'v Value, cx: &mut Ctx, outer: &[&'v Value], out: &mut Vec<(&'v Value, Vec<&'v Value>)>) -> bool {
        if let Some(c) = e.get("condition")
            && !self.loot_test(c, cx)
        {
            return false;
        }
        let mut mods: Vec<&Value> = e.get("modifier").into_iter().collect();
        mods.extend_from_slice(outer);
        let children = || e.get("children").and_then(Value::as_array).into_iter().flatten();
        match short(obj_type(e)) {
            "alternatives" => {
                for c in children() {
                    if self.loot_expand(c, cx, &mods, out) {
                        return true;
                    }
                }
                false
            }
            "group" => {
                for c in children() {
                    self.loot_expand(c, cx, &mods, out);
                }
                true
            }
            "sequence" => {
                for c in children() {
                    if !self.loot_expand(c, cx, &mods, out) {
                        return false;
                    }
                }
                true
            }
            "tag" if e.get("expand").and_then(Value::as_bool) == Some(true) => {
                cx.unknown.push("a tag entry that expands".to_string());
                false
            }
            // A single entry, whose own modifiers apply when its stack is made.
            _ => {
                out.push((e, outer.to_vec()));
                true
            }
        }
    }

    /// `createItemStack` of a single entry, through its modifiers and the pool's and table's.
    fn loot_create(&mut self, e: &Value, cx: &mut Ctx, outer: &[&Value], out: &mut Vec<Stack>) {
        let mut chain: Vec<&Value> = e.get("modifier").into_iter().collect();
        chain.extend_from_slice(outer);
        let stacks = match short(obj_type(e)) {
            "item" => {
                let Some(id) = e.get("name").and_then(Value::as_str) else { return };
                vec![self.loot_stack(id, 1)]
            }
            "empty" => return,
            "dynamic" => {
                let name = e.get("name").and_then(Value::as_str).unwrap_or("");
                cx.params.dynamic.iter().filter(|(n, _)| short(n) == short(name)).flat_map(|(_, s)| s.clone()).collect()
            }
            "tag" => {
                // Every item of the tag, each a stack of one.
                let tag = e.get("name").and_then(Value::as_str).unwrap_or("");
                let ids: Vec<String> = self.p.data.items.iter().filter(|i| i.has_tag(tag)).map(|i| i.id.clone()).collect();
                ids.iter().map(|id| self.loot_stack(id, 1)).collect()
            }
            "loot_table" => {
                if let Some(Value::String(id)) = e.get("value") {
                    let p = LootParams {
                        origin: cx.params.origin,
                        state: cx.params.state,
                        tool: cx.params.tool.clone(),
                        entity: cx.params.entity,
                        be: cx.params.be.clone(),
                        explosion_radius: cx.params.explosion_radius,
                        explosive_source: cx.params.explosive_source,
                        dynamic: Vec::new(),
                        on_fire: cx.params.on_fire,
                        cube_size: cx.params.cube_size,
                        entity_data: cx.params.entity_data.clone(),
                        damage: cx.params.damage.clone(),
                        attacker: cx.params.attacker,
                    };
                    // `NestedLootTable` draws from its parent's context, not its own sequence.
                    self.loot_table_from(id, &p, Some(cx.src.clone()))
                } else {
                    cx.unknown.push("a loot table written inline".to_string());
                    return;
                }
            }
            other => {
                cx.unknown.push(format!("the entry type {other}"));
                return;
            }
        };
        for st in stacks {
            self.loot_emit(st, cx, &chain, out);
        }
    }

    fn loot_stack(&self, id: &str, count: i32) -> Stack {
        let max = self.p.data.item(id).map_or(64, |i| i.max_stack);
        Stack { item: id.to_string(), count: count.max(0) as u32, max, components: None }
    }

    /// The modifiers in turn, then `createStackSplitter`.
    fn loot_emit(&mut self, mut st: Stack, cx: &mut Ctx, chain: &[&Value], out: &mut Vec<Stack>) {
        let mut count = st.count as i32;
        for m in chain {
            self.loot_modify(m, &mut st, &mut count, cx);
        }
        let max = st.max as i32;
        if count < max {
            st.count = count.max(0) as u32;
            out.push(st);
        } else {
            while count > 0 {
                let n = max.min(count);
                count -= n;
                out.push(Stack { count: n as u32, ..st.clone() });
            }
        }
    }

    /// `LootItemFunction.apply`; a list is a `SequenceFunction`. A stack whose count fell to
    /// nothing goes on through the rest, as the game's empty stack does.
    fn loot_modify(&mut self, f: &Value, st: &mut Stack, count: &mut i32, cx: &mut Ctx) {
        if let Value::Array(fs) = f {
            for f in fs {
                self.loot_modify(f, st, count, cx);
            }
            return;
        }
        if f.is_string() {
            cx.unknown.push(format!("the item modifier {}", text(f)));
            return;
        }
        // `LootItemConditionalFunction.apply`.
        if let Some(c) = f.get("condition")
            && !self.loot_test(c, cx)
        {
            return;
        }
        match short(obj_type(f)) {
            "set_count" => {
                let base = if f.get("add").and_then(Value::as_bool) == Some(true) { *count } else { 0 };
                let n = f.get("count").map_or(1, |c| self.loot_number(c, cx));
                *count = base + n;
            }
            "explosion_decay" => {
                if let Some(r) = cx.params.explosion_radius {
                    let p = 1.0f32 / r;
                    let mut kept = 0;
                    for _ in 0..*count {
                        if self.loot_float(cx) <= p {
                            kept += 1;
                        }
                    }
                    *count = kept;
                }
            }
            "apply_bonus" => {
                // The tool is given, if only as an empty stack, so the formula always runs.
                let ench = f.get("enchantment").and_then(Value::as_str).unwrap_or("");
                let level = enchantment_level(cx.params.tool.as_ref(), ench);
                let params = f.get("parameters");
                let param = |k: &str| params.and_then(|p| p.get(k));
                match short(f.get("formula").and_then(Value::as_str).unwrap_or("")) {
                    "ore_drops" => {
                        if level > 0 {
                            let bonus = (self.loot_int(cx, level + 2) - 1).max(0);
                            *count *= bonus + 1;
                        }
                    }
                    "uniform_bonus_count" => {
                        let m = param("bonusMultiplier").and_then(Value::as_i64).unwrap_or(1) as i32;
                        *count += self.loot_int(cx, m * level + 1);
                    }
                    "binomial_with_bonus_count" => {
                        let extra = param("extra").and_then(Value::as_i64).unwrap_or(0) as i32;
                        let p = param("probability").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        for _ in 0..level + extra {
                            if self.loot_float(cx) < p {
                                *count += 1;
                            }
                        }
                    }
                    other => cx.unknown.push(format!("the bonus formula {other}")),
                }
            }
            // `EnchantedCountIncreaseFunction`: the living attacker's level of the enchantment
            // where it counts (`getEnchantmentLevel`) times the count, rounded, up to the limit.
            "enchanted_count_increase" => {
                if let Some(a) = cx.params.attacker {
                    let ench = f.get("enchantment").and_then(Value::as_str).unwrap_or("");
                    let level = self.ench_level_on(a, ench);
                    if level != 0 {
                        let per = f.get("count").map_or(0.0, |v| self.loot_float_number(v, cx));
                        let addition = level as f32 * per;
                        // `Math.round(float)`.
                        *count += (addition + 0.5).floor() as i32;
                        if let Some(limit) = f.get("limit").and_then(Value::as_i64).filter(|l| *l > 0) {
                            *count = (*count).min(limit as i32);
                        }
                    }
                }
            }
            "limit_count" => {
                // `IntLimit.clamp`: the bounds given, each read when it applies.
                let limit = f.get("limit");
                let lo = limit.and_then(|l| l.get("min")).map(|v| self.loot_number(v, cx));
                let hi = limit.and_then(|l| l.get("max")).map(|v| self.loot_number(v, cx));
                *count = match (lo, hi) {
                    (Some(lo), Some(hi)) => (*count).clamp(lo, hi.max(lo)),
                    (Some(lo), None) => (*count).max(lo),
                    (None, Some(hi)) => (*count).min(hi),
                    (None, None) => *count,
                };
            }
            "copy_state" => {
                let Some(s) = cx.params.state else { return };
                let mut props = match component(st, "minecraft:block_state") {
                    Some(Nbt::Compound(m)) => m,
                    _ => HashMap::new(),
                };
                for p in f.get("properties").and_then(Value::as_array).into_iter().flatten() {
                    let name = text(p);
                    if let Some(v) = self.p.data.get(s, &name) {
                        props.insert(name, Nbt::String(v.to_string()));
                    }
                }
                set_component(st, "minecraft:block_state", Nbt::Compound(props));
            }
            "copy_components" => {
                if f.get("source").and_then(Value::as_str) != Some("block_entity") {
                    cx.unknown.push("copying components from something other than the block entity".to_string());
                    return;
                }
                let Some(be) = &cx.params.be else { return };
                let have = self.be_components(be, cx.params.state);
                let include: Option<Vec<String>> =
                    f.get("include").and_then(Value::as_array).map(|l| l.iter().map(text).collect());
                let exclude: Vec<String> = f.get("exclude").and_then(Value::as_array).map_or(Vec::new(), |l| l.iter().map(text).collect());
                for (k, v) in have {
                    let named = |l: &[String]| l.iter().any(|i| short(i) == short(&k));
                    if include.as_deref().is_none_or(named) && !named(&exclude) {
                        // `applyComponents` keeps a stack plain where the value is the item's own.
                        if !self.default_component(&st.item, &k, &v) {
                            set_component(st, &k, v);
                        }
                    }
                }
            }
            // `EnchantRandomlyFunction`: one of the options (every enchantment when none are
            // given) that can go on the item, unless it is a book or `only_compatible` is off,
            // at a random level; a book becomes an enchanted book.
            "enchant_randomly" => {
                let book = st.item == "minecraft:book";
                let check = !book && f.get("only_compatible").and_then(Value::as_bool).unwrap_or(true);
                let options = match f.get("options") {
                    Some(o) => self.holder_list(Some(o), "minecraft:enchantment"),
                    None => self.p.data.enchantments.list.iter().map(|e| e.id.clone()).collect(),
                };
                let fits: Vec<String> = options.into_iter().filter(|id| !check || self.ench_supported_item(id, &st.item)).collect();
                if fits.is_empty() {
                    return;
                }
                let r = loot_rng(cx);
                // RANDOM: `Util.getRandomSafe`, then `Mth.nextInt(random, min, max)`.
                let id = fits[self.rng_int_pub(r, fits.len() as i32) as usize].clone();
                let Some(e) = self.p.data.enchantments.get(&id) else { return };
                let (lo, hi) = (e.min_level(), e.max_level);
                let level = if lo >= hi { lo } else { self.rng_int_pub(r, hi - lo + 1) + lo };
                if book {
                    *st = self.loot_stack("minecraft:enchanted_book", 1);
                    *count = 1;
                }
                crate::enchant::upgrade_enchantments(st, &[(id, level)]);
            }
            // `EnchantWithLevelsFunction`: `EnchantmentHelper.enchantItem` at the cost given, from
            // the options (every enchantment when none are given); a book becomes a new enchanted
            // book.
            "enchant_with_levels" => {
                let cost = f.get("levels").map_or(0, |v| self.loot_number(v, cx));
                let options = match f.get("options") {
                    Some(o) => self.holder_list(Some(o), "minecraft:enchantment"),
                    None => self.p.data.enchantments.list.iter().map(|e| e.id.clone()).collect(),
                };
                let r = loot_rng(cx);
                let picked = self.ench_select(r, st, cost, &options);
                if st.item == "minecraft:book" {
                    *st = self.loot_stack("minecraft:enchanted_book", 1);
                    *count = 1;
                }
                crate::enchant::upgrade_enchantments(st, &picked);
            }
            // `SetEnchantmentsFunction`: each level set (or added to what it has), within 0 and
            // 255; a book becomes an enchanted book with its count.
            "set_enchantments" => {
                if st.item == "minecraft:book" {
                    st.item = "minecraft:enchanted_book".into();
                }
                let add = f.get("add").and_then(Value::as_bool).unwrap_or(false);
                let have = crate::enchant::item_enchantments(Some(&Stack { count: 1, ..st.clone() }));
                let mut set: Vec<(String, i32)> = Vec::new();
                for (id, v) in f.get("enchantments").and_then(Value::as_object).into_iter().flatten() {
                    let n = self.loot_number(v, cx);
                    let old = have.iter().find(|h| &h.0 == id).map_or(0, |h| h.1);
                    let level = if add { (old + n).clamp(0, 255) } else { n.clamp(0, 255) };
                    set.push((id.clone(), level));
                }
                crate::enchant::set_enchantment_levels(st, &set);
            }
            other => cx.unknown.push(format!("the item modifier {other}")),
        }
    }

    /// `BlockEntity.collectComponents`, for the block entities whose components loot tables copy.
    fn be_components(&self, be: &crate::world::BlockEntity, state: Option<StateId>) -> Vec<(String, Nbt)> {
        let mut out = Vec::new();
        let tag = |k: &str| match &be.nbt {
            Some(Nbt::Compound(m)) => m.get(k).cloned(),
            _ => None,
        };
        let class = state.and_then(|s| self.p.info(s).declarer("getDrops").map(str::to_string));
        if let Some(n) = tag("CustomName") {
            out.push(("minecraft:custom_name".to_string(), n));
        }
        if let Some(l) = tag("lock") {
            out.push(("minecraft:lock".to_string(), l));
        }
        if let Some(Nbt::String(t)) = tag("LootTable") {
            let mut m = HashMap::new();
            m.insert("loot_table".to_string(), Nbt::String(t));
            if let Some(seed) = tag("LootTableSeed") {
                m.insert("seed".to_string(), seed);
            }
            out.push(("minecraft:container_loot".to_string(), Nbt::Compound(m)));
        }
        // `ItemContainerContents.fromItems`: each stack with its slot.
        let contents = |items: Vec<(i32, Nbt)>| {
            Nbt::List(
                items
                    .into_iter()
                    .map(|(slot, item)| {
                        let mut m = HashMap::new();
                        m.insert("slot".to_string(), Nbt::Int(slot));
                        m.insert("item".to_string(), item);
                        Nbt::Compound(m)
                    })
                    .collect(),
            )
        };
        match &be.data {
            Data::Container(inv) => {
                let items: Vec<(i32, Nbt)> = inv
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.as_ref().filter(|s| s.count > 0).map(|s| (i as i32, crate::held::stack_to_nbt(s))))
                    .collect();
                out.push(("minecraft:container".to_string(), contents(items)));
            }
            _ if class.as_deref() == Some("DecoratedPotBlock") => {
                let item: Vec<(i32, Nbt)> = tag("item").into_iter().map(|i| (0, i)).collect();
                out.push(("minecraft:container".to_string(), contents(item)));
                out.push(("minecraft:pot_decorations".to_string(), tag("sherds").unwrap_or(Nbt::Compound(HashMap::new()))));
            }
            _ => {}
        }
        if let Some(b) = tag("bees") {
            out.push(("minecraft:bees".to_string(), b));
        } else if class.as_deref() == Some("BeehiveBlock") {
            out.push(("minecraft:bees".to_string(), Nbt::List(Vec::new())));
        }
        out
    }

    /// Whether `v` is the item's own value of the component `key`: an empty container or hive for
    /// the items that carry one, and four bricks on a decorated pot.
    fn default_component(&self, item: &str, key: &str, v: &Nbt) -> bool {
        match short(key) {
            "container" => matches!(v, Nbt::List(l) if l.is_empty()),
            "bees" => matches!(v, Nbt::List(l) if l.is_empty()) && matches!(short(item), "beehive" | "bee_nest"),
            "pot_decorations" => {
                let brick = |s: &str| {
                    let Nbt::Compound(m) = v else { return false };
                    match m.get(s) {
                        Some(Nbt::String(id)) => short(id) == "brick",
                        Some(Nbt::Compound(c)) => matches!(c.get("id"), Some(Nbt::String(id)) if short(id) == "brick"),
                        _ => false,
                    }
                };
                ["back", "left", "right", "front"].iter().all(|s| brick(s))
            }
            _ => false,
        }
    }

    /// `ContextIntProvider.getInt`.
    fn loot_number(&mut self, v: &Value, cx: &mut Ctx) -> i32 {
        if let Some(n) = v.as_f64() {
            return n as i32;
        }
        match short(obj_type(v)) {
            "constant" => v.get("value").map_or(0, |n| self.loot_number(n, cx)),
            "uniform" => {
                let lo = v.get("min").map_or(0, |n| self.loot_number(n, cx));
                let hi = v.get("max").map_or(0, |n| self.loot_number(n, cx));
                // `Mth.nextInt`.
                if lo >= hi { lo } else { self.loot_int(cx, hi - lo + 1) + lo }
            }
            "binomial" => {
                let n = v.get("n").map_or(0, |n| self.loot_number(n, cx));
                let p = v.get("p").map_or(0.0, |p| self.loot_float_number(p, cx));
                let mut k = 0;
                for _ in 0..n {
                    if self.loot_float(cx) < p {
                        k += 1;
                    }
                }
                k
            }
            other => {
                cx.unknown.push(format!("the number provider {other}"));
                0
            }
        }
    }

    /// `ContextFloatProvider.getFloat`.
    fn loot_float_number(&mut self, v: &Value, cx: &mut Ctx) -> f32 {
        if let Some(n) = v.as_f64() {
            return n as f32;
        }
        match short(obj_type(v)) {
            "constant" => v.get("value").map_or(0.0, |n| self.loot_float_number(n, cx)),
            "uniform" => {
                let lo = v.get("min").map_or(0.0, |n| self.loot_float_number(n, cx));
                let hi = v.get("max").map_or(0.0, |n| self.loot_float_number(n, cx));
                // `Mth.nextFloat`.
                if lo >= hi { lo } else { self.loot_float(cx) * (hi - lo) + lo }
            }
            other => {
                cx.unknown.push(format!("the number provider {other}"));
                0.0
            }
        }
    }

    /// `LootItemCondition.test`; a name is a predicate from the registry, and a list must all pass.
    fn loot_test(&mut self, c: &Value, cx: &mut Ctx) -> bool {
        match c {
            Value::String(id) => {
                let p = self.p.clone();
                match p.data.predicates.get(id.as_str()) {
                    Some(c) => self.loot_test(c, cx),
                    None => {
                        cx.unknown.push(format!("the predicate {id}, which the game data does not have"));
                        false
                    }
                }
            }
            Value::Array(cs) => cs.iter().all(|c| self.loot_test(c, cx)),
            _ => self.loot_condition(c, cx),
        }
    }

    fn loot_condition(&mut self, c: &Value, cx: &mut Ctx) -> bool {
        let params = cx.params;
        match short(obj_type(c)) {
            "survives_explosion" => match params.explosion_radius {
                Some(r) => self.loot_float(cx) <= 1.0f32 / r,
                None => true,
            },
            "table_bonus" => {
                let ench = c.get("enchantment").and_then(Value::as_str).unwrap_or("");
                let level = enchantment_level(params.tool.as_ref(), ench);
                let chances: Vec<f32> = c.get("chances").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).map(|f| f as f32).collect();
                let Some(&chance) = chances.get((level as usize).min(chances.len().saturating_sub(1))) else { return false };
                self.loot_float(cx) < chance
            }
            "random_chance" => {
                let p = c.get("chance").map_or(0.0, |p| self.loot_float_number(p, cx));
                self.loot_float(cx) < p
            }
            "match_block" => {
                let Some(s) = params.state else { return false };
                if c.get("nbt").is_some() || c.get("components").is_some() {
                    cx.unknown.push("a block condition on its block entity".to_string());
                    return false;
                }
                self.loot_block_matches(c, s)
            }
            "match_tool" => match c.get("predicate") {
                None => true,
                Some(p) => self.item_matches(p, params.tool.as_ref(), cx),
            },
            "location_check" => {
                let off = |k: &str| c.get(k).and_then(Value::as_i64).unwrap_or(0) as i32;
                let at = Pos::new(params.origin.x + off("offsetX"), params.origin.y + off("offsetY"), params.origin.z + off("offsetZ"));
                let Some(pred) = c.get("predicate") else { return true };
                let known = pred.as_object().is_some_and(|m| m.keys().all(|k| k == "block"));
                if !known {
                    cx.unknown.push("a location check on more than the block".to_string());
                    return false;
                }
                match pred.get("block") {
                    Some(b) => {
                        if b.get("nbt").is_some() || b.get("components").is_some() {
                            cx.unknown.push("a block condition on its block entity".to_string());
                            return false;
                        }
                        self.loot_block_matches(b, self.get(at))
                    }
                    None => true,
                }
            }
            "entity_properties" => {
                // `EntityPredicate.matches` fails with no entity; an empty one passes any.
                let target = c.get("entity").and_then(Value::as_str).unwrap_or("this");
                let entity = target == "this" && params.entity;
                match c.get("predicate") {
                    None => true,
                    Some(p) if p.as_object().is_some_and(|m| m.is_empty()) => entity,
                    // A dying entity's `flags.is_on_fire`.
                    Some(p)
                        if p.as_object().is_some_and(|m| m.len() == 1)
                            && p.get("flags").and_then(Value::as_object).is_some_and(|f| f.len() == 1)
                            && p.pointer("/flags/is_on_fire").is_some_and(Value::is_boolean) =>
                    {
                        entity && p.pointer("/flags/is_on_fire").and_then(Value::as_bool) == Some(params.on_fire)
                    }
                    // `SlimePredicate` (`type_specific/cube_mob`): a cube mob's size, exact or in
                    // a range.
                    Some(p)
                        if p.as_object().is_some_and(|m| m.len() == 1)
                            && p.pointer("/minecraft:type_specific~1cube_mob").is_some_and(|v| {
                                v.as_object().is_some_and(|m| m.keys().all(|k| k == "size"))
                            }) =>
                    {
                        let want = p.pointer("/minecraft:type_specific~1cube_mob/size");
                        entity && params.cube_size.is_some_and(|size| int_matches(want, size))
                    }
                    Some(p) => match entity_predicate(p, params) {
                        Some(m) => entity && m,
                        None => {
                            cx.unknown.push("a condition on the breaking entity".to_string());
                            false
                        }
                    },
                }
            }
            // `DamageSourceCondition`: only the entity types of the causing and direct entities
            // are known.
            "damage_source_properties" => {
                let Some((source, direct)) = params.damage.clone() else { return false };
                let Some(pred) = c.get("predicate").and_then(Value::as_object) else { return true };
                let mut ok = true;
                for (key, want) in pred {
                    let have = match key.as_str() {
                        "source_entity" => &source,
                        "direct_entity" => &direct,
                        _ => {
                            cx.unknown.push(format!("a damage source's {key}"));
                            return false;
                        }
                    };
                    let Some(want) = want.as_object() else { return false };
                    for (k, v) in want {
                        if k != "minecraft:entity_type" {
                            cx.unknown.push(format!("a damage source entity's {k}"));
                            return false;
                        }
                        ok &= have.as_deref().is_some_and(|id| entity_type_matches(v, id));
                    }
                }
                ok
            }
            "any_of" => {
                for t in c.get("terms").and_then(Value::as_array).into_iter().flatten() {
                    if self.loot_test(t, cx) {
                        return true;
                    }
                }
                false
            }
            "all_of" => {
                for t in c.get("terms").and_then(Value::as_array).into_iter().flatten() {
                    if !self.loot_test(t, cx) {
                        return false;
                    }
                }
                true
            }
            "inverted" => c.get("term").is_some_and(|t| !self.loot_test(t, cx)),
            // `LootItemKilledByPlayerCondition`: nothing here is a player.
            "killed_by_player" => false,
            // `WeatherCheck`: each given flag matches `isRaining` and `isThundering`.
            "weather_check" => {
                let want = |k: &str| c.get(k).and_then(Value::as_bool);
                want("raining").is_none_or(|w| w == self.is_raining())
                    && want("thundering").is_none_or(|w| w == self.is_thundering())
            }
            // `LootItemRandomChanceWithEnchantedBonusCondition`: the enchanted chance at the
            // living attacker's level of the enchantment, else the chance without it.
            "random_chance_with_enchanted_bonus" => {
                let ench = c.get("enchantment").and_then(Value::as_str).unwrap_or("");
                let level = cx.params.attacker.map_or(0, |a| self.ench_level_on(a, ench));
                let p = if level > 0 {
                    c.get("enchanted_chance").map_or(0.0, |v| crate::enchant::level_value(v, level))
                } else {
                    c.get("unenchanted_chance").and_then(Value::as_f64).unwrap_or(0.0) as f32
                };
                self.loot_float(cx) < p
            }
            other => {
                cx.unknown.push(format!("the condition {other}"));
                false
            }
        }
    }

    /// `BlockPredicate.matchesState`: the blocks (an id, a list or a `#tag`) and the properties,
    /// each an exact value or a range.
    fn loot_block_matches(&self, c: &Value, s: StateId) -> bool {
        let info = self.p.info(s);
        let is = |v: &str| match v.strip_prefix('#') {
            Some(tag) => info.has_tag(tag),
            None => short(&info.id) == short(v),
        };
        let blocks_ok = match c.get("blocks") {
            None => true,
            Some(Value::String(b)) => is(b),
            Some(Value::Array(l)) => l.iter().filter_map(Value::as_str).any(is),
            Some(_) => false,
        };
        if !blocks_ok {
            return false;
        }
        let Some(state) = c.get("state").and_then(Value::as_object) else { return true };
        state.iter().all(|(name, want)| {
            let Some(have) = self.p.data.get(s, name) else { return false };
            let values = info.props.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice()).unwrap_or(&[]);
            let rank = |v: &str| values.iter().position(|x| x == v);
            match want {
                Value::Object(r) => {
                    // `RangedMatcher`, by the property's order of values.
                    let h = rank(have);
                    let lo = r.get("min").map(|m| rank(&text(m)));
                    let hi = r.get("max").map(|m| rank(&text(m)));
                    lo.is_none_or(|l| l.is_some() && h >= l) && hi.is_none_or(|m| m.is_some() && h <= m)
                }
                v => have == text(v),
            }
        })
    }

    /// `ItemPredicate.test`: the items (an id, a list or a `#tag`), the count, and enchantments.
    fn item_matches(&mut self, p: &Value, tool: Option<&Stack>, cx: &mut Ctx) -> bool {
        let item = tool.map_or("minecraft:air", |t| t.item.as_str());
        let count = tool.map_or(0, |t| t.count as i64);
        let data = self.p.clone();
        let is = |v: &str| match v.strip_prefix('#') {
            Some(tag) => data.data.item(item).is_some_and(|i| i.has_tag(tag)),
            None => short(item) == short(v),
        };
        if let Some(items) = p.get("items") {
            let ok = match items {
                Value::String(s) => is(s),
                Value::Array(l) => l.iter().filter_map(Value::as_str).any(is),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        if let Some(c) = p.get("count") {
            let ok = match c {
                Value::Number(n) => n.as_i64() == Some(count),
                v => v.get("min").and_then(Value::as_i64).is_none_or(|m| count >= m) && v.get("max").and_then(Value::as_i64).is_none_or(|m| count <= m),
            };
            if !ok {
                return false;
            }
        }
        if p.get("components").is_some() {
            cx.unknown.push("a tool condition on its components".to_string());
            return false;
        }
        let Some(preds) = p.get("predicates").and_then(Value::as_object) else { return true };
        for (k, v) in preds {
            if short(k) != "enchantments" {
                cx.unknown.push(format!("the tool condition {k}"));
                return false;
            }
            // `EnchantmentsPredicate`: each listed enchantment check must find a match.
            for e in v.as_array().into_iter().flatten() {
                let ids: Vec<String> = match e.get("enchantments") {
                    Some(Value::String(s)) => vec![s.clone()],
                    Some(Value::Array(l)) => l.iter().map(text).collect(),
                    _ => Vec::new(),
                };
                // `EnchantmentPredicate.containedIn`: a level of nothing never matches.
                let in_range = |level: i32| {
                    level > 0
                        && match e.get("levels") {
                            None => true,
                            Some(Value::Number(n)) => n.as_i64() == Some(level as i64),
                            Some(r) => {
                                r.get("min").and_then(Value::as_i64).is_none_or(|m| level as i64 >= m)
                                    && r.get("max").and_then(Value::as_i64).is_none_or(|m| level as i64 <= m)
                            }
                        }
                };
                if ids.iter().any(|id| id.starts_with('#')) {
                    cx.unknown.push("a tool condition on a tag of enchantments".to_string());
                    return false;
                }
                let found = if ids.is_empty() {
                    let applied = enchantments(tool);
                    if e.get("levels").is_some() { applied.iter().any(|(_, l)| in_range(*l)) } else { !applied.is_empty() }
                } else {
                    ids.iter().any(|id| in_range(enchantment_level(tool, id)))
                };
                if !found {
                    return false;
                }
            }
        }
        true
    }
}

/// Where an explosion's drops gather, as `ServerExplosion.StackCollector`.
pub(crate) struct Collected {
    pub pos: Pos,
    pub stack: Stack,
}

/// `ServerExplosion.addOrAppendStack`: the stack merges into those gathered so far, at most 16 to
/// a stack, and what is left starts its own, even when nothing is left and none was gathered yet.
pub(crate) fn add_or_append(stacks: &mut Vec<Collected>, mut stack: Stack, pos: Pos) {
    for c in stacks.iter_mut() {
        // `ItemEntity.areMergable` and `merge`.
        if stack.count + c.stack.count <= stack.max && c.stack.same_kind(&stack) {
            let delta = (c.stack.max.min(16) as i64 - c.stack.count as i64).min(stack.count as i64).max(0) as u32;
            c.stack.count += delta;
            stack.count -= delta;
        }
        if stack.count == 0 {
            return;
        }
    }
    stacks.push(Collected { pos, stack });
}

impl Sim {
    /// `Block.getDrops`, by the class whose version the block runs; `params` lacks the state,
    /// which this adds.
    pub(crate) fn block_drops(&mut self, s: StateId, mut params: LootParams) -> Vec<Stack> {
        let pos = params.origin;
        let p = self.p.clone();
        let info = p.info(s);
        match info.declarer("getDrops") {
            // `LiquidBlock.getDrops`.
            Some("LiquidBlock") => return Vec::new(),
            // `MovingPistonBlock.getDrops`: the moving block's drops.
            Some("MovingPistonBlock") => {
                let moved = match params.be.as_ref().map(|b| &b.data) {
                    Some(Data::Moving(m)) => m.moved,
                    _ => return Vec::new(),
                };
                return self.block_drops(moved, params);
            }
            // `BeehiveBlock.getDrops`: blown up by TNT or the like, the bees come out first.
            Some("BeehiveBlock") if params.explosive_source => {
                if let Some(Some(Nbt::Compound(m))) = params.be.as_ref().map(|b| &b.nbt)
                    && matches!(m.get("bees"), Some(Nbt::List(l)) if !l.is_empty())
                {
                    let s = self.get(pos);
                    self.beehive_empty(pos, s, None, crate::mob::kinds::BeeRelease::Emergency);
                    let left = self.be_tag(pos, "bees").unwrap_or(Nbt::List(Vec::new()));
                    if let Some(Some(Nbt::Compound(m))) = params.be.as_mut().map(|b| &mut b.nbt) {
                        m.insert("bees".to_string(), left);
                    }
                }
            }
            // `DecoratedPotBlock.getDrops`: a cracked pot gives its sherds, left, back, front and
            // right.
            Some("DecoratedPotBlock") if params.be.is_some() => {
                let sides = match params.be.as_ref().and_then(|b| b.nbt.as_ref()) {
                    Some(Nbt::Compound(m)) => match m.get("sherds") {
                        Some(Nbt::Compound(m)) => m.clone(),
                        _ => HashMap::new(),
                    },
                    _ => HashMap::new(),
                };
                let mut sherds = Vec::new();
                for side in ["left", "back", "front", "right"] {
                    let (id, count) = match sides.get(side) {
                        Some(Nbt::String(id)) => (id.clone(), 1),
                        Some(Nbt::Compound(c)) => match c.get("id") {
                            Some(Nbt::String(id)) => (id.clone(), c.get("count").and_then(nbt_int).unwrap_or(1)),
                            _ => continue,
                        },
                        _ => continue,
                    };
                    sherds.push(self.loot_stack(&id, count));
                }
                params.dynamic.push(("minecraft:sherds", sherds));
            }
            // `ShulkerBoxBlock.getDrops`: its slots, for a table that asks for them.
            Some("ShulkerBoxBlock") if params.be.is_some() => {
                if let Some(Data::Container(inv)) = params.be.as_ref().map(|b| &b.data) {
                    let items = inv
                        .items
                        .iter()
                        .map(|s| s.clone().unwrap_or(Stack { item: "minecraft:air".to_string(), count: 0, max: 64, components: None }))
                        .collect();
                    params.dynamic.push(("minecraft:contents", items));
                }
            }
            _ => {}
        }
        if info.loot.is_empty() {
            return Vec::new();
        }
        params.state = Some(s);
        self.loot_table(&info.loot, &params)
    }

    /// `Block.dropResources` with the tool it was broken with and whether an entity broke it:
    /// each drop pops out, then `spawnAfterBreak` with experience.
    pub(crate) fn drop_resources_with(&mut self, pos: Pos, s: StateId, tool: Option<&Stack>, entity: bool) {
        let be = self.bes.get(pos).cloned();
        self.drop_resources_from(pos, s, be, tool, entity);
    }

    /// [`Sim::drop_resources_with`] for a block whose block entity, `be`, was taken before it broke.
    pub(crate) fn drop_resources_from(&mut self, pos: Pos, s: StateId, be: Option<crate::world::BlockEntity>, tool: Option<&Stack>, entity: bool) {
        let params = LootParams { tool: tool.filter(|t| t.count > 0).cloned(), entity, be, ..LootParams::block(pos, s) };
        let stacks = self.block_drops(s, params);
        self.record_drop(pos, s, &stacks);
        for st in stacks {
            self.pop_stack(pos, st);
        }
        self.spawn_after_break_with(s, pos, true, tool);
    }

    /// `Block.popResource`: the place is drawn even for a stack that turned out empty, which then
    /// makes no item, as none does where blocks do not drop.
    pub(crate) fn pop_stack(&mut self, pos: Pos, st: Stack) {
        let mut d = || self.random.next_double() * 0.5 - 0.25;
        let (x, y, z) = (d(), d(), d());
        if st.count == 0 || self.p.data.settings.game_rule("block_drops") == Some("false") {
            return;
        }
        let at = [pos.x as f64 + 0.5 + x, pos.y as f64 + 0.5 + y - 0.125, pos.z as f64 + 0.5 + z];
        self.spawn_item(at, st, 10);
        self.chance(pos, "a dropped item appears at a place drawn by chance");
    }
}

/// `MinMaxBounds.Ints` as a predicate gives it: an exact value or `min`/`max` bounds.
fn int_matches(want: Option<&Value>, have: i32) -> bool {
    match want {
        None => true,
        Some(Value::Number(n)) => n.as_i64() == Some(have as i64),
        Some(Value::Object(m)) => {
            m.get("min").and_then(Value::as_i64).is_none_or(|min| have as i64 >= min)
                && m.get("max").and_then(Value::as_i64).is_none_or(|max| have as i64 <= max)
        }
        Some(_) => false,
    }
}

/// `EntityTypePredicate`: an id, a `#tag` or a list of ids.
fn entity_type_matches(want: &Value, id: &str) -> bool {
    let is = |v: &str| match v.strip_prefix('#') {
        Some(tag) => crate::living::type_in_tag(id, tag),
        None => short(v) == short(id),
    };
    match want {
        Value::String(v) => is(v),
        Value::Array(l) => l.iter().filter_map(Value::as_str).any(is),
        _ => false,
    }
}

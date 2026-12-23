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
    /// `TOOL`; `None` is `ItemStack.EMPTY` when `empty_tool`, and else no tool is given.
    pub tool: Option<Stack>,
    pub empty_tool: bool,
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
    /// `DAMAGE_SOURCE` of a death.
    pub source: Option<crate::living::DamageSource>,
    /// `ATTACKING_ENTITY` and `DIRECT_ATTACKING_ENTITY` of a death.
    pub attacker: Option<usize>,
    pub direct: Option<usize>,
    /// `THIS_ENTITY` itself, when the simulator has it: its conditions are checked in full.
    pub this: Option<usize>,
    /// `ORIGIN` exactly, when it is not the middle of [`LootParams::origin`].
    pub at: Option<[f64; 3]>,
    /// `ENCHANTMENT_LEVEL` and `ENCHANTMENT_ACTIVE`, of an enchantment's own conditions.
    pub level: i32,
    pub active: Option<bool>,
    /// `ADDITIONAL_COST_COMPONENT_ALLOWED`: enchanting adds a trade's extra cost.
    pub additional_cost: bool,
    /// `TARGET_ENTITY`, of `/compute`.
    pub target: Option<usize>,
    /// `LAST_DAMAGE_PLAYER`: the player that killed the entity.
    pub killer_player: Option<usize>,
    /// `LootParams.getLuck`: the killing player's luck.
    pub luck: f32,
}

impl LootParams {
    pub(crate) fn block(pos: Pos, state: StateId) -> LootParams {
        LootParams { state: Some(state), ..LootParams::origin(pos) }
    }

    /// Only `ORIGIN`, at the middle of `pos`.
    pub(crate) fn origin(pos: Pos) -> LootParams {
        LootParams {
            origin: pos,
            state: None,
            tool: None,
            empty_tool: false,
            entity: false,
            be: None,
            explosion_radius: None,
            explosive_source: false,
            dynamic: Vec::new(),
            source: None,
            attacker: None,
            direct: None,
            this: None,
            at: None,
            level: 0,
            active: None,
            additional_cost: false,
            target: None,
            killer_player: None,
            luck: 0.0,
        }
    }

    /// `ORIGIN` as the game gives it.
    pub(crate) fn origin_exact(&self) -> [f64; 3] {
        self.at.unwrap_or([self.origin.x as f64 + 0.5, self.origin.y as f64 + 0.5, self.origin.z as f64 + 0.5])
    }
}

/// The generator a table draws from.
#[derive(Clone)]
enum Src {
    Sequence(String),
    Level,
    /// `LootContext.Builder.withOptionalRandomSeed`: a generator of its own, `Sim::loot_seeded`.
    Seeded,
}

/// `LootContext` while a table runs: its generator, and whether it drew.
pub(crate) struct Ctx<'a> {
    pub(crate) params: &'a LootParams,
    src: Src,
    pub(crate) drew: bool,
    /// The kinds of loot the simulator does not copy, met on the way.
    pub(crate) unknown: Vec<String>,
    /// `visitedElements`: the tables running, by where they are written, so that one never runs
    /// inside itself.
    visited: Vec<*const Value>,
}

/// `LootPoolEntry`: an entry container that passed, with the modifiers around it, and which of
/// the items or tables it names when it expands to one entry each.
struct Picked<'v> {
    entry: &'v Value,
    mods: Vec<&'v Value>,
    only: Option<usize>,
}

/// Where an entry that `LootPoolEntryContainer.expand` gives goes: kept for a pool to draw from,
/// or made into stacks at once, before the next entry is tested.
enum Expanded<'a, 'v> {
    Kept(&'a mut Vec<Picked<'v>>),
    Made(&'a mut Vec<Stack>),
}

/// The enchantment engine's name for the table's generator; using it counts as a draw.
fn loot_rng(cx: &mut Ctx) -> crate::enchant::Rng {
    cx.drew = true;
    match &cx.src {
        Src::Sequence(k) => crate::enchant::Rng::Sequence(crate::enchant::intern(k)),
        Src::Level => crate::enchant::Rng::Level,
        Src::Seeded => crate::enchant::Rng::Seeded,
    }
}

pub(crate) fn obj_type(v: &Value) -> &str {
    v.get("type").or_else(|| v.get("function")).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// The text of a JSON value that names something, as a property matcher compares it.
pub(crate) fn text(v: &Value) -> String {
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

/// `DyeColor.getTextureDiffuseColor`, in `DyeColor.VALUES` order.
pub(crate) const DYE_DIFFUSE: [i32; 16] = [
    16383998, 16351261, 13061821, 3847130, 16701501, 8439583, 15961002, 4673362, 10329495, 1481884, 8991416, 3949738,
    8606770, 6192150, 11546150, 1908001,
];

/// `DyedItemColor.applyDyes`: the colors averaged, scaled back to their average brightness.
pub(crate) fn apply_dyes(current: Option<i32>, dyes: &[i32]) -> i32 {
    let (mut r_total, mut g_total, mut b_total, mut intensity, mut n) = (0i32, 0i32, 0i32, 0i32, 0i32);
    for c in current.into_iter().chain(dyes.iter().copied()) {
        let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
        intensity += r.max(g.max(b));
        r_total += r;
        g_total += g;
        b_total += b;
        n += 1;
    }
    let (r, g, b) = (r_total / n, g_total / n, b_total / n);
    let average = intensity as f32 / n as f32;
    let result = r.max(g.max(b)) as f32;
    let scale = |c: i32| (c as f32 * average / result) as i32;
    ((scale(r) & 255) << 16) | ((scale(g) & 255) << 8) | (scale(b) & 255)
}

/// `itemStack.update(POTION_CONTENTS, EMPTY, potion, PotionContents::withPotion)`.
fn set_potion(st: &mut Stack, id: &str) {
    let mut m = match component(st, "minecraft:potion_contents") {
        Some(Nbt::Compound(m)) => m,
        _ => HashMap::new(),
    };
    m.insert("potion".to_string(), Nbt::String(id.to_string()));
    set_component(st, "minecraft:potion_contents", Nbt::Compound(m));
}

/// Takes the component `key` off a stack.
pub(crate) fn remove_component(st: &mut Stack, key: &str) {
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => return,
    };
    m.remove(key);
    st.components = if m.is_empty() { None } else { Some(to_snbt(&Nbt::Compound(m))) };
}

/// Sets the component `key` of a stack.
pub(crate) fn set_component(st: &mut Stack, key: &str, v: Nbt) {
    let mut m = match st.components.as_deref().map(from_snbt) {
        Some(Ok(Nbt::Compound(m))) => m,
        _ => HashMap::new(),
    };
    if key == "minecraft:max_stack_size"
        && let Some(n) = nbt_int(&v)
    {
        st.max = n.max(1) as u32;
    }
    m.remove(&format!("!{key}"));
    m.insert(key.to_string(), v);
    st.components = Some(to_snbt(&Nbt::Compound(m)));
}

pub(crate) fn nbt_int(v: &Nbt) -> Option<i32> {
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

pub(crate) use rdk_core::nbt::subset as nbt_subset;

/// `EnchantmentHelper.getItemEnchantmentLevel`.
pub(crate) fn enchantment_level(st: Option<&Stack>, id: &str) -> i32 {
    enchantments(st).into_iter().find(|(k, _)| short(k) == short(id)).map_or(0, |(_, l)| l)
}

/// A table a `loot_table` entry names: by id, or written in place (at an index of its list).
enum Nested {
    Named(String),
    Inline(Option<usize>),
}

/// `LootTable.createStackSplitter`.
fn split_stack(st: Stack, out: &mut Vec<Stack>) {
    if st.count < st.max {
        out.push(st);
        return;
    }
    let mut count = st.count;
    while count > 0 {
        let n = st.max.max(1).min(count);
        count -= n;
        out.push(Stack { count: n, ..st.clone() });
    }
}

impl Sim {
    fn loot_int(&mut self, cx: &mut Ctx, bound: i32) -> i32 {
        cx.drew = true;
        match &cx.src {
            Src::Sequence(k) => self.loot_random(&k.clone()).next_int(bound),
            Src::Level => self.random.next_int(bound),
            Src::Seeded => self.loot_seeded.next_int(bound),
        }
    }

    fn loot_float(&mut self, cx: &mut Ctx) -> f32 {
        cx.drew = true;
        match &cx.src {
            Src::Sequence(k) => self.loot_random(&k.clone()).next_float(),
            Src::Level => self.random.next_float(),
            Src::Seeded => self.loot_seeded.next_float(),
        }
    }

    /// `LootContext.Builder.create(randomSequence)`: a context drawing from the random sequence
    /// `sequence`, or from the level's generator without one.
    pub(crate) fn loot_context<'a>(params: &'a LootParams, sequence: Option<&str>) -> Ctx<'a> {
        let src = match sequence {
            Some(k) => Src::Sequence(k.to_string()),
            None => Src::Level,
        };
        Ctx { params, src, drew: false, unknown: Vec::new(), visited: Vec::new() }
    }

    /// What a context met on the way: a chance note if it drew, `what` naming what was drawn,
    /// and a note for each kind of loot the simulator does not copy.
    pub(crate) fn loot_context_done(&mut self, mut cx: Ctx, at: Pos, what: &str) {
        if cx.drew {
            self.chance(at, format!("{what} is drawn by chance"));
        }
        cx.unknown.sort();
        cx.unknown.dedup();
        for u in cx.unknown {
            self.note(at, format!("{what} uses {u}, which the simulator does not copy"));
        }
    }

    /// `ContextIntProvider.getInt` in a context.
    pub(crate) fn context_int(&mut self, v: &Value, cx: &mut Ctx) -> i32 {
        self.loot_number(v, cx)
    }

    /// `ContextFloatProvider.getFloat` in a context.
    pub(crate) fn context_float(&mut self, v: &Value, cx: &mut Ctx) -> f32 {
        self.loot_float_number(v, cx)
    }

    /// `ContextIntProvider.getIntUnsafe`: `None` where the game throws `ArithmeticException`.
    pub(crate) fn context_int_unsafe(&mut self, v: &Value, cx: &mut Ctx) -> Option<i32> {
        self.ctx_int(v, cx).ok()
    }

    /// `ContextFloatProvider.getFloatUnsafe`: `None` where the game throws.
    pub(crate) fn context_float_unsafe(&mut self, v: &Value, cx: &mut Ctx) -> Option<f32> {
        self.ctx_float(v, cx).ok()
    }

    /// `LootItemCondition.test` in a context.
    pub(crate) fn context_test(&mut self, c: &Value, cx: &mut Ctx) -> bool {
        self.loot_test(c, cx)
    }

    /// `nextInt(bound)` from a context's generator.
    pub(crate) fn context_next_int(&mut self, cx: &mut Ctx, bound: i32) -> i32 {
        self.loot_int(cx, bound)
    }

    /// `LootItemFunction.apply` to a stack in a context; an emptied stack comes back as air.
    pub(crate) fn context_apply(&mut self, f: &Value, st: &mut Stack, cx: &mut Ctx) {
        let mut count = st.count as i32;
        self.loot_modify(f, st, &mut count, cx);
        if count <= 0 || st.item == "minecraft:air" {
            *st = self.loot_stack("minecraft:air", 0);
        } else {
            st.count = count as u32;
            *st = self.settle_stack(st.clone());
        }
    }

    /// `ItemStackTemplate.create`: the item, its count and its component patch.
    pub(crate) fn stack_from_template(&self, v: &Value) -> Stack {
        let (id, count, patch) = match v {
            Value::String(id) => (id.as_str(), 1, None),
            v => (
                v.get("id").and_then(Value::as_str).unwrap_or("minecraft:air"),
                v.get("count").and_then(Value::as_i64).unwrap_or(1) as i32,
                v.get("components").and_then(Value::as_object),
            ),
        };
        let mut st = self.loot_stack(id, count);
        for (k, v) in patch.into_iter().flatten() {
            match k.strip_prefix('!') {
                Some(gone) => remove_component(&mut st, &crate::living::full_id(gone)),
                None => set_component(&mut st, &crate::living::full_id(k), rdk_core::brewing::json_to_nbt(v)),
            }
        }
        let st = self.settle_stack(st);
        if self.sound_stack(&st) { st } else { self.loot_stack("minecraft:air", 0) }
    }

    /// `LootTable.getRandomItems`: the stacks the table `id` gives, split to their stack size.
    /// Stacks whose count fell to nothing are kept, as `popResource` still draws for them.
    pub(crate) fn loot_table(&mut self, id: &str, params: &LootParams) -> Vec<Stack> {
        self.loot_table_from(id, params, None)
    }

    /// `LootTable.getRandomItems(params, level.getRandom())`: the table `id` drawing from the
    /// level's generator, whatever random sequence it names.
    pub(crate) fn loot_table_level(&mut self, id: &str, params: &LootParams) -> Vec<Stack> {
        self.loot_table_from(id, params, Some(Src::Level))
    }

    /// `LootTable.getRandomItems(params, seed)`: the table `id` drawing from
    /// `RandomSource.create(seed)`, or as [`Sim::loot_table`] for a seed of 0.
    pub(crate) fn loot_table_seeded(&mut self, id: &str, params: &LootParams, seed: i64) -> Vec<Stack> {
        if seed == 0 {
            return self.loot_table(id, params);
        }
        self.loot_seeded = crate::random::LegacyRandom::new(seed);
        self.loot_table_from(id, params, Some(Src::Seeded))
    }

    /// `LootTable.getRandomItemsRaw`: the pools' stacks, not yet split to their stack size, each
    /// through the table's modifier and then `outer`.
    fn loot_table_raw(&mut self, table: &Value, cx: &mut Ctx, outer: &[&Value], out: &mut Vec<Stack>) {
        let here: *const Value = table;
        if cx.visited.contains(&here) {
            return;
        }
        cx.visited.push(here);
        let mut mods: Vec<&Value> = table.get("modifier").into_iter().collect();
        mods.extend_from_slice(outer);
        for pool in table.get("pools").and_then(Value::as_array).into_iter().flatten() {
            self.loot_pool(pool, cx, &mods, out);
        }
        cx.visited.pop();
    }

    /// `loot_table`, drawing from `src` when it is given.
    fn loot_table_from(&mut self, id: &str, params: &LootParams, src: Option<Src>) -> Vec<Stack> {
        let p = self.p.clone();
        let Some(table) = p.data.loot_tables.get(id) else {
            self.note(params.origin, format!("drops by the loot table {id}, which the game data does not have; dump it again"));
            return Vec::new();
        };
        self.loot_table_run(table, id, params, src)
    }

    /// The same for a table written out in a command.
    pub(crate) fn loot_table_written(&mut self, table: &Value, params: &LootParams) -> Vec<Stack> {
        self.loot_table_run(table, "in the command", params, None)
    }

    fn loot_table_run(&mut self, table: &Value, id: &str, params: &LootParams, src: Option<Src>) -> Vec<Stack> {
        let src = src.unwrap_or_else(|| match table.get("random_sequence").and_then(Value::as_str) {
            Some(k) => Src::Sequence(k.to_string()),
            None => Src::Level,
        });
        let mut cx = Ctx { params, src, drew: false, unknown: Vec::new(), visited: Vec::new() };
        let mut raw = Vec::new();
        self.loot_table_raw(table, &mut cx, &[], &mut raw);
        let mut out = Vec::new();
        for st in raw {
            split_stack(st, &mut out);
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
        // The bonus rolls, times the luck.
        let bonus = pool.get("bonus_rolls").map_or(0.0, |r| self.loot_float_number(r, cx));
        let n = rolls + (bonus * cx.params.luck).floor() as i32;
        for _ in 0..n {
            self.loot_add_random(pool, cx, &mods, out);
        }
    }

    /// `LootPool.addRandomItem`: the entries that pass, one drawn by weight.
    fn loot_add_random(&mut self, pool: &Value, cx: &mut Ctx, mods: &[&Value], out: &mut Vec<Stack>) {
        let mut valid: Vec<Picked> = Vec::new();
        for e in pool.get("entries").and_then(Value::as_array).into_iter().flatten() {
            self.loot_expand(e, cx, &[], &mut Expanded::Kept(&mut valid));
        }
        let luck = cx.params.luck;
        let weight = |e: &Value| {
            let w = e.get("weight").and_then(Value::as_i64).unwrap_or(1) as f32;
            let q = e.get("quality").and_then(Value::as_i64).unwrap_or(0) as f32;
            // `Math.max(Mth.floor(weight + quality * luck), 0)`.
            ((w + q * luck).floor() as i32).max(0)
        };
        valid.retain(|e| weight(e.entry) > 0);
        let total: i32 = valid.iter().map(|e| weight(e.entry)).sum();
        if total == 0 || valid.is_empty() {
            return;
        }
        let chosen = if valid.len() == 1 {
            0
        } else {
            let mut index = self.loot_int(cx, total);
            let mut chosen = valid.len() - 1;
            for (i, e) in valid.iter().enumerate() {
                index -= weight(e.entry);
                if index < 0 {
                    chosen = i;
                    break;
                }
            }
            chosen
        };
        let mut picked = valid.swap_remove(chosen);
        picked.mods.extend_from_slice(mods);
        self.loot_create(&picked, cx, out);
    }

    /// `LootPoolEntryContainer.expand`: the single entries this one gives, each with the modifiers
    /// of the composites it sits in, innermost first. Returns whether it ran.
    fn loot_expand<'v>(&mut self, e: &'v Value, cx: &mut Ctx, outer: &[&'v Value], out: &mut Expanded<'_, 'v>) -> bool {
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
            // `EntryGroup.compose`: a group passes whatever its entries do.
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
            // `ExpandableContainerBase.addExpandedEntries`: an entry for each item or table, each
            // of this entry's weight.
            kind @ ("tag" | "loot_table") if e.get("expand").and_then(Value::as_bool) == Some(true) => {
                let n = if kind == "tag" { self.loot_tag_items(e, cx).len() } else { self.loot_nested(e, cx).len() };
                for i in 0..n {
                    self.loot_expanded(Picked { entry: e, mods: mods.clone(), only: Some(i) }, cx, out);
                }
                true
            }
            _ => {
                self.loot_expanded(Picked { entry: e, mods, only: None }, cx, out);
                true
            }
        }
    }

    /// The consumer `expand` hands an entry to.
    fn loot_expanded<'v>(&mut self, p: Picked<'v>, cx: &mut Ctx, out: &mut Expanded<'_, 'v>) {
        match out {
            Expanded::Kept(l) => l.push(p),
            Expanded::Made(l) => self.loot_create(&p, cx, l),
        }
    }

    /// The items a `tag` entry names: its `items`, a `HolderSet`, a tag's in the tag's order.
    fn loot_tag_items(&self, e: &Value, cx: &mut Ctx) -> Vec<String> {
        match e.get("items") {
            Some(Value::String(t)) if t.starts_with('#') => {
                let known = self.p.data.registry_tags.get("minecraft:item").and_then(|m| m.get(&t[1..]));
                if let Some(ids) = known {
                    return ids.clone();
                }
                let ids: Vec<String> =
                    self.p.data.items.iter().filter(|i| i.has_tag(&t[1..])).map(|i| i.id.clone()).collect();
                if ids.len() > 1 {
                    cx.unknown.push(format!("the order of the item tag {t}, which the game data does not have; dump it again"));
                }
                ids
            }
            Some(Value::String(id)) => vec![id.clone()],
            Some(Value::Array(l)) => l.iter().map(text).collect(),
            _ => {
                cx.unknown.push("a tag entry without its items".to_string());
                Vec::new()
            }
        }
    }

    /// The tables a `loot_table` entry names: its `value`, a `HolderSet` whose members are ids or
    /// tables written in place.
    fn loot_nested(&self, e: &Value, cx: &mut Ctx) -> Vec<Nested> {
        match e.get("value") {
            Some(Value::String(t)) if t.starts_with('#') => {
                let known = self.p.data.registry_tags.get("minecraft:loot_table").and_then(|m| m.get(&t[1..]));
                match known {
                    Some(ids) => ids.iter().cloned().map(Nested::Named).collect(),
                    None => {
                        cx.unknown.push(format!("the loot table tag {t}, which the game data does not have; dump it again"));
                        Vec::new()
                    }
                }
            }
            Some(Value::String(id)) => vec![Nested::Named(id.clone())],
            Some(Value::Object(_)) => vec![Nested::Inline(None)],
            Some(Value::Array(l)) => l
                .iter()
                .enumerate()
                .map(|(i, v)| v.as_str().map_or(Nested::Inline(Some(i)), |id| Nested::Named(id.to_string())))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `LootPoolEntry.createItemStack`, through the entry's modifiers and the ones around it.
    fn loot_create(&mut self, picked: &Picked, cx: &mut Ctx, out: &mut Vec<Stack>) {
        let e = picked.entry;
        let pick = |i: usize| picked.only.is_none_or(|o| o == i);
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
            // Every item of the tag, each a stack of one.
            "tag" => {
                let ids = self.loot_tag_items(e, cx);
                ids.iter().enumerate().filter(|(i, _)| pick(*i)).map(|(_, id)| self.loot_stack(id, 1)).collect()
            }
            // `NestedLootTable`: `getRandomItemsRaw`, drawing from its parent's context.
            "loot_table" => {
                let p = self.p.clone();
                for (i, t) in self.loot_nested(e, cx).into_iter().enumerate() {
                    if !pick(i) {
                        continue;
                    }
                    let table = match &t {
                        Nested::Named(id) => p.data.loot_tables.get(id),
                        Nested::Inline(None) => e.get("value"),
                        Nested::Inline(Some(k)) => e.get("value").and_then(|v| v.get(*k)),
                    };
                    match (table, t) {
                        (Some(table), _) => self.loot_table_raw(table, cx, &picked.mods, out),
                        (None, Nested::Named(id)) => {
                            cx.unknown.push(format!("the loot table {id}, which the game data does not have; dump it again"));
                        }
                        (None, Nested::Inline(_)) => {}
                    }
                }
                return;
            }
            // `SlotLoot`: copies of the stacks in the slots.
            "slots" => match e.get("slot_source") {
                Some(src) => self.loot_slots(src, cx).into_iter().filter(|s| s.count > 0).collect(),
                None => return,
            },
            other => {
                cx.unknown.push(format!("the entry type {other}"));
                return;
            }
        };
        for st in stacks {
            self.loot_emit(st, cx, &picked.mods, out);
        }
    }

    /// The options a modifier draws from, a `HolderSet` of `registry`; a tag that the game data
    /// lacks is unknown.
    pub(crate) fn loot_options(&self, options: &Value, registry: &str, cx: &mut Ctx) -> Vec<String> {
        if let Some(tag) = options.as_str().and_then(|s| s.strip_prefix('#'))
            && !self.p.data.registry_tags.get(registry).is_some_and(|m| m.contains_key(tag))
        {
            cx.unknown.push(format!("the {} tag #{tag}, which the game data does not have; dump it again", short(registry)));
        }
        self.holder_list(Some(options), registry)
    }

    pub(crate) fn loot_stack(&self, id: &str, count: i32) -> Stack {
        let max = self.p.data.item(id).map_or(64, |i| i.max_stack);
        Stack { item: id.to_string(), count: count.max(0) as u32, max, components: None }
    }

    /// The modifiers in turn.
    fn loot_emit(&mut self, mut st: Stack, cx: &mut Ctx, chain: &[&Value], out: &mut Vec<Stack>) {
        let mut count = st.count as i32;
        for m in chain {
            self.loot_modify(m, &mut st, &mut count, cx);
        }
        st.count = count.max(0) as u32;
        out.push(self.settle_stack(st));
    }

    /// The entries of `set_contents`: each made as it is expanded, with no weight drawn.
    pub(crate) fn loot_entries(&mut self, entries: Option<&Value>, cx: &mut Ctx) -> Vec<Stack> {
        let mut raw = Vec::new();
        for e in entries.and_then(Value::as_array).into_iter().flatten() {
            self.loot_expand(e, cx, &[], &mut Expanded::Made(&mut raw));
        }
        let mut out = Vec::new();
        for st in raw {
            split_stack(st, &mut out);
        }
        out
    }

    /// `LootItemFunction.apply`; a list is a `SequenceFunction`. A stack whose count fell to
    /// nothing goes on through the rest, as the game's empty stack does.
    pub(crate) fn loot_modify(&mut self, f: &Value, st: &mut Stack, count: &mut i32, cx: &mut Ctx) {
        // `getCount` of a stack that fell below nothing is 0.
        *count = (*count).max(0);
        if let Value::Array(fs) = f {
            for f in fs {
                self.loot_modify(f, st, count, cx);
            }
            return;
        }
        // A reference to the `item_modifier` registry.
        if let Value::String(id) = f {
            let p = self.p.clone();
            match p.data.item_modifiers.get(id) {
                Some(m) => self.loot_modify(m, st, count, cx),
                None => cx.unknown.push(format!("the item modifier {id}, which the game data does not have")),
            }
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
                if let Some(a) = cx.params.attacker.filter(|&a| self.is_living(a)) {
                    let ench = f.get("enchantment").and_then(Value::as_str).unwrap_or("");
                    let level = self.ench_level_on(a, ench);
                    if level != 0 {
                        let per = f.get("count").map_or(0.0, |v| self.loot_float_number(v, cx));
                        let addition = level as f32 * per;
                        // `Math.round(float)`.
                        *count += (addition as f64 + 0.5).floor() as i32;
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
                    // The lower bound holds when the two cross.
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
                let source = f.get("source").and_then(Value::as_str).unwrap_or("");
                let have = match source {
                    "block_entity" => match &cx.params.be {
                        Some(be) => self.be_components(be, cx.params.state),
                        None => return,
                    },
                    "tool" => match &cx.params.tool {
                        Some(t) => self.stack_components(t),
                        None => return,
                    },
                    who => match self.loot_entity(who, cx) {
                        Some(j) => self.entity_components(j).into_iter().collect(),
                        None => return,
                    },
                };
                let include: Option<Vec<String>> =
                    f.get("include").and_then(Value::as_array).map(|l| l.iter().map(text).collect());
                let exclude: Vec<String> = f.get("exclude").and_then(Value::as_array).map_or(Vec::new(), |l| l.iter().map(text).collect());
                let kept = have.into_iter().filter(|(k, _)| {
                    let named = |l: &[String]| l.iter().any(|i| short(i) == short(k));
                    include.as_deref().is_none_or(named) && !named(&exclude)
                });
                self.apply_components(st, kept);
            }
            // `EnchantRandomlyFunction`: one of the options (every enchantment when none are
            // given) that can go on the item, unless it is a book or `only_compatible` is off,
            // at a random level; a book becomes an enchanted book.
            "enchant_randomly" => {
                let book = st.item == "minecraft:book";
                let check = !book && f.get("only_compatible").and_then(Value::as_bool).unwrap_or(true);
                let options = match f.get("options") {
                    Some(o) => self.loot_options(o, "minecraft:enchantment", cx),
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
                if f.get("include_additional_cost_component").and_then(Value::as_bool) == Some(true) && cx.params.additional_cost {
                    // RANDOM: `2 + random.nextInt(5 + level * 10) + 3 * level`.
                    let extra = 2 + self.rng_int_pub(r, 5 + level * 10) + 3 * level;
                    set_component(st, "minecraft:additional_trade_cost", Nbt::Int(extra));
                }
            }
            // `EnchantWithLevelsFunction`: `EnchantmentHelper.enchantItem` at the cost given, from
            // the options (every enchantment when none are given); a book becomes a new enchanted
            // book.
            "enchant_with_levels" => {
                let cost = f.get("levels").map_or(0, |v| self.loot_number(v, cx));
                let options = match f.get("options") {
                    Some(o) => self.loot_options(o, "minecraft:enchantment", cx),
                    None => self.p.data.enchantments.list.iter().map(|e| e.id.clone()).collect(),
                };
                let r = loot_rng(cx);
                let picked = self.ench_select(r, st, cost, &options);
                if st.item == "minecraft:book" {
                    *st = self.loot_stack("minecraft:enchanted_book", 1);
                    *count = 1;
                }
                crate::enchant::upgrade_enchantments(st, &picked);
                let empty = *count <= 0 || st.item == "minecraft:air";
                if f.get("include_additional_cost_component").and_then(Value::as_bool) == Some(true)
                    && cx.params.additional_cost
                    && !empty
                    && cost > 0
                {
                    set_component(st, "minecraft:additional_trade_cost", Nbt::Int(cost));
                }
            }
            // `FilteredFunction`: `on_pass` when the stack matches `item_filter`, else `on_fail`.
            "filtered" => {
                let here = Stack { count: (*count).max(0) as u32, ..st.clone() };
                let pass = match f.get("item_filter") {
                    Some(p) => self.item_check(p, Some(&here), &mut cx.unknown),
                    None => true,
                };
                if let Some(next) = f.get(if pass { "on_pass" } else { "on_fail" }) {
                    self.loot_modify(next, st, count, cx);
                }
            }
            // `DiscardItem`: `ItemStack.EMPTY`.
            "discard" => {
                *st = self.loot_stack("minecraft:air", 0);
                *count = 0;
            }
            // `SetComponentsFunction`: the patch applied; a `!` key takes a component off.
            "set_components" => {
                for (k, v) in f.get("components").and_then(Value::as_object).into_iter().flatten() {
                    match k.strip_prefix('!') {
                        Some(gone) => remove_component(st, &crate::living::full_id(gone)),
                        None => set_component(st, &crate::living::full_id(k), rdk_core::brewing::json_to_nbt(v)),
                    }
                }
            }
            // `SetPotionFunction`: `PotionContents.withPotion`.
            "set_potion" => {
                if let Some(id) = f.get("id").and_then(Value::as_str) {
                    set_potion(st, id);
                }
            }
            // `SetRandomPotionFunction`: one of the options, or of every potion.
            "set_random_potion" => {
                let options = match f.get("options") {
                    Some(o) => self.loot_options(o, "minecraft:potion", cx),
                    None => self.p.data.potions.clone(),
                };
                if !options.is_empty() {
                    // RANDOM: `Util.getRandomSafe`.
                    let k = self.loot_int(cx, options.len() as i32) as usize;
                    set_potion(st, &options[k]);
                }
            }
            // `SetStewEffectFunction`: one of the effects added to a suspicious stew, its
            // duration in seconds unless the effect is instant.
            "set_stew_effect" => {
                let effects: Vec<Value> = f.get("effects").and_then(Value::as_array).cloned().unwrap_or_default();
                if st.item == "minecraft:suspicious_stew" && !effects.is_empty() {
                    // RANDOM: `Util.getRandom(effects)`.
                    let e = &effects[self.loot_int(cx, effects.len() as i32) as usize];
                    let id = e.get("type").and_then(Value::as_str).unwrap_or("").to_string();
                    let mut duration = e.get("duration").map_or(0, |d| self.loot_number(d, cx));
                    let instant =
                        crate::living::tables::EFFECTS.iter().find(|x| short(x.id) == short(&id)).is_some_and(|x| x.instantaneous);
                    if !instant {
                        duration = duration.wrapping_mul(20);
                    }
                    let mut entry = HashMap::new();
                    entry.insert("id".to_string(), Nbt::String(id));
                    // `lenientOptionalFieldOf("duration", 160)` leaves the default out.
                    if duration != 160 {
                        entry.insert("duration".to_string(), Nbt::Int(duration));
                    }
                    let mut list = match component(st, "minecraft:suspicious_stew_effects") {
                        Some(Nbt::List(l)) => l,
                        _ => Vec::new(),
                    };
                    list.push(Nbt::Compound(entry));
                    set_component(st, "minecraft:suspicious_stew_effects", Nbt::List(list));
                }
            }
            // `SetRandomDyesFunction`: that many dyes drawn from the sixteen and mixed in, as
            // `DyedItemColor.applyDyes`, onto a copy of one.
            "set_random_dyes" => {
                let rolls = f.get("number_of_dyes").map_or(0, |n| self.loot_number(n, cx));
                if rolls > 0 {
                    let mut dyes = Vec::with_capacity(rolls as usize);
                    for _ in 0..rolls {
                        // RANDOM: `Util.getRandom(DyeColor.VALUES)`.
                        dyes.push(DYE_DIFFUSE[self.loot_int(cx, 16) as usize]);
                    }
                    let current = match component(st, "minecraft:dyed_color") {
                        Some(Nbt::Int(c)) => Some(c),
                        _ => None,
                    };
                    *count = 1;
                    set_component(st, "minecraft:dyed_color", Nbt::Int(apply_dyes(current, &dyes)));
                }
            }
            // `ExplorationMapFunction`: a map of the nearest structure of the destination; the
            // simulator's world has none, so it finds none and the stack stays as it was.
            "exploration_map" => {
                if *count > 0 && st.item != "minecraft:air" {
                    cx.unknown.push("an exploration map, which finds no structure in the simulator's world".to_string());
                }
            }
            // `SetEnchantmentsFunction`: each level set (or added to what it has), within 0 and
            // 255; a book becomes an enchanted book with its count.
            "set_enchantments" => {
                if st.item == "minecraft:book" && *count > 0 {
                    self.transmute(st, "minecraft:enchanted_book");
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
            _ => self.loot_modify_item(f, st, count, cx),
        }
    }

    /// `ItemStack.applyComponents`, which keeps a stack plain where the value is the item's own.
    pub(crate) fn apply_components(&self, st: &mut Stack, components: impl IntoIterator<Item = (String, Nbt)>) {
        for (k, v) in components {
            if !self.default_component(&st.item, &k, &v) {
                set_component(st, &k, v);
            }
        }
    }

    /// `BlockEntity.collectComponents`, for the block entities whose components loot tables copy.
    pub(crate) fn be_components(&self, be: &crate::world::BlockEntity, state: Option<StateId>) -> Vec<(String, Nbt)> {
        let mut out = Vec::new();
        let tag = |k: &str| match &be.nbt {
            Some(Nbt::Compound(m)) => m.get(k).cloned(),
            _ => None,
        };
        let class = state.and_then(|s| self.p.info(s).declarer("getDrops").map(str::to_string));
        // One of `Sim::set_be_name`'s places.
        let name = tag("CustomName").or_else(|| tag("custom_name")).or_else(|| match tag("components") {
            Some(Nbt::Compound(m)) => m.get("minecraft:custom_name").cloned(),
            _ => None,
        });
        if let Some(n) = name {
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
                    .filter_map(|(i, s)| s.as_ref().filter(|s| s.count > 0).map(|s| (i as i32, crate::held::template_to_nbt(s))))
                    .collect();
                out.push(("minecraft:container".to_string(), contents(items)));
            }
            _ if class.as_deref() == Some("DecoratedPotBlock") => {
                let item: Vec<(i32, Nbt)> = tag("item").and_then(|i| self.stack_from_nbt(&i)).iter().map(|s| (0, crate::held::template_to_nbt(s))).collect();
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

    /// `ContextIntProvider.getInt`.
    /// `ContextIntProvider.getInt`: nothing where the game's arithmetic throws.
    fn loot_number(&mut self, v: &Value, cx: &mut Ctx) -> i32 {
        self.ctx_int(v, cx).unwrap_or(0)
    }

    /// `ContextFloatProvider.getFloat`: nothing where it throws or is not finite.
    fn loot_float_number(&mut self, v: &Value, cx: &mut Ctx) -> f32 {
        match self.ctx_float(v, cx) {
            Ok(f) if f.is_finite() => f,
            _ => 0.0,
        }
    }

    /// The providers of a `HolderSet` field: a list, or one.
    fn provider_list(v: Option<&Value>) -> Vec<Value> {
        match v {
            Some(Value::Array(a)) => a.clone(),
            Some(x) => vec![x.clone()],
            None => Vec::new(),
        }
    }

    /// `WeightedList.getRandomOrThrow` over `distribution`: `nextInt(total)`, then by weight.
    fn ctx_weighted(&mut self, v: &Value, cx: &mut Ctx) -> Result<Value, ()> {
        let entries: Vec<(Value, i32)> = v
            .get("distribution")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| Some((e.get("data")?.clone(), e.get("weight").and_then(Value::as_i64).unwrap_or(1) as i32)))
                    .collect()
            })
            .unwrap_or_default();
        let total: i32 = entries.iter().map(|e| e.1).sum();
        if total <= 0 {
            return Err(());
        }
        let mut k = self.loot_int(cx, total);
        for (data, w) in entries {
            k -= w;
            if k < 0 {
                return Ok(data);
            }
        }
        Err(())
    }

    /// `ConditionalProvider` and `DispatcherProvider`: the value whose condition passes.
    fn ctx_select(&mut self, v: &Value, cx: &mut Ctx) -> Option<Value> {
        match short(obj_type(v)) {
            "conditional" => {
                let pass = v.get("condition").is_some_and(|c| self.loot_test(c, cx));
                if pass { v.get("on_true").cloned() } else { v.get("on_false").cloned() }
            }
            _ => {
                for c in v.get("cases").and_then(Value::as_array).into_iter().flatten() {
                    if c.get("condition").is_some_and(|k| self.loot_test(k, cx)) {
                        return c.get("value").cloned();
                    }
                }
                v.get("default").cloned()
            }
        }
    }

    /// `ContextIntProvider.getIntUnsafe`; `Err` where the game throws `ArithmeticException`.
    fn ctx_int(&mut self, v: &Value, cx: &mut Ctx) -> Result<i32, ()> {
        if let Value::String(id) = v {
            let p = self.p.clone();
            return match p.data.context_int_providers.get(&crate::living::full_id(id)) {
                Some(x) => self.ctx_int(x, cx),
                None => {
                    cx.unknown.push(format!("the number provider {id}, which the game data does not have"));
                    Ok(0)
                }
            };
        }
        if let Some(n) = v.as_i64() {
            return Ok(n as i32);
        }
        if let Some(n) = v.as_f64() {
            return Ok(n as i32);
        }
        let field = |k: &str| v.get(k).cloned().unwrap_or(Value::from(0));
        // `ContextIntProvider.longToIntSafe`.
        let narrow = |x: i64| i32::try_from(x).map_err(|_| ());
        match short(obj_type(v)) {
            "constant" => self.ctx_int(&field("value"), cx),
            "uniform" => {
                let lo = self.ctx_int(&field("min"), cx)?;
                let hi = self.ctx_int(&field("max"), cx)?;
                // `Mth.nextInt`.
                Ok(if lo >= hi { lo } else { self.loot_int(cx, hi.wrapping_sub(lo).wrapping_add(1)).wrapping_add(lo) })
            }
            "binomial" => {
                let n = self.ctx_int(&field("n"), cx)?;
                let p = self.ctx_float(&field("p"), cx)?;
                if !p.is_finite() {
                    return Err(());
                }
                let mut k = 0;
                for _ in 0..n {
                    if self.loot_float(cx) < p {
                        k += 1;
                    }
                }
                Ok(k)
            }
            "abs" => self.ctx_int(&field("input"), cx)?.checked_abs().ok_or(()),
            "negate" => self.ctx_int(&field("input"), cx)?.checked_neg().ok_or(()),
            "from_float" => {
                // `floatToIntSafe`: a finite value, cast to a long, then narrowed.
                let f = self.ctx_float(&field("input"), cx)?;
                if !f.is_finite() {
                    return Err(());
                }
                narrow(f as i64)
            }
            "add" | "mul" | "avg" | "max" | "min" => {
                let ty = short(obj_type(v)).to_string();
                let mut vals = Vec::new();
                for x in Self::provider_list(v.get("inputs")) {
                    vals.push(self.ctx_int(&x, cx)? as i64);
                }
                match ty.as_str() {
                    "add" => narrow(vals.iter().fold(0i64, |a, b| a.wrapping_add(*b))),
                    "mul" => narrow(vals.iter().fold(1i64, |a, b| a.wrapping_mul(*b))),
                    "avg" if vals.is_empty() => Err(()),
                    "avg" => narrow(vals.iter().fold(0i64, |a, b| a.wrapping_add(*b)) / vals.len() as i64),
                    "max" => Ok(vals.iter().fold(i32::MIN, |a, b| a.max(*b as i32))),
                    _ => Ok(vals.iter().fold(i32::MAX, |a, b| a.min(*b as i32))),
                }
            }
            "sub" | "floor_mod" | "floor_div" | "mod" | "div" => {
                let ty = short(obj_type(v)).to_string();
                let a = self.ctx_int(&field("left"), cx)?;
                let b = self.ctx_int(&field("right"), cx)?;
                match ty.as_str() {
                    "sub" => a.checked_sub(b).ok_or(()),
                    _ if b == 0 => Err(()),
                    // `Math.floorMod`.
                    "floor_mod" => {
                        let r = a.wrapping_rem_euclid(b);
                        Ok(if b < 0 && r != 0 { r + b } else { r })
                    }
                    // `Math.floorDivExact`.
                    "floor_div" => {
                        if a == i32::MIN && b == -1 {
                            return Err(());
                        }
                        let q = a / b;
                        Ok(if (a % b != 0) && ((a < 0) != (b < 0)) { q - 1 } else { q })
                    }
                    // Java's `%`, which overflows quietly, and `Math.divideExact`.
                    "mod" => Ok(a.wrapping_rem(b)),
                    _ => a.checked_div(b).ok_or(()),
                }
            }
            "pow" => {
                let base = self.ctx_int(&field("base"), cx)?;
                let exp = self.ctx_int(&field("exponent"), cx)?;
                // `Math.powExact`.
                if (base == 0 && exp == 0) || exp < 0 {
                    return Err(());
                }
                base.checked_pow(exp as u32).ok_or(())
            }
            "weighted_list" => {
                let x = self.ctx_weighted(v, cx)?;
                self.ctx_int(&x, cx)
            }
            "conditional" | "number_dispatcher" => match self.ctx_select(v, cx) {
                Some(x) => self.ctx_int(&x, cx),
                None => Ok(0),
            },
            "score" => match self.provided_score(v, cx) {
                Some(n) => Ok(n),
                None => self.ctx_int(&field("fallback"), cx),
            },
            "storage" => match self.stored_number(v).map(|n| n.0) {
                Some(n) => Ok(n),
                None => self.ctx_int(&field("fallback"), cx),
            },
            // `EnvironmentAttributeValue`: only integer attributes, none of which the simulator
            // copies.
            "environment_attribute" => {
                cx.unknown.push(format!("the environment attribute {}", text(&field("attribute"))));
                Ok(0)
            }
            other => {
                cx.unknown.push(format!("the number provider {other}"));
                Ok(0)
            }
        }
    }

    /// `ScoreboardValue.getScoreInfo`: the score of the holder `target` names, if it has one.
    fn provided_score(&self, v: &Value, cx: &mut Ctx) -> Option<i32> {
        let target = v.get("target")?;
        let who = match target.get("name").and_then(Value::as_str) {
            // `FixedScoreboardNameProvider`.
            Some(name) => name.to_string(),
            // `ContextScoreboardNameProvider`, also written as the bare entity target.
            None => {
                let entity = target.as_str().or_else(|| target.get("target").and_then(Value::as_str))?;
                self.scoreboard_name(self.loot_entity(entity, cx)?)
            }
        };
        self.scoreboard.score(&who, v.get("score").and_then(Value::as_str)?)
    }

    /// `StoredNumberAccess.getNumericTag` as `intValue` and `floatValue`: the one number the path
    /// finds in the command storage.
    fn stored_number(&self, v: &Value) -> Option<(i32, f32)> {
        let id = v.get("storage").and_then(Value::as_str)?;
        let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        let path = rdk_core::nbt_path::NbtPath::parse(v.get("path").and_then(Value::as_str)?).ok()?;
        let found = path.get(self.command_storage(&id)?).ok()?;
        let [n] = found.as_slice() else { return None };
        Some(match *n {
            Nbt::Byte(n) => (n as i32, n as f32),
            Nbt::Short(n) => (n as i32, n as f32),
            Nbt::Int(n) => (n, n as f32),
            Nbt::Long(n) => (n as i32, n as f32),
            // `FloatTag.box().intValue()` is Java's cast, which saturates as Rust's does.
            Nbt::Float(n) => (n as i32, n),
            Nbt::Double(n) => (n as i32, n as f32),
            _ => return None,
        })
    }

    /// `ContextFloatProvider.getFloatUnsafe`; `Err` where the game throws.
    fn ctx_float(&mut self, v: &Value, cx: &mut Ctx) -> Result<f32, ()> {
        if let Value::String(id) = v {
            let p = self.p.clone();
            return match p.data.context_float_providers.get(&crate::living::full_id(id)) {
                Some(x) => self.ctx_float(x, cx),
                None => {
                    cx.unknown.push(format!("the number provider {id}, which the game data does not have"));
                    Ok(0.0)
                }
            };
        }
        if let Some(n) = v.as_f64() {
            return Ok(n as f32);
        }
        let field = |k: &str| v.get(k).cloned().unwrap_or(Value::from(0));
        match short(obj_type(v)) {
            "constant" => self.ctx_float(&field("value"), cx),
            "uniform" => {
                let lo = self.ctx_float(&field("min"), cx)?;
                let hi = self.ctx_float(&field("max"), cx)?;
                // `Mth.nextFloat`.
                Ok(if lo >= hi { lo } else { self.loot_float(cx) * (hi - lo) + lo })
            }
            "abs" => Ok(self.ctx_float(&field("input"), cx)?.abs()),
            "negate" => Ok(-self.ctx_float(&field("input"), cx)?),
            // `Mth.ceil`: an int, widened.
            "ceil" => {
                let f = self.ctx_float(&field("input"), cx)?;
                let i = f as i32;
                Ok((if (i as f32) < f { i + 1 } else { i }) as f32)
            }
            "floor" => Ok((self.ctx_float(&field("input"), cx)? as f64).floor() as f32),
            // `Math.round(float)`.
            "round" => {
                let f = self.ctx_float(&field("input"), cx)?;
                Ok(if f.is_nan() { 0.0 } else { ((f as f64 + 0.5).floor() as i32) as f32 })
            }
            "truncate" => {
                let f = self.ctx_float(&field("input"), cx)? as f64;
                Ok(if f > 0.0 { f.floor() } else { f.ceil() } as f32)
            }
            "sin" => Ok(crate::placing::sin(self.ctx_float(&field("input"), cx)? as f64)),
            "cos" => Ok(crate::placing::cos(self.ctx_float(&field("input"), cx)? as f64)),
            "sqrt" => Ok((self.ctx_float(&field("input"), cx)? as f64).sqrt() as f32),
            "from_int" => Ok(self.ctx_int(&field("input"), cx)? as f32),
            "add" | "mul" | "avg" | "max" | "min" | "length" => {
                let ty = short(obj_type(v)).to_string();
                let mut vals = Vec::new();
                for x in Self::provider_list(v.get("inputs")) {
                    vals.push(self.ctx_float(&x, cx)?);
                }
                Ok(match ty.as_str() {
                    "add" => vals.iter().fold(0.0f32, |a, b| a + b),
                    "mul" => vals.iter().fold(1.0f32, |a, b| a * b),
                    "avg" => vals.iter().fold(0.0f32, |a, b| a + b) / vals.len() as f32,
                    // `Math.max` and `Math.min`, which keep a NaN.
                    "max" => vals.iter().fold(-f32::MAX, |a, b| if a.is_nan() || b.is_nan() { f32::NAN } else { a.max(*b) }),
                    "min" => vals.iter().fold(f32::MAX, |a, b| if a.is_nan() || b.is_nan() { f32::NAN } else { a.min(*b) }),
                    _ => (vals.iter().fold(0.0f32, |a, b| a + b * b) as f64).sqrt() as f32,
                })
            }
            // `Modulus` reads the right side first, and the left only when it is not 0.
            "mod" => {
                let b = self.ctx_float(&field("right"), cx)?;
                if b == 0.0 {
                    return Ok(f32::NAN);
                }
                Ok(self.ctx_float(&field("left"), cx)? % b)
            }
            "sub" | "div" => {
                let ty = short(obj_type(v)).to_string();
                let a = self.ctx_float(&field("left"), cx)?;
                let b = self.ctx_float(&field("right"), cx)?;
                Ok(if ty == "sub" { a - b } else { a / b })
            }
            "pow" => {
                let base = self.ctx_float(&field("base"), cx)?;
                let exp = self.ctx_float(&field("exponent"), cx)?;
                Ok(if base == 0.0 && exp == 0.0 { f32::NAN } else { (base as f64).powf(exp as f64) as f32 })
            }
            // `EnvironmentAttributeValue`: the attribute where `ORIGIN` is.
            "environment_attribute" => {
                let id = v.get("attribute").and_then(Value::as_str).unwrap_or("");
                match self.env_float(id, cx.params.origin) {
                    Some(f) => Ok(f),
                    None => {
                        cx.unknown.push(format!("the environment attribute {id}"));
                        Ok(0.0)
                    }
                }
            }
            // `EnchantmentLevelProvider`: `ENCHANTMENT_LEVEL`, 0 in a table's context.
            "enchantment_level" => Ok(v.get("amount").map_or(0.0, |a| crate::enchant::level_value(a, cx.params.level))),
            "weighted_list" => {
                let x = self.ctx_weighted(v, cx)?;
                self.ctx_float(&x, cx)
            }
            "conditional" | "number_dispatcher" => match self.ctx_select(v, cx) {
                Some(x) => self.ctx_float(&x, cx),
                None => Ok(0.0),
            },
            "storage" => match self.stored_number(v).map(|n| n.1) {
                Some(n) => Ok(n),
                None => self.ctx_float(&field("fallback"), cx),
            },
            other => {
                cx.unknown.push(format!("the number provider {other}"));
                Ok(0.0)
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
                self.loot_block_matches(c, s) && self.block_entity_matches(c, params.be.as_ref(), s, params.origin, &mut cx.unknown)
            }
            // `MatchTool.test`: never without a tool.
            "match_tool" if params.tool.is_none() && !params.empty_tool => false,
            "match_tool" => match c.get("predicate") {
                None => true,
                Some(p) => self.item_matches(p, params.tool.as_ref(), cx),
            },
            "location_check" => {
                let off = |k: &str| c.get(k).and_then(Value::as_i64).unwrap_or(0) as f64;
                let o = params.origin_exact();
                match c.get("predicate") {
                    Some(p) => self.location_predicate(p, [o[0] + off("offsetX"), o[1] + off("offsetY"), o[2] + off("offsetZ")]),
                    None => true,
                }
            }
            // `EntityPredicate.matches` fails with no entity; no predicate passes even then.
            "entity_properties" => {
                let target = c.get("entity").and_then(Value::as_str).unwrap_or("this");
                let Some(p) = c.get("predicate") else { return true };
                match self.loot_entity(target, cx) {
                    Some(j) => self.entity_predicate(p, j, params.origin_exact()),
                    None if target == "this" && params.entity => {
                        if p.as_object().is_some_and(|m| m.is_empty()) {
                            return true;
                        }
                        cx.unknown.push("a condition on the breaking entity".to_string());
                        false
                    }
                    None => false,
                }
            }
            "environment_attribute_check" => {
                let id = c.get("attribute").and_then(Value::as_str).unwrap_or("");
                match self.env_equals(id, c.get("value").unwrap_or(&Value::Null), params.origin) {
                    Some(ok) => ok,
                    None => {
                        cx.unknown.push(format!("the environment attribute {id}"));
                        false
                    }
                }
            }
            "damage_source_properties" => {
                let Some(src) = params.source.clone() else { return false };
                c.get("predicate").is_none_or(|p| self.damage_source_predicate(p, &src, params.origin_exact()))
            }
            // `EntityHasScoreCondition`: a score in every objective named, each in its range.
            "entity_scores" => {
                let target = c.get("entity").and_then(Value::as_str).unwrap_or("this");
                let Some(i) = self.loot_entity(target, cx) else { return false };
                let who = self.scoreboard_name(i);
                let mut scores = c.get("scores").and_then(Value::as_object).into_iter().flatten();
                scores.all(|(objective, range)| {
                    let have = self.scoreboard.score(&who, objective);
                    have.is_some_and(|n| self.loot_int_range(Some(range), n, cx))
                })
            }
            // `TimeCheck`: the clock's total ticks, modulo the period.
            "time_check" => {
                if let Some(clock) = c.get("clock").and_then(Value::as_str).filter(|k| short(k) != "overworld") {
                    cx.unknown.push(format!("the time of the clock {clock}"));
                    return false;
                }
                let mut t = self.clock() as i64;
                if let Some(period) = c.get("period").and_then(Value::as_i64).filter(|p| *p != 0) {
                    t %= period;
                }
                self.loot_int_range(c.get("value"), t as i32, cx)
            }
            // `EnchantmentActiveCheck`: only an enchantment's context has `ENCHANTMENT_ACTIVE`.
            "enchantment_active_check" => {
                params.active.is_some_and(|a| Some(a) == c.get("active").and_then(Value::as_bool))
            }
            "int_value_check" => {
                let v = c.get("value").map_or(0, |v| self.loot_number(v, cx));
                self.loot_int_range(c.get("test"), v, cx)
            }
            "float_value_check" => {
                let v = c.get("value").map_or(0.0, |v| self.loot_float_number(v, cx));
                self.loot_float_range(c.get("test"), v, cx)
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
            // `LootItemKilledByPlayerCondition`.
            "killed_by_player" => cx.params.killer_player.is_some(),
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
                let level = cx.params.attacker.filter(|&a| self.is_living(a)).map_or(0, |a| self.ench_level_on(a, ench));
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
    pub(crate) fn loot_block_matches(&self, c: &Value, s: StateId) -> bool {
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
        self.item_check(p, tool, &mut cx.unknown)
    }

    /// `ItemPredicate.test`: the items, the count, the exact components and the component
    /// predicates. What it cannot judge goes into `unknown`, and fails.
    pub(crate) fn item_check(&self, p: &Value, st: Option<&Stack>, unknown: &mut Vec<String>) -> bool {
        let st = st.filter(|t| t.count > 0 && t.item != "minecraft:air");
        let item = st.map_or("minecraft:air", |t| t.item.as_str());
        let count = st.map_or(0, |t| t.count as i64);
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
        if p.get("components").is_none() && p.get("predicates").is_none() {
            return true;
        }
        let have = st.map_or(Vec::new(), |t| self.stack_components(t));
        self.components_match(p, &have, crate::component_check::Holder::Item, unknown)
    }

    /// `EnchantmentsPredicate`: each listed check must find a match among `applied`.
    pub(crate) fn enchantments_check(&self, v: &Value, applied: &[(String, i32)]) -> bool {
        for e in v.as_array().into_iter().flatten() {
            let ids: Vec<String> = match e.get("enchantments") {
                Some(x @ Value::String(_)) => self.holder_list(Some(x), "minecraft:enchantment"),
                Some(Value::Array(l)) => l.iter().map(text).collect(),
                _ => Vec::new(),
            };
            let in_range = |level: i32| e.get("levels").is_none_or(|w| crate::enchant::in_range(w, level as f64));
            let level_of = |id: &str| applied.iter().find(|(k, _)| short(k) == short(id)).map_or(0, |(_, l)| *l);
            // `EnchantmentPredicate.containedIn`: a listed one in range; else any in range;
            // else any at all.
            let found = if e.get("enchantments").is_some() {
                ids.iter().any(|id| {
                    let l = level_of(id);
                    l > 0 && in_range(l)
                })
            } else if e.get("levels").is_some() {
                applied.iter().any(|(_, l)| in_range(*l))
            } else {
                !applied.is_empty()
            };
            if !found {
                return false;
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
        // Every block's drops have a `TOOL`.
        params.empty_tool = true;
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
                    sherds.extend(match sides.get(side) {
                        Some(Nbt::String(id)) => Some(self.loot_stack(id, 1)),
                        Some(of) => self.stack_from_nbt(of),
                        None => None,
                    });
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
        if st.count == 0 || self.game_rule("block_drops") == Some("false") {
            return;
        }
        let at = [pos.x as f64 + 0.5 + x, pos.y as f64 + 0.5 + y - 0.125, pos.z as f64 + 0.5 + z];
        self.spawn_item(at, st, 10);
        self.chance(pos, "a dropped item appears at a place drawn by chance");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn new_sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        sim.seed(1);
        sim
    }

    fn int(sim: &mut Sim, v: Value) -> i32 {
        let params = LootParams::origin(Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let n = sim.context_int(&v, &mut cx);
        assert!(cx.unknown.is_empty(), "{:?}", cx.unknown);
        n
    }

    fn float(sim: &mut Sim, v: Value) -> f32 {
        let params = LootParams::origin(Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let f = sim.context_float(&v, &mut cx);
        assert!(cx.unknown.is_empty(), "{:?}", cx.unknown);
        f
    }

    /// The `ContextIntProvider`s that draw nothing, with Java's arithmetic: `floorDiv` and
    /// `floorMod` round down, `/` and `%` toward zero, and what throws (`powExact`'s overflow and
    /// `0^0`, `absExact(MIN_VALUE)`, a narrowed sum or product out of range, a float that is
    /// not finite) gives 0 through `getInt`.
    #[test]
    fn int_providers_do_javas_arithmetic() {
        let mut sim = new_sim();
        let cases = [
            (json!({"type": "minecraft:add", "inputs": [1, 2, 3]}), 6),
            (json!({"type": "minecraft:sub", "left": 2, "right": 5}), -3),
            (json!({"type": "minecraft:floor_div", "left": -7, "right": 2}), -4),
            (json!({"type": "minecraft:div", "left": -7, "right": 2}), -3),
            (json!({"type": "minecraft:div", "left": i32::MIN, "right": -1}), 0),
            (json!({"type": "minecraft:floor_mod", "left": -7, "right": 2}), 1),
            (json!({"type": "minecraft:mod", "left": -7, "right": 2}), -1),
            (json!({"type": "minecraft:floor_div", "left": 1, "right": 0}), 0),
            (json!({"type": "minecraft:pow", "base": 2, "exponent": 10}), 1024),
            (json!({"type": "minecraft:pow", "base": 0, "exponent": 0}), 0),
            (json!({"type": "minecraft:pow", "base": 2, "exponent": 31}), 0),
            (json!({"type": "minecraft:abs", "input": i32::MIN}), 0),
            (json!({"type": "minecraft:negate", "input": 5}), -5),
            (json!({"type": "minecraft:avg", "inputs": [1, 2]}), 1),
            (json!({"type": "minecraft:max", "inputs": []}), i32::MIN),
            (json!({"type": "minecraft:min", "inputs": []}), i32::MAX),
            (json!({"type": "minecraft:mul", "inputs": [65536, 65536]}), 0),
            (json!({"type": "minecraft:add", "inputs": [i32::MAX, 1]}), 0),
            (json!({"type": "minecraft:from_float", "input": 2.9}), 2),
            (json!({"type": "minecraft:from_float", "input": {"type": "minecraft:div", "left": 0, "right": 0}}), 0),
            (json!({"type": "minecraft:constant", "value": 7}), 7),
            (json!({"type": "minecraft:conditional", "condition": {"type": "minecraft:all_of", "terms": []}, "on_true": 7}), 7),
            (json!({"type": "minecraft:conditional", "condition": {"type": "minecraft:any_of", "terms": []}, "on_true": 7}), 0),
            (
                json!({"type": "minecraft:number_dispatcher", "cases": [
                    {"condition": {"type": "minecraft:any_of", "terms": []}, "value": 1},
                    {"condition": {"type": "minecraft:all_of", "terms": []}, "value": 2}
                ], "default": 3}),
                2,
            ),
        ];
        for (v, want) in cases {
            assert_eq!(int(&mut sim, v.clone()), want, "{v}");
        }
    }

    /// The `ContextFloatProvider`s that draw nothing: `Mth.ceil`, `Math.round` (halves up),
    /// truncation toward zero, `Mth.sin`'s table, and `getFloat`'s 0 for what is not finite.
    #[test]
    fn float_providers_do_javas_arithmetic() {
        let mut sim = new_sim();
        let cases = [
            (json!({"type": "minecraft:ceil", "input": 1.2}), 2.0),
            (json!({"type": "minecraft:floor", "input": -1.5}), -2.0),
            (json!({"type": "minecraft:round", "input": 2.5}), 3.0),
            (json!({"type": "minecraft:round", "input": -2.5}), -2.0),
            // The float below a half, to which adding a half in floats gives 1.
            (json!({"type": "minecraft:round", "input": 0.49999997}), 0.0),
            (json!({"type": "minecraft:truncate", "input": -1.7}), -1.0),
            (json!({"type": "minecraft:mod", "left": 5, "right": 0}), 0.0),
            (json!({"type": "minecraft:div", "left": 1, "right": 0}), 0.0),
            (json!({"type": "minecraft:length", "inputs": [3, 4]}), 5.0),
            (json!({"type": "minecraft:max", "inputs": []}), -f32::MAX),
            (json!({"type": "minecraft:pow", "base": 2, "exponent": 0.5}), std::f32::consts::SQRT_2),
            (json!({"type": "minecraft:from_int", "input": {"type": "minecraft:sub", "left": 1, "right": 4}}), -3.0),
            (json!({"type": "minecraft:sin", "input": std::f64::consts::FRAC_PI_2}), crate::placing::sin(std::f64::consts::FRAC_PI_2)),
        ];
        for (v, want) in cases {
            assert_eq!(float(&mut sim, v.clone()), want, "{v}");
        }
    }

    /// The providers that draw take the level's generator in order: `Mth.nextInt` for
    /// `uniform`, a `nextFloat` per trial of `binomial`, and `nextInt(totalWeight)` for
    /// `weighted_list`.
    #[test]
    fn drawing_providers_draw_in_the_games_order() {
        let mut sim = new_sim();
        let mut r = sim.random.clone();
        let uniform = r.next_int(4) + 3;
        let trials = (0..3).filter(|_| r.next_float() < 0.5).count() as i32;
        let pick = if r.next_int(4) < 1 { 5 } else { 9 };
        assert_eq!(int(&mut sim, json!({"type": "minecraft:uniform", "min": 3, "max": 6})), uniform);
        assert_eq!(int(&mut sim, json!({"type": "minecraft:binomial", "n": 3, "p": 0.5})), trials);
        let weighted = json!({"type": "minecraft:weighted_list", "distribution": [{"data": 5, "weight": 1}, {"data": 9, "weight": 3}]});
        assert_eq!(int(&mut sim, weighted), pick);
        // Equal bounds draw nothing.
        let mut after = sim.random.clone();
        assert_eq!(int(&mut sim, json!({"type": "minecraft:uniform", "min": 4, "max": 4})), 4);
        assert_eq!(sim.random.next_int(1000), after.next_int(1000));
    }

    fn entries(sim: &mut Sim, v: Value) -> (Vec<(String, u32)>, Vec<String>) {
        let params = LootParams::origin(Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let got = sim.loot_entries(Some(&v), &mut cx);
        (got.into_iter().map(|s| (s.item, s.count)).collect(), cx.unknown)
    }

    /// `EntryGroup.compose`: `alternatives` stops at a group, even one whose only entry fails.
    #[test]
    fn a_group_passes_whatever_its_entries_do() {
        let mut sim = new_sim();
        let never = json!({ "type": "minecraft:item", "name": "minecraft:egg", "condition": { "type": "minecraft:any_of", "terms": [] } });
        let stone = json!({ "type": "minecraft:item", "name": "minecraft:stone" });
        let of = |group: Value| {
            json!([{ "type": "minecraft:alternatives", "children": [{ "type": "minecraft:group", "children": group }, stone] }])
        };
        assert_eq!(entries(&mut sim, of(json!([never]))), (Vec::new(), Vec::new()));
        assert_eq!(entries(&mut sim, of(json!([never, never]))), (Vec::new(), Vec::new()));
    }

    /// `SetContainerContents.run` makes each stack inside `expand`, so a group's second entry is
    /// tested after its first one's modifiers have drawn.
    #[test]
    fn contents_are_made_as_they_are_expanded() {
        for seed in 0..16 {
            let mut sim = new_sim();
            sim.seed(seed);
            let mut r = sim.random.clone();
            let mut want = vec![("minecraft:stone".to_string(), r.next_int(16) as u32 + 1)];
            if r.next_float() < 0.5 {
                want.push(("minecraft:egg".to_string(), 1));
            }
            let count = json!({ "type": "minecraft:set_count", "count": { "type": "minecraft:uniform", "min": 1, "max": 16 } });
            let got = entries(&mut sim, json!([{ "type": "minecraft:group", "children": [
                { "type": "minecraft:item", "name": "minecraft:stone", "modifier": count },
                { "type": "minecraft:item", "name": "minecraft:egg", "condition": { "type": "minecraft:random_chance", "chance": 0.5 } }
            ] }]));
            assert_eq!(got, (want, Vec::new()), "seed {seed}");
        }
    }

    /// A tag entry goes through the tag in its own order; data without the order says so.
    #[test]
    fn a_tag_entry_keeps_the_tags_order() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut data = rdk_core::data::GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        // `mangrove_propagule` comes before `azalea` among the items, and after it in the tag.
        let order = ["minecraft:azalea", "minecraft:mangrove_propagule"].map(str::to_string).to_vec();
        data.registry_tags.entry("minecraft:item".into()).or_default().insert("minecraft:saplings".into(), order.clone());
        data.registry_tags.get_mut("minecraft:item").unwrap().remove("minecraft:mushrooms");
        let data = std::sync::Arc::new(data);
        let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        let tag = |t: &str| json!([{ "type": "minecraft:tag", "items": t, "expand": true }]);
        let (got, unknown) = entries(&mut sim, tag("#minecraft:saplings"));
        assert_eq!((got.into_iter().map(|g| g.0).collect::<Vec<_>>(), unknown), (order, Vec::new()));
        let (got, unknown) = entries(&mut sim, tag("#minecraft:mushrooms"));
        assert!(got.len() > 1 && unknown.iter().all(|u| u.contains("#minecraft:mushrooms")) && !unknown.is_empty(), "{got:?} {unknown:?}");
    }

    fn modify(sim: &mut Sim, f: Value, item: &str, n: i32) -> (Stack, Vec<String>) {
        let params = LootParams::origin(Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let mut st = sim.loot_stack(item, n);
        sim.context_apply(&f, &mut st, &mut cx);
        (st, cx.unknown)
    }

    /// `MatchTool.test`: a block's drops have the empty hand for a tool, which `{}` matches; a
    /// context without a tool never passes.
    #[test]
    fn a_block_s_drops_always_have_a_tool() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let mut data = rdk_core::data::GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let any = json!({ "type": "minecraft:match_tool", "predicate": {} });
        let entry = json!({ "type": "minecraft:item", "name": "minecraft:stone" });
        let table = json!({ "pools": [{ "rolls": 1, "condition": any, "entries": [entry] }] });
        data.loot_tables.insert("minecraft:blocks/dirt".into(), table);
        let dirt = data.id_of(&rdk_core::BlockState::parse("dirt").unwrap()).unwrap();
        let data = std::sync::Arc::new(data);
        let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        let at = Pos::new(0, 0, 0);
        assert_eq!(sim.block_drops(dirt, LootParams::block(at, dirt)).len(), 1);
        assert_eq!(sim.loot_table("minecraft:blocks/dirt", &LootParams::origin(at)).len(), 0);
    }

    /// `ItemStackTemplate.create`: `ItemStack.EMPTY` for a stack that is not valid.
    #[test]
    fn a_template_of_a_worn_out_tool_gives_nothing() {
        let sim = new_sim();
        let axe = |damage: i32| json!({ "id": "minecraft:iron_axe", "components": { "minecraft:damage": damage } });
        for (template, count) in [(axe(249), 1), (axe(250), 0), (json!({ "id": "minecraft:egg", "count": 17 }), 0)] {
            assert_eq!(sim.stack_from_template(&template).count, count, "{template}");
        }
    }

    /// `IntLimit.createLimiter`: `Math.clamp(input, min, Math.max(max, min))`.
    #[test]
    fn a_count_limit_whose_bounds_cross_gives_the_lower() {
        let mut sim = new_sim();
        let f = json!({ "type": "minecraft:limit_count", "limit": { "min": 5, "max": 2 } });
        assert_eq!(modify(&mut sim, f, "minecraft:stone", 9).0.count, 5);
    }

    /// `transmuteCopy(ENCHANTED_BOOK)`: enchanted books do not stack.
    #[test]
    fn an_enchanted_book_made_from_a_book_stacks_to_one() {
        let mut sim = new_sim();
        let f = json!({ "type": "minecraft:set_enchantments", "enchantments": { "minecraft:sharpness": 1 } });
        let (st, _) = modify(&mut sim, f, "minecraft:book", 2);
        assert_eq!((st.item.as_str(), st.count, st.max), ("minecraft:enchanted_book", 2, 1));
    }

    #[test]
    fn options_the_data_lacks_are_noted() {
        let mut sim = new_sim();
        for kind in ["enchant_randomly", "enchant_with_levels", "set_random_potion", "set_instrument"] {
            let f = json!({ "type": format!("minecraft:{kind}"), "options": "#rdk:nowhere", "levels": 5 });
            let (_, unknown) = modify(&mut sim, f, "minecraft:book", 1);
            assert!(unknown.iter().any(|u| u.contains("#rdk:nowhere")), "{kind}: {unknown:?}");
        }
        let params = LootParams::origin(Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let c = json!({ "type": "minecraft:time_check", "clock": "minecraft:the_end", "value": 0 });
        assert!(!sim.context_test(&c, &mut cx) && cx.unknown.len() == 1);
    }

    /// `DyedItemColor.applyDyes`: one red dye on undyed leather is red's diffuse color.
    #[test]
    fn one_dye_is_its_own_color() {
        assert_eq!(apply_dyes(None, &[DYE_DIFFUSE[14]]), DYE_DIFFUSE[14] & 0xFFFFFF);
        // White and black: (254+29)/2 and the like, scaled to the average brightness.
        let mixed = apply_dyes(None, &[DYE_DIFFUSE[0], DYE_DIFFUSE[15]]);
        let (r, g, b) = ((mixed >> 16) & 255, (mixed >> 8) & 255, mixed & 255);
        assert!(r > 100 && r < 160 && g > 100 && b > 100, "{mixed:x}");
    }
}

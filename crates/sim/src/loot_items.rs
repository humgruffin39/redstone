//! What the rest of the loot functions do to an item (`net.minecraft.world.level.storage.loot
//! .functions`): its name, damage, contents and other components. The ones that count, enchant
//! or fill potions are in [`loot`](crate::loot).

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::Slot;
use crate::loot::{Ctx, component, nbt_int, obj_type, remove_component, set_component, short, text};
use crate::world::{Data, Stack};
use rdk_core::brewing::json_to_nbt;
use rdk_core::nbt::{Nbt, from_snbt};
use rdk_core::nbt_path::{NbtPath, merge};
use serde_json::Value;
use std::collections::HashMap;

type Map = HashMap<String, Nbt>;

/// `ListOperation.apply`: `mode` of `op` joins `new` into `old`, leaving `old` as it is where the
/// game logs an error.
fn list_operation(op: &Value, old: Vec<Nbt>, new: Vec<Nbt>, max: usize) -> Vec<Nbt> {
    let offset = op.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    match op.get("mode").and_then(Value::as_str).unwrap_or("append") {
        "replace_all" => new,
        "replace_section" => {
            if offset > old.len() {
                return old;
            }
            let resume = offset + op.get("size").and_then(Value::as_u64).map_or(new.len(), |n| n as usize);
            let mut out = old[..offset].to_vec();
            out.extend(new);
            out.extend(old.iter().skip(resume).cloned());
            if out.len() > max { old } else { out }
        }
        "insert" => {
            if offset > old.len() || old.len() + new.len() > max {
                return old;
            }
            let mut out = old;
            out.splice(offset..offset, new);
            out
        }
        _ => {
            if old.len() + new.len() > max {
                return old;
            }
            [old, new].concat()
        }
    }
}

/// The compound component `key`, empty when the stack has none.
fn compound(st: &Stack, key: &str) -> Map {
    match component(st, key) {
        Some(Nbt::Compound(m)) => m,
        _ => Map::new(),
    }
}

fn list_in(m: &Map, key: &str) -> Vec<Nbt> {
    match m.get(key) {
        Some(Nbt::List(l)) => l.clone(),
        _ => Vec::new(),
    }
}

/// Puts a list a codec leaves out when it is empty.
fn put_list(m: &mut Map, key: &str, l: Vec<Nbt>) {
    if l.is_empty() {
        m.remove(key);
    } else {
        m.insert(key.to_string(), Nbt::List(l));
    }
}

/// Puts a flag a codec leaves out when it is off.
fn put_flag(m: &mut Map, key: &str, on: bool) {
    if on {
        m.insert(key.to_string(), Nbt::Byte(1));
    } else {
        m.remove(key);
    }
}

/// The JSON list `v`, as NBT.
fn json_list(v: Option<&Value>) -> Vec<Nbt> {
    v.and_then(Value::as_array).into_iter().flatten().map(json_to_nbt).collect()
}

/// `WrittenBookContent.EMPTY` for a stack with no book.
fn written_book(st: &Stack) -> Map {
    match component(st, "minecraft:written_book_content") {
        Some(Nbt::Compound(m)) => m,
        _ => {
            let title = Nbt::Compound([("raw".to_string(), Nbt::String(String::new()))].into());
            [
                ("title".to_string(), title),
                ("author".to_string(), Nbt::String(String::new())),
                ("resolved".to_string(), Nbt::Byte(1)),
            ]
            .into()
        }
    }
}

/// `SlotRanges.nameToIds`.
pub(crate) fn slot_range(name: &str) -> Option<Vec<i32>> {
    let one = |i: i32| Some(vec![i]);
    match name {
        "contents" => return one(0),
        "weapon" | "weapon.mainhand" => return one(98),
        "weapon.offhand" => return one(99),
        "weapon.*" => return Some(vec![98, 99]),
        "armor.head" => return one(103),
        "armor.chest" => return one(102),
        "armor.legs" => return one(101),
        "armor.feet" => return one(100),
        "armor.body" => return one(105),
        "armor.*" => return Some(vec![103, 102, 101, 100, 105]),
        "saddle" => return one(106),
        "horse.chest" | "player.cursor" => return one(499),
        _ => {}
    }
    let (head, n) = name.rsplit_once('.')?;
    let (first, size) = match head {
        "container" => (0, 54),
        "hotbar" => (0, 9),
        "inventory" => (9, 27),
        "enderchest" => (200, 27),
        "mob.inventory" => (300, 8),
        "horse" => (500, 15),
        "player.crafting" => (500, 4),
        _ => return None,
    };
    if n == "*" {
        return Some((first..first + size).collect());
    }
    n.parse::<i32>().ok().filter(|i| (0..size).contains(i)).map(|i| vec![first + i])
}

/// The equipment slot `LivingEntity.getSlot` gives for a slot number.
pub(crate) fn equipment_slot(i: i32) -> Option<Slot> {
    Some(match i {
        98 => Slot::MainHand,
        99 => Slot::OffHand,
        100 => Slot::Feet,
        101 => Slot::Legs,
        102 => Slot::Chest,
        103 => Slot::Head,
        105 => Slot::Body,
        106 => Slot::Saddle,
        _ => return None,
    })
}

/// A fraction in lowest terms, as `org.apache.commons.lang3.math.Fraction`; `None` where it would
/// overflow an int.
fn fraction(n: i128, d: i128) -> Option<(i128, i128)> {
    let (mut a, mut b) = (n.abs().max(1), d);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (n, d) = if n == 0 { (0, 1) } else { (n / a, d / a) };
    (n <= i32::MAX as i128 && d <= i32::MAX as i128).then_some((n, d))
}

fn add(a: (i128, i128), b: (i128, i128)) -> Option<(i128, i128)> {
    fraction(a.0 * b.1 + b.0 * a.1, a.1 * b.1)
}

impl Sim {
    /// `Entity.getSlot(slot).get()`: `Ok(None)` for a slot the entity does not have, an air stack
    /// for an empty one, and an error for one the simulator does not answer for.
    pub(crate) fn entity_slot(&self, j: usize, slot: i32) -> Result<Option<Stack>, ()> {
        let empty = || Stack { item: "minecraft:air".into(), count: 0, max: 64, components: None };
        if let EntityKind::Item { stack, .. } = &self.entities[j].kind {
            // `ItemEntity.getSlot`: slot 0 is the item.
            return Ok((slot == 0).then(|| stack.clone()));
        }
        if !self.is_living(j) {
            return Err(());
        }
        let l = self.living(j);
        if let Some(s) = equipment_slot(slot) {
            return Ok(Some(l.item(s).cloned().unwrap_or_else(empty)));
        }
        match l.player.as_ref() {
            Some(p) if (0..36).contains(&slot) => Ok(Some(p.inventory.items.get(slot as usize).cloned().flatten().unwrap_or_else(empty))),
            Some(p) if (200..227).contains(&slot) => Ok(Some(p.ender_chest[(slot - 200) as usize].clone().unwrap_or_else(empty))),
            _ => Err(()),
        }
    }

    /// `BundleContents.getWeight` of one item, as a fraction of a bundle.
    fn bundle_item_weight(&self, st: &Stack) -> Option<(i128, i128)> {
        if component(st, "minecraft:bundle_contents").is_some() || st.item.ends_with("bundle") {
            let mut total = (0, 1);
            for it in self.contents_of(st, "minecraft:bundle_contents").into_iter().flatten() {
                let w = self.bundle_item_weight(&it)?;
                total = add(total, fraction(w.0 * it.count as i128, w.1)?)?;
            }
            // `BUNDLE_IN_BUNDLE_WEIGHT`.
            return add(total, (1, 16));
        }
        match component(st, "minecraft:bees") {
            Some(Nbt::List(l)) if !l.is_empty() => Some((1, 1)),
            _ => Some((1, st.max.max(1) as i128)),
        }
    }

    /// `BundleContents.weight` of what a bundle holds, or none if it is too much to count.
    pub(crate) fn bundle_weight(&self, items: &[Stack]) -> Option<(i128, i128)> {
        items.iter().try_fold((0, 1), |total, st| {
            let w = self.bundle_item_weight(st)?;
            add(total, fraction(w.0 * st.count as i128, w.1)?)
        })
    }

    /// `BundleContents.Mutable.getMaxAmountToAdd`: how many of `st` have room beside `items`.
    pub(crate) fn bundle_room(&self, items: &[Stack], st: &Stack) -> u32 {
        let (Some(weight), Some(w)) = (self.bundle_weight(items), self.bundle_item_weight(st)) else { return 0 };
        ((weight.1 - weight.0) * w.1 / (weight.1 * w.0)).clamp(0, u32::MAX as i128) as u32
    }

    /// `BundleContents.canItemBeInBundle`.
    pub(crate) fn fits_in_bundle(&self, st: &Stack) -> bool {
        let fits = self.p.data.item(&st.item).is_none_or(|i| i.fits_in_containers);
        st.count > 0 && st.item != "minecraft:air" && fits
    }

    /// `BundleContents.Mutable.tryInsert`: takes what fits by weight off `st`, merged with the
    /// same items and put first. Returns how many went in.
    pub(crate) fn bundle_insert(&self, items: &mut Vec<Stack>, st: &mut Stack) -> u32 {
        let n = if self.fits_in_bundle(st) { st.count.min(self.bundle_room(items, st)) } else { 0 };
        if n > 0 {
            let same = items.iter().position(|i| st.max > 1 && i.same_kind(st));
            let had = same.map_or(0, |i| items.remove(i).count);
            items.insert(0, Stack { count: had + n, ..st.clone() });
            st.count -= n;
        }
        n
    }

    /// `tryInsert` of each stack into an empty bundle.
    fn bundle_of(&self, stacks: Vec<Stack>) -> Vec<Stack> {
        let mut items: Vec<Stack> = Vec::new();
        for mut st in stacks {
            self.bundle_insert(&mut items, &mut st);
        }
        items
    }

    /// `ContainerComponent.itemCopies` of the component `key`: a `container`'s slots, empty ones
    /// among them, or the items of a bundle or a crossbow.
    pub(crate) fn contents_of(&self, st: &Stack, key: &str) -> Vec<Option<Stack>> {
        let Some(Nbt::List(l)) = component(st, key) else { return Vec::new() };
        if short(key) != "container" {
            return l.iter().map(|i| self.stack_from_nbt(i)).collect();
        }
        let mut out: Vec<Option<Stack>> = Vec::new();
        for e in &l {
            let Nbt::Compound(m) = e else { continue };
            let (Some(slot), Some(item)) = (m.get("slot").and_then(nbt_int), m.get("item")) else { continue };
            let slot = slot.max(0) as usize;
            if out.len() <= slot {
                out.resize(slot + 1, None);
            }
            out[slot] = self.stack_from_nbt(item);
        }
        out
    }

    /// `ContainerComponentManipulator.setContents`.
    fn set_contents_of(&self, st: &mut Stack, key: &str, items: Vec<Stack>) {
        let live = |s: &Stack| s.count > 0 && s.item != "minecraft:air";
        let list: Vec<Nbt> = match short(key) {
            "container" => items
                .iter()
                .enumerate()
                .filter(|(_, s)| live(s))
                .map(|(i, s)| {
                    let slot = ("slot".to_string(), Nbt::Int(i as i32));
                    Nbt::Compound([slot, ("item".to_string(), crate::held::stack_to_nbt(s))].into())
                })
                .collect(),
            "bundle_contents" => self.bundle_of(items).iter().map(crate::held::stack_to_nbt).collect(),
            _ => items.iter().filter(|s| live(s)).map(crate::held::stack_to_nbt).collect(),
        };
        // A stack whose item carries the empty component stays plain with it.
        let own = crate::component_check::empty_default(&st.item, key).is_some();
        if list.is_empty() && own {
            remove_component(st, key);
        } else {
            set_component(st, key, Nbt::List(list));
        }
    }

    /// The entity a loot context's `EntityTarget` names, when the simulator has it.
    pub(crate) fn loot_entity(&self, target: &str, cx: &mut Ctx) -> Option<usize> {
        match target {
            "this" => cx.params.this,
            "attacker" => cx.params.attacker,
            "direct_attacker" => cx.params.direct,
            "attacking_player" => cx.params.killer_player,
            other => {
                cx.unknown.push(format!("the entity `{other}`"));
                None
            }
        }
    }

    /// The components entity `j` answers for (`Entity.get`), those the simulator keeps.
    pub(crate) fn entity_components(&self, j: usize) -> Vec<(String, Nbt)> {
        let mut out = Vec::new();
        let data = if self.is_mob(j) { self.mob_kind(j).loot_entity_data(self, j) } else { None };
        if let Some(Value::Object(m)) = data.as_ref().and_then(|d| d.get("minecraft:components")) {
            out.extend(m.iter().map(|(k, v)| (k.clone(), json_to_nbt(v))));
        }
        if let Some(d) = self.entity_villager_data(j) {
            out.push(("minecraft:villager/variant".to_string(), Nbt::String(format!("minecraft:{}", d.kind.name()))));
        }
        out
    }

    /// `IntRangePredicate.test`: an exact provider, or `min` and `max`, each read as it is needed.
    pub(crate) fn loot_int_range(&mut self, range: Option<&Value>, have: i32, cx: &mut Ctx) -> bool {
        let Some(r) = range else { return true };
        if r.is_object() && r.get("type").is_none() {
            return r.get("min").is_none_or(|m| have >= self.context_int(m, cx))
                && r.get("max").is_none_or(|m| have <= self.context_int(m, cx));
        }
        self.context_int(r, cx) == have
    }

    /// `FloatRangePredicate.test`.
    pub(crate) fn loot_float_range(&mut self, range: Option<&Value>, have: f32, cx: &mut Ctx) -> bool {
        let Some(r) = range else { return true };
        if r.is_object() && r.get("type").is_none() {
            return r.get("min").is_none_or(|m| have >= self.context_float(m, cx))
                && r.get("max").is_none_or(|m| have <= self.context_float(m, cx));
        }
        self.context_float(r, cx) == have
    }

    /// `SlotSource.provide(context).itemCopies()`.
    pub(crate) fn loot_slots(&mut self, src: &Value, cx: &mut Ctx) -> Vec<Stack> {
        if let Value::Array(terms) = src {
            return terms.iter().flat_map(|t| self.loot_slots(t, cx)).collect();
        }
        let inner = |sim: &mut Sim, cx: &mut Ctx| match src.get("slot_source") {
            Some(s) => sim.loot_slots(s, cx),
            None => Vec::new(),
        };
        let empty = || Stack { item: "minecraft:air".into(), count: 0, max: 64, components: None };
        match short(obj_type(src)) {
            "empty" => Vec::new(),
            "group" => match src.get("terms") {
                Some(t @ Value::Array(_)) => self.loot_slots(t, cx),
                _ => {
                    cx.unknown.push("a slot source by name".to_string());
                    Vec::new()
                }
            },
            "contents" => {
                let key = src.get("component").and_then(Value::as_str).unwrap_or("").to_string();
                let held = inner(self, cx);
                held.iter().flat_map(|s| self.contents_of(s, &key)).map(|s| s.unwrap_or_else(empty)).collect()
            }
            "filtered" => {
                let held = inner(self, cx);
                let Some(want) = src.get("item_filter") else { return held };
                held.into_iter().filter(|s| self.item_check(want, Some(s), &mut cx.unknown)).collect()
            }
            // `SlotCollection.Limited`: the first slots, empty or not.
            "limit_slots" => {
                let n = src.get("limit").and_then(Value::as_u64).unwrap_or(0) as usize;
                inner(self, cx).into_iter().take(n).collect()
            }
            "slot_range" => {
                let slots = src.get("slots").and_then(Value::as_str).and_then(slot_range).unwrap_or_default();
                match src.get("source").and_then(Value::as_str).unwrap_or("container") {
                    // No loot table's context has a `CONTAINER`.
                    "container" => Vec::new(),
                    "block_entity" => match cx.params.be.as_ref().map(|b| &b.data) {
                        Some(Data::Container(inv)) => slots
                            .iter()
                            .filter_map(|&i| inv.items.get(i as usize))
                            .map(|s| s.clone().unwrap_or_else(empty))
                            .collect(),
                        _ => Vec::new(),
                    },
                    who => match self.loot_entity(who, cx) {
                        Some(j) => {
                            let mut out = Vec::new();
                            for i in slots {
                                match self.entity_slot(j, i) {
                                    Ok(s) => out.extend(s),
                                    Err(()) => cx.unknown.push(format!("an entity's slot {i}")),
                                }
                            }
                            out
                        }
                        None => Vec::new(),
                    },
                }
            }
            other => {
                cx.unknown.push(format!("the slot source {other}"));
                Vec::new()
            }
        }
    }

    /// The keys the entity an NBT provider gives may save that are not in `have`.
    fn loot_nbt_unsaved(&self, source: Option<&Value>, have: &Nbt, cx: &mut Ctx) -> Vec<&'static str> {
        let target = source.and_then(|s| s.as_str().or_else(|| s.get("target")?.as_str()));
        match (target.filter(|t| *t != "block_entity").and_then(|t| self.loot_entity(t, cx)), have) {
            (Some(j), Nbt::Compound(m)) => self.unsaved_keys(j, m),
            _ => Vec::new(),
        }
    }

    /// `NbtProvider.get`.
    fn loot_nbt(&self, source: Option<&Value>, cx: &mut Ctx) -> Option<Nbt> {
        let target = match source? {
            Value::String(s) => s.as_str(),
            v if short(obj_type(v)) == "context" => v.get("target")?.as_str()?,
            v => {
                cx.unknown.push(format!("the NBT provider {}", short(obj_type(v))));
                return None;
            }
        };
        if target == "block_entity" {
            let be = cx.params.be.as_ref()?;
            return Some(self.saved_block_entity(be, cx.params.state?, cx.params.origin));
        }
        let j = self.loot_entity(target, cx)?;
        Some(self.saved_entity(j))
    }

    /// `ItemStack.transmuteCopy`: `st` becomes `item` with the same changes to its components.
    pub(crate) fn transmute(&self, st: &mut Stack, item: &str) {
        let made = self.loot_stack(item, 1);
        let max = component(st, "minecraft:max_stack_size").as_ref().and_then(nbt_int);
        st.max = max.map_or(made.max, |n| n.max(1) as u32);
        st.item = made.item;
    }

    /// `ItemAttributeModifiers.withModifierAdded`: in place of one of the same attribute and id.
    fn add_attribute(list: &mut Vec<Nbt>, attribute: &str, id: &str, entry: Map) {
        let is = |m: &Map, k: &str, want: &str| matches!(m.get(k), Some(Nbt::String(s)) if short(s) == short(want));
        list.retain(|e| !matches!(e, Nbt::Compound(m) if is(m, "type", attribute) && is(m, "id", id)));
        list.push(Nbt::Compound(entry));
    }

    /// Whether a text component needs `ComponentUtils.resolve`: it holds a selector, a score or a
    /// path into saved data.
    fn unresolved(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                ["selector", "score", "nbt"].iter().any(|k| m.contains_key(*k)) || m.values().any(Sim::unresolved)
            }
            Value::Array(l) => l.iter().any(Sim::unresolved),
            _ => false,
        }
    }

    /// `SetNameFunction.createResolver` over a line of text: plain text stays as it is.
    fn resolve_text(&self, f: &Value, line: &Value, cx: &mut Ctx) -> Nbt {
        if f.get("entity").is_some() && Sim::unresolved(line) {
            cx.unknown.push("text that names an entity, a score or saved data".to_string());
        }
        json_to_nbt(line)
    }

    /// `LootItemFunction.run` of the functions that change what the stack is or carries. `count` is
    /// the stack's count, which may have fallen to nothing.
    pub(crate) fn loot_modify_item(&mut self, f: &Value, st: &mut Stack, count: &mut i32, cx: &mut Ctx) {
        let empty = *count <= 0 || st.item == "minecraft:air";
        let str_of = |k: &str| f.get(k).and_then(Value::as_str);
        let flag_of = |k: &str| f.get(k).and_then(Value::as_bool);
        match short(obj_type(f)) {
            // `SequenceFunction`, written out with its own condition.
            "sequence" => {
                if let Some(fs) = f.get("functions") {
                    self.loot_modify(fs, st, count, cx);
                }
            }
            "set_name" => {
                if let Some(name) = f.get("name") {
                    let key = if str_of("target") == Some("item_name") { "minecraft:item_name" } else { "minecraft:custom_name" };
                    let name = self.resolve_text(f, name, cx);
                    set_component(st, key, name);
                }
            }
            "set_lore" => {
                let new: Vec<Nbt> = f
                    .get("lore")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|l| self.resolve_text(f, l, cx))
                    .collect();
                let old = match component(st, "minecraft:lore") {
                    Some(Nbt::List(l)) => l,
                    _ => Vec::new(),
                };
                match list_operation(f, old, new, 256) {
                    l if l.is_empty() => remove_component(st, "minecraft:lore"),
                    l => set_component(st, "minecraft:lore", Nbt::List(l)),
                }
            }
            // `SetItemDamageFunction`: a share of the durability left, from 0 to 1.
            "set_damage" => {
                if empty || !crate::mob::equipment::damageable(self, st) {
                    return;
                }
                let max = self.p.data.item(&st.item).map_or(0, |i| i.max_damage);
                let max = component(st, "minecraft:max_damage").as_ref().and_then(nbt_int).unwrap_or(max);
                let base = if flag_of("add") == Some(true) {
                    1.0 - crate::mob::equipment::damage_value(st).clamp(0, max) as f32 / max as f32
                } else {
                    0.0
                };
                let value = f.get("damage").map_or(0.0, |v| self.context_float(v, cx));
                let share = 1.0 - (value + base).clamp(0.0, 1.0);
                match ((share * max as f32).floor() as i32).clamp(0, max) {
                    0 => remove_component(st, "minecraft:damage"),
                    n => set_component(st, "minecraft:damage", Nbt::Int(n)),
                }
            }
            // `SmeltItemFunction`: a smelting recipe's result for the whole stack, up to its size.
            "furnace_smelt" => {
                if empty {
                    return;
                }
                let p = self.p.clone();
                let Some(r) = p.data.cook("smelting", &st.item) else { return };
                let (item, n, components) = &r.result;
                let mut made = self.loot_stack(item, 1);
                if let Some(Ok(Nbt::Compound(m))) = components.as_deref().map(from_snbt) {
                    for (k, v) in m {
                        set_component(&mut made, &k, v);
                    }
                }
                let each = if flag_of("use_input_count").unwrap_or(true) { *count } else { 1 };
                *count = each.wrapping_mul(*n as i32).min(made.max as i32);
                *st = made;
            }
            // `ItemStack.transmuteCopy`: another item with the same changes to its components.
            "set_item" => {
                if empty {
                    *st = self.loot_stack("minecraft:air", 0);
                    *count = 0;
                    return;
                }
                self.transmute(st, str_of("item").unwrap_or("minecraft:air"));
            }
            "set_loot_table" => {
                if empty {
                    return;
                }
                let mut m = Map::new();
                m.insert("loot_table".into(), Nbt::String(str_of("loot_table_id").unwrap_or("").to_string()));
                if let Some(seed) = f.get("seed").and_then(Value::as_i64).filter(|s| *s != 0) {
                    m.insert("seed".into(), Nbt::Long(seed));
                }
                set_component(st, "minecraft:container_loot", Nbt::Compound(m));
            }
            "set_ominous_bottle_amplifier" => {
                let n = f.get("amplifier").map_or(0, |v| self.context_int(v, cx)).clamp(0, 4);
                if n == 0 && st.item == "minecraft:ominous_bottle" {
                    // The item's own.
                    remove_component(st, "minecraft:ominous_bottle_amplifier");
                } else {
                    set_component(st, "minecraft:ominous_bottle_amplifier", Nbt::Int(n));
                }
            }
            "set_instrument" => {
                let options = f.get("options").map_or(Vec::new(), |o| self.loot_options(o, "minecraft:instrument", cx));
                if options.is_empty() {
                    return;
                }
                // RANDOM: `HolderSet.getRandomElement`, `Util.getRandomSafe`.
                let k = self.context_next_int(cx, options.len() as i32) as usize;
                set_component(st, "minecraft:instrument", Nbt::String(options[k].clone()));
            }
            "set_fireworks" => {
                // A rocket's own is a flight of one and no explosions.
                let own = crate::component_check::empty_default(&st.item, "minecraft:fireworks");
                let mut m = match component(st, "minecraft:fireworks").or_else(|| own.clone()) {
                    Some(Nbt::Compound(m)) => m,
                    _ => Map::new(),
                };
                if let Some(n) = f.get("flight_duration").and_then(Value::as_i64) {
                    m.insert("flight_duration".into(), Nbt::Byte(n as i8));
                }
                if m.get("flight_duration").and_then(nbt_int) == Some(0) {
                    m.remove("flight_duration");
                }
                if let Some(op) = f.get("explosions") {
                    // `StandAlone.apply` has no size limit of its own.
                    let l = list_operation(op, list_in(&m, "explosions"), json_list(op.get("values")), usize::MAX);
                    put_list(&mut m, "explosions", l);
                }
                let new = Nbt::Compound(m);
                if own.as_ref() == Some(&new) {
                    remove_component(st, "minecraft:fireworks");
                } else {
                    set_component(st, "minecraft:fireworks", new);
                }
            }
            "set_firework_explosion" => {
                let mut m = compound(st, "minecraft:firework_explosion");
                m.entry("shape".into()).or_insert_with(|| Nbt::String("small_ball".into()));
                if let Some(s) = str_of("shape") {
                    m.insert("shape".into(), Nbt::String(s.to_string()));
                }
                for k in ["colors", "fade_colors"] {
                    if f.get(k).is_some() {
                        put_list(&mut m, k, json_list(f.get(k)));
                    }
                }
                for (k, to) in [("trail", "has_trail"), ("twinkle", "has_twinkle")] {
                    if let Some(on) = flag_of(k) {
                        put_flag(&mut m, to, on);
                    }
                }
                set_component(st, "minecraft:firework_explosion", Nbt::Compound(m));
            }
            "set_banner_pattern" => {
                let new = json_list(f.get("patterns"));
                let old = match component(st, "minecraft:banner_patterns") {
                    Some(Nbt::List(l)) if flag_of("append") == Some(true) => l,
                    _ => Vec::new(),
                };
                let l = [old, new].concat();
                if l.is_empty() && st.item.ends_with("_banner") {
                    remove_component(st, "minecraft:banner_patterns");
                } else {
                    set_component(st, "minecraft:banner_patterns", Nbt::List(l));
                }
            }
            "set_custom_data" => {
                let tag = match f.get("tag") {
                    Some(Value::String(s)) => from_snbt(s).ok(),
                    Some(v) => Some(json_to_nbt(v)),
                    None => None,
                };
                let Some(Nbt::Compound(tag)) = tag else { return };
                let mut m = compound(st, "minecraft:custom_data");
                merge(&mut m, &tag);
                set_custom_data(st, m);
            }
            "set_attributes" => {
                let key = "minecraft:attribute_modifiers";
                let mut list = match component(st, key) {
                    _ if flag_of("replace").unwrap_or(true) => Vec::new(),
                    Some(Nbt::List(l)) => l,
                    _ => json_list(self.p.data.item(&st.item).and_then(|i| i.components.get(key))),
                };
                for m in f.get("modifiers").and_then(Value::as_array).into_iter().flatten() {
                    let slots: Vec<String> = match m.get("slot") {
                        Some(Value::Array(l)) => l.iter().map(text).collect(),
                        Some(v) => vec![text(v)],
                        None => continue,
                    };
                    // RANDOM: `Util.getRandom(modifier.slots, random)`, then the amount.
                    let slot = slots[self.context_next_int(cx, slots.len() as i32) as usize].clone();
                    let amount = m.get("amount").map_or(0.0, |v| self.context_float(v, cx)) as f64;
                    let get = |k: &str| m.get(k).map(text).unwrap_or_default();
                    let mut e: Map = [
                        ("type".to_string(), Nbt::String(get("attribute"))),
                        ("id".to_string(), Nbt::String(get("id"))),
                        ("amount".to_string(), Nbt::Double(amount)),
                        ("operation".to_string(), Nbt::String(get("operation"))),
                    ]
                    .into();
                    if slot != "any" {
                        e.insert("slot".into(), Nbt::String(slot));
                    }
                    Sim::add_attribute(&mut list, &get("attribute"), &get("id"), e);
                }
                set_component(st, key, Nbt::List(list));
            }
            // `ToggleTooltips`: `TooltipDisplay.withHidden` for each component named.
            "toggle_tooltips" => {
                let mut m = compound(st, "minecraft:tooltip_display");
                let mut hidden = list_in(&m, "hidden_components");
                for (k, shown) in f.get("toggles").and_then(Value::as_object).into_iter().flatten() {
                    let at = hidden.iter().position(|h| matches!(h, Nbt::String(s) if short(s) == short(k)));
                    match (at, shown.as_bool() == Some(true)) {
                        (Some(i), true) => _ = hidden.remove(i),
                        (None, false) => hidden.push(Nbt::String(k.clone())),
                        _ => {}
                    }
                }
                put_list(&mut m, "hidden_components", hidden);
                if m.is_empty() {
                    remove_component(st, "minecraft:tooltip_display");
                } else {
                    set_component(st, "minecraft:tooltip_display", Nbt::Compound(m));
                }
            }
            // `CopyNameFunction`: `Nameable.getCustomName`, taking the name off with none. The
            // simulator's entities have no names.
            "copy_name" => {
                let name = match str_of("source").unwrap_or("") {
                    "block_entity" => {
                        let Some(be) = cx.params.be.as_ref() else { return };
                        match &be.nbt {
                            Some(Nbt::Compound(m)) => m.get("CustomName").cloned(),
                            _ => None,
                        }
                    }
                    who => {
                        if self.loot_entity(who, cx).is_none() {
                            return;
                        }
                        None
                    }
                };
                match name {
                    Some(n) => set_component(st, "minecraft:custom_name", n),
                    None => remove_component(st, "minecraft:custom_name"),
                }
            }
            // `CopyCustomDataFunction`: each operation copies what a path finds in the source into
            // the stack's custom data.
            "copy_custom_data" => {
                let Some(source) = self.loot_nbt(f.get("source"), cx) else { return };
                // Fields of an entity that the simulator does not write are noted where a path asks
                // for them.
                let unsaved = self.loot_nbt_unsaved(f.get("source"), &source, cx);
                let mut target = None;
                for op in f.get("ops").and_then(Value::as_array).into_iter().flatten() {
                    let path = |k: &str| op.get(k).and_then(Value::as_str).and_then(|p| NbtPath::parse(p).ok());
                    let (Some(from), Some(to)) = (path("source"), path("target")) else { continue };
                    let asked = from.root_keys();
                    let of = unsaved.iter().filter(|k| asked.as_ref().is_none_or(|a| a.contains(k)));
                    cx.unknown.extend(of.map(|k| format!("an entity's saved {k}")));
                    let Ok(found) = from.get(&source) else { continue };
                    let t = target.get_or_insert_with(|| Nbt::Compound(compound(st, "minecraft:custom_data")));
                    // What an operation cannot do it leaves (`CommandSyntaxException` is caught).
                    _ = match op.get("op").and_then(Value::as_str).unwrap_or("") {
                        "replace" => to.set(t, &found[found.len() - 1]).map(|_| ()),
                        "append" => to.for_each_or_create(t, &Nbt::List(Vec::new()), |v| {
                            if let Nbt::List(l) = v {
                                l.extend(found.iter().cloned());
                            }
                        }),
                        _ => to.for_each_or_create(t, &Nbt::Compound(Map::new()), |v| {
                            for s in &found {
                                if let (Nbt::Compound(a), Nbt::Compound(b)) = (&mut *v, s) {
                                    merge(a, b);
                                }
                            }
                        }),
                    };
                }
                if let Some(Nbt::Compound(m)) = target {
                    set_custom_data(st, m);
                }
            }
            "fill_player_head" => {
                let who = self.loot_entity(str_of("entity").unwrap_or(""), cx);
                if st.item == "minecraft:player_head" && who.is_some_and(|j| self.is_player(j)) {
                    cx.unknown.push("a player's profile".to_string());
                }
            }
            "set_contents" => {
                if !empty {
                    let items = self.loot_entries(f.get("entries"), cx);
                    self.set_contents_of(st, str_of("component").unwrap_or(""), items);
                }
            }
            // `ContainerComponentManipulator.modifyItems`: each stack inside through the modifier,
            // then cut to its stack size.
            "modify_contents" => {
                let key = str_of("component").unwrap_or("");
                if empty || component(st, key).is_none() {
                    return;
                }
                let Some(modifier) = f.get("modifier") else { return };
                let mut items = Vec::new();
                for held in self.contents_of(st, key) {
                    let mut held = held.unwrap_or_else(|| self.loot_stack("minecraft:air", 0));
                    if held.count > 0 {
                        self.context_apply(modifier, &mut held, cx);
                        held.count = held.count.min(held.max);
                    }
                    items.push(held);
                }
                self.set_contents_of(st, key, items);
            }
            "set_book_cover" => {
                let mut m = written_book(st);
                for k in ["title", "author"] {
                    if let Some(v) = f.get(k) {
                        m.insert(k.into(), json_to_nbt(v));
                    }
                }
                match f.get("generation").and_then(Value::as_i64) {
                    Some(0) => _ = m.remove("generation"),
                    Some(n) => _ = m.insert("generation".into(), Nbt::Int(n as i32)),
                    None => {}
                }
                set_component(st, "minecraft:written_book_content", Nbt::Compound(m));
            }
            // `WrittenBookContent.withReplacedPages`: the pages are no longer resolved.
            "set_written_book_pages" => {
                let mut m = written_book(st);
                let l = list_operation(f, list_in(&m, "pages"), json_list(f.get("pages")), usize::MAX);
                put_list(&mut m, "pages", l);
                m.remove("resolved");
                set_component(st, "minecraft:written_book_content", Nbt::Compound(m));
            }
            "set_writable_book_pages" => {
                let mut m = compound(st, "minecraft:writable_book_content");
                let l = list_operation(f, list_in(&m, "pages"), json_list(f.get("pages")), 100);
                put_list(&mut m, "pages", l);
                set_component(st, "minecraft:writable_book_content", Nbt::Compound(m));
            }
            // `SetCustomModelDataFunction`: floats, flags, strings and colors, in that order.
            "set_custom_model_data" => {
                let mut m = compound(st, "minecraft:custom_model_data");
                for k in ["floats", "flags", "strings", "colors"] {
                    let Some(op) = f.get(k) else { continue };
                    let mut new = Vec::new();
                    for v in op.get("values").and_then(Value::as_array).into_iter().flatten() {
                        new.push(match k {
                            "floats" => Nbt::Float(self.context_float(v, cx)),
                            // `ExtraCodecs.RGB_COLOR_CODEC` also takes three floats.
                            "colors" => match v.as_array() {
                                Some(rgb) => {
                                    let c = |i: usize| {
                                        let f = rgb.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                                        (f * 255.0).floor() as i32 & 255
                                    };
                                    Nbt::Int(255 << 24 | c(0) << 16 | c(1) << 8 | c(2))
                                }
                                None => Nbt::Int(self.context_int(v, cx)),
                            },
                            _ => json_to_nbt(v),
                        });
                    }
                    let l = list_operation(op, list_in(&m, k), new, usize::MAX);
                    put_list(&mut m, k, l);
                }
                set_component(st, "minecraft:custom_model_data", Nbt::Compound(m));
            }
            other => cx.unknown.push(format!("the item modifier {other}")),
        }
    }
}

/// `CustomData.set`: an empty tag takes the component off.
fn set_custom_data(st: &mut Stack, m: Map) {
    if m.is_empty() {
        remove_component(st, "minecraft:custom_data");
    } else {
        set_component(st, "minecraft:custom_data", Nbt::Compound(m));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loot::LootParams;
    use serde_json::json;

    #[test]
    fn list_operations_join_lists_as_the_game_does() {
        let l = |v: &[i32]| v.iter().map(|n| Nbt::Int(*n)).collect::<Vec<_>>();
        let run = |op: &str, max| list_operation(&serde_json::from_str(op).unwrap(), l(&[1, 2, 3]), l(&[8, 9]), max);
        assert_eq!(run(r#"{"mode":"replace_all"}"#, 1), l(&[8, 9]));
        assert_eq!(run(r#"{"mode":"append"}"#, 5), l(&[1, 2, 3, 8, 9]));
        assert_eq!(run(r#"{"mode":"append"}"#, 4), l(&[1, 2, 3]));
        assert_eq!(run(r#"{"mode":"insert","offset":1}"#, 5), l(&[1, 8, 9, 2, 3]));
        assert_eq!(run(r#"{"mode":"insert","offset":4}"#, 9), l(&[1, 2, 3]));
        assert_eq!(run(r#"{"mode":"replace_section","offset":1}"#, 9), l(&[1, 8, 9]));
        assert_eq!(run(r#"{"mode":"replace_section","offset":1,"size":1}"#, 9), l(&[1, 8, 9, 3]));
        assert_eq!(run(r#"{"mode":"replace_section","offset":1,"size":1}"#, 3), l(&[1, 2, 3]));
    }

    #[test]
    fn slot_ranges_have_the_game_s_numbers() {
        assert_eq!(slot_range("container.*").map(|v| v.len()), Some(54));
        assert_eq!(slot_range("inventory.3"), Some(vec![12]));
        assert_eq!(slot_range("armor.*"), Some(vec![103, 102, 101, 100, 105]));
        assert_eq!(slot_range("hotbar.9"), None);
        assert_eq!(slot_range("nothing"), None);
    }

    fn new_sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        let mut sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        sim.seed(1);
        sim
    }

    /// Runs the modifier `f` on `n` of `item`; nothing it uses may be unknown.
    fn modify(sim: &mut Sim, f: Value, item: &str, n: i32) -> Stack {
        let params = LootParams::origin(rdk_core::Pos::new(0, 0, 0));
        let mut cx = Sim::loot_context(&params, None);
        let mut st = sim.loot_stack(item, n);
        sim.context_apply(&f, &mut st, &mut cx);
        assert_eq!(cx.unknown, Vec::<String>::new());
        st
    }

    fn snbt(s: &str) -> Option<Nbt> {
        Some(from_snbt(s).unwrap())
    }

    #[test]
    fn set_damage_takes_a_share_of_the_durability() {
        let mut sim = new_sim();
        let damage = |st: &Stack| component(st, "minecraft:damage");
        // An iron sword has 250: `floor((1 - 0.25) * 250)`.
        let st = modify(&mut sim, json!({ "type": "set_damage", "damage": 0.25 }), "minecraft:iron_sword", 1);
        assert_eq!(damage(&st), Some(Nbt::Int(187)));
        // Added to what is left: 1 - (1 - 187/250) = 0.748 used, so `floor((1 - 0.502) * 250)`.
        let twice = json!([{ "type": "set_damage", "damage": 0.25 }, { "type": "set_damage", "damage": 0.25, "add": true }]);
        let st = modify(&mut sim, twice, "minecraft:iron_sword", 1);
        assert_eq!(damage(&st), Some(Nbt::Int(124)));
        let st = modify(&mut sim, json!({ "type": "set_damage", "damage": 0.25 }), "minecraft:stone", 1);
        assert_eq!(st.components, None);
    }

    #[test]
    fn furnace_smelt_cooks_the_whole_stack() {
        let mut sim = new_sim();
        let st = modify(&mut sim, json!({ "type": "furnace_smelt" }), "minecraft:porkchop", 3);
        assert_eq!((st.item.as_str(), st.count), ("minecraft:cooked_porkchop", 3));
        let one = json!({ "type": "furnace_smelt", "use_input_count": false });
        assert_eq!(modify(&mut sim, one, "minecraft:porkchop", 3).count, 1);
        let st = modify(&mut sim, json!({ "type": "furnace_smelt" }), "minecraft:stick", 3);
        assert_eq!((st.item.as_str(), st.count), ("minecraft:stick", 3));
    }

    #[test]
    fn set_item_keeps_the_components_a_stack_was_given() {
        let mut sim = new_sim();
        let f = json!([{ "type": "set_name", "name": "Odd" }, { "type": "set_item", "item": "minecraft:map" }]);
        let st = modify(&mut sim, f, "minecraft:stick", 2);
        assert_eq!((st.item.as_str(), st.count), ("minecraft:map", 2));
        assert_eq!(component(&st, "minecraft:custom_name"), Some(Nbt::String("Odd".into())));
    }

    #[test]
    fn contents_are_set_and_changed_in_a_container_and_a_bundle() {
        let mut sim = new_sim();
        let entries = json!([
            { "type": "item", "name": "minecraft:stone", "modifier": { "type": "set_count", "count": 65 } },
            { "type": "item", "name": "minecraft:egg", "modifier": { "type": "set_count", "count": 3 } },
        ]);
        let set = |c: &str| json!({ "type": "set_contents", "component": c, "entries": entries.clone() });
        // `LootTable.createStackSplitter`: 65 stone takes two slots.
        let st = modify(&mut sim, set("minecraft:container"), "minecraft:chest", 1);
        let held = |sim: &Sim, st: &Stack, key: &str| -> Vec<(String, u32)> {
            sim.contents_of(st, key).into_iter().flatten().map(|s| (short(&s.item).to_string(), s.count)).collect()
        };
        let want = |l: &[(&str, u32)]| l.iter().map(|(i, n)| (i.to_string(), *n)).collect::<Vec<_>>();
        assert_eq!(held(&sim, &st, "minecraft:container"), want(&[("stone", 64), ("stone", 1), ("egg", 3)]));
        // The first 64 stone fill a bundle: nothing else fits.
        let st = modify(&mut sim, set("minecraft:bundle_contents"), "minecraft:bundle", 1);
        assert_eq!(held(&sim, &st, "minecraft:bundle_contents"), want(&[("stone", 64)]));
        // `modifyItems` cuts each stack to its size: an egg stacks to 16.
        let more = json!([set("minecraft:container"), {
            "type": "modify_contents", "component": "minecraft:container", "modifier": { "type": "set_count", "count": 20 },
        }]);
        let st = modify(&mut sim, more, "minecraft:chest", 1);
        assert_eq!(held(&sim, &st, "minecraft:container"), want(&[("stone", 20), ("stone", 20), ("egg", 16)]));
    }

    #[test]
    fn a_bundle_merges_what_is_put_in_and_puts_it_first() {
        let sim = new_sim();
        let st = |i: &str, n: i32| sim.loot_stack(i, n);
        // Stone, eggs and stone again: 10/64 + 4/16 + 6/64 of a bundle, the stone merged and in
        // front, then as much gravel as the rest holds: 32.
        let got = sim.bundle_of(vec![
            st("minecraft:stone", 10),
            st("minecraft:egg", 4),
            st("minecraft:stone", 6),
            st("minecraft:gravel", 64),
            st("minecraft:shulker_box", 1),
        ]);
        let got: Vec<(&str, u32)> = got.iter().map(|s| (short(&s.item), s.count)).collect();
        assert_eq!(got, vec![("gravel", 32), ("stone", 16), ("egg", 4)]);
    }

    #[test]
    fn fireworks_lore_tooltips_and_books_are_written_as_the_game_saves_them() {
        let mut sim = new_sim();
        let f = json!({ "type": "set_fireworks", "flight_duration": 2, "explosions": { "mode": "append", "values": [{ "shape": "star" }] } });
        let st = modify(&mut sim, f, "minecraft:firework_rocket", 1);
        assert_eq!(component(&st, "minecraft:fireworks"), snbt("{flight_duration:2b,explosions:[{shape:\"star\"}]}"));
        // `Items.FIREWORK_ROCKET` has `Fireworks(1, [])` of its own, which the explosions join.
        let f = json!({ "type": "set_fireworks", "explosions": { "mode": "append", "values": [{ "shape": "star" }] } });
        let st = modify(&mut sim, f, "minecraft:firework_rocket", 1);
        assert_eq!(component(&st, "minecraft:fireworks"), snbt("{flight_duration:1b,explosions:[{shape:\"star\"}]}"));
        let f = json!({ "type": "set_fireworks", "flight_duration": 1 });
        assert_eq!(component(&modify(&mut sim, f, "minecraft:firework_rocket", 1), "minecraft:fireworks"), None);
        // `Items.OMINOUS_BOTTLE` has an amplifier of 0 of its own.
        let f = json!({ "type": "set_ominous_bottle_amplifier", "amplifier": 0 });
        assert_eq!(modify(&mut sim, f, "minecraft:ominous_bottle", 1).components, None);
        let f = json!({ "type": "set_lore", "mode": "append", "lore": ["a", "b"] });
        let st = modify(&mut sim, f, "minecraft:stick", 1);
        assert_eq!(component(&st, "minecraft:lore"), snbt("[\"a\",\"b\"]"));
        let f = json!({ "type": "toggle_tooltips", "toggles": { "minecraft:lore": false, "minecraft:enchantments": true } });
        let st = modify(&mut sim, f, "minecraft:stick", 1);
        assert_eq!(component(&st, "minecraft:tooltip_display"), snbt("{hidden_components:[\"minecraft:lore\"]}"));
        let f = json!({ "type": "set_book_cover", "title": "T", "author": "A", "generation": 1 });
        let st = modify(&mut sim, f, "minecraft:written_book", 1);
        assert_eq!(
            component(&st, "minecraft:written_book_content"),
            snbt("{title:\"T\",author:\"A\",generation:1,resolved:1b}")
        );
    }

    #[test]
    fn copy_custom_data_reads_the_block_entity_as_it_saves() {
        let mut sim = new_sim();
        let pos = rdk_core::Pos::new(1, 2, 3);
        let s = sim.p.data.block_index("minecraft:hopper").map(|b| sim.p.default_of(b)).unwrap();
        sim.put(pos, s);
        let params = LootParams { be: sim.bes.get(pos).cloned(), ..LootParams::block(pos, s) };
        let mut cx = Sim::loot_context(&params, None);
        let mut st = sim.loot_stack("minecraft:hopper", 1);
        let f = json!({ "type": "copy_custom_data", "source": "block_entity", "ops": [
            { "source": "id", "target": "what", "op": "replace" },
            { "source": "y", "target": "heights", "op": "append" },
            { "source": "TransferCooldown", "target": "deep.wait", "op": "replace" },
            { "source": "missing", "target": "missing", "op": "replace" },
        ] });
        sim.context_apply(&f, &mut st, &mut cx);
        // A new hopper's `cooldownTime` is -1.
        assert_eq!(
            component(&st, "minecraft:custom_data"),
            snbt("{what:\"minecraft:hopper\",heights:[2],deep:{wait:-1}}")
        );
    }

    /// What an entity may save that the simulator does not write is told where a path asks for it,
    /// and only there.
    #[test]
    fn copy_custom_data_tells_of_what_is_not_written() {
        let mut sim = new_sim();
        let tag = r#"{id:"minecraft:end_crystal",ShowBottom:0b}"#;
        let uid = sim.load_entity(&rdk_core::nbt::from_snbt(tag).unwrap(), Some([0.5, 1.0, 0.5])).unwrap();
        let this = sim.index_of(uid);
        for (path, told) in [
            ("ShowBottom", None),
            ("none_of_its", None),
            ("beam_target", Some("beam_target")),
            ("{ShowBottom:0b}.beam_target[0]", Some("beam_target")),
            ("{}", Some("beam_target")),
        ] {
            let params = LootParams { entity: true, this, ..LootParams::block(rdk_core::Pos::new(0, 1, 0), 0) };
            let mut cx = Sim::loot_context(&params, None);
            let mut st = sim.loot_stack("minecraft:stick", 1);
            let f = json!({ "type": "copy_custom_data", "source": "this", "ops": [
                { "source": path, "target": "got", "op": "replace" },
            ] });
            sim.context_apply(&f, &mut st, &mut cx);
            let want: Vec<String> = told.iter().map(|k| format!("an entity's saved {k}")).collect();
            assert_eq!(cx.unknown, want, "{path}");
        }
    }
}

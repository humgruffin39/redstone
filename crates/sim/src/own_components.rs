//! What an item has of itself. A stack keeps only how it differs (`PatchedDataComponentMap`): a
//! component set to the item's own value leaves the patch, as does one taken off that the item
//! never had. So stacks that are alike stay alike, however they came by their components.

use crate::Sim;
use crate::component_check::empty_default;
use crate::living::component_removed;
use crate::loot::{component, nbt_int, short};
use crate::mob::equipment::damageable;
use crate::world::Stack;
use rdk_core::brewing::json_to_nbt;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use std::collections::HashMap;

type Map = HashMap<String, Nbt>;

/// An item's own value of a component.
enum Own {
    Value(Nbt),
    Nothing,
    /// The game data was dumped before the items' own components were, and does not tell.
    Unknown,
}

/// The fields a codec leaves out where they have these values (`optionalFieldOf` with a default),
/// by component. Data can still spell them out.
fn field_defaults(key: &str) -> &'static str {
    match key {
        "use_effects" => "{can_sprint:0b,interact_vibrations:1b,speed_multiplier:0.2f}",
        "tooltip_display" => "{hide_tooltip:0b,hidden_components:[]}",
        "attack_animation" | "interact_animation" => "{type:whack,duration:6}",
        "weapon" => "{item_damage_per_attack:1,disable_blocking_for_seconds:0.0f}",
        "tool" => "{default_mining_speed:1.0f,damage_per_block:1,can_destroy_blocks_in_creative:1b}",
        "consumable" => {
            "{consume_seconds:1.6f,animation:eat,sound:\"entity.generic.eat\",has_consume_particles:1b,on_consume_effects:[]}"
        }
        "food" => "{can_always_eat:0b}",
        "writable_book_content" => "{pages:[]}",
        "fireworks" => "{flight_duration:0b,explosions:[]}",
        "potion_contents" => "{custom_effects:[]}",
        "death_protection" => "{death_effects:[]}",
        "blocks_attacks" => "{block_delay_seconds:0.0f,disable_cooldown_scale:1.0f}",
        "kinetic_weapon" => {
            "{contact_cooldown_ticks:10,delay_ticks:0,forward_movement:0.0f,damage_multiplier:1.0f}"
        }
        "sign_text_front" | "sign_text_back" => "{color:black,has_glowing_text:0b}",
        "piercing_weapon" => "{deals_knockback:1b,dismounts:0b}",
        "attack_range" => {
            "{min_reach:0.0f,max_reach:3.0f,min_creative_reach:0.0f,max_creative_reach:5.0f,hitbox_margin:0.3f,mob_factor:1.0f}"
        }
        "equippable" => {
            "{equip_sound:\"item.armor.equip_generic\",dispensable:1b,swappable:1b,damage_on_hurt:1b,equip_on_interact:0b,can_be_sheared:0b,shearing_sound:\"item.shears.snip\"}"
        }
        _ => "{}",
    }
}

/// An id or `#tag` without the namespace it has anyway.
fn plain(id: &str) -> (bool, &str) {
    let tag = id.strip_prefix('#');
    (tag.is_some(), short(tag.unwrap_or(id)))
}

/// `ItemStackTemplate.CODEC` takes the item alone as well.
fn template(v: &Nbt) -> Option<&str> {
    match v {
        Nbt::String(id) => Some(short(id)),
        Nbt::Compound(m) => match m.get("id") {
            Some(Nbt::String(id)) => {
                let one = |(k, v): (&String, &Nbt)| match (k.as_str(), v) {
                    ("id", _) => true,
                    ("count", v) => number(v).is_some_and(|n| n as i32 == 1),
                    ("components", Nbt::Compound(m)) => m.is_empty(),
                    _ => false,
                };
                m.iter().all(one).then_some(short(id))
            }
            _ => None,
        },
        _ => None,
    }
}

fn number(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Float(f) => Some(f64::from(*f)),
        Nbt::Double(d) => Some(*d),
        Nbt::Long(n) => Some(*n as f64),
        other => nbt_int(other).map(f64::from),
    }
}

/// Whether the codec of the component `key` reads `given`, in the field `field`, as `own`, which is
/// as the codec writes it: any number does for a number or a switch, an id needs no namespace, and
/// a set of one may be written as a list.
fn agree(key: &str, field: &str, own: &Nbt, given: &Nbt) -> bool {
    match (own, given) {
        // `CustomData` keeps the tags as they are.
        _ if matches!(key, "bucket_entity_data" | "entity_data" | "custom_data") && field != "id" => match (own, given) {
            (Nbt::Compound(x), Nbt::Compound(y)) if field.is_empty() => {
                x.len() == y.len()
                    && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| if k == "id" { agree(key, k, v, w) } else { v == w }))
            }
            _ => own == given,
        },
        _ if (key == "pot_decorations" && !field.is_empty() || key == "use_remainder") && template(own).is_some() => {
            template(own) == template(given)
        }
        (Nbt::Compound(x), Nbt::Compound(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| agree(key, k, v, w)))
        }
        (Nbt::List(x), Nbt::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| agree(key, field, v, w)),
        (Nbt::String(x), Nbt::String(y)) => {
            let text = matches!(key, "item_name" | "sign_text_front" | "sign_text_back" | "block_state");
            if text { x == y } else { plain(x) == plain(y) }
        }
        // `HolderSetCodec`.
        (Nbt::String(x), Nbt::List(y)) => {
            let set = matches!(field, "items" | "blocks" | "types" | "type" | "bypassed_by" | "allowed_entities")
                || matches!(field, "targeting_entity_types" | "effects")
                || key == "provides_banner_patterns";
            set && !x.starts_with('#') && matches!(&y[..], [Nbt::String(y)] if plain(x) == plain(y))
        }
        (own, given) => match (own, number(given)) {
            (Nbt::Byte(x), Some(y)) if field != "flight_duration" => (*x != 0) == (y != 0.0),
            // `Number.intValue`.
            (Nbt::Byte(_) | Nbt::Int(_), Some(y)) => nbt_int(own) == Some(y as i32),
            // Only the amount of a modifier is a double.
            (Nbt::Float(_) | Nbt::Double(_), Some(y)) => {
                let x = number(own).unwrap_or(f64::NAN);
                if field == "amount" { x == y } else { x as f32 == y as f32 }
            }
            _ => own == given,
        },
    }
}

/// Whether the codec of the component `key` reads two values as the same, `own` as the item has it.
fn alike(key: &str, own: &Nbt, given: &Nbt) -> bool {
    let key = short(key);
    let Ok(Nbt::Compound(defaults)) = from_snbt(field_defaults(key)) else { return agree(key, "", own, given) };
    let read = |v: &Nbt| {
        let mut v = v.clone();
        if let Nbt::Compound(m) = &mut v {
            m.retain(|k, v| defaults.get(k).is_none_or(|d| !agree(key, k, d, v)));
        }
        v
    };
    agree(key, "", &read(own), &read(given))
}

/// `DataComponents.COMMON_ITEM_COMPONENTS` as the codecs write them.
fn common(key: &str) -> Option<Nbt> {
    Some(match key {
        "max_stack_size" => Nbt::Int(64),
        "lore" | "attribute_modifiers" => Nbt::List(Vec::new()),
        "enchantments" | "use_effects" | "tooltip_display" | "attack_animation" | "interact_animation" => {
            Nbt::Compound(Map::new())
        }
        "repair_cost" => Nbt::Int(0),
        "rarity" => Nbt::String("common".into()),
        "break_sound" => Nbt::String("entity.item.break".into()),
        _ => return None,
    })
}

impl Sim {
    fn own_value(&self, item: &str, key: &str) -> Own {
        let k = short(key);
        let Some(info) = self.p.data.item(item) else { return Own::Unknown };
        let or_nothing = |v: Option<Nbt>| v.map_or(Own::Nothing, Own::Value);
        if k == "item_model" {
            return Own::Value(Nbt::String(info.id.clone()));
        }
        if let Some(all) = &info.own_components {
            return or_nothing(all.get(&format!("minecraft:{k}")).map(json_to_nbt).or_else(|| common(k)));
        }
        if let Some(v) = info.components.get(&format!("minecraft:{k}")) {
            return Own::Value(json_to_nbt(v));
        }
        match k {
            "max_stack_size" => Own::Value(Nbt::Int(info.max_stack as i32)),
            "max_damage" => or_nothing((info.max_damage > 0).then_some(Nbt::Int(info.max_damage))),
            "damage" => or_nothing((info.max_damage > 0).then_some(Nbt::Int(0))),
            "lore" | "enchantments" | "repair_cost" | "attribute_modifiers" => or_nothing(common(k)),
            "pot_decorations" if short(item) == "decorated_pot" => {
                let sides = ["back", "left", "right", "front"];
                Own::Value(Nbt::Compound(sides.map(|s| (s.to_string(), Nbt::String("brick".into()))).into()))
            }
            _ => empty_default(item, k).map_or(Own::Unknown, Own::Value),
        }
    }

    /// Whether `v` is the item's own value of the component `key`, as far as the simulator knows.
    pub(crate) fn default_component(&self, item: &str, key: &str, v: &Nbt) -> bool {
        matches!(self.own_value(item, key), Own::Value(own) if alike(key, &own, v))
    }

    /// Whether the item has a component `key` of its own, or may have.
    pub(crate) fn has_own_component(&self, item: &str, key: &str) -> bool {
        !matches!(self.own_value(item, key), Own::Nothing)
    }

    /// `ItemStack.get(component)`: the stack's own, else its item's, as far as the simulator knows.
    pub(crate) fn whole_component(&self, st: &Stack, key: &str) -> Option<Nbt> {
        if let Some(v) = component(st, key) {
            return Some(v);
        }
        match self.own_value(&st.item, key) {
            Own::Value(v) if !component_removed(st, key) => Some(v),
            _ => None,
        }
    }

    /// The stacks inside a component as `ItemStackTemplate.CODEC` writes them again, and a
    /// container's in the order of their slots (`ItemContainerContents.fromSlots`).
    pub(crate) fn settle_held(&self, key: &str, v: Nbt) -> Nbt {
        let again = |t: &Nbt| match t {
            Nbt::String(id) => self.stack_from_nbt(&Nbt::Compound([("id".to_string(), Nbt::String(id.clone()))].into())),
            t => self.stack_from_nbt(t),
        };
        let write = |t: Nbt| again(&t).map_or(t, |st| crate::held::template_to_nbt(&st));
        match (short(key), v) {
            ("container", Nbt::List(slots)) => {
                let mut by_slot = std::collections::BTreeMap::new();
                for e in &slots {
                    let Nbt::Compound(m) = e else { return Nbt::List(slots) };
                    let (Some(slot), Some(item)) = (m.get("slot").and_then(nbt_int), m.get("item")) else {
                        return Nbt::List(slots);
                    };
                    by_slot.insert(slot, write(item.clone()));
                }
                let slot = |(n, item)| {
                    Nbt::Compound([("slot".to_string(), Nbt::Int(n)), ("item".to_string(), item)].into())
                };
                Nbt::List(by_slot.into_iter().map(slot).collect())
            }
            ("bundle_contents" | "charged_projectiles", Nbt::List(l)) => Nbt::List(l.into_iter().map(write).collect()),
            ("use_remainder" | "sulfur_cube_content", v) => write(v),
            (_, v) => v,
        }
    }

    /// `PatchedDataComponentMap.fromPatch`: takes out of `patch` what changes nothing.
    pub(crate) fn settle_patch(&self, item: &str, patch: Map) -> Map {
        let full = |k: &str| if k.contains(':') { k.to_string() } else { format!("minecraft:{k}") };
        patch
            .into_iter()
            .map(|(k, v)| match k.strip_prefix('!') {
                Some(gone) => (format!("!{}", full(gone)), v),
                None => (full(&k), v),
            })
            .map(|(k, v)| {
                let v = self.settle_held(&k, v);
                (k, v)
            })
            .filter(|(k, v)| match k.strip_prefix('!') {
                Some(gone) => self.has_own_component(item, gone),
                None => !self.default_component(item, k, v),
            })
            .collect()
    }

    /// The stack with its components as the game keeps them, and the size they leave it.
    pub(crate) fn settle_stack(&self, st: Stack) -> Stack {
        let Some(Ok(Nbt::Compound(patch))) = st.components.as_deref().map(from_snbt) else { return st };
        let patch = self.settle_patch(&st.item, patch);
        let max = match patch.get("minecraft:max_stack_size").and_then(nbt_int) {
            Some(n) => n.max(1) as u32,
            // `getMaxStackSize`: 1 without the component.
            None if patch.contains_key("!minecraft:max_stack_size") => 1,
            None => self.p.data.item(&st.item).map_or(64, |i| i.max_stack),
        };
        let components = (!patch.is_empty()).then(|| to_snbt(&Nbt::Compound(patch)));
        Stack { max, components, ..st }
    }

    /// `ItemStack.isBroken`: a stack that wears has worn out.
    pub(crate) fn is_broken(&self, st: &Stack) -> bool {
        damageable(self, st) && self.damage_value(st) >= self.max_damage(st)
    }

    /// `ItemStack.validateStrict` of a stack from a template: no more than fit and not broken.
    pub(crate) fn sound_stack(&self, st: &Stack) -> bool {
        let stacks = st.max == 1 || self.max_damage(st) == 0;
        st.count <= st.max && stacks && !self.is_broken(st) && self.overfull(st).is_none()
    }

    /// `ItemStack.validateContainedItemSizes` of what the stack holds, and whether a bundle's weight
    /// can be told: what is wrong.
    pub(crate) fn overfull(&self, st: &Stack) -> Option<String> {
        for key in ["minecraft:container", "minecraft:bundle_contents", "minecraft:charged_projectiles"] {
            let Some(Nbt::List(held)) = component(st, key) else { continue };
            let item = |v: &Nbt| match v {
                Nbt::Compound(m) if short(key) == "container" => self.stack_from_nbt(m.get("item")?),
                v => self.stack_from_nbt(v),
            };
            let held: Vec<Stack> = held.iter().filter_map(item).collect();
            if let Some(s) = held.iter().find(|s| s.count > s.max) {
                return Some(format!("Item stack with count of {} was larger than maximum: {}", s.count, s.max));
            }
            if short(key) == "bundle_contents" && self.bundle_weight(&held).is_none() {
                return Some("Excessive total bundle weight".to_string());
            }
        }
        None
    }

    /// `ItemStackTemplate.create` of a stack kept inside another; nothing for one that is not
    /// valid.
    pub(crate) fn contained_stack(&self, tag: &Nbt) -> Option<Stack> {
        self.stack_from_nbt(tag).filter(|st| self.sound_stack(st))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_check::COMMON;
    use rdk_core::data::GameData;
    use std::sync::Arc;

    fn data() -> GameData {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        GameData::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn read(sim: &Sim, item: &str, components: &str) -> Stack {
        let tag = format!("{{id:\"{item}\",count:1,components:{components}}}");
        sim.stack_from_nbt(&from_snbt(&tag).unwrap()).unwrap()
    }

    /// Every component of its own that the game data knows of any item, spelled out on it.
    #[test]
    fn no_item_keeps_a_component_that_is_its_own() {
        let data = Arc::new(data());
        let sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        let mut checked = 0;
        for info in data.items.iter().filter(|i| i.id != "minecraft:air") {
            let plain = read(&sim, &info.id, "{}");
            assert_eq!((plain.components.as_deref(), plain.max), (None, info.max_stack), "{}", info.id);
            let mut all = sim.stack_components(&plain);
            all.extend(COMMON.iter().filter_map(|k| {
                let known = info.own_components.is_some()
                    || matches!(*k, "lore" | "enchantments" | "repair_cost" | "max_stack_size");
                let Own::Value(v) = sim.own_value(&info.id, k) else { return None };
                known.then(|| (format!("minecraft:{k}"), v))
            }));
            for (k, v) in &all {
                let one = Nbt::Compound([(k.clone(), v.clone())].into());
                let st = read(&sim, &info.id, &to_snbt(&one));
                assert_eq!(st.components, None, "{} {k}", info.id);
                assert!(st.same_kind(&plain));
                checked += 1;
            }
            let whole = Nbt::Compound(all.into_iter().collect());
            assert_eq!(read(&sim, &info.id, &to_snbt(&whole)).components, None, "{}", info.id);
        }
        assert!(checked > 5000, "{checked}");
    }

    /// Other ways to write a value that its codec reads the same: ids without a namespace, numbers
    /// of other kinds, sets of one as a list.
    fn rewritten(key: &str, field: &str, v: &Nbt, how: usize) -> Nbt {
        let raw = matches!(key, "entity_data" | "bucket_entity_data") && field != "id";
        let text = matches!(key, "item_name" | "sign_text_front" | "sign_text_back" | "block_state");
        match v {
            Nbt::Compound(m) => {
                Nbt::Compound(m.iter().map(|(k, v)| (k.clone(), rewritten(key, k, v, how))).collect())
            }
            Nbt::List(l) => Nbt::List(l.iter().map(|v| rewritten(key, field, v, how)).collect()),
            v if raw || text => v.clone(),
            Nbt::String(s) => match how {
                0 => Nbt::String(s.replacen("minecraft:", "", 1)),
                1 if s.contains(':') => v.clone(),
                1 => Nbt::String(s.clone()),
                _ if matches!(field, "items" | "blocks" | "types" | "targeting_entity_types") && !s.starts_with('#') => {
                    Nbt::List(vec![v.clone()])
                }
                _ => v.clone(),
            },
            Nbt::Byte(b) => [Nbt::Int(*b as i32), Nbt::Double(*b as f64), Nbt::Long(*b as i64)][how].clone(),
            Nbt::Int(n) => [Nbt::Long(*n as i64), Nbt::Double(*n as f64), Nbt::Float(*n as f32)][how].clone(),
            // A double holds more than a float does.
            Nbt::Double(d) if field == "amount" && f64::from(*d as f32) != *d => v.clone(),
            Nbt::Double(d) => [Nbt::Float(*d as f32), Nbt::Double(f64::from(*d as f32)), Nbt::Float(*d as f32)][how].clone(),
            other => other.clone(),
        }
    }

    #[test]
    fn another_way_to_write_an_item_s_own_component_changes_nothing() {
        let data = Arc::new(data());
        let sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        let (mut wrong, mut checked) = (Vec::new(), 0);
        for info in data.items.iter().filter(|i| i.id != "minecraft:air") {
            let mut all: Vec<(String, Nbt)> = sim.stack_components(&sim.stack_of(&info.id));
            all.extend(info.own_components.iter().flatten().map(|(k, v)| (k.clone(), json_to_nbt(v))));
            for (k, v) in &all {
                for how in 0..3 {
                    let other = rewritten(short(k), "", v, how);
                    checked += usize::from(other != *v);
                    if !sim.default_component(&info.id, k, &other) {
                        wrong.push(format!("{} {k}: {} for {}", info.id, to_snbt(&other), to_snbt(v)));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} of {checked}: {:#?}", wrong.len(), &wrong[..wrong.len().min(20)]);
        assert!(checked > 500, "{checked}");
    }

    /// Nor are values alike that a codec tells apart.
    #[test]
    fn values_a_codec_reads_apart_are_not_alike() {
        let of = |s: &str| from_snbt(s).unwrap();
        for (key, own, given, yes) in [
            ("damage", "0", "1b", false),
            ("max_stack_size", "16", "16.9d", true),
            ("fireworks", "{flight_duration:1b}", "{flight_duration:2b}", false),
            ("food", "{nutrition:2,saturation:0.4d}", "{nutrition:2b,saturation:0.4f}", true),
            ("food", "{nutrition:2,saturation:0.4d}", "{nutrition:2,saturation:0.5f}", false),
            ("attribute_modifiers", "[{amount:0.1d}]", "[{amount:0.1f}]", false),
            ("enchantment_glint_override", "1b", "7", true),
            ("repairable", "{items:\"#minecraft:planks\"}", "{items:\"#planks\"}", true),
            ("repairable", "{items:\"#minecraft:planks\"}", "{items:\"planks\"}", false),
            ("repairable", "{items:\"minecraft:planks\"}", "{items:[\"planks\"]}", true),
            ("use_remainder", "{id:\"minecraft:bowl\"}", "bowl", true),
            ("use_remainder", "{id:\"minecraft:bowl\"}", "{id:bowl,count:2}", false),
            ("pot_decorations", "{back:{id:\"minecraft:brick\"}}", "{back:{id:brick,components:{damage:1}}}", false),
            ("entity_data", "{id:\"minecraft:cow\"}", "{id:cow}", true),
            ("entity_data", "{id:\"minecraft:cow\",Age:1}", "{id:cow,Age:1b}", false),
            ("item_name", "{translate:\"a\"}", "{translate:\"minecraft:a\"}", false),
        ] {
            assert_eq!(alike(key, &of(own), &of(given)), yes, "{key} {own} {given}");
        }
    }

    /// Stacks inside a component come out as their codec writes them, whatever they were read from.
    #[test]
    fn stacks_inside_a_component_are_written_one_way() {
        let data = Arc::new(data());
        let sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        for (item, given, want) in [
            (
                "barrel",
                "{container:[{slot:2,item:stone},{slot:0,item:{id:barrel,count:1,components:{container:[{slot:0b,item:{id:stone,count:3b}}]}}}]}",
                r#"{"minecraft:container":[{slot:0,item:{id:"minecraft:barrel",components:{"minecraft:container":[{slot:0,item:{id:"minecraft:stone",count:3}}]}}},{slot:2,item:{id:"minecraft:stone"}}]}"#,
            ),
            (
                "crossbow",
                "{charged_projectiles:[{id:arrow,count:1}]}",
                r#"{"minecraft:charged_projectiles":[{id:"minecraft:arrow"}]}"#,
            ),
            (
                "bundle",
                "{bundle_contents:[{id:stone,count:2,components:{}}]}",
                r#"{"minecraft:bundle_contents":[{id:"minecraft:stone",count:2}]}"#,
            ),
        ] {
            let got = read(&sim, item, given).components.unwrap();
            assert_eq!(from_snbt(&got).unwrap(), from_snbt(want).unwrap(), "{item}");
        }
    }

    /// Other values stay, as does a component that is taken off and one the item has not.
    #[test]
    fn what_differs_from_the_item_stays() {
        let data = Arc::new(data());
        let sim = Sim::new(data.clone(), crate::Rules::detect(&data));
        for (item, components, left, max) in [
            ("writable_book", "{writable_book_content:{pages:[]}}", None, 1),
            ("writable_book", "{writable_book_content:{pages:[\"a\"]}}", Some("minecraft:writable_book_content"), 1),
            ("writable_book", "{\"!minecraft:writable_book_content\":{}}", Some("!minecraft:writable_book_content"), 1),
            ("stone", "{repair_cost:0,damage:3}", Some("minecraft:damage"), 64),
            ("stone", "{max_stack_size:16}", Some("minecraft:max_stack_size"), 16),
            ("stone", "{\"!max_stack_size\":{}}", Some("!minecraft:max_stack_size"), 1),
            ("stone", "{max_stack_size:64b}", None, 64),
            ("iron_sword", "{damage:0,enchantments:{}}", None, 1),
            ("iron_sword", "{damage:1,enchantments:{}}", Some("minecraft:damage"), 1),
            ("firework_rocket", "{fireworks:{flight_duration:1,explosions:[]}}", None, 64),
            ("firework_rocket", "{fireworks:{}}", Some("minecraft:fireworks"), 64),
            ("shulker_box", "{container:[]}", None, 1),
            ("decorated_pot", "{pot_decorations:{back:brick,left:brick,right:\"minecraft:brick\",front:brick}}", None, 64),
        ] {
            let st = read(&sim, item, components);
            let keys: Vec<String> = match st.components.as_deref().map(|c| from_snbt(c).unwrap()) {
                Some(Nbt::Compound(m)) => m.into_keys().collect(),
                _ => Vec::new(),
            };
            assert_eq!(keys, left.into_iter().collect::<Vec<_>>(), "{item} {components}");
            assert_eq!(st.max, max, "{item} {components}");
        }
    }
}

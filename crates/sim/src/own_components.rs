//! What an item has of itself. A stack keeps only how it differs (`PatchedDataComponentMap`): a
//! component set to the item's own value leaves the patch, as does one taken off that the item
//! never had. So stacks that are alike stay alike, however they came by their components.

use crate::Sim;
use crate::component_check::{empty_default, same};
use crate::living::component_removed;
use crate::loot::{component, nbt_int, short};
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

/// Ids without the namespace they have anyway.
fn plain(v: &Nbt) -> Nbt {
    match v {
        Nbt::String(s) => Nbt::String(s.strip_prefix("minecraft:").unwrap_or(s).to_string()),
        Nbt::List(l) => Nbt::List(l.iter().map(plain).collect()),
        Nbt::Compound(m) => Nbt::Compound(m.iter().map(|(k, v)| (k.clone(), plain(v))).collect()),
        other => other.clone(),
    }
}

/// Whether the codec of the component `key` reads two values as the same.
fn alike(key: &str, a: &Nbt, b: &Nbt) -> bool {
    let Ok(Nbt::Compound(defaults)) = from_snbt(field_defaults(short(key))) else { return same(&plain(a), &plain(b)) };
    let read = |v: &Nbt| {
        let mut v = plain(v);
        if let ("pot_decorations", Nbt::Compound(sides)) = (short(key), &mut v) {
            // `ItemStackTemplate.CODEC` takes the item alone as well.
            for side in sides.values_mut() {
                if let Nbt::Compound(m) = side
                    && let (1, Some(id)) = (m.len(), m.remove("id"))
                {
                    *side = id;
                }
            }
        }
        if let Nbt::Compound(m) = &mut v {
            m.retain(|k, v| defaults.get(k).is_none_or(|d| !close(d, v)));
        }
        v
    };
    same(&read(a), &read(b))
}

/// As [`same`], with a decimal written as a double or a float.
fn close(a: &Nbt, b: &Nbt) -> bool {
    let float = |v: &Nbt| match v {
        Nbt::Float(f) => Some(*f),
        Nbt::Double(d) => Some(*d as f32),
        _ => None,
    };
    same(a, b) || matches!((float(a), float(b)), (Some(x), Some(y)) if x == y)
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

    /// `PatchedDataComponentMap.fromPatch`: takes out of `patch` what changes nothing.
    pub(crate) fn settle_patch(&self, item: &str, patch: Map) -> Map {
        let full = |k: &str| if k.contains(':') { k.to_string() } else { format!("minecraft:{k}") };
        patch
            .into_iter()
            .map(|(k, v)| match k.strip_prefix('!') {
                Some(gone) => (format!("!{}", full(gone)), v),
                None => (full(&k), v),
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

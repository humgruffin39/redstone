//! `Validatable.validate`: whether an element that a command names asks only for what the command's
//! context gives.

use crate::loot::short;
use rdk_core::data::GameData;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Element {
    Table,
    Entry,
    Modifier,
    Condition,
    Int,
    Float,
    Slots,
}

/// Reports errors only, as the game's warnings change nothing.
struct Check<'a> {
    data: &'a GameData,
    /// The parameters besides `ORIGIN` and `THIS_ENTITY`, by their JSON names.
    gives: &'a [&'a str],
    visited: Vec<(Element, &'a str)>,
}

/// Whether `v` has no error in a context that gives an origin, maybe an entity, and `gives`.
pub(crate) fn fits(data: &GameData, kind: Element, v: &Value, gives: &[&str]) -> bool {
    Check { data, gives, visited: Vec::new() }.held(kind, Some(v))
}

fn full(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") }
}

fn type_of(v: &Value) -> &str {
    v.get("type").and_then(Value::as_str).map_or("", short)
}

fn items<'v>(v: &'v Value, key: &str) -> impl Iterator<Item = &'v Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

impl<'a> Check<'a> {
    fn has(&self, param: &str) -> bool {
        matches!(param, "this" | "origin") || self.gives.contains(&param)
    }

    fn registered(&self, kind: Element, id: &str) -> Option<&'a Value> {
        match kind {
            Element::Table => self.data.loot_tables.get(id),
            Element::Modifier => self.data.item_modifiers.get(id),
            Element::Condition => self.data.predicates.get(id),
            Element::Int => self.data.context_int_providers.get(id),
            Element::Float => self.data.context_float_providers.get(id),
            Element::Entry | Element::Slots => None,
        }
    }

    /// An element inside itself is an error.
    fn held(&mut self, kind: Element, v: Option<&'a Value>) -> bool {
        match v {
            None => true,
            Some(Value::Array(all)) => all.iter().all(|v| self.held(kind, Some(v))),
            Some(Value::String(id)) => {
                let entered = (kind, id.as_str());
                if self.visited.contains(&entered) {
                    return false;
                }
                self.visited.push(entered);
                let good = match id.strip_prefix('#') {
                    Some(tag) if kind == Element::Table => {
                        let tables = self.data.registry_tags.get("minecraft:loot_table").and_then(|m| m.get(tag));
                        tables.into_iter().flatten().all(|t| self.id(kind, t))
                    }
                    Some(_) => true,
                    None => self.registered(kind, &full(id)).is_none_or(|v| self.element(kind, v)),
                };
                self.visited.pop();
                good
            }
            Some(v) => self.element(kind, v),
        }
    }

    fn id(&mut self, kind: Element, id: &'a str) -> bool {
        if self.visited.contains(&(kind, id)) {
            return false;
        }
        self.visited.push((kind, id));
        let good = self.registered(kind, id).is_none_or(|v| self.element(kind, v));
        self.visited.pop();
        good
    }

    fn element(&mut self, kind: Element, v: &'a Value) -> bool {
        match kind {
            Element::Table => {
                items(v, "pools").all(|p| {
                    self.when_it_can_pass(p, |s| {
                        s.held(Element::Modifier, p.get("modifier"))
                            && s.held(Element::Entry, p.get("entries"))
                            && s.held(Element::Int, p.get("rolls"))
                            && s.held(Element::Float, p.get("bonus_rolls"))
                    })
                }) && self.held(Element::Modifier, v.get("modifier"))
            }
            Element::Entry => self.entry(v),
            Element::Modifier => self.when_it_can_pass(v, |s| s.modifier(v)),
            Element::Condition => self.condition(v),
            Element::Int | Element::Float => self.number(kind, v),
            Element::Slots => match type_of(v) {
                "slot_range" => self.has(v.get("source").and_then(Value::as_str).unwrap_or("container")),
                _ => self.held(Element::Slots, v.get("slot_source")) && self.held(Element::Slots, v.get("terms")),
            },
        }
    }

    /// Checks `rest` only if the condition can pass.
    fn when_it_can_pass(&mut self, v: &'a Value, rest: impl FnOnce(&mut Self) -> bool) -> bool {
        let condition = v.get("condition");
        self.held(Element::Condition, condition)
            && (condition.is_some_and(|c| self.constant(c) == Some(false)) || rest(self))
    }

    /// The game checks the modifier of a single entry again even when the entry cannot pass.
    fn entry(&mut self, v: &'a Value) -> bool {
        self.when_it_can_pass(v, |s| s.held(Element::Modifier, v.get("modifier")))
            && match type_of(v) {
                "alternatives" | "group" | "sequence" => self.held(Element::Entry, v.get("children")),
                kind => {
                    self.held(Element::Modifier, v.get("modifier"))
                        && (kind != "loot_table" || self.held(Element::Table, v.get("value")))
                        && (kind != "slots" || self.held(Element::Slots, v.get("slot_source")))
                }
            }
    }

    fn modifier(&mut self, v: &'a Value) -> bool {
        let source = |key: &str| v.get(key).and_then(Value::as_str);
        match type_of(v) {
            "sequence" => self.held(Element::Modifier, v.get("functions")),
            "filtered" => ["on_pass", "on_fail"].iter().all(|k| self.held(Element::Modifier, v.get(*k))),
            "modify_contents" => self.held(Element::Modifier, v.get("modifier")),
            "set_contents" => self.held(Element::Entry, v.get("entries")),
            "copy_state" => self.has("block_state"),
            "apply_bonus" => self.has("tool"),
            "copy_components" | "copy_name" => source("source").is_none_or(|p| self.has(p)),
            "fill_player_head" | "set_name" | "set_lore" => source("entity").is_none_or(|p| self.has(p)),
            // Also written as the bare target. A storage asks for nothing.
            "copy_custom_data" => {
                let from = v.get("source");
                let target = from.and_then(|s| s.as_str().or_else(|| s.get("target").and_then(Value::as_str)));
                target.is_none_or(|p| self.has(p))
            }
            "enchanted_count_increase" => self.has("attacker") && self.held(Element::Float, v.get("count")),
            "enchant_randomly" | "enchant_with_levels" => {
                let costs = v.get("include_additional_cost_component").and_then(Value::as_bool) == Some(true);
                (!costs || self.has("additional_cost")) && self.held(Element::Int, v.get("levels"))
            }
            "set_count" => self.held(Element::Int, v.get("count")),
            "limit_count" => v.get("limit").is_none_or(|l| self.bounds(Element::Int, l)),
            "set_damage" => self.held(Element::Float, v.get("damage")),
            "set_ominous_bottle_amplifier" => self.held(Element::Int, v.get("amplifier")),
            "set_random_dyes" => self.held(Element::Int, v.get("number_of_dyes")),
            "set_attributes" => items(v, "modifiers").all(|m| self.held(Element::Float, m.get("amount"))),
            "set_stew_effect" => items(v, "effects").all(|e| self.held(Element::Int, e.get("duration"))),
            "set_enchantments" => {
                let levels = v.get("enchantments").and_then(Value::as_object);
                levels.into_iter().flat_map(|m| m.values()).all(|n| self.held(Element::Int, Some(n)))
            }
            "set_custom_model_data" => [("floats", Element::Float), ("colors", Element::Int)]
                .iter()
                .all(|(k, kind)| self.held(*kind, v.get(*k).and_then(|f| f.get("values")))),
            _ => true,
        }
    }

    fn bounds(&mut self, kind: Element, v: &'a Value) -> bool {
        self.held(kind, v.get("min")) && self.held(kind, v.get("max"))
    }

    /// Two bounds or one number.
    fn range(&mut self, kind: Element, v: Option<&'a Value>) -> bool {
        match v {
            Some(v) if v.is_object() && v.get("type").is_none() => self.bounds(kind, v),
            v => self.held(kind, v),
        }
    }

    /// A condition that lacks what it asks for never passes, which is no error.
    fn condition(&mut self, v: &'a Value) -> bool {
        match type_of(v) {
            "all_of" | "any_of" => self.held(Element::Condition, v.get("terms")),
            "inverted" => self.held(Element::Condition, v.get("term")),
            "int_value_check" => self.held(Element::Int, v.get("value")) && self.range(Element::Int, v.get("test")),
            "float_value_check" => {
                self.held(Element::Float, v.get("value")) && self.range(Element::Float, v.get("test"))
            }
            "time_check" => self.range(Element::Int, v.get("value")),
            "entity_scores" => {
                let scores = v.get("scores").and_then(Value::as_object);
                scores.into_iter().flat_map(|m| m.values()).all(|r| self.range(Element::Int, Some(r)))
            }
            _ => true,
        }
    }

    /// The recursion ends because [`Check::held`] has refused ids inside themselves.
    fn constant(&self, v: &'a Value) -> Option<bool> {
        let all = |terms: &'a [Value]| {
            let mut found = terms.iter().map(|t| self.constant(t));
            if found.clone().any(|t| t == Some(false)) {
                Some(false)
            } else {
                found.all(|t| t == Some(true)).then_some(true)
            }
        };
        let asks = |params: &[&str]| if params.iter().all(|p| self.has(p)) { None } else { Some(false) };
        let entity = || asks(&[v.get("entity").and_then(Value::as_str).unwrap_or("this")]);
        if let Value::String(id) = v {
            return self.registered(Element::Condition, &full(id)).and_then(|c| self.constant(c));
        }
        if let Value::Array(terms) = v {
            return all(terms);
        }
        let terms = v.get("terms").and_then(Value::as_array).map_or(&[] as &[Value], Vec::as_slice);
        match type_of(v) {
            "all_of" => all(terms),
            "any_of" => {
                let mut found = terms.iter().map(|t| self.constant(t));
                if found.clone().any(|t| t == Some(true)) {
                    Some(true)
                } else {
                    found.all(|t| t == Some(false)).then_some(false)
                }
            }
            "inverted" => v.get("term").and_then(|t| self.constant(t)).map(|c| !c),
            "survives_explosion" if !self.has("explosion_radius") => Some(true),
            "damage_source_properties" => asks(&["damage_source"]),
            "enchantment_active_check" => asks(&["enchantment_active"]),
            "entity_scores" | "entity_properties" => entity(),
            "killed_by_player" => asks(&["attacking_player"]),
            "match_tool" => asks(&["tool"]),
            "match_block" if ["nbt", "components", "predicates"].iter().any(|k| v.get(*k).is_some()) => {
                asks(&["block_state", "block_entity"])
            }
            "match_block" => asks(&["block_state"]),
            _ => None,
        }
    }

    fn number(&mut self, kind: Element, v: &'a Value) -> bool {
        match type_of(v) {
            "enchantment_level" => self.has("enchantment_level"),
            "from_int" => self.held(Element::Int, v.get("input")),
            "from_float" => self.held(Element::Float, v.get("input")),
            "binomial" => self.held(Element::Int, v.get("n")) && self.held(Element::Float, v.get("p")),
            "weighted_list" => items(v, "distribution").all(|e| self.held(kind, e.get("data"))),
            "conditional" => {
                let condition = v.get("condition");
                if !self.held(Element::Condition, condition) {
                    return false;
                }
                let always = condition.and_then(|c| self.constant(c));
                (always == Some(false) || self.held(kind, v.get("on_true")))
                    && (always == Some(true) || self.held(kind, v.get("on_false")))
            }
            "number_dispatcher" => {
                items(v, "cases").all(|c| self.when_it_can_pass(c, |s| s.held(kind, c.get("value"))))
                    && self.held(kind, v.get("default"))
            }
            "score" => {
                let target = v.get("target");
                let entity = target.and_then(|t| t.as_str().or_else(|| t.get("target").and_then(Value::as_str)));
                entity.is_none_or(|p| self.has(p)) && self.held(kind, v.get("fallback"))
            }
            _ => ["input", "inputs", "left", "right", "base", "exponent", "min", "max", "fallback"]
                .iter()
                .all(|k| self.held(kind, v.get(*k))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data() -> GameData {
        let mut data = rdk_core::standard::fresh();
        let round = json!({ "type": "minecraft:inverted", "term": "t:round" });
        data.predicates.insert("t:round".into(), round);
        let nested = |id: &str| json!({ "pools": [{ "rolls": 1, "entries": [{ "type": "minecraft:loot_table", "value": id }] }] });
        data.loot_tables.insert("t:itself".into(), nested("t:itself"));
        data.loot_tables.insert("t:chest".into(), nested("minecraft:chests/simple_dungeon"));
        data
    }

    #[test]
    fn an_element_may_ask_only_for_what_the_context_has() {
        let data = data();
        let tool = json!({ "type": "minecraft:apply_bonus", "enchantment": "minecraft:fortune", "formula": "minecraft:ore_drops" });
        let attacker =
            json!({ "type": "minecraft:enchanted_count_increase", "enchantment": "minecraft:looting", "count": 1 });
        let level = json!({ "type": "minecraft:enchantment_level", "amount": 1.0 });
        let set = json!({ "type": "minecraft:set_count", "count": { "type": "minecraft:from_float", "input": level } });
        for (kind, v, asks) in [
            (Element::Modifier, tool.clone(), "tool"),
            (Element::Modifier, json!([{ "type": "minecraft:discard" }, tool]), "tool"),
            (Element::Modifier, attacker, "attacker"),
            (Element::Modifier, set, "enchantment_level"),
            (Element::Modifier, json!({ "type": "minecraft:copy_name", "source": "block_entity" }), "block_entity"),
            (
                Element::Int,
                json!({ "type": "minecraft:score", "target": "target_entity", "score": "a" }),
                "target_entity",
            ),
        ] {
            assert!(!fits(&data, kind, &v, &[]), "{v}");
            assert!(fits(&data, kind, &v, &[asks]), "{v}");
        }
        assert!(fits(&data, Element::Modifier, &json!({ "type": "minecraft:copy_name", "source": "this" }), &[]));
        assert!(fits(&data, Element::Int, &json!(3), &[]));
    }

    #[test]
    fn what_a_condition_never_lets_through_is_not_looked_at() {
        let data = data();
        let bonus = |condition: Value| json!({ "type": "minecraft:apply_bonus", "enchantment": "minecraft:fortune", "formula": "minecraft:ore_drops", "condition": condition });
        let by_player = json!({ "type": "minecraft:killed_by_player" });
        let not = |c: &Value| json!({ "type": "minecraft:inverted", "term": c });
        let any = |c: &[&Value]| json!({ "type": "minecraft:any_of", "terms": c });
        let survives = json!({ "type": "minecraft:survives_explosion" });
        let chance = json!({ "type": "minecraft:random_chance", "chance": 0.5 });
        for (condition, good) in [
            (by_player.clone(), true),
            (not(&by_player), false),
            (not(&survives), true),
            (any(&[&by_player, &by_player]), true),
            (any(&[&by_player, &chance]), false),
            (json!({ "type": "minecraft:all_of", "terms": [chance, by_player] }), true),
        ] {
            assert_eq!(fits(&data, Element::Modifier, &bonus(condition.clone()), &[]), good, "{condition}");
        }
        assert!(fits(&data, Element::Condition, &by_player, &[]));
    }

    #[test]
    fn tables_are_followed_by_their_ids() {
        let data = data();
        assert!(!fits(&data, Element::Table, &json!("t:itself"), &[]));
        assert!(!fits(&data, Element::Condition, &json!("t:round"), &[]));
        assert!(fits(&data, Element::Table, &json!("t:chest"), &[]));
        assert!(!fits(&data, Element::Table, &json!("minecraft:blocks/coal_ore"), &[]));
        assert!(fits(&data, Element::Table, &json!("minecraft:blocks/coal_ore"), &["tool"]));
        assert!(!fits(&data, Element::Table, &json!("minecraft:entities/zombie"), &["tool"]));
        assert!(fits(&data, Element::Table, &json!("minecraft:gameplay/fishing"), &["tool"]));
    }
}

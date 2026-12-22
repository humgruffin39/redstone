//! Component predicates (`net.minecraft.core.component.predicates`): what a condition asks of the
//! components of an item, a block entity or an entity.

use crate::Sim;
use crate::enchant::in_range;
use crate::living::EffectInstance;
use crate::loot::{nbt_int, nbt_subset, short, text};
use crate::world::Stack;
use rdk_core::brewing::json_to_nbt;
use rdk_core::nbt::{Nbt, from_snbt};
use serde_json::Value;

/// `DataComponents.COMMON_ITEM_COMPONENTS`: what every item but air carries by default.
pub(crate) const COMMON: &[&str] = &[
    "max_stack_size",
    "lore",
    "enchantments",
    "repair_cost",
    "use_effects",
    "attribute_modifiers",
    "rarity",
    "break_sound",
    "tooltip_display",
    "attack_animation",
    "interact_animation",
];

/// The component of an item's own that is empty by default (`Items`), where the game data does not
/// give it.
pub(crate) fn empty_default(item: &str, key: &str) -> Option<Nbt> {
    let item = short(item);
    let bundle = item == "bundle" || item.ends_with("_bundle");
    let list = || Some(Nbt::List(Vec::new()));
    let map = || Some(Nbt::Compound(Default::default()));
    match short(key) {
        "container" => {
            let holds = matches!(
                item,
                "chest"
                    | "trapped_chest"
                    | "chiseled_bookshelf"
                    | "decorated_pot"
                    | "furnace"
                    | "blast_furnace"
                    | "smoker"
                    | "hopper"
                    | "dispenser"
                    | "dropper"
                    | "crafter"
                    | "brewing_stand"
                    | "barrel"
                    | "campfire"
                    | "soul_campfire"
            ) || item.ends_with("_shelf")
                || item.ends_with("shulker_box");
            holds.then(list).flatten()
        }
        "bundle_contents" if bundle => list(),
        "charged_projectiles" if item == "crossbow" => list(),
        "bees" if matches!(item, "beehive" | "bee_nest") => list(),
        "banner_patterns" if item.ends_with("_banner") || item == "shield" => list(),
        "potion_contents" if matches!(item, "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow") => map(),
        "writable_book_content" if item == "writable_book" => map(),
        "stored_enchantments" if item == "enchanted_book" => map(),
        "map_decorations" if item == "filled_map" => map(),
        "bucket_entity_data" if item.ends_with("_bucket") && !matches!(item, "water_bucket" | "lava_bucket" | "milk_bucket" | "powder_snow_bucket") => {
            map()
        }
        "fireworks" if item == "firework_rocket" => {
            Some(Nbt::Compound([("flight_duration".to_string(), Nbt::Byte(1))].into()))
        }
        _ => None,
    }
}

/// The components [`empty_default`] knows.
const EMPTY_DEFAULTS: &[&str] = &[
    "container",
    "bundle_contents",
    "charged_projectiles",
    "bees",
    "banner_patterns",
    "potion_contents",
    "writable_book_content",
    "stored_enchantments",
    "map_decorations",
    "bucket_entity_data",
    "fireworks",
];

/// What the components belong to, as far as it says which ones the simulator cannot see.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holder {
    Item,
    BlockEntity,
    Entity,
}

fn field<'a>(v: &'a Nbt, k: &str) -> Option<&'a Nbt> {
    match v {
        Nbt::Compound(m) => m.get(k),
        _ => None,
    }
}

fn string(v: Option<&Nbt>) -> Option<&str> {
    match v {
        Some(Nbt::String(s)) => Some(s),
        _ => None,
    }
}

fn double(v: &Nbt) -> Option<f64> {
    match v {
        Nbt::Double(d) => Some(*d),
        Nbt::Float(f) => Some(*f as f64),
        other => nbt_int(other).map(|n| n as f64),
    }
}

/// The items of a list, or none.
fn list(v: Option<&Nbt>) -> Vec<Nbt> {
    match v {
        Some(Nbt::List(l)) => l.clone(),
        _ => Vec::new(),
    }
}

/// Whether two values are the same once a codec has read them: numbers by value.
pub(crate) fn same(a: &Nbt, b: &Nbt) -> bool {
    match (a, b) {
        (Nbt::Compound(x), Nbt::Compound(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Nbt::List(x), Nbt::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w)),
        _ => a == b || matches!((double(a), double(b)), (Some(x), Some(y)) if x == y),
    }
}

/// The text of `Filterable.raw`: a page is a plain value or `{raw, filtered}`.
fn raw(v: &Nbt) -> &Nbt {
    field(v, "raw").unwrap_or(v)
}

/// `MobEffectInstancePredicate.matches`.
pub(crate) fn effect_matches(want: &Value, e: &EffectInstance) -> bool {
    let flag = |k: &str, have: bool| want.get(k).and_then(Value::as_bool).is_none_or(|w| w == have);
    want.get("amplifier").is_none_or(|a| in_range(a, e.amplifier as f64))
        && want.get("duration").is_none_or(|d| in_range(d, e.duration as f64))
        && flag("ambient", e.ambient)
        && flag("visible", e.visible)
}

/// `CollectionPredicate.test`, with `check` testing one element.
fn collection<T>(p: Option<&Value>, have: &[T], mut check: impl FnMut(&Value, &T) -> bool) -> bool {
    let Some(p) = p else { return true };
    let all = |k: &str| p.get(k).and_then(Value::as_array).into_iter().flatten();
    // `CollectionContentsPredicate`: each test finds an element, `CollectionCountsPredicate`: a
    // count of them.
    all("contains").all(|t| have.iter().any(|h| check(t, h)))
        && all("count").all(|c| {
            let Some(t) = c.get("test") else { return false };
            let n = have.iter().filter(|h| check(t, h)).count();
            c.get("count").is_none_or(|w| in_range(w, n as f64))
        })
        && p.get("size").is_none_or(|w| in_range(w, have.len() as f64))
}

/// `FireworkExplosionPredicate.FireworkPredicate.test`.
fn explosion_matches(want: &Value, have: &Nbt) -> bool {
    let flag = |k: &str| {
        let on = field(have, k).and_then(nbt_int).is_some_and(|n| n != 0);
        want.get(k).and_then(Value::as_bool).is_none_or(|w| w == on)
    };
    let shape = string(field(have, "shape")).unwrap_or("small_ball");
    want.get("shape").and_then(Value::as_str).is_none_or(|w| w == shape) && flag("has_twinkle") && flag("has_trail")
}

impl Sim {
    /// The components of a stack (`ItemStack.getComponents`): its own over those of its item that
    /// the simulator knows. A component taken off (`!id`) is gone.
    pub(crate) fn stack_components(&self, st: &Stack) -> Vec<(String, Nbt)> {
        let own = match st.components.as_deref().map(from_snbt) {
            Some(Ok(Nbt::Compound(m))) => m,
            _ => Default::default(),
        };
        let info = self.p.data.item(&st.item);
        let mut out: Vec<(String, Nbt)> =
            info.into_iter().flat_map(|i| &i.components).map(|(k, v)| (k.clone(), json_to_nbt(v))).collect();
        for k in EMPTY_DEFAULTS.iter().filter(|k| !info.is_some_and(|i| i.components.contains_key(&format!("minecraft:{k}")))) {
            out.extend(empty_default(&st.item, k).map(|v| (format!("minecraft:{k}"), v)));
        }
        if let Some(max) = info.map(|i| i.max_damage).filter(|m| *m > 0) {
            out.push(("minecraft:max_damage".into(), Nbt::Int(max)));
            out.push(("minecraft:damage".into(), Nbt::Int(0)));
        }
        out.retain(|(k, _)| {
            !own.keys().any(|o| short(o) == short(k) || o.strip_prefix('!').is_some_and(|o| short(o) == short(k)))
        });
        out.extend(own.into_iter().filter(|(k, _)| !k.starts_with('!')));
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// A `HolderSet` contains `id`; `None` for a tag the game data does not have.
    fn holder_set_has(&self, set: &Value, registry: &str, id: &str, unknown: &mut Vec<String>) -> bool {
        if let Value::String(s) = set
            && let Some(tag) = s.strip_prefix('#')
            && self.p.data.registry_tag(registry, tag).is_empty()
        {
            unknown.push(format!("the {} tag {tag}, which is empty or not in the game data", short(registry)));
            return false;
        }
        self.holder_list(Some(set), registry).iter().any(|w| short(w) == short(id))
    }

    /// `DataComponentMatchers.test`: the exact `components` of `p`, then its `predicates`, against
    /// the components `have`.
    pub(crate) fn components_match(
        &self,
        p: &Value,
        have: &[(String, Nbt)],
        holder: Holder,
        unknown: &mut Vec<String>,
    ) -> bool {
        let get = |k: &str| have.iter().find(|(n, _)| short(n) == short(k)).map(|(_, v)| v);
        // `DataComponentExactPredicate`: each component equal to the one given.
        for (k, v) in p.get("components").and_then(Value::as_object).into_iter().flatten() {
            match get(k) {
                Some(h) if same(h, &json_to_nbt(v)) => {}
                Some(_) => return false,
                None => {
                    if holder == Holder::Entity || (holder == Holder::Item && COMMON.contains(&short(k))) {
                        unknown.push(format!("the default component {}", short(k)));
                    }
                    return false;
                }
            }
        }
        let preds = p.get("predicates").and_then(Value::as_object);
        preds.into_iter().flatten().all(|(k, v)| self.component_predicate(short(k), v, get(k), &get, holder, unknown))
    }

    /// One `DataComponentPredicate`, `have` being the component of its own name.
    fn component_predicate<'a>(
        &self,
        kind: &str,
        want: &Value,
        have: Option<&'a Nbt>,
        get: &dyn Fn(&str) -> Option<&'a Nbt>,
        holder: Holder,
        unknown: &mut Vec<String>,
    ) -> bool {
        // These two have a default of their own on every item.
        match kind {
            "enchantments" | "stored_enchantments" => {
                let applied: Vec<(String, i32)> = match have {
                    // Older data nests them as `{levels: {id: level}}`.
                    Some(Nbt::Compound(m)) => {
                        let m = match m.get("levels") {
                            Some(Nbt::Compound(l)) => l,
                            _ => m,
                        };
                        m.iter().filter_map(|(k, v)| Some((k.clone(), nbt_int(v)?))).filter(|(_, l)| *l > 0).collect()
                    }
                    None if holder != Holder::Item || kind == "stored_enchantments" => return false,
                    _ => Vec::new(),
                };
                return self.enchantments_check(want, &applied);
            }
            // `NbtPredicate.matches(DataComponentGetter)`: with no custom data, an empty tag.
            "custom_data" => {
                let tag = match want {
                    Value::String(s) => from_snbt(s).ok(),
                    other => Some(json_to_nbt(other)),
                };
                let none = Nbt::Compound(Default::default());
                return tag.is_some_and(|w| nbt_subset(&w, have.unwrap_or(&none)));
            }
            _ => {}
        }
        let Some(have) = have else {
            // `AnyValue` and the rest fail with no such component; what every item has but the
            // game data does not show is a note away from a plain no.
            if holder == Holder::Item && COMMON.contains(&kind) {
                return match kind {
                    "attribute_modifiers" => collection(want.get("modifiers"), &[] as &[Nbt], |_, _| false),
                    _ => true,
                };
            }
            if holder == Holder::Entity {
                unknown.push(format!("an entity's component {kind}"));
            }
            return false;
        };
        let opt = |k: &str| want.get(k).and_then(Value::as_str);
        let stacks = |l: Vec<Nbt>| -> Vec<Stack> { l.iter().filter_map(|n| self.stack_from_nbt(n)).collect() };
        match kind {
            // `DamagePredicate`: the damage, and what is left of the durability.
            "damage" => {
                let dmg = nbt_int(have).unwrap_or(0) as f64;
                let max = get("max_damage").and_then(nbt_int).unwrap_or(0) as f64;
                want.get("durability").is_none_or(|w| in_range(w, max - dmg))
                    && want.get("damage").is_none_or(|w| in_range(w, dmg))
            }
            // `PotionsPredicate`.
            "potion_contents" => {
                let potion = match have {
                    Nbt::String(s) => Some(s.as_str()),
                    v => string(field(v, "potion")),
                };
                if let Some(set) = want.get("potions")
                    && !potion.is_some_and(|p| self.holder_set_has(set, "minecraft:potion", p, unknown))
                {
                    return false;
                }
                let holder = [("minecraft:potion_contents".to_string(), have.clone())].into_iter().collect();
                let snbt = rdk_core::nbt::to_snbt(&Nbt::Compound(holder));
                let effects = crate::shooter::potion_effects(&Stack {
                    item: "minecraft:potion".into(),
                    count: 1,
                    max: 1,
                    components: Some(snbt),
                });
                // `MobEffectsPredicate.test`: the effect is named and matches.
                collection(want.get("effects"), &effects, |t, e| {
                    t.as_object().is_some_and(|m| {
                        m.iter().any(|(id, w)| short(id) == short(e.id) && effect_matches(w, e))
                    })
                })
            }
            // `ItemContainerContents.nonEmptyItems`.
            "container" => {
                let l = list(Some(have)).iter().filter_map(|e| field(e, "item").cloned()).collect();
                collection(want.get("items"), &stacks(l), |t, s| self.item_check(t, Some(s), unknown))
            }
            "bundle_contents" => {
                collection(want.get("items"), &stacks(list(Some(have))), |t, s| self.item_check(t, Some(s), unknown))
            }
            "firework_explosion" => explosion_matches(want, have),
            "fireworks" => {
                let l = list(field(have, "explosions"));
                let flight = field(have, "flight_duration").and_then(nbt_int).unwrap_or(0);
                collection(want.get("explosions"), &l, explosion_matches)
                    && want.get("flight_duration").is_none_or(|w| in_range(w, flight as f64))
            }
            "writable_book_content" => collection(want.get("pages"), &list(field(have, "pages")), |t, page| {
                string(Some(raw(page))) == t.as_str()
            }),
            "written_book_content" => {
                let title = field(have, "title").map(raw);
                let generation = field(have, "generation").and_then(nbt_int).unwrap_or(0);
                let resolved = field(have, "resolved").and_then(nbt_int).is_some_and(|n| n != 0);
                opt("author").is_none_or(|w| string(field(have, "author")) == Some(w))
                    && opt("title").is_none_or(|w| string(title) == Some(w))
                    && want.get("generation").is_none_or(|w| in_range(w, generation as f64))
                    && want.get("resolved").and_then(Value::as_bool).is_none_or(|w| w == resolved)
                    && collection(want.get("pages"), &list(field(have, "pages")), |t, page| {
                        same(raw(page), &json_to_nbt(t))
                    })
            }
            "attribute_modifiers" => collection(want.get("modifiers"), &list(Some(have)), |t, m| {
                let is = |k: &str, w: &Value| string(field(m, k)).is_some_and(|h| short(h) == short(&text(w)));
                t.get("attribute").is_none_or(|w| {
                    string(field(m, "type")).is_some_and(|h| self.holder_set_has(w, "minecraft:attribute", h, unknown))
                }) && t.get("id").is_none_or(|w| is("id", w))
                    && t.get("amount").is_none_or(|w| {
                        field(m, "amount").and_then(double).is_some_and(|a| in_range(w, a))
                    })
                    && t.get("operation").is_none_or(|w| is("operation", w))
                    && t.get("slot").is_none_or(|w| string(field(m, "slot")).unwrap_or("any") == text(w))
            }),
            "trim" => [("material", "minecraft:trim_material"), ("pattern", "minecraft:trim_pattern")].iter().all(
                |(k, registry)| {
                    want.get(k).is_none_or(|w| {
                        string(field(have, k)).is_some_and(|h| self.holder_set_has(w, registry, h, unknown))
                    })
                },
            ),
            "jukebox_playable" => want.get("song").is_none_or(|w| {
                string(Some(have)).is_some_and(|h| self.holder_set_has(w, "minecraft:jukebox_song", h, unknown))
            }),
            "villager/variant" => {
                string(Some(have)).is_some_and(|h| self.holder_set_has(want, "minecraft:villager_type", h, unknown))
            }
            // `AnyValue`, by a component's own id: there is one.
            _ => true,
        }
    }

    /// `BlockPredicate.matchesBlockEntity`: the `nbt` of `p` against the block entity as saved,
    /// then its component predicates.
    pub(crate) fn block_entity_matches(
        &self,
        p: &Value,
        be: Option<&crate::world::BlockEntity>,
        s: rdk_core::data::StateId,
        pos: rdk_core::Pos,
        unknown: &mut Vec<String>,
    ) -> bool {
        if let Some(w) = p.get("nbt") {
            let tag = match w {
                Value::String(t) => from_snbt(t).ok(),
                other => Some(json_to_nbt(other)),
            };
            let (Some(be), Some(tag)) = (be, tag) else { return false };
            if !nbt_subset(&tag, &self.saved_block_entity(be, s, pos)) {
                return false;
            }
        }
        let asks = |k: &str| p.get(k).and_then(Value::as_object).is_some_and(|m| !m.is_empty());
        if !asks("components") && !asks("predicates") {
            return true;
        }
        be.is_some_and(|be| self.components_match(p, &self.be_components(be, Some(s)), Holder::BlockEntity, unknown))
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
        Sim::new(data.clone(), crate::Rules::detect(&data))
    }

    #[test]
    fn a_collection_counts_what_passes_a_test() {
        let is = |t: &Value, h: &i32| t.as_i64() == Some(*h as i64);
        let run = |p: Value| collection(Some(&p), &[1, 1, 2], is);
        assert!(run(json!({ "contains": [1, 2] })));
        assert!(!run(json!({ "contains": [1, 3] })));
        assert!(run(json!({ "count": [{ "test": 1, "count": 2 }, { "test": 3, "count": 0 }] })));
        assert!(!run(json!({ "count": [{ "test": 1, "count": { "min": 3 } }] })));
        assert!(run(json!({ "size": { "min": 3 } })) && !run(json!({ "size": 2 })));
    }

    #[test]
    fn item_predicates_look_into_components() {
        let sim = new_sim();
        let check = |item: &str, components: &str, p: Value| {
            let mut st = sim.loot_stack(item, 1);
            st.components = (!components.is_empty()).then(|| components.to_string());
            let mut unknown = Vec::new();
            let ok = sim.item_check(&json!({ "predicates": p }), Some(&st), &mut unknown);
            assert_eq!(unknown, Vec::<String>::new());
            ok
        };
        let full = r#"{"minecraft:container":[{slot:3,item:{id:"minecraft:egg",count:2}}]}"#;
        let eggs = json!({ "container": { "items": { "contains": [{ "items": "minecraft:egg", "count": 2 }], "size": 1 } } });
        assert!(check("minecraft:chest", full, eggs.clone()));
        assert!(!check("minecraft:chest", "", eggs));
        assert!(check("minecraft:chest", "", json!({ "container": { "items": { "size": 0 } } })));
        // Only an item with the component passes at all.
        assert!(!check("minecraft:stone", "", json!({ "container": {} })));
        // Swiftness has a duration of 3600 ticks (`Potions.SWIFTNESS`).
        let swift = r#"{"minecraft:potion_contents":{potion:"minecraft:swiftness"}}"#;
        let p = |min: i32| json!({ "potion_contents": { "effects": { "contains": [{ "minecraft:speed": { "duration": { "min": min } } }] } } });
        assert!(check("minecraft:potion", swift, p(3600)) && !check("minecraft:potion", swift, p(3601)));
        let book = r#"{"minecraft:written_book_content":{title:{raw:"T"},author:"A",pages:[{raw:"x"}]}}"#;
        assert!(check("minecraft:written_book", book, json!({ "written_book_content": { "title": "T", "generation": 0, "pages": { "contains": ["x"] } } })));
        assert!(!check("minecraft:written_book", book, json!({ "written_book_content": { "author": "B" } })));
        // Any other id asks only that the component is there.
        assert!(check("minecraft:leather_boots", r#"{"minecraft:dyed_color":255}"#, json!({ "minecraft:dyed_color": {} })));
        assert!(!check("minecraft:leather_boots", "", json!({ "minecraft:dyed_color": {} })));
        // An undamaged sword has a damage of 0 and all 250 of its durability.
        assert!(check("minecraft:iron_sword", "", json!({ "damage": { "damage": 0, "durability": 250 } })));
        assert!(!check("minecraft:stone", "", json!({ "damage": {} })));
    }

    #[test]
    fn a_block_predicate_reads_the_block_entity_as_saved() {
        let mut sim = new_sim();
        let pos = rdk_core::Pos::new(1, 2, 3);
        let s = sim.p.data.block_index("minecraft:barrel").map(|b| sim.p.default_of(b)).unwrap();
        sim.put(pos, s);
        assert!(sim.block_predicate_at(&json!({ "blocks": "minecraft:barrel", "nbt": "{id:\"minecraft:barrel\",Items:[]}" }), pos));
        assert!(!sim.block_predicate_at(&json!({ "nbt": "{Lock:\"x\"}" }), pos));
        assert!(sim.block_predicate_at(&json!({ "predicates": { "container": { "items": { "size": 0 } } } }), pos));
        assert!(!sim.block_predicate_at(&json!({ "nbt": "{}" }), pos.below()));
    }

    #[test]
    fn a_place_is_tested_for_its_biome_and_for_smoke() {
        let mut sim = new_sim();
        let at = [0.5, 5.0, 0.5];
        assert!(sim.location_predicate(&json!({ "biomes": ["minecraft:desert", "minecraft:plains"] }), at));
        assert!(!sim.location_predicate(&json!({ "biomes": "minecraft:desert" }), at));
        // `CampfireBlock.isSmokeyPos`: a lit campfire up to five blocks below.
        assert!(sim.location_predicate(&json!({ "smokey": false }), at));
        let fire = sim.p.data.block_index("minecraft:campfire").map(|b| sim.p.default_of(b)).unwrap();
        sim.put(rdk_core::Pos::new(0, 0, 0), fire);
        assert!(sim.location_predicate(&json!({ "smokey": true }), at));
        assert!(!sim.location_predicate(&json!({ "smokey": true }), [0.5, 6.0, 0.5]));
    }
}

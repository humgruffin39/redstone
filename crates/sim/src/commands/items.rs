//! Items in commands: `ItemParser`, `ItemPredicateArgument`, `SlotSourceArgument` and the loot
//! modifiers written out in a command.

use super::args::{Value, read_identifier};
use super::range::Range;
use super::reader::{CommandError, ErrorKind, Parsed, Reader};
use super::snbt::read_tag;
use super::tree::Context;
use crate::Sim;
use crate::component_check::{COMMON, Holder, same};
use crate::load::Map;
use crate::loot::{LootParams, nbt_int, short};
use crate::loot_check::{Element, fits};
use crate::slot_access::empty;
use crate::world::Stack;
use rdk_core::Pos;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use serde_json::{Value as Json, json};

/// The components of `DataComponents` that are saved (`isTransient` is false).
const COMPONENTS: &[&str] = &[
    "custom_data", "max_stack_size", "max_damage", "damage", "unbreakable", "use_effects", "custom_name",
    "minimum_attack_charge", "damage_type", "item_name", "item_model", "lore", "rarity", "enchantments",
    "can_place_on", "can_break", "attribute_modifiers", "custom_model_data", "tooltip_display", "repair_cost",
    "enchantment_glint_override", "intangible_projectile", "food", "consumable", "use_remainder",
    "use_cooldown", "damage_resistant", "tool", "weapon", "attack_range", "enchantable", "equippable",
    "repairable", "glider", "tooltip_style", "death_protection", "blocks_attacks", "piercing_weapon",
    "kinetic_weapon", "attack_animation", "interact_animation", "block_transformer", "villager_food",
    "stored_enchantments", "dye", "dyed_color", "map_id", "map_decorations", "charged_projectiles",
    "bundle_contents", "potion_contents", "potion_duration_scale", "suspicious_stew_effects",
    "writable_book_content", "written_book_content", "trim", "debug_stick_state", "entity_data",
    "bucket_entity_data", "block_entity_data", "instrument", "provides_trim_material",
    "ominous_bottle_amplifier", "jukebox_playable", "provides_banner_patterns", "recipes", "lodestone_tracker",
    "firework_explosion", "fireworks", "profile", "note_block_sound", "banner_patterns", "base_color",
    "pot_decorations", "container", "block_state", "bees", "sulfur_cube_content", "lock", "container_loot",
    "break_sound", "compostable", "cooking_fuel", "brewing_fuel", "mob_visibility", "villager/variant",
    "wolf/variant", "wolf/sound_variant", "wolf/collar", "fox/variant", "salmon/size", "parrot/variant",
    "tropical_fish/pattern", "tropical_fish/base_color", "tropical_fish/pattern_color", "mooshroom/variant",
    "rabbit/variant", "pig/variant", "pig/sound_variant", "cow/variant", "cow/sound_variant", "chicken/variant",
    "chicken/sound_variant", "zombie_nautilus/variant", "frog/variant", "horse/variant", "painting/variant",
    "llama/variant", "axolotl/variant", "cat/variant", "cat/sound_variant", "cat/collar", "sheep/color",
    "shulker/color", "provides_pottery_pattern", "sign_text_front", "sign_text_back", "waxed", "cushion/color",
];

/// `DataComponentPredicates`, each of which is asked with `~`.
const PREDICATES: &[&str] = &[
    "damage", "enchantments", "stored_enchantments", "potion_contents", "custom_data", "container",
    "bundle_contents", "firework_explosion", "fireworks", "writable_book_content", "written_book_content",
    "attribute_modifiers", "trim", "jukebox_playable", "villager/variant",
];

/// `ItemInput`: an item and its `DataComponentPatch`, a removed component's key after a `!`.
#[derive(Clone, Debug)]
pub(crate) struct ItemInput {
    id: String,
    components: Map,
    /// The components whose values nothing here checks.
    unchecked: Vec<String>,
}

#[derive(Clone, Debug)]
enum Kind {
    Any,
    Item(String),
    Tag(String),
}

#[derive(Clone, Debug)]
enum Test {
    Count(Range<i32>),
    Has(String),
    Equals(String, Nbt),
    Matches(String, Json),
}

/// `ItemPredicateArgument.Result`: every condition holds, each through one of its alternatives,
/// which may be negated.
#[derive(Clone, Debug)]
pub(crate) struct ItemPredicate {
    kind: Kind,
    conditions: Vec<Vec<(bool, Test)>>,
    unchecked: Vec<String>,
}

/// Which items are asked for, as the commands write it: an id, a `#tag` or `*`, and in brackets what
/// must be so of the components.
#[derive(Clone, Debug)]
pub struct ItemTest(ItemPredicate);

impl Sim {
    /// Reads `ItemPredicateArgument` from all of `text`, with a note at `at` for the values of
    /// components that are not checked.
    pub fn item_test(&mut self, text: &str, at: Pos) -> Result<ItemTest, CommandError> {
        let mut r = Reader::new(text);
        let p = ItemPredicate::read(self, &mut r)?;
        r.skip_whitespace();
        if r.peek().is_some() {
            return Err(r.error("command.expected.separator"));
        }
        for k in &p.unchecked {
            self.note(at, format!("the item asked for gives the component {k} a value the simulator does not check"));
        }
        Ok(ItemTest(p))
    }

    /// Whether `st` is one of the items asked for, with a note at `at` for what is not seen.
    pub fn item_fits(&mut self, test: &ItemTest, st: &Stack, at: Pos) -> bool {
        // A tag that was loaded may write a value otherwise than the codec does.
        let Some(Ok(Nbt::Compound(own))) = st.components.as_deref().map(from_snbt) else {
            return self.item_passes(&test.0, st, at);
        };
        let mut plain = Map::default();
        for (k, v) in own {
            let id = if k.contains(':') || k.starts_with('!') { k } else { format!("minecraft:{k}") };
            let v = if let Checked::Good(v) = self.check_component(&id, &v) { v } else { self.settle_held(&id, v) };
            plain.insert(id, v);
        }
        let st = Stack { components: Some(to_snbt(&Nbt::Compound(plain))), ..st.clone() };
        self.item_passes(&test.0, &st, at)
    }
}

/// What reading a component's value comes to.
enum Checked {
    /// Its value as the codec writes it.
    Good(Nbt),
    Malformed,
    Unknown,
}

/// The fields of modifiers, predicates and tables that their codecs read with `Codec.BOOL`.
const FLAGS: &[&str] = &[
    "active", "add", "ambient", "append", "backward", "blocked", "bold", "can_see_sky", "expand", "expected", "flags",
    "forward", "has_raid", "has_trail", "has_twinkle", "in_open_water", "include_additional_cost_component", "is_baby",
    "is_captain", "is_direct", "is_fall_flying", "is_flying", "is_in_water", "is_on_fire", "is_on_ground",
    "is_sneaking", "is_sprinting", "is_swimming", "italic", "jump", "left", "obfuscated", "only_compatible",
    "raining", "replace", "resolved", "right", "sheared", "skip_existing_chunks", "smokey", "sneak", "sprint",
    "strikethrough", "thundering", "toggles", "trail", "twinkle", "underlined", "use_input_count", "visible",
];

/// The value of the field `key` as the JSON the loot code reads: a codec takes any number for a
/// flag, and a byte for any number. A tag that is only NBT goes as its text, which keeps its types.
fn to_json(key: &str, v: &Nbt) -> Json {
    let key = short(key);
    match v {
        Nbt::List(l) => l.iter().map(|v| to_json(key, v)).collect(),
        Nbt::Compound(_) if matches!(key, "tag" | "nbt" | "custom_data") => Json::from(to_snbt(v)),
        Nbt::Compound(m) if key == "components" => {
            Json::Object(m.iter().map(|(k, v)| (k.clone(), typed_json(v))).collect())
        }
        Nbt::Compound(m) => {
            // A number provider's two operands are no keys a player holds.
            let operand = |k: &str| m.contains_key("type") && matches!(k, "left" | "right");
            let of = |k: &str, v: &Nbt| match k {
                _ if key == "toggles" => to_json(key, v),
                _ if operand(k) => to_json("", v),
                _ => to_json(k, v),
            };
            Json::Object(m.iter().map(|(k, v)| (k.clone(), of(k, v))).collect())
        }
        Nbt::String(_) | Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) => plain_json(v),
        number if FLAGS.contains(&key) => Json::from(crate::sign::nbt_flag(number)),
        Nbt::Byte(n) => Json::from(*n),
        number => plain_json(number),
    }
}

/// NBT as JSON that `json_to_nbt` gives back with the types its numbers have.
fn typed_json(v: &Nbt) -> Json {
    match v {
        Nbt::Compound(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), typed_json(v))).collect()),
        Nbt::List(l) => l.iter().map(typed_json).collect(),
        _ => {
            let plain = plain_json(v);
            if rdk_core::brewing::json_to_nbt(&plain) == *v {
                return plain;
            }
            Json::Object([(rdk_core::brewing::TYPED.to_string(), Json::from(to_snbt(v)))].into_iter().collect())
        }
    }
}

/// NBT as JSON whose fields are not known here: a byte of 0 or 1 is what `false` and `true` come to.
fn plain_json(v: &Nbt) -> Json {
    match v {
        Nbt::Byte(b @ 0..=1) => Json::from(*b == 1),
        Nbt::Byte(n) => Json::from(*n),
        Nbt::Short(n) => Json::from(*n),
        Nbt::Int(n) => Json::from(*n),
        Nbt::Long(n) => Json::from(*n),
        Nbt::Float(n) => Json::from(*n),
        Nbt::Double(n) => Json::from(*n),
        Nbt::String(s) => Json::from(s.as_str()),
        Nbt::List(l) => l.iter().map(plain_json).collect(),
        Nbt::Compound(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), plain_json(v))).collect()),
        Nbt::ByteArray(l) => l.iter().map(|n| Json::from(*n)).collect(),
        Nbt::IntArray(l) => l.iter().map(|n| Json::from(*n)).collect(),
        Nbt::LongArray(l) => l.iter().map(|n| Json::from(*n)).collect(),
    }
}

fn full_id(id: &str) -> String {
    if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") }
}

/// `MinMaxBounds.Ints.CODEC`: a number, or its least and its most.
fn int_range(v: &Nbt) -> Option<Range<i32>> {
    let int = nbt_int;
    if let Some(n) = int(v) {
        return Some(Range { min: Some(n), max: Some(n) });
    }
    let Nbt::Compound(m) = v else { return None };
    let bound = |k: &str| match m.get(k) {
        Some(v) => int(v).map(Some),
        None => Some(None),
    };
    let r = Range { min: bound("min")?, max: bound("max")? };
    (!matches!((r.min, r.max), (Some(a), Some(b)) if a > b)).then_some(r)
}

impl Sim {
    /// `DataComponentType.codec().parse`, for the components whose codec is copied here.
    fn check_component(&self, key: &str, v: &Nbt) -> Checked {
        let whole = |low: i32, high: i32| match nbt_int(v) {
            Some(n) if (low..=high).contains(&n) => Checked::Good(Nbt::Int(n)),
            _ => Checked::Malformed,
        };
        let items = |of: &dyn Fn(&Nbt) -> Option<Nbt>| {
            let Nbt::List(l) = v else { return Checked::Malformed };
            l.iter().map(of).collect::<Option<Vec<Nbt>>>().map_or(Checked::Unknown, |l| Checked::Good(Nbt::List(l)))
        };
        match short(key) {
            "max_stack_size" => whole(1, 99),
            "max_damage" => whole(1, i32::MAX),
            "damage" | "repair_cost" => whole(0, i32::MAX),
            "unbreakable" | "glider" | "intangible_projectile" => match v {
                Nbt::Compound(_) => Checked::Good(Nbt::Compound(Map::default())),
                _ => Checked::Malformed,
            },
            "custom_data" => match v {
                Nbt::Compound(_) => Checked::Good(v.clone()),
                Nbt::String(_) => Checked::Unknown,
                _ => Checked::Malformed,
            },
            "enchantment_glint_override" => match nbt_int(v) {
                Some(n) => Checked::Good(Nbt::Byte((n != 0) as i8)),
                None => Checked::Malformed,
            },
            "custom_name" | "item_name" => match v {
                Nbt::String(_) => Checked::Good(v.clone()),
                Nbt::Compound(m) if m.len() == 1 && matches!(m.get("text"), Some(Nbt::String(_))) => {
                    Checked::Good(m["text"].clone())
                }
                Nbt::Compound(_) | Nbt::List(_) => Checked::Unknown,
                _ => Checked::Malformed,
            },
            // `ItemEnchantments.CODEC`: levels from 1 to 255.
            "enchantments" | "stored_enchantments" => {
                let Nbt::Compound(m) = v else { return Checked::Malformed };
                let known = |id: &str| self.p.data.enchantments.list.iter().any(|e| e.id == id);
                let mut out = Map::default();
                for (id, level) in m {
                    let id = full_id(id);
                    match nbt_int(level) {
                        Some(n @ 1..=255) if known(&id) => out.insert(id, Nbt::Int(n)),
                        _ => return Checked::Malformed,
                    };
                }
                Checked::Good(Nbt::Compound(out))
            }
            // `PotionContents.CODEC`: a potion alone, or beside a colour and effects.
            "potion_contents" => {
                let potion = match v {
                    Nbt::String(s) => s,
                    Nbt::Compound(m) if m.is_empty() => return Checked::Good(v.clone()),
                    Nbt::Compound(m) => match m.get("potion") {
                        Some(Nbt::String(s)) if m.len() == 1 => s,
                        _ => return Checked::Unknown,
                    },
                    _ => return Checked::Malformed,
                };
                let id = full_id(potion);
                if !self.p.data.potions.contains(&id) {
                    return Checked::Malformed;
                }
                Checked::Good(Nbt::Compound([("potion".to_string(), Nbt::String(id))].into()))
            }
            "container" => items(&|e| {
                let Nbt::Compound(m) = e else { return None };
                let slot = m.get("slot").and_then(nbt_int).filter(|n| (0..256).contains(n))?;
                let item = self.check_stack(m.get("item")?)?;
                Some(Nbt::Compound([("slot".to_string(), Nbt::Int(slot)), ("item".to_string(), item)].into()))
            }),
            "bundle_contents" | "charged_projectiles" => items(&|e| self.check_stack(e)),
            _ => Checked::Unknown,
        }
    }

    /// `ItemStackTemplate.CODEC` of a stack inside another, a count of 1 left out; `None` for what is not checked here.
    fn check_stack(&self, v: &Nbt) -> Option<Nbt> {
        let Nbt::Compound(m) = v else { return None };
        let Some(Nbt::String(id)) = m.get("id") else { return None };
        let id = full_id(id);
        let info = self.p.data.item(&id).filter(|i| i.id != "minecraft:air")?;
        let count = m.get("count").map_or(Some(1), nbt_int).filter(|n| (1..=info.max_stack as i32).contains(n))?;
        if m.keys().any(|k| k != "id" && k != "count") {
            return None;
        }
        let mut out = Map::from([("id".to_string(), Nbt::String(id))]);
        if count != 1 {
            out.insert("count".to_string(), Nbt::Int(count));
        }
        Some(Nbt::Compound(out))
    }

    /// `ItemInput.createItemStack`: the stack, and a note for each value that was not checked.
    pub(super) fn item_arg(&mut self, c: &Context, name: &str, count: i32) -> Parsed<Stack> {
        let Some(Value::Item(input)) = c.arg(name) else { return Err(CommandError::failed(format!("no item {name}"))) };
        let plain = self.loot_stack(&input.id, 1);
        let own = self.stack_components(&plain);
        let mut kept = input.components.clone();
        kept.retain(|k, v| match k.strip_prefix('!') {
            Some(gone) => own.iter().any(|(o, _)| o == gone) || COMMON.contains(&short(gone)),
            None => !self.default_component(&input.id, k, v),
        });
        let max = match kept.get("minecraft:max_stack_size").and_then(nbt_int) {
            Some(n) => n as u32,
            None if kept.contains_key("!minecraft:max_stack_size") => 1,
            None => plain.max,
        };
        let components = (!kept.is_empty()).then(|| to_snbt(&Nbt::Compound(kept)));
        let st = Stack { max, components, ..plain };
        if count > max as i32 {
            return Err(CommandError::failed(format!("arguments.item.overstacked: {} {max}", input.id)));
        }
        // `ItemStack.validateStrict`.
        if max > 1 && self.stack_components(&st).iter().any(|(k, _)| k == "minecraft:max_damage") {
            return Err(CommandError::failed("arguments.item.malformed: Item cannot be both damageable and stackable"));
        }
        if let Some(why) = self.overfull(&st) {
            return Err(CommandError::failed(format!("arguments.item.malformed: {why}")));
        }
        if self.is_broken(&st) {
            let (damage, most) = (self.damage_value(&st), self.max_damage(&st));
            let why = format!("Item stack damage {damage} was equal to or greater than maximum: {most}");
            return Err(CommandError::failed(format!("arguments.item.malformed: {why}")));
        }
        self.note_unchecked(c.source.noted_at, &input.unchecked);
        Ok(Stack { count: count as u32, ..st })
    }

    fn note_unchecked(&mut self, at: Pos, components: &[String]) {
        for k in components {
            self.note(at, format!("gives the component {k} a value the simulator does not check"));
        }
    }

    /// `ItemPredicateArgument.getItemPredicate`.
    pub(super) fn item_predicate_arg(&mut self, c: &Context, name: &str) -> Parsed<ItemPredicate> {
        let Some(Value::ItemPredicate(p)) = c.arg(name) else {
            return Err(CommandError::failed(format!("no item predicate {name}")));
        };
        self.note_unchecked(c.source.noted_at, &p.unchecked);
        Ok(p.clone())
    }

    /// `ItemPredicateArgument.Result.test`, with a note at `at` for what it cannot see.
    pub(super) fn item_passes(&mut self, p: &ItemPredicate, st: &Stack, at: Pos) -> bool {
        let is = match &p.kind {
            Kind::Any => true,
            Kind::Item(id) => st.item == *id,
            Kind::Tag(tag) => self.p.data.item(&st.item).is_some_and(|i| i.has_tag(tag)),
        };
        if !is {
            return false;
        }
        let have = self.stack_components(st);
        let find = |k: &str| have.iter().find(|(n, _)| n == k).map(|(_, v)| v);
        let mut unknown = Vec::new();
        let passes = p.conditions.iter().all(|any| {
            any.iter().any(|(negated, test)| {
                let holds = match test {
                    Test::Count(range) => range.holds(st.count as i32),
                    Test::Has(k) => find(k).is_some() || (st.count > 0 && COMMON.contains(&short(k))),
                    Test::Equals(k, want) => match (find(k), short(k)) {
                        (Some(v), _) => same(v, want),
                        (None, "max_stack_size") => nbt_int(want) == Some(st.max as i32),
                        (None, "repair_cost") => nbt_int(want) == Some(0),
                        (None, "enchantments") => matches!(want, Nbt::Compound(m) if m.is_empty()),
                        (None, "lore") => matches!(want, Nbt::List(l) if l.is_empty()),
                        (None, k) => {
                            if COMMON.contains(&k) {
                                unknown.push(format!("the default component {k}"));
                            }
                            false
                        }
                    },
                    Test::Matches(k, want) => {
                        let ask = json!({ "predicates": { short(k): want } });
                        self.components_match(&ask, &have, Holder::Item, &mut unknown)
                    }
                };
                holds != *negated
            })
        });
        for u in unknown {
            self.note(at, format!("the item predicate asks for {u}, which the simulator does not see"));
        }
        passes
    }

    /// The source's entity as `THIS_ENTITY` of a loot context, which is one of the source's level.
    pub(super) fn source_entity_here(&mut self, c: &Context) -> Option<usize> {
        let uid = c.source.entity?;
        let here = self.find_entity(uid);
        if here.is_none() && self.entity_in_levels(uid).is_some() {
            self.note(c.source.noted_at, "loot tables, modifiers and predicates do not see a source's entity that is in another level");
        }
        here
    }

    /// `ItemCommands.applyModifier` to a stack, by the source of the command.
    pub(super) fn apply_modifier(&mut self, c: &Context, modifier: &Json, stacks: Vec<Stack>) -> Vec<Stack> {
        let at = c.source.pos.map(|v| v.floor() as i32);
        let this = self.source_entity_here(c);
        let origin = Pos::new(at[0], at[1], at[2]);
        let params = LootParams { at: Some(c.source.pos), this, entity: this.is_some(), ..LootParams::origin(origin) };
        let mut cx = Sim::loot_context(&params, None);
        let made = stacks.into_iter().map(|mut st| {
            self.context_apply(modifier, &mut st, &mut cx);
            st.count = st.count.min(st.max);
            if st.count == 0 { empty() } else { st }
        });
        let made = made.collect();
        self.loot_context_done(cx, c.source.noted_at, "the item modifier");
        made
    }

    /// Whether a loot condition holds for an entity at `at`, as `checkCustomPredicate` and the
    /// selector option `predicate` ask.
    pub(super) fn predicate_holds(&mut self, test: &Json, this: Option<usize>, at: [f64; 3], noted: Pos) -> bool {
        let [x, y, z] = at.map(|v| v.floor() as i32);
        let params = LootParams { at: Some(at), this, entity: this.is_some(), ..LootParams::origin(Pos::new(x, y, z)) };
        let mut cx = Sim::loot_context(&params, None);
        let holds = self.context_test(test, &mut cx);
        self.loot_context_done(cx, noted, "the predicate");
        holds
    }
}

/// `readComponentType`, and what `~` asks for when `predicate`.
fn read_component(r: &mut Reader, predicate: bool) -> Parsed<String> {
    let start = r.cursor;
    let id = read_identifier(r)?;
    let name = id.strip_prefix("minecraft:").unwrap_or("");
    if COMPONENTS.contains(&name) || (predicate && PREDICATES.contains(&name)) {
        return Ok(id);
    }
    let key = if predicate { "arguments.item.predicate.unknown" } else { "arguments.item.component.unknown" };
    Err(r.error_at(start, format!("{key}: {id}")))
}

/// A component's value as its codec takes it, noting in `unchecked` what is not checked.
fn read_value(sim: &Sim, r: &mut Reader, id: &str, unchecked: &mut Vec<String>) -> Parsed<Nbt> {
    let start = r.cursor;
    let tag = read_tag(r)?;
    match sim.check_component(id, &tag) {
        Checked::Good(v) => Ok(v),
        Checked::Malformed => Err(r.error_at(start, format!("arguments.item.component.malformed: {id}"))),
        Checked::Unknown => {
            unchecked.push(short(id).to_string());
            Ok(sim.settle_held(id, tag))
        }
    }
}

impl ItemInput {
    /// `ItemParser.parse`.
    pub(super) fn read(sim: &Sim, r: &mut Reader) -> Parsed<ItemInput> {
        let start = r.cursor;
        let id = read_identifier(r)?;
        if sim.p.data.item(&id).is_none() {
            return Err(r.error_at(start, format!("argument.item.id.invalid: {id}")));
        }
        let mut input = ItemInput { id, components: Map::default(), unchecked: Vec::new() };
        if r.peek() != Some('[') {
            return Ok(input);
        }
        r.skip();
        let mut seen: Vec<String> = Vec::new();
        while r.peek().is_some_and(|c| c != ']') {
            r.skip_whitespace();
            let removed = r.peek() == Some('!');
            if removed {
                r.skip();
            }
            if r.peek().is_none() {
                return Err(r.error("arguments.item.component.expected"));
            }
            let id = read_component(r, false)?;
            if seen.contains(&id) {
                return Err(r.error(format!("arguments.item.component.repeated: {id}")));
            }
            seen.push(id.clone());
            r.skip_whitespace();
            if removed {
                input.components.insert(format!("!{id}"), Nbt::Compound(Map::default()));
            } else {
                r.expect('=')?;
                r.skip_whitespace();
                let value = read_value(sim, r, &id, &mut input.unchecked)?;
                input.components.insert(id, value);
                r.skip_whitespace();
            }
            if r.peek() != Some(',') {
                break;
            }
            r.skip();
            r.skip_whitespace();
            if r.peek().is_none() {
                return Err(r.error("arguments.item.component.expected"));
            }
        }
        r.expect(']')?;
        Ok(input)
    }
}

impl ItemPredicate {
    /// `ComponentPredicateParser.createGrammar`: whitespace may come before every piece.
    pub(super) fn read(sim: &Sim, r: &mut Reader) -> Parsed<ItemPredicate> {
        r.skip_whitespace();
        let start = r.cursor;
        let kind = match r.peek() {
            Some('*') => {
                r.skip();
                Kind::Any
            }
            Some('#') => {
                r.skip();
                r.skip_whitespace();
                let start = r.cursor;
                let id = read_identifier(r)?;
                if !sim.p.data.items.iter().any(|i| i.has_tag(&id)) {
                    return Err(r.error_at(start, format!("arguments.item.tag.unknown: {id}")));
                }
                Kind::Tag(id)
            }
            _ => {
                let id = read_identifier(r)?;
                if sim.p.data.item(&id).is_none() {
                    return Err(r.error_at(start, format!("argument.item.id.invalid: {id}")));
                }
                Kind::Item(id)
            }
        };
        let mut p = ItemPredicate { kind, conditions: Vec::new(), unchecked: Vec::new() };
        let mut after = r.clone();
        after.skip_whitespace();
        if after.peek() != Some('[') {
            return Ok(p);
        }
        *r = after;
        r.skip();
        r.skip_whitespace();
        while r.peek() != Some(']') {
            let mut any = Vec::new();
            loop {
                r.skip_whitespace();
                let negated = r.peek() == Some('!');
                if negated {
                    r.skip();
                    r.skip_whitespace();
                }
                any.push((negated, Test::read(sim, r, &mut p.unchecked)?));
                r.skip_whitespace();
                if r.peek() != Some('|') {
                    break;
                }
                r.skip();
            }
            p.conditions.push(any);
            if r.peek() != Some(',') {
                break;
            }
            r.skip();
            r.skip_whitespace();
            if r.peek() == Some(']') {
                return Err(r.error("argument.id.invalid"));
            }
        }
        if r.peek() != Some(']') {
            return Err(r.error("argument.literal.incorrect: ]"));
        }
        r.skip();
        Ok(p)
    }
}

impl Test {
    fn read(sim: &Sim, r: &mut Reader, unchecked: &mut Vec<String>) -> Parsed<Test> {
        // The sign after the name says which of the two registries it is of.
        let mut look = r.clone();
        read_identifier(&mut look)?;
        look.skip_whitespace();
        let sign = look.peek().filter(|c| matches!(c, '=' | '~'));
        let count = r.clone().read_while(|c| c.is_ascii_lowercase() || c == ':');
        let count = count == "count" || count == "minecraft:count";
        let id = if count { read_identifier(r)? } else { read_component(r, sign == Some('~'))? };
        let Some(sign) = sign else {
            // The pseudo component `count` is there for every stack.
            return Ok(if count { Test::Count(Range { min: None, max: None }) } else { Test::Has(id) });
        };
        r.skip_whitespace();
        r.skip();
        r.skip_whitespace();
        let start = r.cursor;
        let kind = if sign == '=' { "component" } else { "predicate" };
        if count {
            let value = read_tag(r)?;
            let range = int_range(&value);
            return range.map(Test::Count).ok_or_else(|| r.error_at(start, format!("arguments.item.{kind}.malformed: {id}")));
        }
        if sign == '=' {
            return Ok(Test::Equals(id.clone(), read_value(sim, r, &id, unchecked)?));
        }
        let value = read_tag(r)?;
        let name = short(&id);
        let shaped = match name {
            "enchantments" | "stored_enchantments" => matches!(value, Nbt::List(_)),
            "custom_data" => matches!(value, Nbt::Compound(_) | Nbt::String(_)),
            _ => matches!(value, Nbt::Compound(_)),
        };
        if !shaped {
            return Err(r.error_at(start, format!("arguments.item.predicate.malformed: {id}")));
        }
        // Any other component is only asked to be there.
        Ok(if PREDICATES.contains(&name) { Test::Matches(id.clone(), to_json(&id, &value)) } else { Test::Has(id) })
    }
}

/// `SlotSourceArgument.parse`: the name of a slot range, or a slot source. The game data has none
/// of these by name.
pub(super) fn read_slots(r: &mut Reader) -> Parsed<Value> {
    let start = r.cursor;
    let name = r.read_while(|c| c != ' ');
    if crate::loot_items::slot_range(&name).is_some() {
        return Ok(Value::Text(name));
    }
    r.cursor = start;
    read_or_id(r, "slot_source", |_| false)
}

/// `ResourceOrIdArgument.parse`: the id of an element that `has` knows, or an element written out.
/// Of the latter only that a modifier or a predicate names its type is checked here.
pub(super) fn read_or_id(r: &mut Reader, registry: &str, has: impl Fn(&str) -> bool) -> Parsed<Value> {
    let provider = registry.ends_with("_provider");
    // The id is tried first, so a plain number reads as one unless a sign no id has leads it.
    if !matches!(r.peek(), Some('{' | '[')) && !(provider && r.peek() == Some('+')) {
        let id = read_identifier(r)?;
        let unknown = format!("argument.resource_or_id.no_such_element: {id} {registry}");
        return if has(&id) { Ok(Value::Text(id)) } else { Err(r.error(unknown)) };
    }
    let tag = read_tag(r)?;
    let typed = |tag: &Nbt| matches!(tag, Nbt::Compound(m) if matches!(m.get("type"), Some(Nbt::String(_))));
    let right = match (registry, &tag) {
        ("loot_table", tag) => matches!(tag, Nbt::Compound(_)),
        ("item_modifier" | "slot_source", Nbt::List(all)) => all.iter().all(typed),
        (_, tag) => typed(tag) || provider && crate::load::number(tag).is_some(),
    };
    let wrong = format!("argument.resource_or_id.failed_to_parse: {}", rdk_core::nbt::to_snbt(&tag));
    if right { Ok(Value::Nbt(tag)) } else { Err(r.error(wrong)) }
}

/// The element a `ResourceOrIdArgument` read, as data packs write it.
pub(super) fn element(c: &Context, name: &str) -> Option<Json> {
    written(c.arg(name)?, name == "feature")
}

fn written(v: &Value, plain: bool) -> Option<Json> {
    match v {
        Value::Text(id) => Some(Json::String(id.clone())),
        Value::Nbt(tag) => {
            let mut element = if plain { plain_json(tag) } else { to_json("", tag) };
            full_ids(&mut element);
            Some(element)
        }
        _ => None,
    }
}

/// `ValidationWrapper.validateStandAlone`: `v`, unless it asks for what a context that gives
/// `gives` lacks. The error has no cursor.
pub(super) fn validated(sim: &Sim, kind: Element, v: Value, gives: &[&str]) -> Parsed<Value> {
    if written(&v, false).is_none_or(|e| fits(&sim.p.data, kind, &e, gives)) {
        return Ok(v);
    }
    let message = "argument.resource.validation_failed".to_string();
    Err(CommandError { kind: ErrorKind::Syntax, message, cursor: None })
}

/// Gives the ids in a written element their namespace, which the codecs add and data packs as
/// the game writes them have.
fn full_ids(v: &mut Json) {
    match v {
        Json::Array(all) => all.iter_mut().for_each(full_ids),
        Json::Object(m) => {
            let kind = m.get("type").and_then(Json::as_str).map(|t| short(t).to_string()).unwrap_or_default();
            for (key, v) in m.iter_mut() {
                let names = match key.as_str() {
                    "name" => matches!(kind.as_str(), "item" | "dynamic"),
                    "value" => kind == "loot_table",
                    "enchantment" | "attribute" | "random_sequence" | "component" => true,
                    "item" => kind == "set_item",
                    "id" => kind == "set_potion",
                    _ => false,
                };
                match v {
                    Json::String(id) if names && !id.starts_with('#') => *id = full_id(id),
                    Json::Array(ids) if names => {
                        ids.iter_mut().for_each(|id| if let Json::String(id) = id { *id = full_id(id) });
                    }
                    Json::Object(levels) if key == "enchantments" && kind == "set_enchantments" => {
                        *levels = std::mem::take(levels).into_iter().map(|(id, v)| (full_id(&id), v)).collect();
                    }
                    v => full_ids(v),
                }
            }
        }
        _ => {}
    }
}

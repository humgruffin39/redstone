use crate::{BlockState, Dir};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

pub type StateId = u32;

pub mod flags {
    pub const AIR: u32 = 1;
    pub const CONDUCTOR: u32 = 2;
    pub const SIGNAL_SOURCE: u32 = 4;
    pub const ANALOG: u32 = 8;
    pub const BLOCK_ENTITY: u32 = 16;
    pub const REPLACEABLE: u32 = 32;
    pub const FLUID: u32 = 64;
    pub const FULL_COLLISION: u32 = 128;
    pub const OCCLUDES: u32 = 256;
    pub const RANDOM_TICKS: u32 = 512;
    pub const SOLID: u32 = 1024;
    pub const EMPTY_COLLISION: u32 = 2048;
    pub const SOLID_RENDER: u32 = 4096;
    pub const IGNITED_BY_LAVA: u32 = 8192;
}

/// In the game's `PushReaction` order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Push {
    PushPull,
    Push,
    Popped,
    Immoveable,
    IgnoreEntity,
}

/// In the game's `SupportType` order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Support {
    Full,
    Center,
    Rigid,
}

pub struct BlockInfo {
    pub id: String,
    /// The block's class, then its superclasses up to `Block`.
    pub classes: Vec<String>,
    /// Behaviour methods the block's classes override.
    pub overrides: Vec<String>,
    /// For each of those, the class whose version the block runs.
    pub declared: Map<String, Value>,
    /// The block's own settings, such as `ticksToStayPressed` or `isSticky`.
    pub fields: Map<String, Value>,
    pub hardness: f32,
    /// 0 in data dumped before it existed.
    pub resistance: f32,
    /// `FireBlock.igniteOdds`, 0 for never.
    pub ignite: i32,
    /// `FireBlock.burnOdds`, 0 for never.
    pub burn: i32,
    pub item: String,
    pub tags: Vec<String>,
    /// The note block instrument, such as `harp` or `zombie`.
    pub instrument: String,
    /// Whether its block entity ticks on the server.
    pub ticker: bool,
    pub requires_tool: bool,
    /// Empty for none.
    pub loot: String,
    /// Friction, speed factor, jump factor and bounce restitution.
    pub motion: [f32; 4],
    /// The `OffsetType` its shapes move by: empty for none, `xz` or `xyz`.
    pub offset: String,
    pub props: Vec<(String, Vec<String>)>,
    /// How far apart in state ids two neighbouring values of each property are.
    pub strides: Vec<u32>,
    pub first_state: StateId,
    pub default_state: StateId,
    pub state_count: u32,
}

impl BlockInfo {
    pub fn is_a(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }

    pub fn overrides(&self, method: &str) -> bool {
        self.overrides.iter().any(|m| m == method)
    }

    pub fn declarer(&self, method: &str) -> Option<&str> {
        self.declared.get(method).and_then(Value::as_str)
    }

    pub fn field_i64(&self, name: &str) -> Option<i64> {
        self.fields.get(name).and_then(Value::as_i64)
    }

    pub fn field_bool(&self, name: &str) -> Option<bool> {
        self.fields.get(name).and_then(Value::as_bool)
    }

    pub fn prop_index(&self, name: &str) -> Option<usize> {
        self.props.iter().position(|(n, _)| n == name)
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    pub fn state_for(&self, values: &[u8]) -> StateId {
        self.first_state + values.iter().zip(&self.strides).map(|(&v, &s)| v as u32 * s).sum::<u32>()
    }
}

pub struct StateInfo {
    pub block: u32,
    pub values: Vec<u8>,
    pub flags: u32,
    pub push: Push,
    support: u32,
    pub color: u32,
    pub light: u8,
    /// Signal out of each face, by direction, when the state alone decides it.
    pub weak: Option<[i8; 6]>,
    pub strong: Option<[i8; 6]>,
    pub analog: i8,
    /// `minecraft:water:8:source` or `minecraft:water:7` for a state holding a fluid, else empty.
    pub fluid: String,
    /// What the bottom face of the collision shape covers, for walls below it (`WallBlock`): bit 0
    /// the post test shape, bits 1-4 the north, east, south and west side test shapes.
    pub cover: u8,
    /// `getLightDampening`, 0 to 15.
    pub dampening: u8,
    /// `propagatesSkylightDown`.
    pub skylight: bool,
    /// Face masks by direction, as indices into [`GameData::faces`], when the light engine looks at
    /// the shape (`canOcclude` and `useShapeForLightOcclusion`).
    pub occlusion: Option<[u16; 6]>,
    pub collision: Collision,
}

/// As fluids see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collision {
    /// `Shapes.empty()`.
    Empty,
    /// `Shapes.block()`.
    Block,
    /// For each direction, the index in [`GameData::faces`] of the layer touching that side, and
    /// the index in [`GameData::shapes`] of the boxes.
    Shape { faces: [u16; 6], boxes: u16 },
}

impl StateInfo {
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    pub fn sturdy(&self, face: Dir, support: Support) -> bool {
        self.support & (1 << (support as u32 * 6 + face as u32)) != 0
    }
}

pub struct ItemInfo {
    pub id: String,
    pub max_stack: u32,
    pub block: Option<String>,
    pub fuel: bool,
    /// False for shulker boxes and bundles.
    pub fits_in_containers: bool,
    pub tags: Vec<String>,
    /// An id in [`GameData::dispense_behaviors`], empty for none.
    pub dispense: String,
    pub remainder: Option<String>,
    /// The `layers` of its `COMPOSTABLE` component: a number or the int provider it names.
    pub compost: Option<Value>,
    /// Damage types of its `DAMAGE_RESISTANT` component.
    pub resists: Vec<String>,
    /// Uses and speed multiplier.
    pub brewing_fuel: Option<(i32, f32)>,
    /// 0 for items that take no damage.
    pub max_damage: i32,
    /// Burn time and speed multiplier.
    pub cooking_fuel: Option<(i32, f32)>,
    /// As the codec writes it: the numbers may be context providers, which depend on the furnace
    /// kind.
    pub cooking_fuel_component: Option<Value>,
    /// The item's own components the simulator reads, as the codec writes them, by id. Older data
    /// lacks some; see [`GameData::has_component_defaults`].
    pub components: Map<String, Value>,
    /// As the codecs write them, by id, without what every item has (`COMMON_ITEM_COMPONENTS`) and
    /// an `item_model` that is the item's id. `None` in data dumped before it existed.
    pub own_components: Option<Map<String, Value>>,
    /// `getHoverName` of a plain stack, in the server's English; `None` in older data.
    pub name: Option<String>,
    /// 0 for items without the component, and in older data.
    pub enchantable: i32,
}

impl ItemInfo {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Settings {
    /// By id, such as `tnt_explodes = "true"`.
    #[serde(default)]
    pub game_rules: BTreeMap<String, String>,
    #[serde(default = "default_chain")]
    pub max_chained_neighbor_updates: u32,
    /// `peaceful`, `easy`, `normal` or `hard`.
    #[serde(default = "default_difficulty")]
    pub difficulty: String,
    #[serde(default = "default_min_y")]
    pub min_y: i32,
    /// Carpet and Carpet Extra rules by name.
    #[serde(default)]
    pub carpet: BTreeMap<String, String>,
}

fn default_chain() -> u32 {
    1_000_000
}

fn default_difficulty() -> String {
    "normal".to_string()
}

fn default_min_y() -> i32 {
    -64
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            game_rules: BTreeMap::new(),
            max_chained_neighbor_updates: default_chain(),
            difficulty: default_difficulty(),
            min_y: default_min_y(),
            carpet: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn game_rule(&self, id: &str) -> Option<&str> {
        self.game_rules.get(id).map(String::as_str)
    }

    pub fn carpet_rule(&self, name: &str) -> Option<&str> {
        self.carpet.get(name).map(String::as_str)
    }
}

/// Fields added later are empty or false in data dumped before they existed. Registries hold each
/// element as its codec writes it, by id or in the registry's order.
pub struct GameData {
    pub mods: Vec<(String, String)>,
    pub redstone_experiments: bool,
    pub minecart_improvements: bool,
    pub settings: Settings,
    pub blocks: Vec<BlockInfo>,
    pub states: Vec<StateInfo>,
    /// Each 16 rows of 16 bits on the sixteenth grid; see [`Collision`].
    pub faces: Vec<[u16; 16]>,
    /// Boxes as `[min x, y, z, max x, y, z]`; see [`Collision`].
    pub shapes: Vec<Vec<[f64; 6]>>,
    pub items: Vec<ItemInfo>,
    /// In the order the game tries them.
    pub recipes: Vec<crate::recipes::Recipe>,
    /// `RecipeManager.getLearnableRecipes`: every recipe but the special ones, with how many
    /// displays the recipe book shows for it.
    pub learnable: std::collections::BTreeMap<String, u32>,
    /// In the order the game tries them.
    pub brewing: Vec<crate::brewing::Brewing>,
    /// Each entity type's id and its classes, from its own up to `Entity`.
    pub entities: Vec<(String, Vec<String>)>,
    /// The record's item id, the song's length in ticks and its comparator output.
    pub jukebox_songs: Vec<(String, u32, u8)>,
    /// Sorted by id, as the game does.
    pub cooking: Vec<crate::cooking::Cooking>,
    pub tree_growers: BTreeMap<String, TreeGrower>,
    pub features: Map<String, Value>,
    pub block_state_providers: Map<String, Value>,
    pub loot_tables: Map<String, Value>,
    pub predicates: Map<String, Value>,
    pub villager_trades: Map<String, Value>,
    pub trade_sets: Map<String, Value>,
    pub damage_types: Map<String, Value>,
    pub item_modifiers: Map<String, Value>,
    pub context_int_providers: Map<String, Value>,
    pub context_float_providers: Map<String, Value>,
    /// In the registry's order.
    pub potions: Vec<String>,
    pub painting_variants: Vec<(String, Value)>,
    /// `Potion.name` by potion id.
    pub potion_names: BTreeMap<String, String>,
    pub component_names: BTreeMap<String, String>,
    pub trial_spawners: Map<String, Value>,
    pub sulfur_cube_archetypes: Vec<(String, Value)>,
    /// Each a list of behaviours a dispenser tries in turn.
    pub dispense_behaviors: Map<String, Value>,
    pub block_transformers: Map<String, Value>,
    /// With `bone_meal_features`, what `getBoneMealFeatures` gives: a feature's id, or the feature
    /// written out.
    pub biomes: Map<String, Value>,
    /// With `spawn_overrides`, and `terrain_adaptation` unless it is `none`.
    pub structures: Vec<(String, Value)>,
    /// The registries of mob variants with spawn conditions, such as `minecraft:wolf_variant`.
    pub spawn_variants: BTreeMap<String, Vec<(String, Value)>>,
    pub enchantments: crate::enchant::Enchantments,
    /// By registry, then tag id, each tag's ids in its order.
    pub registry_tags: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    by_id: HashMap<String, u32>,
    item_by_id: HashMap<String, u32>,
    state_names: Vec<String>,
}

/// Each feature with its weight.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TreeGrower {
    #[serde(rename = "trees")]
    pub trees: Vec<(String, i32)>,
    #[serde(rename = "megaTrees")]
    pub mega_trees: Vec<(String, i32)>,
    #[serde(rename = "flowerTrees")]
    pub flower_trees: Vec<(String, i32)>,
    /// Empty for none.
    #[serde(rename = "shortestTreeType")]
    pub shortest_tree_type: String,
}

#[derive(Deserialize)]
struct RawData {
    mods: Vec<(String, String)>,
    redstone_experiments: bool,
    #[serde(default)]
    minecart_improvements: bool,
    #[serde(default)]
    settings: Settings,
    blocks: Vec<RawBlock>,
    items: Vec<RawItem>,
    #[serde(default)]
    recipes: Vec<Value>,
    #[serde(default)]
    entities: Vec<(String, Vec<String>)>,
    #[serde(default)]
    jukebox_songs: Vec<(String, u32, u8)>,
    #[serde(default)]
    tree_growers: BTreeMap<String, TreeGrower>,
    #[serde(default)]
    features: Map<String, Value>,
    #[serde(default)]
    block_state_providers: Map<String, Value>,
    #[serde(default)]
    loot_tables: Map<String, Value>,
    #[serde(default)]
    predicates: Map<String, Value>,
    #[serde(default)]
    villager_trades: Map<String, Value>,
    #[serde(default)]
    trade_sets: Map<String, Value>,
    #[serde(default)]
    damage_types: Map<String, Value>,
    #[serde(default)]
    item_modifiers: Map<String, Value>,
    #[serde(default)]
    context_int_providers: Map<String, Value>,
    #[serde(default)]
    context_float_providers: Map<String, Value>,
    #[serde(default)]
    potions: Vec<String>,
    #[serde(default)]
    painting_variants: Vec<(String, Value)>,
    #[serde(default)]
    potion_names: BTreeMap<String, String>,
    #[serde(default)]
    component_names: BTreeMap<String, String>,
    #[serde(default)]
    trial_spawners: Map<String, Value>,
    #[serde(default)]
    sulfur_cube_archetypes: Vec<(String, Value)>,
    #[serde(default)]
    dispense_behaviors: Map<String, Value>,
    #[serde(default)]
    block_transformers: Map<String, Value>,
    #[serde(default)]
    biomes: Map<String, Value>,
    #[serde(default)]
    structures: Vec<(String, Value)>,
    #[serde(default)]
    spawn_variants: BTreeMap<String, Vec<(String, Value)>>,
    /// `[[id, definition], ...]` in the registry's order.
    #[serde(default)]
    enchantments: Vec<(String, Value)>,
    #[serde(default)]
    enchantment_providers: Map<String, Value>,
    #[serde(default)]
    registry_tags: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    faces: Vec<[u16; 16]>,
    #[serde(default)]
    shapes: Vec<Vec<f64>>,
}

/// One item as dumped, in the order [`GameData::from_json`] names the fields. Older data lacks the
/// later ones.
#[derive(Deserialize)]
struct RawItem(
    String,
    u32,
    String,
    bool,
    bool,
    Vec<String>,
    String,
    String,
    Value,
    #[serde(default)] Vec<String>,
    #[serde(default)] Option<(i32, f32)>,
    #[serde(default)] i32,
    #[serde(default)] Option<(i32, f32)>,
    #[serde(default)] i32,
    #[serde(default)] Value,
    #[serde(default)] Map<String, Value>,
    #[serde(default)] Option<String>,
    #[serde(default)] Option<Map<String, Value>>,
);

/// One state as dumped: `[values, flags, push, support, colour, light, weak, strong, analog, fluid,
/// cover, collision, lighting]`.
type RawState = (Vec<u8>, u32, u8, u32, u32, u8, Option<[i8; 6]>, Option<[i8; 6]>, i8, String, u8, Vec<u16>, Vec<u16>);

#[derive(Deserialize)]
struct RawBlock {
    id: String,
    classes: Vec<String>,
    overrides: Vec<String>,
    #[serde(default)]
    declared: Map<String, Value>,
    fields: Map<String, Value>,
    hardness: f32,
    #[serde(default)]
    resistance: f32,
    #[serde(default)]
    ignite: i32,
    #[serde(default)]
    burn: i32,
    item: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    instrument: String,
    #[serde(default)]
    ticker: bool,
    #[serde(default)]
    requires_tool: bool,
    #[serde(default)]
    loot: String,
    #[serde(default = "default_motion")]
    motion: [f32; 4],
    #[serde(default)]
    offset: String,
    props: Vec<(String, Vec<String>)>,
    states: Vec<RawState>,
    default: u32,
}

fn default_motion() -> [f32; 4] {
    [0.6, 1.0, 1.0, 0.0]
}

impl GameData {
    pub fn from_json(text: &str) -> Result<GameData> {
        let raw: RawData = serde_json::from_str(text).context("bad game data")?;
        let mut blocks = Vec::with_capacity(raw.blocks.len());
        let mut states = Vec::new();
        let mut state_names = Vec::new();
        for (bi, b) in raw.blocks.into_iter().enumerate() {
            let first = states.len() as StateId;
            // The game lists states with the last property changing fastest.
            let mut strides = vec![1u32; b.props.len()];
            for i in (0..b.props.len().saturating_sub(1)).rev() {
                strides[i] = strides[i + 1] * b.props[i + 1].1.len() as u32;
            }
            let state_count = b.states.len() as u32;
            for (i, s) in b.states.into_iter().enumerate() {
                let at: u32 = s.0.iter().zip(&strides).map(|(&v, &st)| v as u32 * st).sum();
                if at != i as u32 {
                    bail!("states of `{}` are not in the expected order", b.id);
                }
                let push = match s.2 {
                    0 => Push::PushPull,
                    1 => Push::Push,
                    2 => Push::Popped,
                    3 => Push::Immoveable,
                    _ => Push::IgnoreEntity,
                };
                let mut name = b.id.strip_prefix("minecraft:").unwrap_or(&b.id).to_string();
                if !b.props.is_empty() {
                    let mut kv: Vec<_> =
                        b.props.iter().zip(&s.0).map(|((k, vs), &v)| format!("{k}={}", vs[v as usize])).collect();
                    kv.sort();
                    name = format!("{name}[{}]", kv.join(","));
                }
                state_names.push(name);
                states.push(StateInfo {
                    block: bi as u32,
                    values: s.0,
                    flags: s.1,
                    push,
                    support: s.3,
                    color: s.4,
                    light: s.5,
                    weak: s.6,
                    strong: s.7,
                    analog: s.8,
                    fluid: s.9,
                    cover: s.10,
                    dampening: s.12.first().copied().unwrap_or(0) as u8,
                    skylight: s.12.get(1) == Some(&1),
                    occlusion: match s.12.as_slice() {
                        [_, _, f @ ..] if f.len() == 6 => Some([f[0], f[1], f[2], f[3], f[4], f[5]]),
                        _ => None,
                    },
                    collision: match s.11.as_slice() {
                        [0] => Collision::Empty,
                        [1] => Collision::Block,
                        [2, f @ ..] if f.len() >= 6 => Collision::Shape {
                            faces: [f[0], f[1], f[2], f[3], f[4], f[5]],
                            boxes: f.get(6).copied().unwrap_or(u16::MAX),
                        },
                        _ => Collision::Empty,
                    },
                });
            }
            blocks.push(BlockInfo {
                id: b.id,
                classes: b.classes,
                overrides: b.overrides,
                declared: b.declared,
                fields: b.fields,
                hardness: b.hardness,
                resistance: b.resistance,
                ignite: b.ignite,
                burn: b.burn,
                item: b.item,
                tags: b.tags,
                instrument: b.instrument,
                ticker: b.ticker,
                requires_tool: b.requires_tool,
                loot: b.loot,
                motion: b.motion,
                offset: b.offset,
                props: b.props,
                strides,
                first_state: first,
                default_state: first + b.default,
                state_count,
            });
        }
        let by_id = blocks.iter().enumerate().map(|(i, b)| (b.id.clone(), i as u32)).collect();
        let items: Vec<ItemInfo> = raw
            .items
            .into_iter()
            .map(
                |RawItem(
                    id,
                    max_stack,
                    block,
                    fuel,
                    fits_in_containers,
                    tags,
                    dispense,
                    remainder,
                    compost,
                    resists,
                    brewing_fuel,
                    max_damage,
                    cooking_fuel,
                    enchantable,
                    cooking_fuel_component,
                    components,
                    name,
                    own_components,
                )| ItemInfo {
                    id,
                    max_stack,
                    block: (!block.is_empty()).then_some(block),
                    fuel,
                    fits_in_containers,
                    tags,
                    dispense,
                    remainder: (!remainder.is_empty()).then_some(remainder),
                    compost: (!compost.is_null()).then_some(compost),
                    resists,
                    brewing_fuel,
                    max_damage,
                    cooking_fuel,
                    cooking_fuel_component: Some(cooking_fuel_component).filter(|v| !v.is_null()),
                    components,
                    own_components,
                    name,
                    enchantable,
                },
            )
            .collect();
        let item_by_id = items.iter().enumerate().map(|(i, it)| (it.id.clone(), i as u32)).collect();
        Ok(GameData {
            mods: raw.mods,
            redstone_experiments: raw.redstone_experiments,
            minecart_improvements: raw.minecart_improvements,
            settings: raw.settings,
            blocks,
            states,
            items,
            recipes: raw
                .recipes
                .iter()
                .filter(|r| {
                    let ty = r.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
                    ty != "brewing" && !crate::cooking::KINDS.contains(&ty)
                })
                .filter_map(crate::recipes::Recipe::from_json)
                .collect(),
            learnable: raw.recipes.iter().filter_map(crate::recipes::learnable).collect(),
            brewing: raw.recipes.iter().filter_map(crate::brewing::Brewing::from_json).collect(),
            entities: raw.entities,
            jukebox_songs: raw.jukebox_songs,
            tree_growers: raw.tree_growers,
            features: raw.features,
            block_state_providers: raw.block_state_providers,
            loot_tables: raw.loot_tables,
            predicates: raw.predicates,
            villager_trades: raw.villager_trades,
            trade_sets: raw.trade_sets,
            damage_types: raw.damage_types,
            item_modifiers: raw.item_modifiers,
            context_int_providers: raw.context_int_providers,
            context_float_providers: raw.context_float_providers,
            potions: raw.potions,
            painting_variants: raw.painting_variants,
            potion_names: raw.potion_names,
            component_names: raw.component_names,
            trial_spawners: raw.trial_spawners,
            sulfur_cube_archetypes: raw.sulfur_cube_archetypes,
            dispense_behaviors: raw.dispense_behaviors,
            block_transformers: raw.block_transformers,
            biomes: raw.biomes,
            structures: raw.structures,
            spawn_variants: raw.spawn_variants,
            enchantments: crate::enchant::Enchantments::new(
                &raw.enchantments,
                raw.registry_tags.get("minecraft:enchantment").cloned().unwrap_or_default(),
                raw.enchantment_providers,
            ),
            registry_tags: raw.registry_tags,
            cooking: {
                let mut c: Vec<_> = raw.recipes.iter().filter_map(crate::cooking::Cooking::from_json).collect();
                c.sort_by(|a, b| a.id.cmp(&b.id));
                c
            },
            faces: raw.faces,
            shapes: raw.shapes.iter().map(|f| f.as_chunks::<6>().0.to_vec()).collect(),
            by_id,
            item_by_id,
            state_names,
        })
    }

    pub fn has_mod(&self, id: &str) -> bool {
        self.mods.iter().any(|(m, _)| m == id)
    }

    pub fn block_index(&self, id: &str) -> Option<u32> {
        self.by_id.get(id).copied()
    }

    pub fn block(&self, id: &str) -> Option<&BlockInfo> {
        self.block_index(id).map(|i| &self.blocks[i as usize])
    }

    /// `tag` works with or without `#`; empty when the data lacks it.
    pub fn registry_tag(&self, registry: &str, tag: &str) -> &[String] {
        self.registry_tags.get(registry).and_then(|t| t.get(tag.trim_start_matches('#'))).map_or(&[], Vec::as_slice)
    }

    /// No item has the component in data dumped before it was read.
    pub fn has_component_defaults(&self, key: &str) -> bool {
        self.items.iter().any(|i| i.components.contains_key(key))
    }

    pub fn item(&self, id: &str) -> Option<&ItemInfo> {
        self.item_by_id.get(id).map(|&i| &self.items[i as usize])
    }

    pub fn state(&self, id: StateId) -> &StateInfo {
        &self.states[id as usize]
    }

    pub fn block_of(&self, id: StateId) -> &BlockInfo {
        &self.blocks[self.states[id as usize].block as usize]
    }

    pub fn name(&self, id: StateId) -> &str {
        &self.state_names[id as usize]
    }

    pub fn to_state(&self, id: StateId) -> BlockState {
        BlockState::parse(self.name(id)).expect("game state names parse")
    }

    /// Properties the text leaves out come from the block's default state.
    pub fn id_of(&self, state: &BlockState) -> Result<StateId> {
        let bi = self.block_index(&state.name).ok_or_else(|| anyhow!("unknown block `{}`", state.name))?;
        let b = &self.blocks[bi as usize];
        let mut values = self.states[b.default_state as usize].values.clone();
        for (k, v) in &state.props {
            let Some(pi) = b.prop_index(k) else {
                bail!("`{}` has no property `{k}`; it has {}", state.short_name(), self.prop_list(b))
            };
            let Some(vi) = b.props[pi].1.iter().position(|x| x == v) else {
                bail!("`{}` property `{k}` cannot be `{v}`; it takes {}", state.short_name(), b.props[pi].1.join(", "))
            };
            values[pi] = vi as u8;
        }
        Ok(b.state_for(&values))
    }

    fn prop_list(&self, b: &BlockInfo) -> String {
        if b.props.is_empty() {
            "none".into()
        } else {
            b.props.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")
        }
    }

    pub fn get(&self, id: StateId, prop: &str) -> Option<&str> {
        let s = self.state(id);
        let b = &self.blocks[s.block as usize];
        let pi = b.prop_index(prop)?;
        Some(&b.props[pi].1[s.values[pi] as usize])
    }

    /// The state itself if the block lacks the property or value.
    pub fn with(&self, id: StateId, prop: &str, value: &str) -> StateId {
        let s = self.state(id);
        let b = &self.blocks[s.block as usize];
        let Some(pi) = b.prop_index(prop) else { return id };
        let Some(vi) = b.props[pi].1.iter().position(|x| x == value) else { return id };
        let (old, stride) = (s.values[pi] as u32, b.strides[pi]);
        id - old * stride + vi as u32 * stride
    }
}

impl GameData {
    /// Relative to the block.
    pub fn boxes(&self, s: StateId) -> &[[f64; 6]] {
        const FULL: [[f64; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        match self.states[s as usize].collision {
            Collision::Empty => &[],
            Collision::Block => &FULL,
            Collision::Shape { boxes, .. } => self.shapes.get(boxes as usize).map_or(&[], |b| b.as_slice()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enchantments_tags_and_enchantability_load_and_old_data_still_does() {
        let old = r#"{"mods": [], "redstone_experiments": false, "blocks": [],
            "items": [["minecraft:book", 64, "", false, true, [], "", "", null]]}"#;
        let d = GameData::from_json(old).unwrap();
        assert!(d.enchantments.is_empty());
        assert!(!d.minecart_improvements);
        assert_eq!(d.item("minecraft:book").unwrap().enchantable, 0);
        assert!(d.registry_tag("minecraft:instrument", "#minecraft:goat_horns").is_empty());
        assert!(d.sulfur_cube_archetypes.is_empty());
        assert!(d.structures.is_empty());
        assert_eq!(d.items[0].name, None);
        assert_eq!(d.items[0].own_components, None);
        assert!(!d.has_component_defaults("minecraft:repairable"));

        let new = r##"{"mods": [], "redstone_experiments": false, "minecart_improvements": true, "blocks": [],
            "items": [["minecraft:book", 64, "", false, true, [], "", "", null, [], null, 0, null, 1],
                ["minecraft:mace", 1, "", false, true, [], "", "", null, [], null, 500, null, 15, null,
                    {"minecraft:repairable": {"items": "minecraft:breeze_rod"}}, "Mace", {"minecraft:rarity": "epic"}]],
            "enchantments": [["minecraft:mending", {"anvil_cost": 4, "description": {"translate": "enchantment.minecraft.mending"},
                "max_cost": {"base": 75, "per_level_above_first": 25}, "max_level": 1,
                "min_cost": {"base": 25, "per_level_above_first": 25}, "slots": ["any"],
                "supported_items": "#minecraft:enchantable/durability", "weight": 2}]],
            "enchantment_providers": {"minecraft:enderman_loot_drop": {"type": "minecraft:single",
                "enchantment": "minecraft:silk_touch", "level": 1}},
            "sulfur_cube_archetypes": [["minecraft:sticky", {"items": "#minecraft:x"}], ["minecraft:light", {}]],
            "structures": [["minecraft:fortress", {"type": "minecraft:fortress", "spawn_overrides": {}}]],
            "registry_tags": {"minecraft:enchantment": {"minecraft:treasure": ["minecraft:mending"]},
                "minecraft:instrument": {"minecraft:goat_horns": ["minecraft:ponder_goat_horn", "minecraft:sing_goat_horn"]}}}"##;
        let d = GameData::from_json(new).unwrap();
        assert!(d.minecart_improvements);
        assert_eq!(d.item("minecraft:book").unwrap().enchantable, 1);
        let ids: Vec<&str> = d.sulfur_cube_archetypes.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["minecraft:sticky", "minecraft:light"]);
        assert_eq!(d.structures[0].1["type"], "minecraft:fortress");
        assert_eq!(d.item("minecraft:mace").unwrap().name.as_deref(), Some("Mace"));
        assert_eq!(d.item("minecraft:mace").unwrap().own_components.as_ref().unwrap()["minecraft:rarity"], "epic");
        assert!(d.has_component_defaults("minecraft:repairable") && !d.has_component_defaults("minecraft:dye"));
        assert_eq!(d.enchantments.get("minecraft:mending").unwrap().weight, 2);
        assert_eq!(d.enchantments.tag("minecraft:treasure"), ["minecraft:mending"]);
        assert!(d.enchantments.providers.contains_key("minecraft:enderman_loot_drop"));
        assert_eq!(d.registry_tag("minecraft:instrument", "#minecraft:goat_horns")[1], "minecraft:sing_goat_horn");
    }
}

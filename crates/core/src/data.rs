//! What the game says about its own blocks and items, as the bench mod dumps it.

use crate::{BlockState, Dir};
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// A global block state id: an index into `GameData::states`.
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
}

/// How a block reacts to a piston, in the game's `PushReaction` order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Push {
    Normal,
    Destroy,
    Block,
    Ignore,
    PushOnly,
}

/// The kinds of support a face can give, as the game's `SupportType`.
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
    /// The block's own settings, such as `ticksToStayPressed` or `isSticky`.
    pub fields: Map<String, Value>,
    pub hardness: f32,
    pub item: String,
    pub props: Vec<(String, Vec<String>)>,
    pub first_state: StateId,
    pub default_state: StateId,
    lookup: HashMap<Vec<u8>, StateId>,
}

impl BlockInfo {
    pub fn is_a(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }

    pub fn overrides(&self, method: &str) -> bool {
        self.overrides.iter().any(|m| m == method)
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
}

pub struct StateInfo {
    pub block: u32,
    pub values: Vec<u8>,
    pub flags: u32,
    pub push: Push,
    support: u32,
    pub color: u32,
    pub light: u8,
    /// Weak and strong signal out of each face, by direction, when the state alone decides it.
    pub weak: Option<[i8; 6]>,
    pub strong: Option<[i8; 6]>,
    pub analog: i8,
    /// `minecraft:water:8` for a state holding a fluid, else empty.
    pub fluid: String,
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
}

/// Every block state and item of one game, with the mods that shaped it.
pub struct GameData {
    pub mods: Vec<(String, String)>,
    pub redstone_experiments: bool,
    pub blocks: Vec<BlockInfo>,
    pub states: Vec<StateInfo>,
    pub items: Vec<ItemInfo>,
    by_id: HashMap<String, u32>,
    item_by_id: HashMap<String, u32>,
    state_names: Vec<String>,
}

#[derive(Deserialize)]
struct RawData {
    mods: Vec<(String, String)>,
    redstone_experiments: bool,
    blocks: Vec<RawBlock>,
    items: Vec<(String, u32, String)>,
}

#[derive(Deserialize)]
struct RawBlock {
    id: String,
    classes: Vec<String>,
    overrides: Vec<String>,
    fields: Map<String, Value>,
    hardness: f32,
    item: String,
    props: Vec<(String, Vec<String>)>,
    states: Vec<(Vec<u8>, u32, u8, u32, u32, u8, Option<[i8; 6]>, Option<[i8; 6]>, i8, String)>,
    default: u32,
}

impl GameData {
    pub fn from_json(text: &str) -> Result<GameData> {
        let raw: RawData = serde_json::from_str(text).context("bad game data")?;
        let mut blocks = Vec::with_capacity(raw.blocks.len());
        let mut states = Vec::new();
        let mut state_names = Vec::new();
        for (bi, b) in raw.blocks.into_iter().enumerate() {
            let first = states.len() as StateId;
            let mut lookup = HashMap::new();
            for (i, s) in b.states.into_iter().enumerate() {
                let push = match s.2 {
                    0 => Push::Normal,
                    1 => Push::Destroy,
                    2 => Push::Block,
                    3 => Push::Ignore,
                    _ => Push::PushOnly,
                };
                let mut name = b.id.strip_prefix("minecraft:").unwrap_or(&b.id).to_string();
                if !b.props.is_empty() {
                    let mut kv: Vec<_> =
                        b.props.iter().zip(&s.0).map(|((k, vs), &v)| format!("{k}={}", vs[v as usize])).collect();
                    kv.sort();
                    name = format!("{name}[{}]", kv.join(","));
                }
                state_names.push(name);
                lookup.insert(s.0.clone(), first + i as StateId);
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
                });
            }
            blocks.push(BlockInfo {
                id: b.id,
                classes: b.classes,
                overrides: b.overrides,
                fields: b.fields,
                hardness: b.hardness,
                item: b.item,
                props: b.props,
                first_state: first,
                default_state: first + b.default,
                lookup,
            });
        }
        let by_id = blocks.iter().enumerate().map(|(i, b)| (b.id.clone(), i as u32)).collect();
        let items: Vec<ItemInfo> = raw
            .items
            .into_iter()
            .map(|(id, max_stack, block)| ItemInfo { id, max_stack, block: (!block.is_empty()).then_some(block) })
            .collect();
        let item_by_id = items.iter().enumerate().map(|(i, it)| (it.id.clone(), i as u32)).collect();
        Ok(GameData {
            mods: raw.mods,
            redstone_experiments: raw.redstone_experiments,
            blocks,
            states,
            items,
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

    pub fn item(&self, id: &str) -> Option<&ItemInfo> {
        self.item_by_id.get(id).map(|&i| &self.items[i as usize])
    }

    pub fn state(&self, id: StateId) -> &StateInfo {
        &self.states[id as usize]
    }

    pub fn block_of(&self, id: StateId) -> &BlockInfo {
        &self.blocks[self.states[id as usize].block as usize]
    }

    /// The state's text form, `minecraft:` left out.
    pub fn name(&self, id: StateId) -> &str {
        &self.state_names[id as usize]
    }

    pub fn to_state(&self, id: StateId) -> BlockState {
        BlockState::parse(self.name(id)).expect("game state names parse")
    }

    /// Finds a state, taking properties the text leaves out from the block's default state.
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
        Ok(b.lookup[&values])
    }

    fn prop_list(&self, b: &BlockInfo) -> String {
        if b.props.is_empty() { "none".into() } else { b.props.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ") }
    }

    /// The value of a property of a state, if the block has it.
    pub fn get(&self, id: StateId, prop: &str) -> Option<&str> {
        let s = self.state(id);
        let b = &self.blocks[s.block as usize];
        let pi = b.prop_index(prop)?;
        Some(&b.props[pi].1[s.values[pi] as usize])
    }

    /// The same state with one property changed; the state itself if the block lacks it.
    pub fn with(&self, id: StateId, prop: &str, value: &str) -> StateId {
        let s = self.state(id);
        let b = &self.blocks[s.block as usize];
        let Some(pi) = b.prop_index(prop) else { return id };
        let Some(vi) = b.props[pi].1.iter().position(|x| x == value) else { return id };
        let mut values = s.values.clone();
        values[pi] = vi as u8;
        b.lookup[&values]
    }
}

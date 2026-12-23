//! What is done to a world and what is asked of it, written down so it runs the same on either side.

use crate::{Seen, World, items, number, short, text};
use anyhow::{Result, bail};
use rdk_core::data::{GameData, Support};
use rdk_core::nbt::{Nbt, from_snbt, path, to_snbt};
use rdk_core::{Area, BlockState, Dir, Pos, StatePattern, Volume};
use rdk_sim::world::Stack;
use rdk_sim::{Dimension, ItemTest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// One thing done to a world.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    /// Sets a block as `/setblock` does; `strict` sends no updates.
    Set {
        at: Pos,
        state: String,
        #[serde(default)]
        strict: bool,
    },
    /// Fills a box as `/fill` does, or only where the block `only` is.
    Fill {
        from: Pos,
        to: Pos,
        state: String,
        #[serde(default)]
        only: Option<String>,
        #[serde(default)]
        strict: bool,
    },
    /// Sets the blocks of a drawing whose lowest north-west corner is `at`: `layers` go up, their
    /// rows south, their characters east, and `legend` tells the block each character stands for.
    /// `.` and a space leave what is there. Whole blocks go first, so what hangs on them stays, and
    /// `redstone_wire` with no properties is placed as a player does, so it connects.
    Build {
        at: Pos,
        legend: BTreeMap<char, String>,
        layers: Vec<Vec<String>>,
        #[serde(default)]
        strict: bool,
    },
    /// Places a block as a player does, then clicks it until it matches.
    Place {
        at: Pos,
        state: String,
    },
    /// Right-clicks a block with an empty hand or `item`.
    Use {
        at: Pos,
        #[serde(default)]
        face: Option<Dir>,
        #[serde(default)]
        item: Option<String>,
        /// Whether the player sneaks, so that an item in hand is used on the block itself.
        #[serde(default)]
        sneak: bool,
    },
    /// Right-clicks the entity of a type nearest to the middle of an area.
    Interact {
        entity: String,
        #[serde(rename = "in")]
        area: Area,
        #[serde(default)]
        item: Option<String>,
        #[serde(default)]
        sneak: bool,
    },
    /// Hits the entity of a type nearest to the middle of an area, at full strength, standing south of it.
    Attack {
        entity: String,
        #[serde(rename = "in")]
        area: Area,
        #[serde(default)]
        item: Option<String>,
    },
    /// Breaks a block as a survival player.
    Mine {
        at: Pos,
        #[serde(default)]
        tool: Option<String>,
    },
    /// Puts items into a container, by `slot` or wherever they fit.
    Insert {
        at: Pos,
        item: String,
        #[serde(default)]
        count: Option<u32>,
        #[serde(default)]
        slot: Option<u32>,
    },
    /// Takes items out of a container: those of `item`, from `slot`, or everything.
    Take {
        at: Pos,
        #[serde(default)]
        item: Option<String>,
        #[serde(default)]
        count: Option<u32>,
        #[serde(default)]
        slot: Option<u32>,
    },
    /// Summons an entity with its feet at `pos`; `nbt` is SNBT.
    Summon {
        entity: String,
        pos: [f64; 3],
        #[serde(default)]
        nbt: Option<String>,
    },
    /// Removes every entity but players that is partly in an area.
    Remove {
        #[serde(rename = "in")]
        area: Area,
    },
    /// Puts the one bystander there is at `pos`, whom mobs and spawners look for.
    Player {
        pos: [f64; 3],
        #[serde(default)]
        creative: bool,
    },
    /// Opens a container's lid, as a player at its menu does.
    Open {
        at: Pos,
    },
    Close {
        at: Pos,
    },
    /// Runs a command with no relative place.
    Command {
        cmd: String,
    },
    /// Lets the game run.
    Tick {
        n: u32,
    },
    /// Lets the game run until `check` holds, for at most `max` ticks.
    Until {
        check: Check,
        max: u32,
    },
    /// Pastes a volume with no updates.
    #[serde(skip)]
    Paste(Arc<Volume>),
    /// Goes to another dimension of the world; see [`World::enter`].
    #[serde(skip)]
    Enter(Dimension),
}

/// Something that holds in a world or does not.
///
/// `at` with `is`, `not`, `changed` or `item` asks about a block, and `in` with `is` or `not` about
/// each block of a box; `entity` with `in` counts entities, or with `item` the items lying there, and
/// with `health`, `feet` or `stuck` only those of which that holds; `all` and `any` join others.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Check {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Pos>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not: Option<String>,
    /// Whether the block differs from when the wait began, or must not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// The least health an entity has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<f64>,
    /// The lowest its feet are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feet: Option<f64>,
    /// Whether its eyes are in a block that suffocates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stuck: Option<bool>,
    /// At least this many; 1 unless `most` is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// At most this many.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub all: Vec<Check>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub any: Vec<Check>,
}

/// What one [`Op`] came to.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Done {
    /// Game ticks that ran.
    pub ticks: u32,
    /// Whether it did not go as asked; `said` then tells why.
    pub failed: bool,
    pub said: Option<String>,
}

impl Done {
    fn fail(why: impl Into<String>) -> Done {
        Done { failed: true, said: Some(why.into()), ticks: 0 }
    }

    fn say(what: impl Into<String>) -> Done {
        Done { said: Some(what.into()), ..Done::default() }
    }
}

/// The box around every place some operations name.
pub fn bounds<'a>(ops: impl IntoIterator<Item = &'a Op>) -> Option<Area> {
    let cell = |p: &[f64; 3]| Area::point(Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32));
    ops.into_iter()
        .filter_map(|op| match op {
            Op::Set { at, .. }
            | Op::Place { at, .. }
            | Op::Use { at, .. }
            | Op::Mine { at, .. }
            | Op::Insert { at, .. }
            | Op::Take { at, .. }
            | Op::Open { at }
            | Op::Close { at } => Some(Area::point(*at)),
            Op::Fill { from, to, .. } => Some(Area::new(*from, *to)),
            Op::Build { at, layers, .. } => {
                let rows = layers.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let wide = layers.iter().flatten().map(|r| r.chars().count()).max().unwrap_or(0).max(1);
                Some(Area::at(*at, Pos::new(wide as i32, layers.len().max(1) as i32, rows as i32)))
            }
            Op::Summon { pos, .. } | Op::Player { pos, .. } => Some(cell(pos)),
            Op::Until { check, .. } => check.bounds(),
            Op::Remove { area } | Op::Interact { area, .. } | Op::Attack { area, .. } => Some(*area),
            Op::Paste(v) => Some(v.area),
            Op::Command { .. } | Op::Tick { .. } | Op::Enter(_) => None,
        })
        .reduce(|a, b| a.union(&b))
}

/// Up to three names of `known` that look like `name`.
fn alike<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Vec<String> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let mut near: Vec<(usize, &str)> = known
        .map(|k| k.strip_prefix("minecraft:").unwrap_or(k))
        .filter_map(|k| {
            let d = distance(name, k);
            let part = k.contains(name) || name.split('_').any(|w| w.len() > 3 && k.split('_').any(|x| x == w));
            (d <= (name.len() / 3).max(2) || part).then_some((d, k))
        })
        .collect();
    near.sort();
    near.into_iter().take(3).map(|(_, k)| k.to_string()).collect()
}

/// The Levenshtein distance.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == *cb { diagonal } else { 1 + diagonal.min(row[j]).min(row[j + 1]) };
            diagonal = row[j + 1];
            row[j + 1] = cost;
        }
    }
    row[b.len()]
}

fn unknown<'a>(what: &str, name: &str, known: impl Iterator<Item = &'a str>) -> anyhow::Error {
    let near = alike(name, known);
    let hint = if near.is_empty() { String::new() } else { format!("; did you mean {}?", near.join(", ")) };
    anyhow::anyhow!("there is no {what} `{name}`{hint}")
}

/// Checks that the game has a block state, and tells what is close when it has not.
pub(crate) fn name_help(data: &GameData, state: &BlockState) -> Result<()> {
    if data.block_index(&state.name).is_none() {
        return Err(unknown("block", state.short_name(), data.blocks.iter().map(|b| b.id.as_str())));
    }
    data.id_of(state).map(|_| ())
}

/// The block state in text that may end in a block entity's tag.
fn state_help(data: &GameData, state: &str) -> Result<()> {
    name_help(data, &BlockState::parse(state.split('{').next().unwrap_or(state))?)
}

/// The entity type's id, without `minecraft:`.
fn entity_help(data: &GameData, id: &str) -> Result<String> {
    let id = short(id);
    if !data.entities.iter().any(|(e, _)| short(e) == id) {
        return Err(unknown("entity", &id, data.entities.iter().map(|(e, _)| e.as_str())));
    }
    if id == "player" {
        bail!(
            "players are not looked for: name another entity, such as a summoned mannequin, which falls, is pushed and hurt like a person"
        );
    }
    Ok(id)
}

/// Refuses a place no entity can be put at (`Level.isInSpawnableBounds`).
fn spawnable(pos: &[f64; 3]) -> Result<()> {
    let [x, y, z] = *pos;
    if x.abs() < 3e7 && z.abs() < 3e7 && y.abs() < 2e7 {
        return Ok(());
    }
    bail!("{x} {y} {z} is outside the world")
}

/// The item id in text that may go on with components, in full.
fn item_help(data: &GameData, item: &str) -> Result<String> {
    let id = rdk_core::full_name(item.split('[').next().unwrap_or(item).trim());
    if data.item(&id).is_none() {
        return Err(unknown("item", &short(&id), data.items.iter().map(|i| i.id.as_str())));
    }
    Ok(id)
}

/// The item a player holds, in full.
fn held_help(data: &GameData, item: &str) -> Result<String> {
    if item.contains('[') {
        bail!("`{item}`: what a player holds here is the plain item, so its components would be left out");
    }
    item_help(data, item)
}

/// Which items are meant.
#[derive(Clone, Debug)]
struct Wanted {
    /// As it was asked for, an id without `minecraft:`.
    told: String,
    /// Where more than the id is asked.
    test: Option<ItemTest>,
}

impl Wanted {
    /// Reads an id, or what `/clear` takes: `potion[potion_contents={potion:"minecraft:water"}]`, `#logs`.
    fn read(w: &mut World, text: &str, at: Pos) -> Result<Wanted> {
        let text = text.trim();
        let more = text.contains('[');
        if !text.starts_with(['#', '*']) {
            let id = item_help(w.data(), text)?;
            if !more {
                return Ok(Wanted { told: short(&id), test: None });
            }
        }
        let place = at + w.origin();
        match w.judge(|sim| sim.item_test(text, place)) {
            Ok(test) => Ok(Wanted { told: text.to_string(), test: Some(test) }),
            Err(e) => bail!(
                "item `{text}`: {}{}; it is written as in `/clear`, such as potion[potion_contents={{potion:\"minecraft:water\"}}] or stone[!custom_name]",
                e.message,
                e.cursor.map_or(String::new(), |c| format!(" (at character {c})"))
            ),
        }
    }

    fn fits(&self, w: &mut World, s: &Slot, at: Pos) -> bool {
        let Some(test) = &self.test else { return s.item == self.told };
        let item = rdk_core::full_name(&s.item).to_string();
        let max = w.data().item(&item).map_or(64, |i| i.max_stack);
        let st = Stack { item, count: s.count, max, components: s.components.clone() };
        let place = at + w.origin();
        w.judge(|sim| sim.item_fits(test, &st, place))
    }
}

/// How many items of each kind there are, those with other components apart and written as a check
/// takes them: `3 potion[potion_contents={potion:"minecraft:water"}], 1 stone`.
pub fn kinds_of(slots: &[Slot]) -> String {
    /// The most kinds, and characters of one, that are told.
    const MOST: (usize, usize) = (8, 160);
    let mut kinds: BTreeMap<(&str, Option<&str>), u32> = BTreeMap::new();
    for s in slots {
        *kinds.entry((&s.item, s.components.as_deref())).or_default() += s.count;
    }
    let one = |((item, components), n): (&(&str, Option<&str>), &u32)| {
        let parts = match components.map(from_snbt) {
            Some(Ok(Nbt::Compound(m))) => {
                let mut parts: Vec<String> = m
                    .iter()
                    .map(|(k, v)| match k.strip_prefix('!') {
                        Some(k) => format!("!{}", short(k)),
                        None => format!("{}={}", short(k), to_snbt(v)),
                    })
                    .collect();
                parts.sort();
                format!("[{}]", parts.join(","))
            }
            _ => String::new(),
        };
        match parts.char_indices().nth(MOST.1) {
            Some((end, _)) => format!("{n} {item}{}...", &parts[..end]),
            None => format!("{n} {item}{parts}"),
        }
    };
    let more = kinds.len().saturating_sub(MOST.0);
    let told: Vec<String> = kinds.iter().take(MOST.0).map(one).collect();
    told.join(", ") + &if more > 0 { format!(" and {more} more kinds") } else { String::new() }
}

/// One filled slot of a container.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub slot: u32,
    /// The item, without `minecraft:`.
    pub item: String,
    pub count: u32,
    /// Its components as SNBT, where it has any.
    pub components: Option<String>,
}

/// The stack an `ItemStack` tag holds, in the slot it names or else in `slot`.
fn slot_of(n: &Nbt, slot: u32) -> Option<Slot> {
    Some(Slot {
        slot: number(path(n, &["Slot"])).map_or(slot, |s| s as u32),
        item: short(text(path(n, &["id"]))?),
        count: number(path(n, &["count"])).unwrap_or(1.0) as u32,
        components: path(n, &["components"]).map(to_snbt),
    })
}

/// The items a block entity's tag saves.
pub fn slots_of(tag: &Nbt) -> Vec<Slot> {
    let mut out: Vec<Slot> =
        items(path(tag, &["Items"])).iter().enumerate().filter_map(|(i, n)| slot_of(n, i as u32)).collect();
    // Blocks that hold a single stack: decorated pots, jukeboxes and lecterns.
    out.extend(["item", "RecordItem", "Book"].iter().filter_map(|k| slot_of(path(tag, &[k])?, 0)));
    out.sort_by_key(|s| s.slot);
    out
}

/// How many slots a container block has; none for other blocks.
pub fn container_size(name: &str) -> Option<u32> {
    let name = name.split('[').next().unwrap_or(name);
    Some(match name {
        "hopper" | "brewing_stand" => 5,
        "dispenser" | "dropper" | "crafter" => 9,
        "furnace" | "blast_furnace" | "smoker" | "shelf" => 3,
        "chiseled_bookshelf" => 6,
        "decorated_pot" | "jukebox" | "lectern" => 1,
        "barrel" => 27,
        n if n.ends_with("_shelf") => 3,
        n if n.ends_with("shulker_box") || n.ends_with("chest") && n != "ender_chest" => 27,
        _ => return None,
    })
}

/// The slots of a chest, or of one half of a double one.
const CHEST_SIZE: u32 = 27;

fn short_of(state: &str) -> &str {
    state.split('[').next().unwrap_or(state)
}

/// Where the other half of a double chest is, as `ChestBlock.getConnectedDirection` tells, and
/// whether the block at `p` holds the first slots: the right half does (`getBlockType`).
pub fn other_half(block: &str, p: Pos) -> Option<(Pos, bool)> {
    let state = BlockState::parse(block).ok().filter(|s| s.short_name().ends_with("chest"))?;
    let facing: Dir = serde_json::from_value(state.get("facing")?.into()).ok()?;
    let (right, turn) = match state.get("type")? {
        "left" => (false, 1),
        "right" => (true, 3),
        _ => return None,
    };
    let round = [Dir::North, Dir::East, Dir::South, Dir::West];
    let way = round[(round.iter().position(|d| *d == facing)? + turn) % 4];
    Some((p.offset(way), right))
}

/// The largest box a check looks through, each tick.
const MOST_CHECKED: usize = 32_768;

const ASKS_NOTHING: &str = "a check asks nothing: give `at` with `is`, `not`, `changed`, `item` or `count`; `in` with `is` or `not`; \
    `entity` with `in`; or `all` or `any`";

/// What is asked of the body of an entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Body {
    health: Option<f64>,
    feet: Option<f64>,
    stuck: Option<bool>,
}

impl Body {
    fn fits(&self, e: &Seen) -> bool {
        let health = number(e.get(&["Health"]));
        self.health.is_none_or(|least| health.is_some_and(|h| h >= least))
            // A block a little lower than it was drawn is no hole.
            && self.feet.is_none_or(|least| e.pos[1] >= least - 1e-4)
            && self.stuck.is_none_or(|s| s == e.in_wall)
    }
}

/// Where an entity is and how it fares.
fn fares(e: &Seen) -> String {
    let [x, y, z] = e.pos;
    let health = number(e.get(&["Health"])).map_or(String::new(), |h| format!(", health {h}"));
    format!("feet at {x:.3} {y:.3} {z:.3}{health}{}", if e.in_wall { ", eyes in a block" } else { "" })
}

/// A [`Check`] made ready: names checked and what to compare with looked up.
#[derive(Clone, Debug)]
pub struct Watch(Kind);

#[derive(Clone, Debug)]
enum Kind {
    Block {
        at: Pos,
        want: StatePattern,
        negate: bool,
    },
    Box {
        area: Area,
        want: StatePattern,
        negate: bool,
    },
    Changed {
        at: Pos,
        before: String,
        want: bool,
    },
    /// Items in a container, those of every kind without `item`.
    Items {
        at: Pos,
        item: Option<Wanted>,
        min: u32,
        max: u32,
    },
    Entities {
        id: String,
        item: Option<Wanted>,
        body: Body,
        area: Area,
        min: u32,
        max: u32,
    },
    Join {
        all: bool,
        parts: Vec<Kind>,
    },
}

impl Check {
    /// The box around every place it asks about.
    pub fn bounds(&self) -> Option<Area> {
        let own = self.at.map(Area::point).into_iter().chain(self.area);
        own.chain(self.all.iter().chain(&self.any).filter_map(Check::bounds)).reduce(|a, b| a.union(&b))
    }

    /// Makes the check ready to ask of `w`; `changed` compares with how `w` is now.
    pub fn watch(&self, w: &mut World) -> Result<Watch> {
        Ok(Watch(self.kind(w)?))
    }

    /// Refuses a question of which a part would go unasked, or whose answer is known before.
    fn sound(&self) -> Result<()> {
        let block = self.is.is_some() || self.not.is_some();
        let amount = self.item.is_some() || self.count.is_some() || self.most.is_some();
        let own = block || amount || self.changed.is_some() || self.entity.is_some();
        if let (Some(least), Some(most)) = (self.count, self.most)
            && least > most
        {
            bail!("`count` {least} is the least and `most` {most} the most, so it can never hold");
        }
        if self.count == Some(0) && self.most.is_none() {
            bail!("`count` 0 always holds; `most` 0 asks that there is none");
        }
        let body = self.health.is_some() || self.feet.is_some() || self.stuck.is_some();
        if body && (self.entity.is_none() || self.item.is_some()) {
            bail!("`health`, `feet` and `stuck` are asked of an `entity` in an area, not of items or blocks");
        }
        if self.entity.is_some() && (self.at.is_some() || block || self.changed.is_some()) {
            bail!(
                "`entity` goes with `in`, `item`, `health`, `feet`, `stuck`, `count` and `most` only: join it with other checks by `all`"
            );
        }
        if self.at.is_some() && self.area.is_some() {
            bail!("give `at` or `in`, not both: `all` joins two checks");
        }
        if self.area.is_some() && self.entity.is_none() && (amount || self.changed.is_some()) {
            bail!("of the blocks `in` an area only `is` and `not` can be asked");
        }
        if own && self.at.is_none() && self.area.is_none() {
            bail!("say where: `at` for a block, `in` for an area");
        }
        if !own && (self.at.is_some() || self.area.is_some()) {
            bail!(ASKS_NOTHING);
        }
        Ok(())
    }

    fn kind(&self, w: &mut World) -> Result<Kind> {
        self.sound()?;
        if let Some(area) = self.at.map(Area::point).or(self.area.filter(|_| self.entity.is_none())) {
            w.inside(area)?;
        }
        let (min, max) = (self.count.unwrap_or(self.most.is_none() as u32), self.most.unwrap_or(u32::MAX));
        let mut found = Vec::new();
        if let Some(id) = &self.entity {
            let Some(area) = self.area else { bail!("a check on `entity` needs `in`: [[x,y,z],[x,y,z]]") };
            let item = self.item.as_deref().map(|i| Wanted::read(w, i, area.min)).transpose()?;
            if item.is_some() && short(id) != "item" {
                bail!("`item` with `entity` counts items lying about: use entity `item`");
            }
            let id = entity_help(w.data(), id)?;
            let body = Body { health: self.health, feet: self.feet, stuck: self.stuck };
            found.push(Kind::Entities { id, item, body, area, min, max });
        }
        if let (Some(area), None, None) = (self.area, &self.entity, self.at) {
            if area.volume() > MOST_CHECKED {
                bail!("a check looks at {MOST_CHECKED} blocks at most, and that box has {}", area.volume());
            }
            for (state, negate) in [(&self.is, false), (&self.not, true)] {
                if let Some(state) = state {
                    let want = StatePattern::parse(state)?;
                    name_help(w.data(), &want.0)?;
                    found.push(Kind::Box { area, want, negate });
                }
            }
        }
        if let Some(at) = self.at {
            for (state, negate) in [(&self.is, false), (&self.not, true)] {
                if let Some(state) = state {
                    let want = StatePattern::parse(state)?;
                    name_help(w.data(), &want.0)?;
                    found.push(Kind::Block { at, want, negate });
                }
            }
            if let Some(want) = self.changed {
                found.push(Kind::Changed { at, before: w.block(at)?, want });
            }
            if self.entity.is_none() && (self.item.is_some() || self.count.is_some() || self.most.is_some()) {
                let item = self.item.as_deref().map(|i| Wanted::read(w, i, at)).transpose()?;
                found.push(Kind::Items { at, item, min, max });
            }
        }
        for (parts, all) in [(&self.all, true), (&self.any, false)] {
            if !parts.is_empty() {
                let parts = parts.iter().map(|c| c.kind(w)).collect::<Result<_>>()?;
                found.push(Kind::Join { all, parts });
            }
        }
        match found.len() {
            0 => bail!(ASKS_NOTHING),
            1 => Ok(found.remove(0)),
            _ => Ok(Kind::Join { all: true, parts: found }),
        }
    }
}

impl Watch {
    pub fn holds(&self, w: &mut World) -> Result<bool> {
        self.0.holds(w)
    }

    /// What it finds now, whether it holds or not.
    pub fn found(&self, w: &mut World) -> Result<String> {
        self.0.found(w)
    }

    /// Which items it counts now, where they have components that it does not ask about.
    pub fn counted(&self, w: &mut World) -> Result<Option<String>> {
        self.0.counted(w)
    }
}

impl Kind {
    fn count(&self, w: &mut World) -> Result<u32> {
        Ok(match self {
            Kind::Entities { id, item: None, body, area, .. } => {
                w.entities(*area)?.iter().filter(|e| e.id == *id && body.fits(e)).count() as u32
            }
            _ => self.items(w)?.0.iter().map(|s| s.count).sum(),
        })
    }

    /// The items it counts, and those it leaves out.
    fn items(&self, w: &mut World) -> Result<(Vec<Slot>, Vec<Slot>)> {
        let (all, item, at) = match self {
            Kind::Items { at, item, .. } => (w.slots(*at)?, item, *at),
            Kind::Entities { id, item: item @ Some(_), area, .. } => {
                let seen = w.entities(*area)?;
                let lying = seen.iter().filter(|e| e.id == *id).filter_map(|e| slot_of(e.get(&["Item"])?, 0));
                (lying.collect(), item, area.min)
            }
            _ => return Ok((Vec::new(), Vec::new())),
        };
        Ok(all.into_iter().partition(|s| item.as_ref().is_none_or(|i| i.fits(w, s, at))))
    }

    fn counted(&self, w: &mut World) -> Result<Option<String>> {
        if let Kind::Join { parts, .. } = self {
            let mut told = Vec::new();
            for p in parts {
                if p.holds(w)? {
                    told.extend(p.counted(w)?);
                }
            }
            return Ok((!told.is_empty()).then(|| told.join("; ")));
        }
        if let Kind::Items { item: Some(Wanted { test: Some(_), .. }), .. }
        | Kind::Entities { item: Some(Wanted { test: Some(_), .. }), .. } = self
        {
            return Ok(None);
        }
        let (items, _) = self.items(w)?;
        Ok(items.iter().any(|s| s.components.is_some()).then(|| kinds_of(&items)))
    }

    /// Of which kinds the items it counts are, or which are there where it counts none.
    fn told_kinds(&self, w: &mut World) -> Result<String> {
        let (items, others) = self.items(w)?;
        let kinds: BTreeSet<_> = items.iter().map(|s| (&s.item, &s.components)).collect();
        Ok(match self.counted(w)? {
            _ if kinds.len() > 1 => format!(": {}", kinds_of(&items)),
            Some(told) => format!(": {told}"),
            None if items.is_empty() && !others.is_empty() => format!("; there are {}", kinds_of(&others)),
            None => String::new(),
        })
    }

    fn holds(&self, w: &mut World) -> Result<bool> {
        Ok(match self {
            Kind::Block { at, want, negate } => want.matches(&BlockState::parse(&w.block(*at)?)?) != *negate,
            Kind::Box { area, want, negate } => {
                for p in area.iter() {
                    if want.matches(&BlockState::parse(&w.block(p)?)?) == *negate {
                        return Ok(false);
                    }
                }
                true
            }
            Kind::Changed { at, before, want } => (w.block(*at)? != *before) == *want,
            // What holds no items does not answer how many of them there are.
            Kind::Items { at, .. } if !w.holds_items(*at)? => false,
            Kind::Items { min, max, .. } | Kind::Entities { min, max, .. } => (*min..=*max).contains(&self.count(w)?),
            Kind::Join { all, parts } => {
                for p in parts {
                    if p.holds(w)? != *all {
                        return Ok(!*all);
                    }
                }
                *all
            }
        })
    }

    fn found(&self, w: &mut World) -> Result<String> {
        Ok(match self {
            Kind::Block { at, .. } => format!("{at} is {}", w.block(*at)?),
            Kind::Box { area, want, negate } => {
                let mut other = Vec::new();
                for p in area.iter() {
                    let now = w.block(p)?;
                    if want.matches(&BlockState::parse(&now)?) == *negate {
                        other.push(format!("{p} is {now}"));
                    }
                }
                match other.len() {
                    0 => format!("all {} blocks fit", area.volume()),
                    n if n > 3 => format!("{} and {} more", other[..3].join(", "), n - 3),
                    _ => other.join(", "),
                }
            }
            Kind::Changed { at, before, .. } => {
                let now = w.block(*at)?;
                if now == *before {
                    format!("{at} is still {now}")
                } else {
                    format!("{at} went from {before} to {now}")
                }
            }
            Kind::Items { at, .. } if !w.holds_items(*at)? => {
                format!("{at} is {}, which holds no items", w.block(*at)?)
            }
            Kind::Items { at, item, .. } => {
                let what = item.as_ref().map_or("items", |i| &i.told);
                format!("{at} holds {} {what}{}", self.count(w)?, self.told_kinds(w)?)
            }
            Kind::Entities { id, item: None, body, area, .. } if *body != Body::default() => {
                let mut seen = w.entities(*area)?;
                seen.retain(|e| e.id == *id);
                let good = seen.iter().filter(|e| body.fits(e)).count();
                // Those that do not fit are what is asked about.
                seen.sort_by_key(|e| body.fits(e));
                let more = if seen.len() > 3 { format!("; and {} more", seen.len() - 3) } else { String::new() };
                let told: Vec<String> = seen.iter().take(3).map(fares).collect();
                format!("{good} of {} {id} in {area:?} fit: {}{more}", seen.len(), told.join("; "))
            }
            Kind::Entities { id, item, area, .. } => {
                let what = item.as_ref().map_or(id, |i| &i.told);
                format!("{} {what} in {area:?}{}", self.count(w)?, self.told_kinds(w)?)
            }
            Kind::Join { all, parts } => {
                // Of those that must all hold, the ones that do are not worth telling next to one that does not.
                let failed = parts.iter().map(|p| Ok(!p.holds(w)?)).collect::<Result<Vec<bool>>>()?;
                let some = *all && failed.contains(&true);
                let told = parts.iter().zip(failed).filter(|(_, failed)| !some || *failed);
                told.map(|(p, _)| p.found(w)).collect::<Result<Vec<_>>>()?.join("; ")
            }
        })
    }
}

/// `/setblock` and `/fill` say this where the block was there already, which is no failure.
fn unchanged(said: &str) -> bool {
    ["commands.setblock.failed", "commands.fill.failed", "Could not set the block", "No blocks were filled"]
        .iter()
        .any(|s| said.starts_with(s))
}

impl World<'_> {
    fn placed_at(&self, p: Pos) -> String {
        (p + self.origin()).to_string()
    }

    /// Does one thing. What the game refuses is told in the result; an error is something that makes
    /// no sense, such as a block that does not exist, or a side that broke down.
    pub fn run(&mut self, op: &Op) -> Result<Done> {
        if let Some(sim) = self.simulator_mut() {
            sim.end_action();
        }
        let data = self.data().clone();
        Ok(match op {
            Op::Set { at, state, strict } => {
                state_help(&data, state)?;
                let cmd = format!("setblock {} {state}{}", self.placed_at(*at), if *strict { " strict" } else { "" });
                let done = self.block_command(&cmd)?;
                if short(state) == "redstone_wire" && done.said.is_none() {
                    Done::say("a dot, as /setblock makes bare wire; `place` connects it")
                } else {
                    done
                }
            }
            Op::Fill { from, to, state, only, strict } => {
                state_help(&data, state)?;
                let area = Area::new(*from, *to);
                if area.volume() > 32_768 {
                    self.tell("gamerule max_block_modifications 100000000")?;
                }
                let only = only.as_ref().map_or(String::new(), |o| format!(" replace {o}"));
                let (a, b) = (self.placed_at(area.min), self.placed_at(area.max));
                self.block_command(&format!("fill {a} {b} {state}{only}{}", if *strict { " strict" } else { "" }))?
            }
            Op::Build { at, legend, layers, strict } => self.build(*at, legend, layers, *strict)?,
            Op::Place { at, state } => {
                let placed = self.place(*at, state)?;
                if placed.issues.is_empty() {
                    Done::say(format!("placed {}", placed.state))
                } else {
                    Done::fail(format!("{}; {at} is {}", placed.issues.join(", "), placed.state))
                }
            }
            Op::Use { at, face, item, sneak } => {
                let face = face.unwrap_or(Dir::Up);
                let before = self.block(*at)?;
                let used = match item {
                    Some(item) => {
                        let id = held_help(&data, item)?;
                        self.use_with(*at, face, Some(&id), *sneak)?
                    }
                    None => self.use_with(*at, face, None, *sneak)?,
                };
                let after = self.block(*at)?;
                if before != after {
                    Done::say(after)
                } else if used {
                    Done::say(format!("{after}, unchanged"))
                } else {
                    Done::fail(format!("{after} does not react to that"))
                }
            }
            Op::Interact { entity, area, item, sneak } => {
                let item = item.as_deref().map(|i| held_help(&data, i)).transpose()?;
                let entity = entity_help(&data, entity)?;
                let Some(who) = self.nearest(&entity, *area)? else {
                    return Ok(Done::fail(format!("no {entity} in {area:?}")));
                };
                match self.interact(&who, item.as_deref(), *sneak)? {
                    true => Done::say(format!("used on {}", who.told())),
                    false => Done::fail(format!("{} does not react to that", who.told())),
                }
            }
            Op::Attack { entity, area, item } => {
                let item = item.as_deref().map(|i| held_help(&data, i)).transpose()?;
                let entity = entity_help(&data, entity)?;
                let Some(who) = self.nearest(&entity, *area)? else {
                    return Ok(Done::fail(format!("no {entity} in {area:?}")));
                };
                match (who.health, self.attack(&who, item.as_deref())?) {
                    (Some(a), Some(b)) if a != b => Done::say(format!("{}: health {a} -> {b}", who.told())),
                    (Some(a), Some(_)) => Done::fail(format!("{}: still has health {a}", who.told())),
                    _ => Done::say(format!("hit {}", who.told())),
                }
            }
            Op::Mine { at, tool } => {
                let tool = tool.as_deref().map(|t| held_help(&data, t)).transpose()?;
                let before = self.block(*at)?;
                // The game breaks air too, as after a block that went a tick before, but no one means to.
                if self.mine(*at, tool.as_deref())? && !BlockState::parse(&before)?.is_air() {
                    Done::say(format!("broke {before}"))
                } else {
                    Done::fail(format!("cannot break {before}"))
                }
            }
            Op::Insert { at, item, count, slot } => self.insert(*at, item, *count, *slot)?,
            Op::Take { at, item, count, slot } => self.take(*at, item.as_deref(), *count, *slot)?,
            Op::Summon { entity, pos, nbt } => {
                spawnable(pos)?;
                self.summon(&entity_help(&data, entity)?, *pos, nbt.as_deref().unwrap_or("{}"))?;
                let tag = nbt.as_deref().and_then(|n| from_snbt(n).ok());
                match tag.is_some_and(|t| number(path(&t, &["NoAI"])).is_some_and(|n| n != 0.0)) {
                    // `LivingEntity.aiStep` only lets it travel with its AI.
                    true => Done::say(
                        "with NoAI it does not fall when its floor goes: a mannequin, or movement_speed 0, stays put and falls",
                    ),
                    false => Done::default(),
                }
            }
            Op::Remove { area } => {
                self.remove_entities(*area)?;
                Done::default()
            }
            Op::Player { pos, creative } => {
                spawnable(pos)?;
                self.player(*pos, *creative)?;
                Done::default()
            }
            Op::Open { at } => {
                self.open(*at, true)?;
                Done::default()
            }
            Op::Close { at } => {
                self.open(*at, false)?;
                Done::default()
            }
            Op::Command { cmd } => Done { said: self.tell(cmd)?, ..Done::default() },
            Op::Tick { n } => {
                self.tick(*n)?;
                Done { ticks: *n, ..Done::default() }
            }
            Op::Until { check, max } => {
                let watch = check.watch(self)?;
                match self.until(&watch, *max)? {
                    Some(ticks) => Done { ticks, failed: false, said: Some(watch.found(self)?) },
                    None => Done {
                        ticks: *max,
                        failed: true,
                        said: Some(format!("not within {max} ticks: {}", watch.found(self)?)),
                    },
                }
            }
            Op::Paste(v) => {
                let missing = self.paste(v)?;
                match missing.len() {
                    0 => Done::default(),
                    n => Done::fail(format!("{n} entities could not be made: {}", missing[..n.min(5)].join("; "))),
                }
            }
            Op::Enter(d) => {
                self.enter(*d)?;
                Done::default()
            }
        })
    }

    fn build(
        &mut self,
        at: Pos,
        legend: &BTreeMap<char, String>,
        layers: &[Vec<String>],
        strict: bool,
    ) -> Result<Done> {
        let mut whole = BTreeMap::new();
        for (c, state) in legend {
            state_help(self.data(), state).map_err(|e| e.context(format!("legend `{c}`")))?;
            let data = self.data();
            let id = data.id_of(&BlockState::parse(state.split('{').next().unwrap_or(state))?)?;
            whole.insert(*c, Dir::ALL.iter().all(|d| data.state(id).sturdy(*d, Support::Full)));
        }
        let mut cells = Vec::new();
        for (y, rows) in layers.iter().enumerate() {
            for (z, row) in rows.iter().enumerate() {
                for (x, c) in row.chars().enumerate().filter(|(_, c)| !matches!(c, '.' | ' ')) {
                    let p = at + Pos::new(x as i32, y as i32, z as i32);
                    let Some(first) = whole.get(&c) else { bail!("`{c}` at {p} is not in the legend") };
                    cells.push((!first, p, &legend[&c]));
                }
            }
        }
        cells.sort_by_key(|(later, ..)| *later);
        let mut failed = Vec::new();
        for (_, at, state) in &cells {
            // `/setblock` makes bare wire a dot, which powers nothing beside it.
            let done = if !strict && short(state) == "redstone_wire" {
                self.run(&Op::Place { at: *at, state: state.to_string() })?
            } else {
                self.run(&Op::Set { at: *at, state: state.to_string(), strict })?
            };
            if done.failed {
                failed.push(format!("{at}: {}", done.said.unwrap_or_default()));
            }
        }
        Ok(match failed.len() {
            0 => Done::say(format!("{} blocks", cells.len())),
            n => Done::fail(format!("{n} of {} blocks: {}", cells.len(), failed[..n.min(5)].join("; "))),
        })
    }

    fn block_command(&mut self, cmd: &str) -> Result<Done> {
        Ok(match self.tell(cmd)? {
            Some(said) if unchanged(&said) => Done::say("no block changed"),
            Some(said) if self.is_sim() => Done::fail(said),
            said => Done { said, ..Done::default() },
        })
    }

    /// Runs until `watch` holds, for at most `max` ticks. Returns how many ran, or `None` when it
    /// never held.
    pub fn until(&mut self, watch: &Watch, max: u32) -> Result<Option<u32>> {
        for ran in 0..=max {
            if watch.holds(self)? {
                return Ok(Some(ran));
            }
            if ran < max {
                self.tick(1)?;
            }
        }
        Ok(None)
    }

    /// Refuses an area that is partly where no block can be.
    fn inside(&self, area: Area) -> Result<()> {
        // The game is only asked what the simulator was asked before.
        let Some(sim) = self.simulator() else { return Ok(()) };
        let (low, high) = (sim.min_y() - self.origin().y, sim.max_y() - self.origin().y);
        let far = [area.min, area.max].iter().any(|p| p.x.abs() > 30_000_000 || p.z.abs() > 30_000_000);
        if far || area.min.y < low || area.max.y > high {
            bail!("{area:?} is not all in the world, which goes from y {low} to {high}");
        }
        Ok(())
    }

    /// Whether the block at `p` is one that can hold items.
    fn holds_items(&mut self, p: Pos) -> Result<bool> {
        Ok(container_size(&self.block(p)?).is_some()
            || self.block_tag(p)?.is_some_and(|t| path(&t, &["Items"]).is_some() || !slots_of(&t).is_empty()))
    }

    /// The size of the container at `p` and its filled slots, those of both halves of a double chest.
    pub fn container(&mut self, p: Pos) -> Result<(u32, Vec<Slot>)> {
        let block = self.block(p)?;
        let Some(size) = container_size(&block) else { bail!("{p} is {block}, which holds no items") };
        Ok((size * self.halves(p)?.len() as u32, self.slots(p)?))
    }

    /// The blocks of the container at `p` in the order of their slots.
    fn halves(&mut self, p: Pos) -> Result<Vec<Pos>> {
        let block = self.block(p)?;
        let Some((other, first)) = other_half(&block, p) else { return Ok(vec![p]) };
        let there = self.block(other)?;
        Ok(match other_half(&there, other) {
            Some((back, _)) if back == p && short_of(&there) == short_of(&block) => {
                if first {
                    vec![p, other]
                } else {
                    vec![other, p]
                }
            }
            _ => vec![p],
        })
    }

    /// The filled slots of the block at `p`, those of both halves of a double chest.
    fn slots(&mut self, p: Pos) -> Result<Vec<Slot>> {
        let mut out = Vec::new();
        for (i, half) in self.halves(p)?.into_iter().enumerate() {
            let slots = self.block_tag(half)?.map(|t| slots_of(&t)).unwrap_or_default();
            out.extend(slots.into_iter().map(|s| Slot { slot: s.slot + CHEST_SIZE * i as u32, ..s }));
        }
        Ok(out)
    }

    /// The block that holds a slot of the container at `p`, and which one of its own it is.
    fn slot_place(&mut self, p: Pos, slot: u32) -> Result<(Pos, u32)> {
        Ok(match self.halves(p)?[..] {
            [first, second] => (if slot < CHEST_SIZE { first } else { second }, slot % CHEST_SIZE),
            _ => (p, slot),
        })
    }

    /// What a click on a slot of the menu of the container at `p` ends with: `Slot.setChanged`, which
    /// tells comparators even of a hopper, whose own `setItem` does not. `/item` leaves it out.
    fn slot_changed(&mut self, p: Pos) -> Result<()> {
        // These have no menu and tell of an item themselves, a shelf with a vibration.
        if short_of(&self.block(p)?).ends_with("shelf") {
            return Ok(());
        }
        self.halves(p)?.into_iter().try_for_each(|half| self.block_entity_changed(half))
    }

    fn set_slot(&mut self, at: Pos, slot: u32, item: &str, count: u32) -> Result<()> {
        let (p, slot) = self.slot_place(at, slot)?;
        let count = if count == 1 { String::new() } else { format!(" {count}") };
        let said =
            self.tell(&format!("item replace block {} container.{slot} with {item}{count}", self.placed_at(p)))?;
        match said {
            Some(said) if self.is_sim() => bail!("slot {slot} at {p} cannot be set: {said}"),
            _ => self.slot_changed(at),
        }
    }

    fn insert(&mut self, p: Pos, item: &str, count: Option<u32>, slot: Option<u32>) -> Result<Done> {
        let id = item_help(self.data(), item)?;
        let max = self.data().item(&id).map_or(64, |i| i.max_stack);
        let (size, have) = self.container(p)?;
        if slot.is_some_and(|s| s >= size) {
            bail!("{p} has slots 0 to {}", size - 1);
        }
        let block = self.block(p)?;
        if slot.is_none() && (block.starts_with("brewing_stand") || size == 3 && !block.contains("shelf")) {
            bail!(
                "{block} gives each slot a use of its own, so say which: furnaces 0 input, 1 fuel, 2 output; brewing stands 0 to 2 bottles, 3 ingredient, 4 fuel"
            );
        }
        let count = count.unwrap_or(1);
        let mut left = count;
        let plain = !item.contains('[');
        let at = |s: u32| have.iter().find(|h| h.slot == s);
        let fits = |s: u32| match at(s) {
            None => max,
            Some(h) if plain && h.components.is_none() && h.item == short(&id) => max.saturating_sub(h.count),
            Some(_) => 0,
        };
        let wanted: Vec<u32> = match slot {
            Some(s) => vec![s],
            None => {
                let (held, empty): (Vec<u32>, Vec<u32>) = (0..size).partition(|s| at(*s).is_some());
                held.into_iter().chain(empty).collect()
            }
        };
        for s in wanted {
            let n = fits(s).min(left);
            if n > 0 {
                self.set_slot(p, s, item, at(s).map_or(0, |h| h.count) + n)?;
                left -= n;
            }
        }
        Ok(match left {
            0 => Done::default(),
            _ => Done::fail(format!("only {} of {count} {} fit", count - left, short(&id))),
        })
    }

    fn take(&mut self, p: Pos, item: Option<&str>, count: Option<u32>, slot: Option<u32>) -> Result<Done> {
        let wanted = item.map(|i| Wanted::read(self, i, p)).transpose()?;
        let (_, have) = self.container(p)?;
        let mut left = count.unwrap_or(u32::MAX);
        let mut taken: Vec<Slot> = Vec::new();
        for h in have {
            if left == 0 || slot.is_some_and(|s| s != h.slot) || wanted.as_ref().is_some_and(|i| !i.fits(self, &h, p)) {
                continue;
            }
            let n = h.count.min(left);
            if n == h.count {
                self.set_slot(p, h.slot, "air", 1)?;
            } else {
                // The stack keeps its components, which only its own slot knows as they are.
                let (half, slot) = self.slot_place(p, h.slot)?;
                let place = self.placed_at(half);
                self.tell(&format!(
                    "item modify block {place} container.{slot} {{type:\"minecraft:set_count\",count:{}}}",
                    h.count - n
                ))?;
                self.slot_changed(p)?;
            }
            left -= n;
            taken.push(Slot { count: n, ..h });
        }
        let what = kinds_of(&taken);
        Ok(match count {
            _ if what.is_empty() => Done::fail("nothing there to take"),
            Some(c) if left > 0 => Done::fail(format!("took only {} of {c}: {what}", c - left)),
            _ => Done::say(format!("took {what}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Setup, game_data};

    fn world() -> World<'static> {
        let mut w = World::sim(game_data("josanism").unwrap(), 1, Vec::new());
        let setup = Setup { origin: Pos::ZERO, causes: true, ..Setup::new((-8, 60, -8), (8, 80, 8)) };
        w.reset(&setup).unwrap();
        w
    }

    fn run(w: &mut World, ops: &str) -> Vec<Done> {
        let ops: Vec<Op> = serde_json::from_str(ops).unwrap();
        ops.iter().map(|o| w.run(o).unwrap()).collect()
    }

    /// `ButtonBlock.press` holds a stone button for 20 ticks.
    #[test]
    fn a_button_lights_a_lamp_until_it_comes_up() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"fill","from":[0,60,0],"to":[4,60,0],"state":"stone"},
                {"do":"place","at":[0,61,0],"state":"stone_button[face=floor]"},
                {"do":"set","at":[1,61,0],"state":"redstone_lamp"},
                {"do":"use","at":[0,61,0]},
                {"do":"until","check":{"at":[1,61,0],"is":"redstone_lamp[lit=true]"},"max":5},
                {"do":"until","check":{"at":[1,61,0],"is":"redstone_lamp[lit=false]"},"max":40}]"#,
        );
        assert!(done.iter().all(|d| !d.failed), "{done:?}");
        assert_eq!(done[4].ticks, 0);
        // The lamp goes out 4 ticks after its power does (`RedstoneLampBlock.neighborChanged`).
        assert_eq!(done[5].ticks, 24);
    }

    #[test]
    fn items_go_into_a_container_and_out_again() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"set","at":[0,60,0],"state":"hopper[enabled=false]"},
                {"do":"insert","at":[0,60,0],"item":"stone","count":100},
                {"do":"insert","at":[0,60,0],"item":"ender_pearl","count":100},
                {"do":"insert","at":[0,60,0],"item":"stone","count":10},
                {"do":"take","at":[0,60,0],"item":"stone","count":50},
                {"do":"insert","at":[0,60,0],"item":"dirt","count":1000}]"#,
        );
        let failed: Vec<bool> = done.iter().map(|d| d.failed).collect();
        assert_eq!(failed, [false, false, true, false, false, true], "{done:?}");
        assert_eq!(done[2].said.as_deref(), Some("only 48 of 100 ender_pearl fit"));
        let slots: Vec<(u32, String, u32)> =
            w.container(Pos::new(0, 60, 0)).unwrap().1.into_iter().map(|s| (s.slot, s.item, s.count)).collect();
        let want = [(0, "dirt", 64), (1, "stone", 46)];
        assert_eq!(slots[1..2], want[1..].iter().map(|(a, b, c)| (*a, b.to_string(), *c)).collect::<Vec<_>>()[..]);
    }

    /// `Slot.set` and `Slot.setChanged`: a comparator learns of what a player puts into a menu and takes
    /// out of it, even of a hopper, a furnace's fuel and a pot, whose own `setItem` tells nobody.
    #[test]
    fn a_comparator_learns_of_what_goes_in_and_out() {
        let mut w = world();
        for (block, item, slot) in [
            ("hopper", "stone", 0),
            ("hopper", "stone", 4),
            ("chest", "stone", 26),
            ("trapped_chest", "stone", 0),
            ("barrel", "stone", 0),
            ("dispenser", "stone", 8),
            ("dropper", "stone", 0),
            ("crafter", "stone", 3),
            ("shulker_box", "stone", 0),
            ("furnace", "stone", 0),
            ("furnace", "coal", 1),
            ("furnace", "stone", 2),
            ("blast_furnace", "coal", 1),
            ("smoker", "coal", 1),
            ("brewing_stand", "potion", 0),
            ("brewing_stand", "nether_wart", 3),
            ("decorated_pot", "stone", 0),
            ("chiseled_bookshelf", "book", 5),
            ("jukebox", "music_disc_13", 0),
        ] {
            let is = |p: bool| {
                format!(r#"{{"do":"until","check":{{"at":[1,61,0],"is":"comparator[powered={p}]"}},"max":4}}"#)
            };
            let done = run(
                &mut w,
                &format!(
                    r#"[{{"do":"fill","from":[0,60,0],"to":[2,60,0],"state":"stone"}},{{"do":"fill","from":[0,61,0],"to":[1,61,0],"state":"air"}},
                        {{"do":"set","at":[0,61,0],"state":"{block}"}},
                        {{"do":"set","at":[1,61,0],"state":"comparator[facing=west]"}},{{"do":"tick","n":4}},
                        {{"do":"insert","at":[0,61,0],"item":"{item}","slot":{slot}}},{},
                        {{"do":"take","at":[0,61,0],"slot":{slot}}},{}]"#,
                    is(true),
                    // A bookshelf tells the slot that was last touched.
                    is(block == "chiseled_bookshelf")
                ),
            );
            assert!(done.iter().all(|d| !d.failed), "{block} {slot}: {done:?}");
        }
        // Part of a stack, and a tag that comes with a block.
        let done = run(
            &mut w,
            r#"[{"do":"fill","from":[0,60,0],"to":[2,60,0],"state":"stone"},{"do":"fill","from":[0,61,0],"to":[1,61,0],"state":"air"},{"do":"set","at":[0,61,0],"state":"hopper"},
                {"do":"set","at":[1,61,0],"state":"comparator[facing=west]"},
                {"do":"insert","at":[0,61,0],"item":"stone","count":320},{"do":"tick","n":4},
                {"do":"take","at":[0,61,0],"count":310},{"do":"tick","n":4}]"#,
        );
        assert!(done.iter().all(|d| !d.failed), "{done:?}");
        let out = |w: &mut World| number(path(&w.block_tag(Pos::new(1, 61, 0)).unwrap().unwrap(), &["OutputSignal"]));
        assert_eq!(out(&mut w), Some(1.0));
        run(
            &mut w,
            r#"[{"do":"fill","from":[0,61,0],"to":[0,61,0],"state":"hopper{Items:[{Slot:0b,id:\"stone\",count:64},{Slot:1b,id:\"stone\",count:64},{Slot:2b,id:\"stone\",count:64}]}"},
                {"do":"tick","n":4}]"#,
        );
        assert_eq!(out(&mut w), Some(9.0));
    }

    #[test]
    fn items_are_told_apart_by_their_components() {
        let mut w = world();
        let potion = |kind: &str| format!("potion[potion_contents={{potion:\\\"minecraft:{kind}\\\"}}]");
        let done = run(
            &mut w,
            &format!(
                r#"[{{"do":"set","at":[0,60,0],"state":"chest"}},
                    {{"do":"insert","at":[0,60,0],"item":"{}","slot":0}},{{"do":"insert","at":[0,60,0],"item":"{}","slot":1}},
                    {{"do":"insert","at":[0,60,0],"item":"{}","slot":2}},{{"do":"insert","at":[0,60,0],"item":"stone","count":5,"slot":3}},
                    {{"do":"insert","at":[0,60,0],"item":"stone[custom_name=\"a\"]","slot":4}},
                    {{"do":"insert","at":[0,60,0],"item":"diamond_sword[enchantments={{sharpness:5}}]","slot":5}},
                    {{"do":"insert","at":[0,60,0],"item":"shulker_box[container=[{{slot:0,item:{{id:dirt}}}}]]","slot":6}},
                    {{"do":"summon","entity":"item","pos":[4.5,60,4.5],"nbt":"{{NoGravity:1b,Item:{{id:potion,components:{{potion_contents:{{potion:swiftness}}}}}}}}"}}]"#,
                potion("swiftness"),
                potion("water"),
                potion("water")
            ),
        );
        assert!(done.iter().all(|d| !d.failed), "{done:?}");
        let mut holds = |check: &str| {
            let watch = serde_json::from_str::<Check>(check).unwrap().watch(&mut w).unwrap();
            (watch.holds(&mut w).unwrap(), watch.found(&mut w).unwrap(), watch.counted(&mut w).unwrap())
        };
        let at = |item: &str, n: u32| format!(r#"{{"at":[0,60,0],"item":"{item}","count":{n},"most":{n}}}"#);
        for (item, n) in [
            (potion("water"), 2),
            (potion("swiftness"), 1),
            (potion("poison"), 0),
            ("potion[!potion_contents={potion:water}]".into(), 1),
            ("stone[!custom_name]".into(), 5),
            ("stone[custom_name]".into(), 1),
            ("*[custom_name]".into(), 1),
            ("diamond_sword[enchantments={sharpness:5}]".into(), 1),
            ("diamond_sword[enchantments={sharpness:4}]".into(), 0),
            ("shulker_box[container=[{slot:0,item:{id:dirt}}]]".into(), 1),
            ("shulker_box[container=[{slot:0,item:{id:stone}}]]".into(), 0),
        ] {
            let (good, found, counted) = holds(&at(&item, n));
            assert!(good, "{item}: {found}");
            assert_eq!(counted, None);
        }
        let kinds = r#"1 potion[potion_contents={potion:"minecraft:swiftness"}], 2 potion[potion_contents={potion:"minecraft:water"}]"#;
        let (good, found, counted) = holds(&at("potion", 3));
        assert_eq!((good, found, counted.as_deref()), (true, format!("0 60 0 holds 3 potion: {kinds}"), Some(kinds)));
        let (_, found, _) = holds(&at(&potion("poison"), 1));
        assert!(found.contains(" holds 0 potion[") && found.contains("; there are 1 diamond_sword["), "{found}");
        assert!(found.contains(kinds) && found.contains("5 stone, 1 stone[custom_name=\"a\"]"), "{found}");
        let lying = |kind: &str| format!(r#"{{"entity":"item","item":"{}","in":[[2,58,2],[6,62,6]]}}"#, potion(kind));
        assert!(holds(&lying("swiftness")).0 && !holds(&lying("water")).0);
        // Only what is asked for is taken.
        let done = run(&mut w, &format!(r#"[{{"do":"take","at":[0,60,0],"item":"{}"}}]"#, potion("water")));
        assert_eq!(done[0].said.as_deref(), Some(r#"took 2 potion[potion_contents={potion:"minecraft:water"}]"#));
        for wrong in ["potion[potion_content=1]", "potion[potion_contents=", "#no_such_tag", "potio[custom_name]"] {
            assert!(serde_json::from_str::<Check>(&at(wrong, 1)).unwrap().watch(&mut w).is_err(), "{wrong}");
        }
        let use_it: Op =
            serde_json::from_str(&format!(r#"{{"do":"use","at":[0,60,0],"item":"{}"}}"#, potion("water"))).unwrap();
        assert!(w.run(&use_it).unwrap_err().to_string().contains("components would be left out"));
    }

    /// `ChestBlock.getConnectedDirection`: the left half of a chest facing north has the other to its
    /// east, and the right half holds the first slots.
    #[test]
    fn a_double_chest_is_one_container() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"set","at":[0,60,0],"state":"chest[facing=north,type=left]"},
                {"do":"set","at":[1,60,0],"state":"chest[facing=north,type=right]"},
                {"do":"insert","at":[0,60,0],"item":"stone","count":1800},
                {"do":"insert","at":[0,60,0],"item":"dirt","slot":53},
                {"do":"take","at":[1,60,0],"item":"stone","count":1730},
                {"do":"until","check":{"at":[1,60,0],"count":71,"most":71},"max":0},
                {"do":"until","check":{"at":[0,60,0],"item":"stone","count":70,"most":70},"max":0}]"#,
        );
        assert!(done.iter().all(|d| !d.failed), "{done:?}");
        let own = |w: &mut World, x: i32| slots_of(&w.block_tag(Pos::new(x, 60, 0)).unwrap().unwrap());
        // The first half was emptied, and of the 72 in the second 2 were taken.
        assert_eq!(own(&mut w, 1).len(), 0);
        let left: Vec<(u32, u32)> = own(&mut w, 0).iter().map(|s| (s.slot, s.count)).collect();
        assert_eq!(left, [(0, 62), (1, 8), (26, 1)]);
        assert_eq!(w.container(Pos::new(1, 60, 0)).unwrap().0, 54);
        // Two chests side by side that are not joined stay apart.
        run(&mut w, r#"[{"do":"set","at":[0,60,3],"state":"chest"},{"do":"set","at":[1,60,3],"state":"chest"}]"#);
        assert_eq!(w.container(Pos::new(1, 60, 3)).unwrap().0, 27);
    }

    #[test]
    fn only_the_parts_that_fail_are_told() {
        let mut w = world();
        run(&mut w, r#"[{"do":"set","at":[0,60,0],"state":"stone"}]"#);
        let check = r#"{"all":[{"at":[0,60,0],"is":"stone"},{"at":[1,60,0],"is":"stone"}]}"#;
        let watch = serde_json::from_str::<Check>(check).unwrap().watch(&mut w).unwrap();
        assert_eq!(watch.found(&mut w).unwrap(), "1 60 0 is air");
    }

    /// `Sheep.mobInteract` shears, `Player.attack` deals a diamond sword's 7, and sneaking keeps a
    /// repeater from being turned (`ServerPlayerGameMode.useItemOn`).
    #[test]
    fn entities_are_clicked_and_hit_and_a_sneaking_player_places() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"fill","from":[-3,60,-3],"to":[5,60,5],"state":"stone"},
                {"do":"summon","entity":"sheep","pos":[0.5,61,0.5],"nbt":"{NoAI:1b}"},
                {"do":"interact","entity":"sheep","in":[[-1,61,-1],[1,62,1]],"item":"shears"},
                {"do":"interact","entity":"sheep","in":[[-1,61,-1],[1,62,1]],"item":"stick"},
                {"do":"attack","entity":"sheep","in":[[-1,61,-1],[1,62,1]],"item":"diamond_sword"},
                {"do":"attack","entity":"cow","in":[[-1,61,-1],[1,62,1]]},
                {"do":"set","at":[4,61,4],"state":"chest"},
                {"do":"use","at":[4,61,4],"item":"stone","sneak":true},
                {"do":"until","check":{"at":[4,62,4],"is":"stone"},"max":0}]"#,
        );
        assert_eq!(done[2].said.as_deref(), Some("used on sheep at 0.500 61.000 0.500"));
        assert!(done[3].failed, "a stick does nothing: {done:?}");
        assert_eq!(done[4].said.as_deref(), Some("sheep at 0.500 61.000 0.500: health 8 -> 1"));
        assert!(done[5].failed && done[5].said.as_deref().unwrap().starts_with("no cow"));
        assert!(!done[7].failed && !done[8].failed, "{done:?}");
        assert!(w.bystander().is_none(), "who clicks does not stay");
    }

    /// The game's bystander takes no damage either.
    #[test]
    fn the_bystander_outlives_a_zombie() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"fill","from":[-3,60,-3],"to":[5,60,5],"state":"stone"},
                {"do":"player","pos":[0.5,61,0.5]},
                {"do":"summon","entity":"zombie","pos":[1.5,61,0.5],"nbt":"{IsBaby:0b}"},
                {"do":"tick","n":600}]"#,
        );
        assert!(done.iter().all(|d| !d.failed));
        assert_eq!(w.bystander(), Some([0.5, 61.0, 0.5]));
    }

    /// A lever on the side of a stone comes before the stone in the drawing's order.
    #[test]
    fn a_drawing_is_built_whole_blocks_first() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"build","at":[0,60,0],"legend":{"S":"stone","l":"lever[face=wall,facing=west]","w":"redstone_wire","L":"redstone_lamp"},
                  "layers":[["SSSS"],["lSwL"]]},
                 {"do":"use","at":[0,61,0],"face":"west"}]"#,
        );
        assert!(done.iter().all(|d| !d.failed), "{done:?}");
        assert_eq!(w.block(Pos::new(3, 61, 0)).unwrap(), "redstone_lamp[lit=true]");
        assert!(w.block(Pos::new(2, 61, 0)).unwrap().contains("power=15"));
    }

    #[test]
    fn a_check_of_a_box_asks_about_each_block() {
        let mut w = world();
        run(
            &mut w,
            r#"[{"do":"fill","from":[0,60,0],"to":[2,60,1],"state":"stone"},{"do":"set","at":[1,60,1],"state":"dirt"}]"#,
        );
        let mut ask = |check: &str| {
            let watch = serde_json::from_str::<Check>(check).unwrap().watch(&mut w).unwrap();
            (watch.holds(&mut w).unwrap(), watch.found(&mut w).unwrap())
        };
        assert!(ask(r#"{"in":[[0,60,0],[2,60,0]],"is":"stone"}"#).0);
        assert_eq!(ask(r#"{"in":[[0,60,0],[2,60,1]],"is":"stone"}"#), (false, "1 60 1 is dirt".into()));
        assert!(ask(r#"{"in":[[0,61,0],[2,61,1]],"not":"stone"}"#).0);
        assert!(!ask(r#"{"in":[[0,60,0],[2,60,1]],"not":"dirt"}"#).0);
    }

    /// A check that is only partly asked, or that nothing could fail, would give false comfort.
    #[test]
    fn a_check_that_would_hold_whatever_happens_is_refused() {
        let mut w = world();
        run(&mut w, r#"[{"do":"set","at":[0,60,0],"state":"stone"},{"do":"set","at":[1,60,0],"state":"barrel"}]"#);
        let watch = |w: &mut World, check: &str| serde_json::from_str::<Check>(check).unwrap().watch(w);
        for (check, why) in [
            (r#"{"at":[0,5000,0],"not":"stone"}"#, "y -64 to 319"),
            (r#"{"at":[33000000,60,0],"not":"stone"}"#, "not all in the world"),
            (r#"{"in":[[0,300,0],[0,320,0]],"not":"stone"}"#, "y -64 to 319"),
            (r#"{"entity":"zombi","in":[[0,60,0],[1,61,1]],"most":0}"#, "did you mean zombie"),
            (r#"{"entity":"player","in":[[0,60,0],[1,61,1]],"most":0}"#, "players"),
            (r#"{"entity":"cow","in":[[0,60,0],[1,61,1]],"is":"stone","most":0}"#, "`entity` goes with"),
            (r#"{"at":[1,60,0],"count":0}"#, "always holds"),
            (r#"{"at":[1,60,0],"count":5,"most":3}"#, "never hold"),
            (r#"{"in":[[0,60,0],[1,60,0]],"is":"stone","count":9}"#, "only `is` and `not`"),
            (r#"{"at":[0,60,0],"in":[[0,60,0],[1,60,0]],"is":"stone"}"#, "not both"),
            (r#"{"item":"stone","most":0}"#, "say where"),
            (r#"{"in":[[0,60,0],[1,60,0]],"any":[{"at":[0,60,0],"is":"stone"}]}"#, "asks nothing"),
        ] {
            let e = watch(&mut w, check).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains(why), "{check}: {e}");
        }
        let none = watch(&mut w, r#"{"at":[0,60,0],"item":"stone","most":0}"#).unwrap();
        assert!(!none.holds(&mut w).unwrap());
        assert_eq!(none.found(&mut w).unwrap(), "0 60 0 is stone, which holds no items");
        assert!(watch(&mut w, r#"{"at":[1,60,0],"most":0}"#).unwrap().holds(&mut w).unwrap());
        let same = watch(&mut w, r#"{"at":[0,60,0],"changed":false}"#).unwrap();
        assert!(same.holds(&mut w).unwrap());
        run(&mut w, r#"[{"do":"set","at":[0,60,0],"state":"dirt"}]"#);
        assert!(!same.holds(&mut w).unwrap());
    }

    /// `ButtonBlock.useWithoutItem` takes the click while it is pressed too; stone and air pass it on.
    #[test]
    fn a_click_that_nothing_reacts_to_fails() {
        let mut w = world();
        let done = run(
            &mut w,
            r#"[{"do":"set","at":[0,60,0],"state":"stone_button[face=floor]","strict":true},{"do":"use","at":[0,60,0]},
                {"do":"use","at":[0,60,0]},{"do":"set","at":[2,60,0],"state":"stone"},{"do":"use","at":[2,60,0]},
                {"do":"use","at":[4,60,0]}]"#,
        );
        assert_eq!(
            done.iter().map(|d| d.failed).collect::<Vec<_>>(),
            [false, false, false, false, true, true],
            "{done:?}"
        );
        assert_eq!(done[5].said.as_deref(), Some("air does not react to that"));
        let far: Op = serde_json::from_str(r#"{"do":"summon","entity":"cow","pos":[1e18,64,0]}"#).unwrap();
        assert!(w.run(&far).unwrap_err().to_string().contains("outside the world"));
    }

    #[test]
    fn a_wrong_name_is_told_with_what_is_close() {
        let mut w = world();
        let mut tell = |op: &str| w.run(&serde_json::from_str(op).unwrap()).unwrap_err().to_string();
        assert!(tell(r#"{"do":"set","at":[0,60,0],"state":"redstone_lmap"}"#).contains("redstone_lamp"));
        assert!(tell(r#"{"do":"set","at":[0,60,0],"state":"repeater[delay=5]"}"#).contains("1, 2, 3, 4"));
        assert!(tell(r#"{"do":"until","check":{"at":[0,60,0]},"max":3}"#).contains("`is`"));
    }

    #[test]
    fn a_restored_or_forked_world_goes_on_the_same() {
        let mut w = world();
        run(
            &mut w,
            r#"[{"do":"fill","from":[0,60,0],"to":[4,60,0],"state":"stone"},
                {"do":"place","at":[0,61,0],"state":"stone_button[face=floor]"},
                {"do":"set","at":[1,61,0],"state":"redstone_lamp"},
                {"do":"use","at":[0,61,0]},{"do":"tick","n":3}]"#,
        );
        let kept = w.save().unwrap();
        let mut other = w.fork().unwrap();
        w.changes().unwrap();
        other.changes().unwrap();
        w.tick(30).unwrap();
        let first = w.changes().unwrap();
        assert!(!first.is_empty());
        w.restore(&kept).unwrap();
        w.changes().unwrap();
        w.tick(30).unwrap();
        other.tick(30).unwrap();
        assert_eq!(first, w.changes().unwrap());
        assert_eq!(first, other.changes().unwrap());
    }

    #[test]
    fn a_pasted_volume_reads_back() {
        let mut w = world();
        run(
            &mut w,
            r#"[{"do":"set","at":[0,60,0],"state":"chest"},{"do":"insert","at":[0,60,0],"item":"stone","count":5},
                {"do":"set","at":[2,60,1],"state":"repeater[delay=3]"}]"#,
        );
        let v = w.volume(Area::new(Pos::new(0, 60, 0), Pos::new(2, 61, 1))).unwrap();
        let mut b = world();
        assert_eq!(b.paste(&v.moved_to(Pos::new(-4, 70, 2))).unwrap(), Vec::<String>::new());
        assert_eq!(b.block(Pos::new(-2, 70, 3)).unwrap(), w.block(Pos::new(2, 60, 1)).unwrap());
        assert_eq!(b.container(Pos::new(-4, 70, 2)).unwrap().1[0].count, 5);
    }

    #[test]
    fn a_paste_keeps_the_default_of_a_value_the_game_does_not_know() {
        let mut v = Volume::new(Area::new(Pos::ZERO, Pos::ZERO));
        v.set(Pos::ZERO, BlockState::new("lever").with("facing", "undefined").with("face", "ceiling"));
        let mut w = world();
        let said = w.paste(&v.moved_to(Pos::new(0, 60, 0))).unwrap();
        assert!(said.len() == 1 && said[0].contains("cannot be `undefined`"), "{said:?}");
        let lever = w.block(Pos::new(0, 60, 0)).unwrap();
        assert_eq!(lever, "lever[face=ceiling,facing=north,powered=false]");
        let mut read = v.clone();
        assert_eq!(crate::read_states(w.data(), &mut read), said);
        assert_eq!(read.get(Pos::ZERO).full(), "minecraft:lever[face=ceiling,facing=north,powered=false]");
        v.set(Pos::ZERO, BlockState::new("some_mod:gear"));
        assert!(w.paste(&v).unwrap_err().to_string().contains("some_mod:gear"));
    }

    #[test]
    fn a_paste_says_what_is_outside_the_build_height() {
        let mut v = Volume::new(Area::new(Pos::new(0, 318, 0), Pos::new(0, 321, 0)));
        for y in 318..=321 {
            v.set(Pos::new(0, y, 0), BlockState::parse("stone").unwrap());
        }
        let mut w = world();
        assert_eq!(w.paste(&v).unwrap(), ["2 blocks outside the build height, -64 to 319"]);
        assert_eq!(w.block(Pos::new(0, 319, 0)).unwrap(), "stone");
        assert_eq!(
            w.paste(&v.moved_to(Pos::new(0, -66, 0))).unwrap(),
            ["2 blocks outside the build height, -64 to 319"]
        );
        assert_eq!(w.block(Pos::new(0, -64, 0)).unwrap(), "stone");
    }
}

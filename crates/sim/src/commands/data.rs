//! `/data`: `DataCommands` over blocks, entities and the command storage.

use super::args::{ArgType, Value};
use super::blocks::loaded_pos;
use super::compute::{Looks, context_sources, number_tag};
use super::path::{Path, too_deep};
use super::reader::{CommandError, Parsed};
use super::snbt::primitive_text;
use super::tree::{Context, NodeId, Tree};
use crate::{Dimension, Sim};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// `DataAccessor`.
#[derive(Clone, Debug)]
pub(crate) enum Accessor {
    Block(Dimension, Pos),
    Entity(u64),
    Storage(String),
}

/// `ALL_PROVIDERS`, by the literal of each.
pub(super) const PROVIDERS: [(&str, fn() -> ArgType); 3] = [
    ("entity", || ArgType::Entities { single: true }),
    ("block", || ArgType::BlockPos),
    ("storage", || ArgType::Id),
];

fn no_change() -> CommandError {
    CommandError::failed("commands.data.merge.failed")
}

impl Accessor {
    /// `ArgProvider.access`: what the argument `name` stands for.
    pub(super) fn find(sim: &mut Sim, c: &Context, name: &str) -> Parsed<Accessor> {
        match c.arg(name) {
            Some(Value::Selector(_)) => Ok(Accessor::Entity(sim.entities_arg(c, name)?[0])),
            Some(Value::Coordinates(_)) => {
                let pos = loaded_pos(sim, c, name)?;
                let none = || CommandError::failed("commands.data.block.invalid");
                sim.bes.get(pos).map(|_| Accessor::Block(sim.dimension(), pos)).ok_or_else(none)
            }
            _ => Ok(Accessor::Storage(c.text(name).to_string())),
        }
    }

    /// `getData`.
    pub(super) fn read(&self, sim: &mut Sim) -> Nbt {
        let found = match self {
            Accessor::Block(level, pos) => {
                let saved = |sim: &mut Sim| sim.bes.get(*pos).map(|be| sim.saved_block_entity(be, sim.get(*pos), *pos));
                sim.in_level(*level, saved).flatten()
            }
            Accessor::Entity(uid) => sim.with_entity(*uid, |sim, i| sim.entity_tag_to_compare(i)),
            Accessor::Storage(id) => sim.command_storage.get(id).cloned(),
        };
        found.unwrap_or_else(|| Nbt::Compound(Default::default()))
    }

    /// `setData`.
    pub(super) fn write(&self, sim: &mut Sim, data: Nbt) -> Parsed<()> {
        let Nbt::Compound(mut data) = data else { return Ok(()) };
        match self {
            Accessor::Block(level, pos) => {
                sim.in_level(*level, |sim| {
                    if sim.bes.get(*pos).is_some() {
                        sim.load_block_entity_placed(*pos, data);
                        sim.block_entity_changed(*pos);
                    }
                });
            }
            Accessor::Entity(uid) => {
                let read = |sim: &mut Sim, i: usize| {
                    if sim.is_player(i) {
                        return Err(CommandError::failed("commands.data.entity.invalid"));
                    }
                    // The UUID stays; riders are not read.
                    data.insert("UUID".into(), sim.saved_uuid(*uid));
                    sim.read_entity(i, &data);
                    Ok(())
                };
                return sim.with_entity(*uid, read).unwrap_or(Ok(()));
            }
            // An empty compound takes the entry away.
            Accessor::Storage(id) if data.is_empty() => _ = sim.command_storage.remove(id),
            Accessor::Storage(id) => _ = sim.command_storage.insert(id.clone(), Nbt::Compound(data)),
        }
        Ok(())
    }
}

impl Sim {
    /// `NbtPredicate.getEntityTagToCompare`: what the entity saves, with a player's held item.
    pub(super) fn entity_tag_to_compare(&self, i: usize) -> Nbt {
        let mut have = self.saved_entity(i);
        if let (Some(p), Nbt::Compound(m)) = (self.player_state(i), &mut have)
            && let Some(st) = self.inv_get(i, p.inventory.selected)
        {
            m.insert("SelectedItem".into(), crate::held::stack_to_nbt(&st));
        }
        have
    }

    /// What the command storage holds under an id (`CommandStorage.get`).
    pub fn command_storage(&self, id: &str) -> Option<&Nbt> {
        self.command_storage.get(id)
    }
}

/// How `/data modify` puts the source values into the target.
#[derive(Clone, Copy)]
enum How {
    Insert,
    Prepend,
    Append,
    Set,
    Merge,
}

/// Where its source values come from: a path or a whole tag, as it is or as text.
#[derive(Clone, Copy)]
enum From {
    Value,
    Data,
    Text,
    /// `compute`: a float, or else an int.
    Number(Looks, bool),
}

pub(super) fn register(t: &mut Tree) {
    let data = t.command("data", 2);
    for (kind, argument) in PROVIDERS {
        let target = provided(t, data, "merge", kind, "target", argument);
        let nbt = t.argument(target, "nbt", ArgType::Compound);
        t.runs(nbt, merge);

        let target = provided(t, data, "get", kind, "target", argument);
        t.runs(target, |sim, c| Accessor::find(sim, c, "target").map(|_| 1));
        let path = t.argument(target, "path", ArgType::NbtPath);
        t.runs(path, get);
        let scale = t.argument(path, "scale", ArgType::Double);
        t.runs(scale, |sim, c| {
            let tag = single(sim, c)?;
            let not = || CommandError::failed(format!("commands.data.get.invalid: {}", path_text(c, "path")));
            Ok((crate::load::number(&tag).ok_or_else(not)? * c.double("scale")).floor() as i32)
        });

        let target = provided(t, data, "remove", kind, "target", argument);
        let path = t.argument(target, "path", ArgType::NbtPath);
        t.runs(path, |sim, c| {
            let accessor = Accessor::find(sim, c, "target")?;
            let mut data = accessor.read(sim);
            let count = path_arg(c, "path")?.remove(&mut data)?;
            if count == 0 {
                return Err(no_change());
            }
            accessor.write(sim, data)?;
            Ok(count)
        });

        let target = provided(t, data, "modify", kind, "target", argument);
        let path = t.argument(target, "targetPath", ArgType::NbtPath);
        let insert = t.literal(path, "insert");
        let index = t.argument(insert, "index", ArgType::Int { min: i32::MIN, max: i32::MAX });
        sources(t, index, How::Insert);
        for (name, how) in
            [("prepend", How::Prepend), ("append", How::Append), ("set", How::Set), ("merge", How::Merge)]
        {
            let n = t.literal(path, name);
            sources(t, n, how);
        }
    }
}

/// `ArgProvider.wrap`: `<name> <kind> <argument>`.
fn provided(t: &mut Tree, parent: NodeId, name: &str, kind: &str, argument: &str, reads: fn() -> ArgType) -> NodeId {
    let n = t.literal(parent, name);
    let n = t.literal(n, kind);
    t.argument(n, argument, reads())
}

/// `decorateModification`: where the values of one way to modify come from.
fn sources(t: &mut Tree, parent: NodeId, how: How) {
    let value = t.literal(parent, "value");
    let value = t.argument(value, "value", ArgType::Nbt);
    t.runs(value, move |sim, c| modify(sim, c, how, From::Value));
    for (name, from) in [("from", From::Data), ("string", From::Text)] {
        for (kind, argument) in PROVIDERS {
            let source = provided(t, parent, name, kind, "source", argument);
            t.runs(source, move |sim, c| modify(sim, c, how, from));
            let path = t.argument(source, "sourcePath", ArgType::NbtPath);
            t.runs(path, move |sim, c| modify(sim, c, how, from));
            if name == "string" {
                let start = t.argument(path, "start", ArgType::Int { min: i32::MIN, max: i32::MAX });
                t.runs(start, move |sim, c| modify(sim, c, how, from));
                let end = t.argument(start, "end", ArgType::Int { min: i32::MIN, max: i32::MAX });
                t.runs(end, move |sim, c| modify(sim, c, how, from));
            }
        }
    }
    let compute = t.literal(parent, "compute");
    context_sources(t, compute, |t, n, looks| {
        for (word, kind) in [("float", ArgType::FloatProvider(looks.gives())), ("integer", ArgType::IntProvider(looks.gives()))] {
            let word_node = t.literal(n, word);
            let provider = t.argument(word_node, "provider", kind);
            t.runs(provider, move |sim, c| modify(sim, c, how, From::Number(looks, word == "float")));
        }
    });
}

pub(super) fn path_arg<'a>(c: &'a Context, name: &str) -> Parsed<&'a Path> {
    match c.arg(name) {
        Some(Value::Path(p)) => Ok(p),
        _ => Err(CommandError::unsupported(name)),
    }
}

fn path_text<'a>(c: &'a Context, name: &str) -> &'a str {
    path_arg(c, name).map_or("", Path::text)
}

/// `CompoundTag.merge`.
pub(crate) fn merge_into(into: &mut Nbt, from: &Nbt) {
    let (Nbt::Compound(into), Nbt::Compound(from)) = (into, from) else { return };
    for (k, v) in from {
        match into.get_mut(k) {
            Some(old @ Nbt::Compound(_)) if matches!(v, Nbt::Compound(_)) => merge_into(old, v),
            _ => _ = into.insert(k.clone(), v.clone()),
        }
    }
}

/// `mergeData`.
fn merge(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let accessor = Accessor::find(sim, c, "target")?;
    let Some(Value::Nbt(nbt)) = c.arg("nbt") else { return Err(no_change()) };
    let old = accessor.read(sim);
    if too_deep(nbt, 0) {
        return Err(CommandError::failed("arguments.nbtpath.too_deep"));
    }
    let mut new = old.clone();
    merge_into(&mut new, nbt);
    if new == old {
        return Err(no_change());
    }
    accessor.write(sim, new)?;
    Ok(1)
}

/// `getSingleTag` of the target at the path.
fn single(sim: &mut Sim, c: &Context) -> Parsed<Nbt> {
    let data = Accessor::find(sim, c, "target")?.read(sim);
    single_tag(path_arg(c, "path")?, &data)
}

/// `getSingleTag`.
pub(super) fn single_tag(path: &Path, data: &Nbt) -> Parsed<Nbt> {
    let mut found = path.get(data)?;
    if found.len() > 1 { Err(CommandError::failed("commands.data.get.multiple")) } else { Ok(found.remove(0)) }
}

/// `getData` with a path: a number rounded down, or a size.
fn get(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let tag = single(sim, c)?;
    Ok(match &tag {
        Nbt::Compound(m) => m.len() as i32,
        Nbt::String(s) => s.encode_utf16().count() as i32,
        tag => match super::path::items(tag) {
            Some(items) => items.len() as i32,
            None => crate::load::number(tag).map_or(0, |n| n.floor() as i32),
        },
    })
}

/// `substring`: from `start` to `end`, each counted from the end if negative.
fn substring(text: &str, start: i32, end: Option<i32>) -> Parsed<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let length = units.len() as i64;
    let offset = |n: i32| if n >= 0 { n as i64 } else { length + n as i64 };
    let (a, b) = (offset(start), end.map_or(length, offset));
    if a < 0 || b > length || a > b {
        return Err(CommandError::failed(format!("commands.data.modify.invalid_substring: {a} {b}")));
    }
    Ok(String::from_utf16_lossy(&units[a as usize..b as usize]))
}

/// The values a modification puts in.
fn source_values(sim: &mut Sim, c: &Context, from: From) -> Parsed<Vec<Nbt>> {
    if let (From::Value, Some(Value::Nbt(v))) = (from, c.arg("value")) {
        return Ok(vec![v.clone()]);
    }
    if let From::Number(looks, float) = from {
        return Ok(vec![number_tag(sim, c, looks, float)?]);
    }
    let data = Accessor::find(sim, c, "source")?.read(sim);
    let found = match c.arg("sourcePath") {
        Some(Value::Path(p)) => p.get(&data)?,
        _ => vec![data],
    };
    if !matches!(from, From::Text) {
        return Ok(found);
    }
    let text = |v: &Nbt| {
        let not = || CommandError::failed(format!("commands.data.modify.expected_value: {}", rdk_core::nbt::to_snbt(v)));
        let text = primitive_text(v).ok_or_else(not)?;
        let cut = match (c.arg("start"), c.arg("end")) {
            (Some(Value::Int(start)), Some(Value::Int(end))) => substring(&text, *start, Some(*end))?,
            (Some(Value::Int(start)), _) => substring(&text, *start, None)?,
            _ => text,
        };
        Ok(Nbt::String(cut))
    };
    found.iter().map(text).collect()
}

/// `manipulateData`.
fn modify(sim: &mut Sim, c: &Context, how: How, from: From) -> Parsed<i32> {
    let values = source_values(sim, c, from)?;
    let accessor = Accessor::find(sim, c, "target")?;
    let path = path_arg(c, "targetPath")?;
    let mut data = accessor.read(sim);
    let count = match how {
        How::Insert => path.insert(c.int("index"), &mut data, &values)?,
        How::Prepend => path.insert(0, &mut data, &values)?,
        How::Append => path.insert(-1, &mut data, &values)?,
        How::Set => values.last().map_or(Ok(0), |v| path.set(&mut data, v))?,
        How::Merge => merge_values(path, &mut data, &values)?,
    };
    if count == 0 {
        return Err(no_change());
    }
    accessor.write(sim, data)?;
    Ok(count)
}

/// `merge` of `/data modify`: how many compounds changed.
fn merge_values(path: &Path, data: &mut Nbt, values: &[Nbt]) -> Parsed<i32> {
    let not = |v: &Nbt| CommandError::failed(format!("commands.data.modify.expected_object: {}", rdk_core::nbt::to_snbt(v)));
    let mut all = Nbt::Compound(Default::default());
    for v in values {
        if too_deep(v, 0) {
            return Err(CommandError::failed("arguments.nbtpath.too_deep"));
        }
        if !matches!(v, Nbt::Compound(_)) {
            return Err(not(v));
        }
        merge_into(&mut all, v);
    }
    let mut count = 0;
    path.get_or_create(data, &Nbt::Compound(Default::default()), &mut |t| {
        if !matches!(t, Nbt::Compound(_)) {
            return Err(not(t));
        }
        let before = t.clone();
        merge_into(t, &all);
        count += (*t != before) as i32;
        Ok(())
    })?;
    Ok(count)
}

/// `storeData`'s constructors: the number type a result is stored as.
pub(super) const NUMBERS: [(&str, fn(f64) -> Nbt); 6] = [
    ("int", |v| Nbt::Int(v as i32)),
    ("float", |v| rdk_core::nbt::float(v as f32)),
    // A double becomes an int before it is cut down.
    ("short", |v| Nbt::Short(v as i32 as i16)),
    ("long", |v| Nbt::Long(v as i64)),
    ("double", rdk_core::nbt::double),
    ("byte", |v| Nbt::Byte(v as i32 as i8)),
];

//! Argument types: how each reads its text, as `net.minecraft.commands.arguments` does.

use super::items::{ItemInput, ItemPredicate, read_or_id, read_slots, validated};
use super::path::Path;
use super::range::Range;
use super::reader::{CommandError, Parsed, Reader};
use super::selector::Selector;
use super::snbt::{matches, read_compound, read_tag};
use super::source::{Anchor, Source};
use crate::Sim;
use crate::loot_check::Element;
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::Nbt;

#[derive(Clone, Copy)]
pub(crate) enum ArgType {
    BlockPos,
    Block,
    BlockPredicate,
    /// `StringArgumentType.greedyString`.
    Greedy,
    /// `StringArgumentType.word`, and the objectives, which read the same.
    Word,
    /// `CompoundTagArgument`, `NbtTagArgument` and `NbtPathArgument`.
    Compound,
    Nbt,
    NbtPath,
    /// `DoubleArgumentType.doubleArg()`.
    Double,
    /// `IntegerArgumentType.integer(min, max)`.
    Int { min: i32, max: i32 },
    /// `DoubleArgumentType.doubleArg(min, max)`.
    DoubleIn { min: f64, max: f64 },
    /// `FloatArgumentType.floatArg(min, max)`, kept as a double.
    Float { min: f32, max: f32 },
    /// `TimeArgument.time(min)`, in ticks.
    Time { min: i32 },
    Bool,
    /// `ResourceArgument.resource`: the registry's name and whether it holds an id.
    Resource(&'static str, fn(&Sim, &str) -> bool),
    /// `ResourceOrTagArgument.resourceOrTag`: as [`ArgType::Resource`]; a tag keeps its `#`.
    ResourceOrTag(&'static str, fn(&Sim, &str) -> bool),
    /// `Vec3Argument`, which centres whole numbers, and `RotationArgument`.
    Vec3,
    Rotation,
    /// `Vec2Argument` and `ColumnPosArgument`: x and z.
    Vec2,
    Column,
    /// `SwizzleArgument`.
    Axes,
    Anchor,
    /// `EntityArgument`: one or many.
    Entities { single: bool },
    /// `EntityArgument.players`.
    Players,
    /// `EntityArgument.player`.
    Player,
    /// `ScoreHolderArgument`.
    Holders { many: bool },
    /// `RangeArgument.intRange`.
    IntRange,
    Operation,
    Criteria,
    DisplaySlot,
    Component,
    TeamColour,
    /// `IdentifierArgument`, and what reads as one.
    Id,
    Heightmap,
    /// `ResourceOrTagArgument` of a biome; a tag keeps its `#`.
    Biome,
    /// `FunctionArgument`; a tag keeps its `#`.
    Function,
    /// `ItemArgument` and `ItemPredicateArgument`.
    Item,
    ItemPredicate,
    /// `SlotSourceArgument`: the name of a range, or a slot source written out.
    Slots,
    /// `SlotArgument`, by the name of the slot.
    Slot,
    /// `ValidatableResourceOrIdArgument`: an id, or the element written out, with what the
    /// command's context gives besides an origin and an entity.
    LootTable(&'static [&'static str]),
    Modifier,
    Predicate,
    /// `ResourceOrTagArgument` of a kind of point of interest; a tag keeps its `#`.
    PoiType,
    /// `ResourceOrIdArgument` of a feature.
    Feature,
    /// `ValidatableResourceOrIdArgument` of a context's float and int providers.
    FloatProvider(&'static [&'static str]),
    IntProvider(&'static [&'static str]),
    /// `HexColorArgument`: an opaque colour.
    HexColour,
    /// `MessageArgument`.
    Message,
    /// `ParticleArgument`.
    Particle,
    /// An argument that reads one of a few words, and the error for any other.
    OneOf(&'static str, &'static [&'static str]),
}

/// `ScoreHolderArgument.Result`.
#[derive(Clone, Debug)]
pub(crate) enum Holders {
    All,
    Name(String),
    Selector(Selector),
}

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Coordinates(Coordinates),
    Block(BlockInput),
    BlockPredicate(BlockPredicate),
    Text(String),
    Int(i32),
    Double(f64),
    Bool(bool),
    Nbt(Nbt),
    Path(Path),
    /// Which of x, y and z were named.
    Axes([bool; 3]),
    Anchor(Anchor),
    Selector(Selector),
    Holders(Holders),
    IntRange(Range<i32>),
    Item(ItemInput),
    ItemPredicate(ItemPredicate),
    /// The selectors in a message.
    Message(Vec<Selector>),
}

/// `WorldCoordinate`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coordinate {
    pub(crate) relative: bool,
    pub(crate) value: f64,
}

impl Coordinate {
    fn get(self, original: f64) -> f64 {
        if self.relative { self.value + original } else { self.value }
    }

    /// `WorldCoordinate.parseDouble`: a whole number without a point is centred if `center`.
    fn parse_double(r: &mut Reader, center: bool) -> Parsed<Coordinate> {
        let relative = match r.peek() {
            Some('^') => return Err(r.error("argument.pos.mixed")),
            None => return Err(r.error("argument.pos.missing.double")),
            Some(c) => c == '~',
        };
        if relative {
            r.skip();
        }
        let start = r.cursor;
        let mut value = if matches!(r.peek(), None | Some(' ')) { 0.0 } else { r.read_double()? };
        if center && !relative && !r.slice(start, r.cursor).contains('.') {
            value += 0.5;
        }
        Ok(Coordinate { relative, value })
    }

    /// `WorldCoordinate.parseInt`.
    fn parse_int(r: &mut Reader) -> Parsed<Coordinate> {
        let relative = match r.peek() {
            Some('^') => return Err(r.error("argument.pos.mixed")),
            None => return Err(r.error("argument.pos.missing.int")),
            Some(c) => c == '~',
        };
        if relative {
            r.skip();
        }
        let value = match r.peek() {
            None | Some(' ') => 0.0,
            _ if relative => r.read_double()?,
            _ => r.read_int()? as f64,
        };
        Ok(Coordinate { relative, value })
    }
}

/// `WorldCoordinates`, `LocalCoordinates.XYZ` (left, up, forwards) and `LocalCoordinates.XZ` (left,
/// forwards).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Coordinates {
    World([Coordinate; 3]),
    Local([f64; 3]),
    LocalFlat([f64; 2]),
}

impl Coordinates {
    pub(crate) fn position(&self, sim: &Sim, source: &Source) -> [f64; 3] {
        let [left, up, forwards] = match *self {
            Coordinates::World(c) => return std::array::from_fn(|k| c[k].get(source.pos[k])),
            Coordinates::Local(l) => l,
            // `LocalCoordinates.XZ.apply`: by the yaw alone.
            Coordinates::LocalFlat([left, forwards]) => {
                let from = source.anchored(sim);
                let yaw = ((source.rot[1] + 90.0) * (std::f64::consts::PI / 180.0) as f32) as f64;
                let (x, z) = (crate::placing::cos(yaw) as f64, crate::placing::sin(yaw) as f64);
                return [from[0] + (x * forwards + z * left), from[1], from[2] + (z * forwards - x * left)];
            }
        };
        // `LocalCoordinates.apply`.
        let from = source.anchored(sim);
        let [pitch, yaw] = source.rot;
        let rad = (std::f64::consts::PI / 180.0) as f32;
        let (cos, sin) = (|a: f32| crate::placing::cos(a as f64) as f64, |a: f32| crate::placing::sin(a as f64) as f64);
        let turn = |a: f32| (cos(a * rad), sin(a * rad));
        let ((y_cos, y_sin), (x_cos, x_sin)) = (turn(yaw + 90.0), turn(-pitch));
        let (x_cos_up, x_sin_up) = turn(-pitch + 90.0);
        // The products are of floats in the game.
        let mul = |a: f64, b: f64| (a as f32 * b as f32) as f64;
        let f = [mul(y_cos, x_cos), x_sin, mul(y_sin, x_cos)];
        let u = [mul(y_cos, x_cos_up), x_sin_up, mul(y_sin, x_cos_up)];
        let l = [-(f[1] * u[2] - f[2] * u[1]), -(f[2] * u[0] - f[0] * u[2]), -(f[0] * u[1] - f[1] * u[0])];
        std::array::from_fn(|k| from[k] + (f[k] * forwards + u[k] * up + l[k] * left))
    }

    /// `WorldCoordinates.getRotation`; a rotation is never local.
    pub(crate) fn rotation(&self, source: &Source) -> [f32; 2] {
        match self {
            Coordinates::World(c) => std::array::from_fn(|k| c[k].get(source.rot[k] as f64) as f32),
            Coordinates::Local(_) | Coordinates::LocalFlat(_) => [0.0; 2],
        }
    }

    /// `isXRelative` and the like: local coordinates always are.
    pub(crate) fn is_relative(&self, axis: usize) -> bool {
        match self {
            Coordinates::World(c) => c[axis].relative,
            Coordinates::Local(_) | Coordinates::LocalFlat(_) => true,
        }
    }

    /// `Coordinates.getBlockPos`.
    pub(crate) fn block_pos(&self, sim: &Sim, source: &Source) -> Pos {
        let p = self.position(sim, source).map(|v| v.floor() as i32);
        Pos::new(p[0], p[1], p[2])
    }

    /// `RotationArgument.parse`: the yaw is written first.
    fn parse_rotation(r: &mut Reader) -> Parsed<Coordinates> {
        let start = r.cursor;
        if r.peek().is_none() {
            return Err(r.error("argument.rotation.incomplete"));
        }
        let yaw = Coordinate::parse_double(r, false)?;
        if r.peek() != Some(' ') {
            return Err(r.error_at(start, "argument.rotation.incomplete"));
        }
        r.skip();
        let pitch = Coordinate::parse_double(r, false)?;
        Ok(Coordinates::World([pitch, yaw, Coordinate { relative: true, value: 0.0 }]))
    }

    /// `Coordinates.parseXZ`: `Vec2Argument`, and `ColumnPosArgument` of `whole` numbers.
    fn parse_flat(r: &mut Reader, whole: bool) -> Parsed<Coordinates> {
        let start = r.cursor;
        let local = r.peek() == Some('^');
        let mut out = [Coordinate { relative: false, value: 0.0 }; 3];
        for (k, at) in [0, 2].into_iter().enumerate() {
            if k > 0 {
                if r.peek() != Some(' ') {
                    return Err(r.error_at(start, "argument.pos2d.incomplete"));
                }
                r.skip();
            } else if r.peek().is_none() {
                return Err(r.error("argument.pos2d.incomplete"));
            }
            out[at] = match r.peek() {
                _ if !local && whole => Coordinate::parse_int(r)?,
                _ if !local => Coordinate::parse_double(r, true)?,
                None => return Err(r.error("argument.pos.missing.double")),
                Some('^') => {
                    r.skip();
                    let value = if matches!(r.peek(), None | Some(' ')) { 0.0 } else { r.read_double()? };
                    Coordinate { relative: true, value }
                }
                Some(_) => return Err(r.error_at(start, "argument.pos.mixed")),
            };
        }
        Ok(if local { Coordinates::LocalFlat([out[0].value, out[2].value]) } else { Coordinates::World(out) })
    }

    /// `BlockPosArgument.parse`, and `Vec3Argument.parse` when not of `whole` numbers.
    fn parse(r: &mut Reader, whole: bool) -> Parsed<Coordinates> {
        let start = r.cursor;
        let local = r.peek() == Some('^');
        let mut world = [Coordinate { relative: false, value: 0.0 }; 3];
        for (k, c) in world.iter_mut().enumerate() {
            if k > 0 {
                if r.peek() != Some(' ') {
                    return Err(r.error_at(start, "argument.pos3d.incomplete"));
                }
                r.skip();
            }
            c.value = match (r.peek(), local) {
                (None, true) => return Err(r.error("argument.pos.missing.double")),
                (_, false) if !whole => {
                    *c = Coordinate::parse_double(r, k != 1)?;
                    continue;
                }
                (Some('^'), true) => {
                    r.skip();
                    if matches!(r.peek(), None | Some(' ')) { 0.0 } else { r.read_double()? }
                }
                (Some(_), true) => return Err(r.error_at(start, "argument.pos.mixed")),
                _ => {
                    *c = Coordinate::parse_int(r)?;
                    continue;
                }
            };
        }
        Ok(if local { Coordinates::Local(world.map(|c| c.value)) } else { Coordinates::World(world) })
    }
}

/// `BlockInput`: a state, the properties that were written, and block entity data.
#[derive(Clone, Debug)]
pub(crate) struct BlockInput {
    pub(crate) state: StateId,
    pub(crate) set: Vec<String>,
    pub(crate) nbt: Option<Nbt>,
}

/// `BlockPredicateArgument.Result`.
#[derive(Clone, Debug)]
pub(crate) enum BlockPredicate {
    Block(BlockInput),
    Tag { tag: String, properties: Vec<(String, String)>, nbt: Option<Nbt> },
}

impl BlockPredicate {
    pub(crate) fn test(&self, sim: &Sim, pos: Pos) -> bool {
        let s = sim.get(pos);
        let nbt = match self {
            BlockPredicate::Block(b) => {
                let same = |k: &String| sim.p.data.get(s, k) == sim.p.data.get(b.state, k);
                if sim.block(s) != sim.block(b.state) || !b.set.iter().all(same) {
                    return false;
                }
                &b.nbt
            }
            BlockPredicate::Tag { tag, properties, nbt } => {
                let same = |(k, v): &(String, String)| sim.p.data.get(s, k) == Some(v);
                if !sim.p.info(s).has_tag(tag) || !properties.iter().all(same) {
                    return false;
                }
                nbt
            }
        };
        let Some(want) = nbt else { return true };
        sim.bes.get(pos).is_some_and(|be| matches(want, &sim.saved_block_entity(be, s, pos)))
    }
}

/// `Identifier.read`: a path without a namespace is of `minecraft`.
pub(crate) fn read_identifier(r: &mut Reader) -> Parsed<String> {
    let start = r.cursor;
    let raw = r.read_while(|c| matches!(c, '0'..='9' | 'a'..='z' | '_' | ':' | '/' | '.' | '-'));
    let (namespace, path) = raw.split_once(':').unwrap_or(("", &raw));
    if path.contains(':') || namespace.contains('/') || namespace == ".." {
        return Err(r.error_at(start, "argument.id.invalid"));
    }
    Ok(format!("{}:{path}", if namespace.is_empty() { "minecraft" } else { namespace }))
}

/// `BlockStateParser`: the id or tag, the properties in brackets, then the data.
fn read_block(sim: &Sim, r: &mut Reader, testing: bool) -> Parsed<BlockPredicate> {
    let start = r.cursor;
    let data = &sim.p.data;
    let tag = r.peek() == Some('#');
    if tag && !testing {
        return Err(r.error("argument.block.tag.disallowed"));
    }
    if tag {
        r.skip();
    }
    let id = read_identifier(r)?;
    let block = data.block_index(&id);
    if tag && !data.blocks.iter().any(|b| b.has_tag(&id)) {
        return Err(r.error_at(start, format!("arguments.block.tag.unknown: {id}")));
    }
    if !tag && block.is_none() {
        return Err(r.error_at(start, format!("argument.block.id.invalid: {id}")));
    }
    let mut state = block.map_or(0, |b| sim.p.default_of(b));
    let mut properties: Vec<(String, String)> = Vec::new();
    if r.peek() == Some('[') {
        r.skip();
        r.skip_whitespace();
        while r.peek().is_some_and(|c| c != ']') {
            r.skip_whitespace();
            let key_start = r.cursor;
            let key = r.read_string()?;
            if !tag && data.get(state, &key).is_none() {
                return Err(r.error_at(key_start, format!("argument.block.property.unknown: {id} {key}")));
            }
            if properties.iter().any(|(k, _)| *k == key) {
                return Err(r.error_at(key_start, format!("argument.block.property.duplicate: {id} {key}")));
            }
            r.skip_whitespace();
            if r.peek() != Some('=') {
                return Err(r.error(format!("argument.block.property.novalue: {id} {key}")));
            }
            r.skip();
            r.skip_whitespace();
            let value_start = r.cursor;
            let value = r.read_string()?;
            if !tag {
                let known = sim.p.info(state).props.iter().any(|(k, vs)| *k == key && vs.contains(&value));
                if !known {
                    return Err(r.error_at(value_start, format!("argument.block.property.invalid: {id} {key} {value}")));
                }
                state = data.with(state, &key, &value);
            }
            properties.push((key, value));
            r.skip_whitespace();
            match r.peek() {
                Some(',') => r.skip(),
                Some(']') | None => break,
                _ => return Err(r.error("argument.block.property.unclosed")),
            }
        }
        if r.peek().is_none() {
            return Err(r.error("argument.block.property.unclosed"));
        }
        r.skip();
    }
    let nbt = if r.peek() == Some('{') { Some(read_compound(r)?) } else { None };
    Ok(if tag {
        BlockPredicate::Tag { tag: id, properties, nbt }
    } else {
        BlockPredicate::Block(BlockInput { state, set: properties.into_iter().map(|p| p.0).collect(), nbt })
    })
}

impl ArgType {
    pub(crate) fn parse(&self, sim: &Sim, r: &mut Reader, source: &Source) -> Parsed<Value> {
        let start = r.cursor;
        // The block parser puts the cursor back, so the error is told where the argument starts.
        let back = |r: &mut Reader, e: CommandError| {
            r.cursor = start;
            e
        };
        Ok(match self {
            ArgType::BlockPos => Value::Coordinates(Coordinates::parse(r, true)?),
            ArgType::Block => match read_block(sim, r, false).map_err(|e| back(r, e))? {
                BlockPredicate::Block(b) => Value::Block(b),
                BlockPredicate::Tag { .. } => return Err(r.error("argument.block.tag.disallowed")),
            },
            ArgType::BlockPredicate => Value::BlockPredicate(read_block(sim, r, true).map_err(|e| back(r, e))?),
            ArgType::Greedy => Value::Text(r.to_end()),
            ArgType::Word => Value::Text(r.read_unquoted()),
            ArgType::TeamColour => {
                let name = r.read_unquoted();
                if !super::scoreboard::COLOURS.contains(&name.as_str()) {
                    return Err(r.error(format!("argument.color.invalid: {name}")));
                }
                Value::Text(name)
            }
            ArgType::Int { min, max } => {
                let n = r.read_int()?;
                if n < *min {
                    return Err(r.error_at(start, format!("argument.integer.low: {min} {n}")));
                }
                if n > *max {
                    return Err(r.error_at(start, format!("argument.integer.big: {max} {n}")));
                }
                Value::Int(n)
            }
            ArgType::Float { min, max } => {
                let n = r.read_float()?;
                if n < *min {
                    return Err(r.error_at(start, format!("argument.float.low: {min} {n}")));
                }
                if n > *max {
                    return Err(r.error_at(start, format!("argument.float.big: {max} {n}")));
                }
                Value::Double(n as f64)
            }
            ArgType::DoubleIn { min, max } => {
                let n = r.read_double()?;
                if n < *min {
                    return Err(r.error_at(start, format!("argument.double.low: {min} {n}")));
                }
                if n > *max {
                    return Err(r.error_at(start, format!("argument.double.big: {max} {n}")));
                }
                Value::Double(n)
            }
            ArgType::Time { min } => {
                let n = r.read_double()?;
                let factor = match r.read_unquoted().as_str() {
                    "d" => 24000.0,
                    "s" => 20.0,
                    "t" | "" => 1.0,
                    _ => return Err(r.error("argument.time.invalid_unit")),
                };
                let exact: f64 = n * factor;
                // `Math.round`: the nearest whole number, halves up.
                let ticks = exact.floor() as i64 + (exact - exact.floor() >= 0.5) as i64;
                if ticks < *min as i64 {
                    return Err(r.error(format!("argument.time.tick_count_too_low: {min} {ticks}")));
                }
                match i32::try_from(ticks) {
                    Ok(ticks) => Value::Int(ticks),
                    Err(_) => {
                        return Err(r.error(format!("argument.time.tick_count_too_high: {} {ticks}", i32::MAX)));
                    }
                }
            }
            ArgType::Vec2 => Value::Coordinates(Coordinates::parse_flat(r, false)?),
            ArgType::Column => Value::Coordinates(Coordinates::parse_flat(r, true)?),
            ArgType::Bool => Value::Bool(r.read_bool()?),
            ArgType::Resource(registry, holds) => {
                let id = read_identifier(r)?;
                if !holds(sim, &id) {
                    return Err(r.error(format!("argument.resource.not_found: {id} minecraft:{registry}")));
                }
                Value::Text(id)
            }
            ArgType::ResourceOrTag(registry, holds) => {
                if r.peek() != Some('#') {
                    return ArgType::Resource(registry, *holds).parse(sim, r, source);
                }
                r.skip();
                let id = read_identifier(r).map_err(|e| back(r, e))?;
                let tags = sim.p.data.registry_tags.get(&format!("minecraft:{registry}"));
                if !tags.is_some_and(|t| t.contains_key(&id)) {
                    let e = r.error(format!("argument.resource_tag.not_found: {id} minecraft:{registry}"));
                    return Err(back(r, e));
                }
                Value::Text(format!("#{id}"))
            }
            ArgType::Compound => Value::Nbt(read_compound(r)?),
            ArgType::Nbt => Value::Nbt(read_tag(r)?),
            ArgType::NbtPath => Value::Path(Path::read(r)?),
            ArgType::Double => Value::Double(r.read_double()?),
            ArgType::Vec3 => Value::Coordinates(Coordinates::parse(r, false)?),
            ArgType::Rotation => Value::Coordinates(Coordinates::parse_rotation(r)?),
            ArgType::Axes => {
                let mut axes = [false; 3];
                while let Some(c) = r.peek().filter(|&c| c != ' ') {
                    r.skip();
                    match "xyz".find(c).filter(|&k| !axes[k]) {
                        Some(k) => axes[k] = true,
                        None => return Err(r.error("arguments.swizzle.invalid")),
                    }
                }
                Value::Axes(axes)
            }
            ArgType::Anchor => match r.read_unquoted().as_str() {
                "feet" => Value::Anchor(Anchor::Feet),
                "eyes" => Value::Anchor(Anchor::Eyes),
                other => return Err(r.error_at(start, format!("argument.anchor.invalid: {other}"))),
            },
            ArgType::Entities { single } => Value::Selector(Selector::parse_argument(sim, r, *single, false)?),
            ArgType::Player => Value::Selector(Selector::parse_argument(sim, r, true, true)?),
            ArgType::Players => Value::Selector(Selector::parse_argument(sim, r, false, true)?),
            ArgType::Item => Value::Item(ItemInput::read(sim, r).map_err(|e| back(r, e))?),
            ArgType::ItemPredicate => Value::ItemPredicate(ItemPredicate::read(sim, r)?),
            ArgType::Slots => validated(sim, Element::Slots, read_slots(r)?, &["container"])?,
            ArgType::Slot => {
                let start = r.cursor;
                let name = r.read_while(|c| c != ' ');
                match crate::loot_items::slot_range(&name) {
                    Some(slots) if slots.len() == 1 => Value::Text(name),
                    Some(_) => return Err(r.error(format!("slot.only_single_allowed: {name}"))),
                    None => {
                        r.cursor = start;
                        return Err(r.error(format!("slot.unknown: {name}")));
                    }
                }
            }
            ArgType::LootTable(gives) => {
                let v = read_or_id(r, "loot_table", |id| sim.p.data.loot_tables.contains_key(id))?;
                validated(sim, Element::Table, v, gives)?
            }
            ArgType::Modifier => {
                let v = read_or_id(r, "item_modifier", |id| sim.p.data.item_modifiers.contains_key(id))?;
                validated(sim, Element::Modifier, v, &[])?
            }
            ArgType::Predicate => {
                let v = read_or_id(r, "predicate", |id| sim.p.data.predicates.contains_key(id))?;
                validated(sim, Element::Condition, v, &[])?
            }
            ArgType::PoiType => {
                let tag = r.peek() == Some('#');
                if tag {
                    r.skip();
                }
                let id = read_identifier(r)?;
                let known = if tag {
                    super::place::POI_TAGS.iter().any(|t| t.0 == id)
                } else {
                    crate::poi::PoiType::ALL.iter().any(|k| k.key() == id)
                };
                if !known {
                    let what = if tag { "resource_tag" } else { "resource" };
                    let e = r.error(format!("argument.{what}.not_found: {id} minecraft:point_of_interest_type"));
                    return Err(if tag { back(r, e) } else { e });
                }
                Value::Text(if tag { format!("#{id}") } else { id })
            }
            ArgType::FloatProvider(gives) => {
                let v = read_or_id(r, "context_float_provider", |id| sim.p.data.context_float_providers.contains_key(id))?;
                validated(sim, Element::Float, v, gives)?
            }
            ArgType::IntProvider(gives) => {
                let v = read_or_id(r, "context_int_provider", |id| sim.p.data.context_int_providers.contains_key(id))?;
                validated(sim, Element::Int, v, gives)?
            }
            ArgType::HexColour => {
                let text = r.read_unquoted();
                let digits: Option<Vec<i32>> = text.chars().map(|c| c.to_digit(16).map(|d| d as i32)).collect();
                let parts = match digits.as_deref() {
                    Some([r, g, b]) => [r * 17, g * 17, b * 17],
                    Some([r, s, g, h, b, c]) => [r * 16 + s, g * 16 + h, b * 16 + c],
                    _ => return Err(r.error(format!("argument.hexcolor.invalid: {text}"))),
                };
                Value::Int(parts.iter().fold(-1, |colour, part| colour << 8 | part))
            }
            ArgType::Feature => read_or_id(r, "worldgen/feature", |id| sim.p.data.features.contains_key(id))?,
            ArgType::Message => Value::Message(super::display::read_message(sim, r)?),
            ArgType::Particle => Value::Text(super::display::read_particle(sim, r)?),
            ArgType::OneOf(error, words) => {
                let word = r.read_unquoted();
                if !words.contains(&word.as_str()) {
                    return Err(r.error(format!("{error}: {word}")));
                }
                Value::Text(word)
            }
            ArgType::Holders { many } => {
                if r.peek() == Some('@') {
                    let s = Selector::parse_argument(sim, r, !many, false)?;
                    return Ok(Value::Holders(Holders::Selector(s)));
                }
                let text = r.read_while(|c| c != ' ');
                Value::Holders(if text == "*" { Holders::All } else { Holders::Name(text) })
            }
            ArgType::IntRange => Value::IntRange(Range::read_ordered(r)?),
            ArgType::Operation => {
                let op = r.read_while(|c| c != ' ');
                if !["=", "+=", "-=", "*=", "/=", "%=", "<", ">", "><"].contains(&op.as_str()) {
                    return Err(r.error("arguments.operation.invalid"));
                }
                Value::Text(op)
            }
            ArgType::Criteria => {
                let name = r.read_while(|c| c != ' ');
                match super::scoreboard::criteria(sim, &name) {
                    Some(name) => Value::Text(name),
                    None => return Err(r.error_at(start, format!("argument.criteria.invalid: {name}"))),
                }
            }
            ArgType::DisplaySlot => {
                let slot = r.read_unquoted();
                let team = slot.strip_prefix("sidebar.team.").is_some_and(|c| super::scoreboard::COLOURS.contains(&c));
                if !team && !["list", "sidebar", "below_name"].contains(&slot.as_str()) {
                    return Err(r.error(format!("argument.scoreboardDisplaySlot.invalid: {slot}")));
                }
                Value::Text(slot)
            }
            ArgType::Component => {
                let v = read_tag(r)?;
                if !super::text::is_text(sim, &v)? {
                    return Err(r.error("argument.component.invalid"));
                }
                Value::Nbt(v)
            }
            ArgType::Id => Value::Text(read_identifier(r)?),
            ArgType::Function => {
                let tag = r.peek() == Some('#');
                if tag {
                    r.skip();
                }
                let id = read_identifier(r)?;
                Value::Text(if tag { format!("#{id}") } else { id })
            }
            ArgType::Biome => {
                let tag = r.peek() == Some('#');
                if tag {
                    r.skip();
                    return Ok(Value::Text(format!("#{}", read_identifier(r)?)));
                }
                let id = read_identifier(r)?;
                if !sim.p.data.biomes.contains_key(&id) {
                    return Err(r.error(format!("argument.resource.not_found: {id} minecraft:worldgen/biome")));
                }
                Value::Text(id)
            }
            ArgType::Heightmap => {
                let name = r.read_unquoted();
                let kept = ["world_surface", "ocean_floor", "motion_blocking", "motion_blocking_no_leaves"];
                if !kept.contains(&name.as_str()) {
                    return Err(r.error(format!("argument.enum.invalid: {name}")));
                }
                Value::Text(name)
            }
        })
    }
}

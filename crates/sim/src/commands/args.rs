//! Argument types: how each reads its text, as `net.minecraft.commands.arguments` does.

use super::reader::{CommandError, Parsed, Reader};
use super::source::Source;
use crate::Sim;
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, snbt_prefix, subset};

pub(crate) enum ArgType {
    BlockPos,
    Block,
    BlockPredicate,
    /// `StringArgumentType.greedyString`.
    Greedy,
}

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Coordinates(Coordinates),
    Block(BlockInput),
    BlockPredicate(BlockPredicate),
    /// Text nothing reads yet.
    Text,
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
}

/// `WorldCoordinates` and `LocalCoordinates` (left, up, forwards).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Coordinates {
    World([Coordinate; 3]),
    Local([f64; 3]),
}

impl Coordinates {
    pub(crate) fn position(&self, source: &Source) -> [f64; 3] {
        let [left, up, forwards] = match *self {
            Coordinates::World(c) => return std::array::from_fn(|k| c[k].get(source.pos[k])),
            Coordinates::Local(l) => l,
        };
        // `LocalCoordinates.apply`.
        let from = source.pos;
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

    /// `Coordinates.getBlockPos`.
    pub(crate) fn block_pos(&self, source: &Source) -> Pos {
        let p = self.position(source).map(|v| v.floor() as i32);
        Pos::new(p[0], p[1], p[2])
    }

    /// `BlockPosArgument.parse`.
    fn parse_block(r: &mut Reader) -> Parsed<Coordinates> {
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
                (None, false) => return Err(r.error("argument.pos.missing.int")),
                (Some('^'), true) => {
                    r.skip();
                    if matches!(r.peek(), None | Some(' ')) { 0.0 } else { r.read_double()? }
                }
                (Some(_), true) => return Err(r.error_at(start, "argument.pos.mixed")),
                (Some('^'), false) => return Err(r.error("argument.pos.mixed")),
                (Some(first), false) => {
                    c.relative = first == '~';
                    if c.relative {
                        r.skip();
                    }
                    match r.peek() {
                        None | Some(' ') => 0.0,
                        _ if c.relative => r.read_double()?,
                        _ => r.read_int()? as f64,
                    }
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
        sim.bes.get(pos).is_some_and(|be| subset(want, &sim.saved_block_entity(be, s, pos)))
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

/// `TagParser.parseCompoundAsArgument`.
pub(crate) fn read_compound(r: &mut Reader) -> Parsed<Nbt> {
    let text = r.remaining();
    match snbt_prefix(&text) {
        Ok((tag @ Nbt::Compound(_), used)) => {
            r.cursor += text[..used].chars().count();
            Ok(tag)
        }
        Ok(_) => Err(r.error("argument.nbt.expected.compound")),
        Err(e) => Err(r.error(format!("snbt.parser: {e}"))),
    }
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
    pub(crate) fn parse(&self, sim: &Sim, r: &mut Reader, _source: &Source) -> Parsed<Value> {
        let start = r.cursor;
        // The block parser puts the cursor back, so the error is told where the argument starts.
        let back = |r: &mut Reader, e: CommandError| {
            r.cursor = start;
            e
        };
        Ok(match self {
            ArgType::BlockPos => Value::Coordinates(Coordinates::parse_block(r)?),
            ArgType::Block => match read_block(sim, r, false).map_err(|e| back(r, e))? {
                BlockPredicate::Block(b) => Value::Block(b),
                BlockPredicate::Tag { .. } => return Err(r.error("argument.block.tag.disallowed")),
            },
            ArgType::BlockPredicate => Value::BlockPredicate(read_block(sim, r, true).map_err(|e| back(r, e))?),
            ArgType::Greedy => {
                r.to_end();
                Value::Text
            },
        })
    }
}

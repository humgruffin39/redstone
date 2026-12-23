//! `/compute`: `ComputeCommand` and `LootContextSources`.

use super::args::{ArgType, Value};
use super::blocks::loaded_pos;
use super::items::element;
use super::loot::source_params;
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::loot::LootParams;
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// `LootContextSources`: what the provider may look at besides the source.
#[derive(Clone, Copy)]
pub(super) enum Looks {
    Default,
    Block,
    Entity,
}

impl Looks {
    /// What the context has besides an origin and an entity.
    pub(super) fn gives(self) -> &'static [&'static str] {
        match self {
            Looks::Default => &[],
            Looks::Block => &["block_state", "block_entity"],
            Looks::Entity => &["target_entity"],
        }
    }
}

pub(super) fn register(t: &mut Tree) {
    let root = t.command("compute", 2);
    context_sources(t, root, providers);
}

/// `LootContextSources.addContextSources`: the words for each context, and `then` what follows.
pub(super) fn context_sources(t: &mut Tree, root: NodeId, then: impl Fn(&mut Tree, NodeId, Looks)) {
    let default = t.literal(root, "default");
    then(t, default, Looks::Default);
    let block = t.literal(root, "block");
    let block = t.argument(block, "computePos", ArgType::BlockPos);
    then(t, block, Looks::Block);
    let entity = t.literal(root, "entity");
    let entity = t.argument(entity, "computeTarget", ArgType::Entities { single: true });
    then(t, entity, Looks::Entity);
}

fn providers(t: &mut Tree, parent: NodeId, looks: Looks) {
    let float = t.literal(parent, "float");
    let provider = t.argument(float, "provider", ArgType::FloatProvider(looks.gives()));
    let scale = t.argument(provider, "scale", ArgType::Float { min: f32::MIN, max: f32::MAX });
    t.runs(provider, move |sim, c| compute_float(sim, c, looks, 1.0));
    t.runs(scale, move |sim, c| compute_float(sim, c, looks, c.double("scale") as f32));
    let int = t.literal(parent, "integer");
    let provider = t.argument(int, "provider", ArgType::IntProvider(looks.gives()));
    t.runs(provider, move |sim, c| {
        let params = params(sim, c, looks)?;
        let Some(v) = element(c, "provider") else { return Ok(0) };
        let mut cx = Sim::loot_context(&params, None);
        let n = sim.context_int_unsafe(&v, &mut cx);
        sim.loot_context_done(cx, c.source.noted_at, "a number `/compute` gives");
        n.ok_or_else(|| invalid(c, "an arithmetic exception"))
    });
}

/// The number as `/data modify` puts it: `getFloat` or `getInt`, 0 where one cannot be told.
pub(super) fn number_tag(sim: &mut Sim, c: &Context, looks: Looks, float: bool) -> Parsed<Nbt> {
    let params = params(sim, c, looks)?;
    let v = element(c, "provider").unwrap_or_default();
    let mut cx = Sim::loot_context(&params, None);
    let tag = if float { rdk_core::nbt::float(sim.context_float(&v, &mut cx)) } else { Nbt::Int(sim.context_int(&v, &mut cx)) };
    sim.loot_context_done(cx, c.source.noted_at, "a number `/data` puts");
    Ok(tag)
}

/// `createContext`, which draws from the level's generator.
fn params(sim: &mut Sim, c: &Context, looks: Looks) -> Parsed<LootParams> {
    let [x, y, z] = c.source.pos.map(|v| v.floor() as i32);
    let mut params = source_params(sim, c, LootParams::origin(Pos::new(x, y, z)));
    params.at = Some(c.source.pos);
    match looks {
        Looks::Default => {}
        Looks::Block => {
            let pos = loaded_pos(sim, c, "computePos")?;
            params.state = Some(sim.get(pos));
            params.be = sim.bes.get(pos).cloned();
        }
        Looks::Entity => {
            let uid = sim.entity_arg(c, "computeTarget")?;
            params.target = sim.find_entity(uid);
            if params.target.is_none() {
                sim.note(c.source.noted_at, "a number `/compute` gives does not see a target that is in another level");
            }
        }
    }
    Ok(params)
}

fn compute_float(sim: &mut Sim, c: &Context, looks: Looks, scale: f32) -> Parsed<i32> {
    let params = params(sim, c, looks)?;
    let Some(v) = element(c, "provider") else { return Ok(0) };
    let mut cx = Sim::loot_context(&params, None);
    let n = sim.context_float_unsafe(&v, &mut cx);
    sim.loot_context_done(cx, c.source.noted_at, "a number `/compute` gives");
    match n {
        None => Err(invalid(c, "an arithmetic exception")),
        Some(n) if n.is_nan() => Err(invalid(c, "NaN")),
        Some(n) if n.is_infinite() => Err(invalid(c, if n > 0.0 { "Infinity" } else { "-Infinity" })),
        // `Mth.floor(float)`.
        Some(n) => Ok((n * scale).floor() as i32),
    }
}

/// `throwInvalidValue`.
fn invalid(c: &Context, value: &str) -> CommandError {
    CommandError::failed(match c.arg("provider") {
        Some(Value::Text(id)) => format!("commands.compute.result.named.invalid: {id} {value}"),
        _ => format!("commands.compute.result.unnamed.invalid: {value}"),
    })
}

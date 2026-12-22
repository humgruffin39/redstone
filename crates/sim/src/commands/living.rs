//! `/summon`, `/damage` and `/effect`.

use super::args::{ArgType, Value};
use super::entities::Tracker;
use super::movement::{in_spawnable_bounds, source_entity, vec3_arg};
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::living::tables::EFFECTS;
use crate::living::{DamageSource, EffectInstance, damage_type};
use crate::mob::SpawnReason;
use crate::load::Map;
use rdk_core::nbt::Nbt;

/// `ResourceArgument.resource` of the entity types.
pub(super) const ENTITY_TYPE: ArgType =
    ArgType::Resource("entity_type", |sim, id| sim.p.data.entities.iter().any(|(e, _)| e == id));
const DAMAGE_TYPE: ArgType = ArgType::Resource("damage_type", |_, id| damage_type(id).is_some());
const EFFECT: ArgType = ArgType::Resource("mob_effect", |_, id| EFFECTS.iter().any(|e| e.id == id));

pub(super) fn register(t: &mut Tree) {
    let summon = t.command("summon", 2);
    let entity = t.argument(summon, "entity", ENTITY_TYPE);
    let run = |sim: &mut Sim, c: &Context| {
        let at = vec3_arg(sim, c, "pos");
        let (tag, finalize) = match c.arg("nbt") {
            Some(Value::Nbt(Nbt::Compound(m))) => (m.clone(), false),
            _ => (Map::new(), true),
        };
        create_entity(sim, c.text("entity"), at, tag, finalize).map(|_| 1)
    };
    t.runs(entity, run);
    let pos = t.argument(entity, "pos", ArgType::Vec3);
    t.runs(pos, run);
    let nbt = t.argument(pos, "nbt", ArgType::Compound);
    t.runs(nbt, run);

    let damage = t.command("damage", 2);
    let target = t.argument(damage, "target", ArgType::Entities { single: true });
    let amount = t.argument(target, "amount", ArgType::Float { min: 0.0, max: f32::MAX });
    let hurt = |sim: &mut Sim, c: &Context| {
        let target = sim.entity_arg(c, "target")?;
        let uid = |sim: &mut Sim, name: &str| -> Parsed<Option<u64>> {
            if c.arg(name).is_none() {
                return Ok(None);
            }
            let i = sim.entity_arg(c, name)?;
            Ok(Some(sim.entities[i].uid))
        };
        let direct = uid(sim, "entity")?;
        let causing = uid(sim, "cause")?.or(direct);
        let kind = damage_type(c.text("damageType")).unwrap_or("minecraft:generic");
        let at = c.arg("location").map(|_| vec3_arg(sim, c, "location"));
        let amount = c.double("amount") as f32;
        if sim.entities[target].alive && sim.hurt_with(target, &DamageSource { kind, direct, causing, at }, amount) {
            Ok(1)
        } else {
            Err(CommandError::failed("commands.damage.invulnerable"))
        }
    };
    t.runs(amount, hurt);
    let kind = t.argument(amount, "damageType", DAMAGE_TYPE);
    t.runs(kind, hurt);
    let at = t.literal(kind, "at");
    let location = t.argument(at, "location", ArgType::Vec3);
    t.runs(location, hurt);
    let by = t.literal(kind, "by");
    let entity = t.argument(by, "entity", ArgType::Entities { single: true });
    t.runs(entity, hurt);
    let from = t.literal(entity, "from");
    let cause = t.argument(from, "cause", ArgType::Entities { single: true });
    t.runs(cause, hurt);

    let effect = t.command("effect", 2);
    let clear = t.literal(effect, "clear");
    t.runs(clear, |sim, c| {
        let who = [source_entity(c)?];
        clear_effects(sim, &who)
    });
    let targets = t.argument(clear, "targets", ArgType::Entities { single: false });
    t.runs(targets, |sim, c| {
        let who = sim.entities_arg(c, "targets")?;
        clear_effects(sim, &who)
    });
    let which = t.argument(targets, "effect", EFFECT);
    t.runs(which, |sim, c| {
        let mut tracker = Tracker::default();
        for uid in sim.entities_arg(c, "targets")? {
            if let Some(i) = living(sim, uid) {
                tracker.track(sim.living_remove_effect(i, c.text("effect")));
            }
        }
        tracker.result("commands.effect.clear.specific.failed")
    });
    let give = t.literal(effect, "give");
    let targets = t.argument(give, "targets", ArgType::Entities { single: false });
    let which = t.argument(targets, "effect", EFFECT);
    t.runs(which, |sim, c| give_effect(sim, c, None));
    let seconds = t.argument(which, "seconds", ArgType::Int { min: 1, max: 1_000_000 });
    amplified(t, seconds, |sim, c| give_effect(sim, c, Some(c.int("seconds"))));
    let infinite = t.literal(which, "infinite");
    amplified(t, infinite, |sim, c| give_effect(sim, c, Some(-1)));
}

fn amplified(t: &mut Tree, node: NodeId, run: fn(&mut Sim, &Context) -> Parsed<i32>) {
    t.runs(node, run);
    let amplifier = t.argument(node, "amplifier", ArgType::Int { min: 0, max: 255 });
    t.runs(amplifier, run);
    let hide = t.argument(amplifier, "hideParticles", ArgType::Bool);
    t.runs(hide, run);
}

/// The index of a living entity, dying or not.
fn living(sim: &Sim, uid: u64) -> Option<usize> {
    sim.find_entity(uid).filter(|&i| sim.is_living(i))
}

/// `SummonCommand.createEntity`; nothing for one that is discarded as it is made, which the
/// command takes for a success.
pub(super) fn create_entity(sim: &mut Sim, id: &str, at: [f64; 3], mut tag: Map, finalize: bool) -> Parsed<Option<u64>> {
    let fail = |why: &str| Err(CommandError::failed(why));
    if matches!(id, "minecraft:player" | "minecraft:fishing_bobber") {
        return fail("entity.not_summonable");
    }
    if !in_spawnable_bounds(at) {
        return fail("commands.summon.invalidPosition");
    }
    if sim.difficulty_id() == 0 && crate::mob::ai::not_in_peaceful(id) {
        return fail("commands.summon.failed.peaceful");
    }
    // `tryAddFreshEntityWithPassengers`: no two entities have one UUID.
    if uuids(&tag).iter().any(|&uuid| sim.entity_with_uuid(uuid).is_some()) {
        return fail("commands.summon.failed.uuid");
    }
    tag.insert("id".into(), Nbt::String(id.into()));
    let Some(uid) = sim.load_entity_at(&tag, Some(at)) else {
        return if id == "minecraft:item" { Ok(None) } else { fail("commands.summon.failed") };
    };
    if finalize
        && let Some(i) = sim.index_of(uid).filter(|&i| sim.is_mob(i))
    {
        let kind = sim.mob_kind(i);
        sim.outside_group(|sim| kind.finalize_spawn(sim, i, SpawnReason::Command));
    }
    Ok(Some(uid))
}

/// The UUIDs an entity's data and its passengers' give.
fn uuids(tag: &Map) -> Vec<u128> {
    let mut found = Vec::new();
    if let Some(Nbt::IntArray(a)) = tag.get("UUID")
        && let [a, b, c, d] = a[..]
    {
        found.push([a, b, c, d].iter().fold(0, |n, &p| n << 32 | p as u32 as u128));
    }
    if let Some(Nbt::List(riders)) = tag.get("Passengers") {
        for r in riders {
            if let Nbt::Compound(m) = r {
                found.extend(uuids(m));
            }
        }
    }
    found
}

/// `giveEffect`, with `computeDurationInTicks`.
fn give_effect(sim: &mut Sim, c: &Context, seconds: Option<i32>) -> Parsed<i32> {
    let Some(effect) = EFFECTS.iter().find(|e| e.id == c.text("effect")) else { return Ok(0) };
    let duration = match seconds {
        Some(s) if effect.instantaneous || s == -1 => s,
        Some(s) => s * 20,
        None if effect.instantaneous => 1,
        None => 600,
    };
    let visible = !matches!(c.arg("hideParticles"), Some(Value::Bool(true)));
    let instance = EffectInstance {
        visible,
        show_icon: visible,
        ..EffectInstance::new(effect.id, duration, c.int("amplifier"))
    };
    let mut tracker = Tracker::default();
    for uid in sim.entities_arg(c, "targets")? {
        if let Some(i) = living(sim, uid) {
            tracker.track(sim.living_add_effect(i, instance.clone()));
        }
    }
    tracker.result("commands.effect.give.failed")
}

/// `clearEffects`.
fn clear_effects(sim: &mut Sim, who: &[u64]) -> Parsed<i32> {
    let mut tracker = Tracker::default();
    for &uid in who {
        if let Some(i) = living(sim, uid) {
            tracker.track(sim.living_remove_all_effects(i));
        }
    }
    tracker.result("commands.effect.clear.everything.failed")
}

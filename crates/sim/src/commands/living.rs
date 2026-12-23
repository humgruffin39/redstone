//! `/summon`, `/damage` and `/effect`.

use super::args::{ArgType, Value};
use super::entities::Tracker;
use super::movement::{in_spawnable_bounds, source_entity, vec3_arg};
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::living::tables::{EFFECTS, EffectInfo};
use crate::living::{DamageSource, EffectInstance, damage_type};
use crate::mob::SpawnReason;
use crate::load::Map;
use rdk_core::nbt::Nbt;

/// `ResourceArgument.resource` of the entity types.
pub(super) const ENTITY_TYPE: ArgType =
    ArgType::Resource("entity_type", |sim, id| sim.p.data.entities.iter().any(|(e, _)| e == id));
const DAMAGE_TYPE: ArgType = ArgType::Resource("damage_type", |_, id| damage_type(id).is_some());
const EFFECT: ArgType = ArgType::ResourceOrTag("mob_effect", |_, id| EFFECTS.iter().any(|e| e.id == id));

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
            c.arg(name).map(|_| sim.entity_arg(c, name)).transpose()
        };
        let direct = uid(sim, "entity")?;
        let causing = uid(sim, "cause")?.or(direct);
        let kind = damage_type(c.text("damageType")).unwrap_or("minecraft:generic");
        let at = c.arg("location").map(|_| vec3_arg(sim, c, "location"));
        let amount = c.double("amount") as f32;
        let source = DamageSource { kind, direct, causing, at };
        if sim.with_entity(target, |sim, i| sim.entities[i].alive && sim.hurt_with(i, &source, amount)) == Some(true) {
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
        let who = sim.entities_arg(c, "targets")?;
        let effects = effects_arg(sim, c)?;
        let mut tracker = Tracker::default();
        for uid in who {
            let gone = effects.iter().filter(|e| change_living(sim, uid, |sim, i| sim.living_remove_effect(i, e.id)));
            tracker.add(gone.count() as i32);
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

/// Whether `change` did anything to entity `uid`, if it is a living one, dying or not.
fn change_living(sim: &mut Sim, uid: u64, change: impl FnOnce(&mut Sim, usize) -> bool) -> bool {
    sim.with_entity(uid, |sim, i| sim.is_living(i) && change(sim, i)) == Some(true)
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

/// `iterableResult`: the effect that was named, or those of its tag, which must have some.
fn effects_arg(sim: &Sim, c: &Context) -> Parsed<Vec<&'static EffectInfo>> {
    let ids = sim.holder_list(Some(&c.text("effect").into()), "minecraft:mob_effect");
    let found: Vec<_> = ids.iter().filter_map(|id| EFFECTS.iter().find(|e| e.id == id)).collect();
    if found.is_empty() { Err(CommandError::failed("commands.effect.no_effects")) } else { Ok(found) }
}

/// `giveEffect`, with `computeDurationInTicks`: every effect to one entity, then to the next.
fn give_effect(sim: &mut Sim, c: &Context, seconds: Option<i32>) -> Parsed<i32> {
    let who = sim.entities_arg(c, "targets")?;
    let visible = !matches!(c.arg("hideParticles"), Some(Value::Bool(true)));
    let instances: Vec<EffectInstance> = effects_arg(sim, c)?
        .into_iter()
        .map(|effect| {
            let duration = match seconds {
                Some(s) if effect.instantaneous || s == -1 => s,
                Some(s) => s * 20,
                None if effect.instantaneous => 1,
                None => 600,
            };
            EffectInstance { visible, show_icon: visible, ..EffectInstance::new(effect.id, duration, c.int("amplifier")) }
        })
        .collect();
    let mut tracker = Tracker::default();
    for uid in who {
        let new = instances.iter().filter(|e| change_living(sim, uid, |sim, i| sim.living_add_effect(i, (*e).clone())));
        tracker.add(new.count() as i32);
    }
    tracker.result("commands.effect.give.failed")
}

/// `clearEffects`.
fn clear_effects(sim: &mut Sim, who: &[u64]) -> Parsed<i32> {
    let mut tracker = Tracker::default();
    for &uid in who {
        tracker.track(change_living(sim, uid, |sim, i| sim.living_remove_all_effects(i)));
    }
    tracker.result("commands.effect.clear.everything.failed")
}

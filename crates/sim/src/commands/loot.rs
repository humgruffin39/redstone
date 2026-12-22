//! `/loot`: `LootCommand`.

use super::args::ArgType;
use super::blocks::loaded_pos;
use super::items::element;
use super::movement::{source_entity, vec3_arg};
use super::reader::{CommandError, Parsed};
use super::tree::{Context, NodeId, Tree};
use crate::Sim;
use crate::items::Cont;
use crate::living::DamageSource;
use crate::loot::LootParams;
use crate::loot_items::slot_range;
use crate::mob::inventory::same_item_same_components;
use crate::slot_access::empty;
use crate::world::Stack;
use rdk_core::Pos;
use serde_json::Value;

/// `LootCommand.DropConsumer`: where the drops go; the count of slots may be given.
#[derive(Clone, Copy)]
enum Output {
    EntitySlots { counted: bool },
    BlockSlots { counted: bool },
    Insert,
    Give,
    Spawn,
}

/// The tool a table is asked with.
#[derive(Clone, Copy)]
enum Tool {
    None,
    Item,
    /// The source's, by the number of the slot.
    Hand(i32),
}

pub(super) fn register(t: &mut Tree) {
    let root = t.command("loot", 2);
    let replace = t.literal(root, "replace");
    let entity = t.literal(replace, "entity");
    let entity = t.argument(entity, "entities", ArgType::Entities { single: false });
    let block = t.literal(replace, "block");
    let block = t.argument(block, "targetPos", ArgType::BlockPos);
    for (target, plain, counted) in [
        (entity, Output::EntitySlots { counted: false }, Output::EntitySlots { counted: true }),
        (block, Output::BlockSlots { counted: false }, Output::BlockSlots { counted: true }),
    ] {
        let slot = t.argument(target, "slot", ArgType::Slot);
        sources(t, slot, plain);
        let count = t.argument(slot, "count", ArgType::Int { min: 0, max: i32::MAX });
        sources(t, count, counted);
    }
    let insert = t.literal(root, "insert");
    let insert = t.argument(insert, "targetPos", ArgType::BlockPos);
    sources(t, insert, Output::Insert);
    let give = t.literal(root, "give");
    let give = t.argument(give, "players", ArgType::Players);
    sources(t, give, Output::Give);
    let spawn = t.literal(root, "spawn");
    let spawn = t.argument(spawn, "targetPos", ArgType::Vec3);
    sources(t, spawn, Output::Spawn);
}

/// What follows a target: `fish`, `loot`, `kill` and `mine`.
fn sources(t: &mut Tree, target: NodeId, output: Output) {
    let fish = t.literal(target, "fish");
    let table = t.argument(fish, "loot_table", ArgType::LootTable);
    let pos = t.argument(table, "pos", ArgType::BlockPos);
    with_tools(t, pos, move |sim, c, tool| {
        let pos = loaded_pos(sim, c, "pos")?;
        let tool = tool_of(sim, c, tool)?;
        let params = LootParams { tool, ..source_params(sim, c, LootParams::origin(pos)) };
        let drops = table_drops(sim, c, &params);
        drop(sim, c, output, drops)
    });

    let loot = t.literal(target, "loot");
    let table = t.argument(loot, "loot_table", ArgType::LootTable);
    t.runs(table, move |sim, c| {
        let params = LootParams { at: Some(c.source.pos), ..source_params(sim, c, LootParams::origin(here(c))) };
        let drops = table_drops(sim, c, &params);
        drop(sim, c, output, drops)
    });

    let kill = t.literal(target, "kill");
    let who = t.argument(kill, "target", ArgType::Entities { single: true });
    t.runs(who, move |sim, c| {
        let uid = sim.entities_arg(c, "target")?[0];
        let drops = kill_drops(sim, c, uid)?;
        drop(sim, c, output, drops)
    });

    let mine = t.literal(target, "mine");
    let pos = t.argument(mine, "pos", ArgType::BlockPos);
    with_tools(t, pos, move |sim, c, tool| {
        let pos = loaded_pos(sim, c, "pos")?;
        let tool = tool_of(sim, c, tool)?;
        let state = sim.get(pos);
        if sim.p.info(state).loot.is_empty() {
            let block = sim.p.info(state).id.clone();
            return Err(CommandError::failed(format!("commands.drop.no_loot_table.block: {block}")));
        }
        let be = sim.bes.get(pos).cloned();
        let params = LootParams { tool, be, ..source_params(sim, c, LootParams::block(pos, state)) };
        let drops = sim.block_drops(state, params);
        drop(sim, c, output, drops)
    });
}

/// `<pos>` alone, with an item, or with what the source holds.
fn with_tools(
    t: &mut Tree,
    pos: NodeId,
    run: impl Fn(&mut Sim, &Context, Tool) -> Parsed<i32> + Clone + Send + Sync + 'static,
) {
    let item = t.argument(pos, "tool", ArgType::Item);
    let main = t.literal(pos, "mainhand");
    let off = t.literal(pos, "offhand");
    for (node, tool) in [(pos, Tool::None), (item, Tool::Item), (main, Tool::Hand(98)), (off, Tool::Hand(99))] {
        let run = run.clone();
        t.runs(node, move |sim, c| run(sim, c, tool));
    }
}

fn here(c: &Context) -> Pos {
    let [x, y, z] = c.source.pos.map(|v| v.floor() as i32);
    Pos::new(x, y, z)
}

/// `params` with the source's entity as `THIS_ENTITY`.
pub(super) fn source_params(sim: &Sim, c: &Context, params: LootParams) -> LootParams {
    let this = c.source.entity.and_then(|uid| sim.find_entity(uid));
    LootParams { this, entity: this.is_some(), ..params }
}

/// `getSourceHandItem` or the item written.
fn tool_of(sim: &mut Sim, c: &Context, tool: Tool) -> Parsed<Option<Stack>> {
    match tool {
        Tool::None => Ok(None),
        Tool::Item => sim.item_arg(c, "tool", 1).map(Some),
        Tool::Hand(slot) => {
            let i = sim.find_entity(source_entity(c)?).filter(|&i| sim.is_living(i));
            let i = i.ok_or_else(|| CommandError::failed("commands.drop.no_held_items"))?;
            Ok(sim.entity_slot(i, slot).ok().flatten().filter(|s| s.count > 0))
        }
    }
}

/// `LootTable.getRandomItems` of the argument `loot_table`.
fn table_drops(sim: &mut Sim, c: &Context, params: &LootParams) -> Vec<Stack> {
    match element(c, "loot_table") {
        Some(Value::String(id)) => sim.loot_table(&id, params),
        Some(table) => sim.loot_table_written(&table, params),
        None => Vec::new(),
    }
}

/// `dropKillLoot`: what the entity's table gives, without what `dropCustomDeathLoot` adds.
fn kill_drops(sim: &mut Sim, c: &Context, uid: u64) -> Parsed<Vec<Stack>> {
    let id = sim.find_entity(uid).map(|i| (i, sim.entity_type_id(i)));
    let Some((i, id)) = id else { return Ok(Vec::new()) };
    let own = if sim.is_mob(i) { sim.mob(i).death_loot.as_ref().map(|(table, _)| table.clone()) } else { None };
    let has = crate::living::type_info(&id).is_some_and(|t| !t.no_loot_table);
    let usual = has.then(|| format!("minecraft:entities/{}", id.trim_start_matches("minecraft:")));
    let Some(table) = own.or(usual) else {
        return Err(CommandError::failed(format!("commands.drop.no_loot_table.entity: {id}")));
    };
    let killer = c.source.entity.and_then(|uid| sim.find_entity(uid));
    let params = LootParams {
        entity: true,
        this: Some(i),
        at: Some(c.source.pos),
        source: Some(DamageSource::of("minecraft:magic")),
        attacker: killer,
        direct: killer,
        killer_player: killer.filter(|&k| sim.is_player(k)),
        ..LootParams::origin(here(c))
    };
    Ok(sim.loot_table(&table, &params))
}

/// `DropConsumer.accept` and `sendFeedback`: how many stacks went somewhere, which may be none.
fn drop(sim: &mut Sim, c: &Context, output: Output, drops: Vec<Stack>) -> Parsed<i32> {
    let mut used = 0;
    match output {
        Output::Spawn => {
            let at = vec3_arg(sim, c, "targetPos");
            for st in drops {
                // `ItemEntity.setDefaultPickUpDelay`. The entity of an empty stack goes at its first tick.
                if st.count > 0 {
                    sim.spawn_item(at, st, 10);
                }
                used += 1;
            }
        }
        Output::Give => {
            let players = sim.players_arg(c, "players")?;
            for st in drops {
                for &uid in &players {
                    let Some(i) = sim.find_entity(uid) else { continue };
                    used += sim.inventory_add(i, &mut st.clone()) as i32;
                }
            }
        }
        Output::Insert => {
            let cont = container(sim, c)?;
            for st in drops {
                used += insert(sim, cont, st) as i32;
            }
        }
        Output::BlockSlots { counted } => {
            let cont = container(sim, c)?;
            let (first, size) = (slot(c), sim.size(cont) as i32);
            let count = if counted { c.int("count") } else { drops.len() as i32 };
            if first >= size {
                return Err(CommandError::failed(format!("commands.item.target.no_such_slot: {first}")));
            }
            for k in 0..count {
                // The game fails with an exception of its own past the last slot.
                if first + k >= size {
                    return Err(CommandError::failed(super::execution::CRASH));
                }
                let at = (first + k) as usize;
                let st = drops.get(k as usize).cloned().unwrap_or_else(empty);
                if fits(sim, cont, &st, at) {
                    sim.set_item(cont, at, Some(st).filter(|s| s.count > 0));
                    used += 1;
                }
            }
        }
        Output::EntitySlots { counted } => {
            let first = slot(c);
            let count = if counted { c.int("count") } else { drops.len() as i32 };
            for uid in sim.entities_arg(c, "entities")? {
                for k in 0..count {
                    let Some(i) = sim.find_entity(uid) else { break };
                    let st = drops.get(k as usize).cloned().unwrap_or_else(empty);
                    match sim.entity_slot(i, first + k) {
                        Ok(Some(_)) => used += sim.set_entity_slot(i, first + k, Some(st)) as i32,
                        Ok(None) => {}
                        Err(()) => {
                            let (who, k) = (sim.entity_type_id(i), first + k);
                            let why = format!("the simulator does not keep slot {k} of {who}");
                            return Err(CommandError::unsupported(why));
                        }
                    }
                }
            }
        }
    }
    Ok(used)
}

/// `SlotArgument.getSlot`.
fn slot(c: &Context) -> i32 {
    slot_range(c.text("slot")).map_or(0, |slots| slots[0])
}

/// `BlockItemAccessor.getContainer`, with its loot table rolled.
fn container(sim: &mut Sim, c: &Context) -> Parsed<Cont> {
    let pos = loaded_pos(sim, c, "targetPos")?;
    let Some(cont) = sim.block_container(pos) else {
        let (x, y, z) = (pos.x, pos.y, pos.z);
        return Err(CommandError::failed(format!("commands.item.target.not_a_container: {x} {y} {z}")));
    };
    sim.unpack_container_loot(pos, None);
    Ok(cont)
}

/// `Container.canPlaceItem`; a shulker box refuses another only through its faces.
fn fits(sim: &Sim, cont: Cont, st: &Stack, slot: usize) -> bool {
    match cont {
        Cont::One(p, _) if sim.p.info(sim.get(p)).is_a("ShulkerBoxBlock") => true,
        _ => sim.can_place(cont, st, slot),
    }
}

/// `distributeToContainer`: joins stacks until a free slot takes the rest; whether anything
/// changed. Room of none in a like stack counts as a change too.
fn insert(sim: &mut Sim, cont: Cont, mut st: Stack) -> bool {
    let mut changed = false;
    for slot in 0..sim.size(cont) {
        if st.count == 0 {
            break;
        }
        if !fits(sim, cont, &st, slot) {
            continue;
        }
        let there = sim.item(cont, slot).map(|s| s.into_owned()).filter(|s| s.count > 0);
        let Some(mut there) = there else {
            sim.set_item(cont, slot, Some(st));
            return true;
        };
        if there.count <= there.max && same_item_same_components(&there, &st) {
            let count = st.count.min(st.max.saturating_sub(there.count));
            st.count -= count;
            there.count += count;
            sim.set_item(cont, slot, Some(there));
            changed = true;
        }
    }
    changed
}

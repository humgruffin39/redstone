//! `/give`, `/clear` and `/item`, and the conditions on items and slots.

use super::args::{ArgType, Value};
use super::blocks::loaded_pos;
use super::entities::Tracker;
use super::execute::counted;
use super::items::{ItemPredicate, element};
use super::reader::{CommandError, Parsed};
use super::slots::{self, Act, Holder, Items, Slots, Spread, Step};
use super::tree::{Context, NodeId, Tree};
use crate::slot_access::empty;
use crate::world::Stack;
use crate::{EntityKind, Sim};

/// `GiveCommand.MAX_ALLOWED_ITEMSTACKS`.
const MOST_STACKS: i32 = 100;

/// The two kinds of `ItemCommands.ALL_PROVIDERS`: each word and its argument.
const HOLDERS: [(&str, ArgType); 2] = [("entity", ArgType::Entities { single: false }), ("block", ArgType::BlockPos)];

pub(super) fn register(t: &mut Tree) {
    let give = t.command("give", 2);
    let targets = t.argument(give, "targets", ArgType::Players);
    let item = t.argument(targets, "item", ArgType::Item);
    t.runs(item, |sim, c| give_item(sim, c, 1));
    let count = t.argument(item, "count", ArgType::Int { min: 1, max: i32::MAX });
    t.runs(count, |sim, c| give_item(sim, c, c.int("count")));

    let clear = t.command("clear", 2);
    t.runs(clear, |sim, c| {
        let me = sim.source_player(c)?;
        clear_inventory(sim, c, vec![me], -1)
    });
    let targets = t.argument(clear, "targets", ArgType::Players);
    let item = t.argument(targets, "item", ArgType::ItemPredicate);
    let most = t.argument(item, "maxCount", ArgType::Int { min: 0, max: i32::MAX });
    for (node, limited) in [(targets, false), (item, false), (most, true)] {
        t.runs(node, move |sim, c| {
            let players = sim.players_arg(c, "targets")?;
            clear_inventory(sim, c, players, if limited { c.int("maxCount") } else { -1 })
        });
    }

    let item = t.command("item", 2);
    for (verb, spread) in [("replace", Spread::Replace), ("fill", Spread::Fill), ("override", Spread::Override)] {
        let verb = t.literal(item, verb);
        for (word, kind) in HOLDERS {
            let target = t.literal(verb, word);
            let target = t.argument(target, "target", kind);
            let slots = t.argument(target, "slots", ArgType::Slots);

            let with = t.literal(slots, "with");
            let with = t.argument(with, "item", ArgType::Item);
            t.runs(with, move |sim, c| {
                let st = sim.item_arg(c, "item", 1)?;
                set_items(sim, c, spread, vec![st], true)
            });
            let count = t.argument(with, "count", ArgType::Int { min: 1, max: 99 });
            t.runs(count, move |sim, c| {
                let st = sim.item_arg(c, "item", c.int("count"))?;
                set_items(sim, c, spread, vec![st], true)
            });

            let from = t.literal(slots, "from");
            for (word, kind) in HOLDERS {
                let source = t.literal(from, word);
                let source = t.argument(source, "source", kind);
                let source = t.argument(source, "sourceSlots", ArgType::Slots);
                let modifier = t.argument(source, "modifier", ArgType::Modifier);
                for node in [source, modifier] {
                    t.runs(node, move |sim, c| {
                        let items = source_items(sim, c, spread != Spread::Override)?;
                        set_items(sim, c, spread, items, false)
                    });
                }
            }
        }
    }
    let modify = t.literal(item, "modify");
    for (word, kind) in HOLDERS {
        let target = t.literal(modify, word);
        let target = t.argument(target, "target", kind);
        let slots = t.argument(target, "slots", ArgType::Slots);
        let modifier = t.argument(slots, "modifier", ArgType::Modifier);
        t.runs(modifier, modify_items);
    }
}

/// `ExecuteCommand.addConditionals`: the literals `items` and `slots`.
pub(super) fn conditions(t: &mut Tree, execute: NodeId, parent: NodeId, expected: bool) {
    let items = t.literal(parent, "items");
    let slots = t.literal(parent, "slots");
    for (word, kind) in HOLDERS {
        let source = t.literal(items, word);
        let source = t.argument(source, "source", kind);
        let source = t.argument(source, "slots", ArgType::Slots);
        let predicate = t.argument(source, "item_predicate", ArgType::ItemPredicate);
        counted(t, execute, predicate, expected, |sim, c| {
            let found = find_slots(sim, c, "source", "slots")?;
            let wanted = sim.item_predicate_arg(c, "item_predicate")?;
            let mut count = 0;
            for st in slots::copies(sim, &Slots::Concat(found)) {
                if sim.item_passes(&wanted, &st, c.source.noted_at) {
                    count += st.count as i32;
                }
            }
            Ok(count)
        });

        let source = t.literal(slots, word);
        let source = t.argument(source, "source", kind);
        let source = t.argument(source, "slots", ArgType::Slots);
        counted(t, execute, source, expected, |sim, c| {
            let found = find_slots(sim, c, "source", "slots")?;
            Ok(slots::copies(sim, &Slots::Concat(found)).len() as i32)
        });
    }
}

impl Sim {
    /// `EntityArgument.getPlayers`.
    pub(super) fn players_arg(&mut self, c: &Context, name: &str) -> Parsed<Vec<u64>> {
        let found = self.optional_entities(c, name)?;
        if found.is_empty() { Err(CommandError::failed("argument.entity.notfound.player")) } else { Ok(found) }
    }

    /// `EntityArgument.getPlayer`.
    pub(super) fn player_arg(&mut self, c: &Context, name: &str) -> Parsed<u64> {
        Ok(self.players_arg(c, name)?[0])
    }

    /// `getPlayerOrException`.
    pub(super) fn source_player(&mut self, c: &Context) -> Parsed<u64> {
        let me = c.source.entity.filter(|&u| self.with_entity(u, |sim, i| sim.is_player(i)) == Some(true));
        me.ok_or_else(|| CommandError::failed("permissions.requires.player"))
    }
}

/// `GiveCommand.giveItem`.
fn give_item(sim: &mut Sim, c: &Context, count: i32) -> Parsed<i32> {
    let players = sim.players_arg(c, "targets")?;
    let one = sim.item_arg(c, "item", 1)?;
    let most = one.max as i32 * MOST_STACKS;
    if count > most {
        return Err(CommandError::failed(format!("commands.give.failed.toomanyitems: {most} {}", one.item)));
    }
    for &uid in &players {
        let mut left = count;
        while left > 0 {
            let size = left.min(one.max as i32);
            left -= size;
            let mut st = Stack { count: size as u32, ..one.clone() };
            sim.with_entity(uid, |sim, i| {
                if sim.inventory_add(i, &mut st) && st.count == 0 {
                    // An item that nobody can pick up and that lasts a tick shows what came.
                    if let Some(j) = sim.create_item_to_drop(i, one.clone(), false)
                        && let EntityKind::Item { age, pickup_delay, .. } = &mut sim.entities[j].kind
                    {
                        *pickup_delay = 32767;
                        *age = 5999;
                    }
                    // The pitch of `ITEM_PICKUP`.
                    let r = &mut sim.entities[i].random;
                    r.next_float();
                    r.next_float();
                } else if let Some(j) = sim.create_item_to_drop(i, st, false) {
                    sim.entities[j].target = Some(uid);
                    if let EntityKind::Item { pickup_delay, .. } = &mut sim.entities[j].kind {
                        *pickup_delay = 0;
                    }
                }
            });
        }
    }
    Ok(players.len() as i32)
}

/// `Inventory.clearOrCountMatchingItems` of one player: how many of the items `wanted` there were in
/// the inventory with what is worn, the crafting grid, and what the pointer carries.
fn clear_player(sim: &mut Sim, c: &Context, i: usize, wanted: Option<&ItemPredicate>, most: i32) -> i32 {
    let mut count = 0;
    for slot in 0..48 {
        let st = match slot {
            0..43 => sim.inv_get(i, slot),
            43..47 => sim.inventory_craft_slot(i, slot - 43),
            _ => sim.carried(i),
        };
        let Some(mut st) = st.filter(|s| s.count > 0) else { continue };
        if !wanted.is_none_or(|p| sim.item_passes(p, &st, c.source.noted_at)) {
            continue;
        }
        if most == 0 {
            count += st.count as i32;
            continue;
        }
        let gone = if most < 0 { st.count } else { st.count.min((most - count) as u32) };
        if gone == 0 {
            continue;
        }
        count += gone as i32;
        st.count -= gone;
        let rest = (st.count > 0).then_some(st);
        match slot {
            0..43 => sim.inv_set(i, slot, rest),
            43..47 => sim.set_inventory_craft_slot(i, slot - 43, rest),
            _ => sim.set_carried(i, rest),
        }
    }
    if most != 0 {
        sim.inventory_menu_changed(i);
    }
    count
}

/// `ClearInventoryCommands.clearInventory`: at most `most` of each player, all if it is negative,
/// and none but counted if it is 0.
fn clear_inventory(sim: &mut Sim, c: &Context, players: Vec<u64>, most: i32) -> Parsed<i32> {
    let wanted = if c.arg("item").is_some() { Some(sim.item_predicate_arg(c, "item")?) } else { None };
    let mut total = 0;
    for &uid in &players {
        let count = sim.with_entity(uid, |sim, i| clear_player(sim, c, i, wanted.as_ref(), most));
        total += count.unwrap_or(0);
    }
    if total == 0 {
        let key = if players.len() == 1 { "clear.failed.single" } else { "clear.failed.multiple" };
        return Err(CommandError::failed(key));
    }
    Ok(total)
}

/// `ItemAccessor.getSlots`, `name` being `target` or `source`: the slots that the argument `range`
/// gives of each holder.
fn find_slots(sim: &mut Sim, c: &Context, name: &str, range: &str) -> Parsed<Vec<Slots>> {
    let holders = if let Some(Value::Coordinates(_)) = c.arg(name) {
        let pos = loaded_pos(sim, c, name)?;
        let Some(cont) = sim.block_container(pos) else {
            let (x, y, z) = (pos.x, pos.y, pos.z);
            return Err(CommandError::failed(format!("commands.item.{name}.not_a_container: {x} {y} {z}")));
        };
        vec![Holder::Block(cont)]
    } else {
        sim.entities_arg(c, name)?.into_iter().map(Holder::Entity).collect()
    };
    let written = match c.arg(range) {
        Some(Value::Nbt(_)) => element(c, range),
        _ => None,
    };
    let numbers = crate::loot_items::slot_range(c.text(range)).unwrap_or_default();
    let of = |holder| match &written {
        Some(v) => slots::provide(sim, &c.source, holder, v),
        None => slots::in_range(sim, holder, &numbers).map(Slots::Of),
    };
    holders.into_iter().map(of).collect()
}

fn no_such_slot(c: &Context, name: &str, range: &str) -> CommandError {
    CommandError::failed(match c.arg(range) {
        Some(Value::Text(slots)) => format!("commands.item.{name}.no_such_slot: {slots}"),
        _ => format!("commands.item.{name}.no_such_slot.unnamed"),
    })
}

/// `ItemCommands.getItems`: copies of what is in the source's slots, which must be `some` slots,
/// through the modifier.
fn source_items(sim: &mut Sim, c: &Context, some: bool) -> Parsed<Vec<Stack>> {
    let slots = Slots::Concat(find_slots(sim, c, "source", "sourceSlots")?);
    let items = slots::copies(sim, &slots);
    if some && items.is_empty() {
        return Err(no_such_slot(c, "source", "sourceSlots"));
    }
    Ok(match element(c, "modifier") {
        Some(m) => sim.apply_modifier(c, &m, items),
        None => items,
    })
}

/// `ItemCommands.setItems`: the items start again for each target.
fn set_items(sim: &mut Sim, c: &Context, spread: Spread, items: Vec<Stack>, known: bool) -> Parsed<i32> {
    let targets = find_slots(sim, c, "target", "slots")?;
    let mut tracker = Tracker::default();
    let mut selected = 0;
    for slots in targets {
        let mut items = Items::new(items.clone(), spread);
        let mut select = |_: &mut Sim, _: &Stack| {
            selected += 1;
            true
        };
        tracker.add(slots::run(sim, &slots, &mut select, &mut Act::Replace(&mut items)));
    }
    if selected == 0 {
        return Err(no_such_slot(c, "target", "slots"));
    }
    tracker.result(if known { "commands.item.target.failed.known_item" } else { "commands.item.target.failed" })
}

/// `ItemCommands.modifyItems`: every slot, whether it holds something or not.
fn modify_items(sim: &mut Sim, c: &Context) -> Parsed<i32> {
    let Some(modifier) = element(c, "modifier") else { return Ok(0) };
    let mut tracker = Tracker::default();
    let mut selected = 0;
    for slots in find_slots(sim, c, "target", "slots")? {
        let mut select = |_: &mut Sim, _: &Stack| {
            selected += 1;
            true
        };
        let mut change = |sim: &mut Sim, st: Stack| {
            Step::Set(sim.apply_modifier(c, &modifier, vec![st]).pop().unwrap_or_else(empty))
        };
        tracker.add(slots::run(sim, &slots, &mut select, &mut Act::Modify(&mut change)));
    }
    if selected == 0 {
        return Err(no_such_slot(c, "target", "slots"));
    }
    tracker.result("commands.item.target.failed")
}

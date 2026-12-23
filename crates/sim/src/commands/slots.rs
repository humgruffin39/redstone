//! `SlotSource`s in commands: which slots of a block or an entity one gives, and what
//! `SlotCollection` reads, replaces and modifies in them.

use super::reader::{CommandError, Parsed};
use super::source::Source;
use crate::items::Cont;
use crate::living::Slot;
use crate::loot::{remove_component, set_component, short};
use crate::loot_items::{equipment_slot, slot_range};
use crate::slot_access::empty;
use crate::world::Stack;
use crate::{EntityKind, Sim};
use rdk_core::nbt::Nbt;
use serde_json::Value;

/// `SlotProvider`: what has the slots.
#[derive(Clone, Copy)]
pub(super) enum Holder {
    Block(Cont),
    /// By its id.
    Entity(u64),
}

/// `SlotCollection`: what a slot source gives.
pub(super) enum Slots {
    Of(Vec<(Holder, i32)>),
    Concat(Vec<Slots>),
    Filtered(Box<Slots>, Value),
    Limited(Box<Slots>, usize),
    /// `FlatMapped` by `ContainerComponentManipulator.getSlots` of a component.
    Contents(Box<Slots>, String),
}

/// `ItemCommands.ItemDistributor`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Spread {
    /// Each item once.
    Replace,
    /// The items over and over.
    Fill,
    /// Each item once, then nothing in the rest.
    Override,
}

/// `ItemProvider`: the items that go into the slots.
pub(super) struct Items {
    items: Vec<Stack>,
    spread: Spread,
    at: usize,
}

impl Items {
    pub(super) fn new(items: Vec<Stack>, spread: Spread) -> Items {
        Items { items, spread, at: 0 }
    }

    pub(super) fn has_next(&self) -> bool {
        match self.spread {
            Spread::Replace => self.at < self.items.len(),
            Spread::Fill => !self.items.is_empty(),
            Spread::Override => true,
        }
    }

    fn peek(&self) -> Stack {
        let at = if self.spread == Spread::Fill { self.at % self.items.len() } else { self.at };
        self.items.get(at).cloned().unwrap_or_else(empty)
    }

    fn next(&mut self) -> Stack {
        let st = self.peek();
        self.at += 1;
        st
    }

    /// `findNextNonEmpty`: goes on to the next item that is one, if there is any.
    fn find_next_non_empty(&mut self) -> bool {
        let n = self.items.len();
        let ahead = if self.spread == Spread::Fill { n } else { n.saturating_sub(self.at) };
        let found = (self.at..self.at + ahead).find(|&k| !is_empty(&self.items[k % n]));
        self.at = found.unwrap_or(self.at);
        found.is_some()
    }
}

fn is_empty(st: &Stack) -> bool {
    st.count == 0 || st.item == "minecraft:air"
}

/// `SlotSelector.trySelectSlot`, told what is in the slot.
type Select<'a> = &'a mut dyn FnMut(&mut Sim, &Stack) -> bool;

/// What is done with a slot that was selected.
pub(super) enum Step {
    /// `SlotAccess.set`.
    Set(Stack),
    /// The stack in the slot itself changes, which the slot is not told.
    Change(Stack),
}

/// What is done with every slot that is selected.
pub(super) enum Act<'a> {
    /// `replaceSlotItems`.
    Replace(&'a mut Items),
    /// `modifySlots`.
    Modify(&'a mut dyn FnMut(&mut Sim, Stack) -> Step),
}

impl Act<'_> {
    fn goes_on(&self) -> bool {
        !matches!(self, Act::Replace(items) if !items.has_next())
    }

    fn step(&mut self, sim: &mut Sim, st: Stack) -> Step {
        match self {
            Act::Replace(items) => Step::Set(items.next()),
            Act::Modify(f) => f(sim, st),
        }
    }
}

/// `SlotSource.provide` in the context of `COMMAND_SLOT_SOURCE`, `holder` being its `CONTAINER`.
pub(super) fn provide(sim: &mut Sim, source: &Source, holder: Holder, v: &Value) -> Parsed<Slots> {
    let list = |sim: &mut Sim, terms: &[Value]| -> Parsed<Slots> {
        Ok(Slots::Concat(terms.iter().map(|t| provide(sim, source, holder, t)).collect::<Parsed<_>>()?))
    };
    if let Value::Array(terms) = v {
        return list(sim, terms);
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    let inner = |sim: &mut Sim| match v.get("slot_source") {
        Some(s) => provide(sim, source, holder, s).map(Box::new),
        None => Err(CommandError::unsupported("a slot source without a `slot_source`")),
    };
    Ok(match short(text("type")) {
        "empty" => Slots::Of(Vec::new()),
        "group" => match v.get("terms") {
            Some(Value::Array(terms)) => list(sim, terms)?,
            _ => return Err(CommandError::unsupported("a slot source by name")),
        },
        "filtered" => Slots::Filtered(inner(sim)?, v.get("item_filter").cloned().unwrap_or_default()),
        "limit_slots" => {
            let limit = v.get("limit").and_then(Value::as_u64).unwrap_or(0) as usize;
            Slots::Limited(inner(sim)?, limit)
        }
        "contents" => Slots::Contents(inner(sim)?, text("component").to_string()),
        "slot_range" => {
            let range = slot_range(text("slots")).unwrap_or_default();
            let of = match text("source") {
                "" | "container" => Some(holder),
                _ => source.entity.map(Holder::Entity),
            };
            Slots::Of(match of {
                Some(of) => in_range(sim, of, &range)?,
                None => Vec::new(),
            })
        }
        other => return Err(CommandError::unsupported(format!("the slot source {other}"))),
    })
}

/// `SlotProvider.getSlotsFromRange`: those of the slots that the holder has.
pub(super) fn in_range(sim: &mut Sim, holder: Holder, range: &[i32]) -> Parsed<Vec<(Holder, i32)>> {
    let uid = match holder {
        Holder::Block(cont) => {
            let size = sim.size(cont) as i32;
            let slots: Vec<_> = range.iter().filter(|&&k| k < size).map(|&k| (holder, k)).collect();
            if let (false, Cont::One(pos, _) | Cont::Kept(pos, _)) = (slots.is_empty(), cont) {
                // `getItem` rolls the loot table first.
                sim.unpack_container_loot(pos, None);
            }
            return Ok(slots);
        }
        Holder::Entity(uid) => uid,
    };
    let slots = sim.with_entity(uid, |sim, i| {
        let mut slots = Vec::new();
        for &slot in range {
            match sim.entity_slot(i, slot) {
                Ok(Some(_)) => slots.push((holder, slot)),
                Ok(None) => {}
                Err(()) => {
                    let who = sim.entity_type_id(i);
                    let why = format!("the simulator does not keep slot {slot} of {who}");
                    return Err(CommandError::unsupported(why));
                }
            }
        }
        if !slots.is_empty() && sim.cart_inv(i).is_some() {
            sim.unpack_vehicle_loot(i, None);
        }
        Ok(slots)
    });
    slots.unwrap_or(Ok(Vec::new()))
}

fn read(sim: &mut Sim, holder: Holder, slot: i32) -> Stack {
    let st = match holder {
        Holder::Block(cont) => sim.item(cont, slot as usize).map(|s| s.into_owned()),
        Holder::Entity(uid) => sim.with_entity(uid, |sim, i| sim.entity_slot(i, slot).ok().flatten()).flatten(),
    };
    st.unwrap_or_else(empty)
}

/// `SlotAccess.set`: whether the slot took it.
fn write(sim: &mut Sim, holder: Holder, slot: i32, st: Stack) -> bool {
    match holder {
        Holder::Block(cont) => {
            sim.set_item(cont, slot as usize, Some(st).filter(|s| !is_empty(s)));
            true
        }
        Holder::Entity(uid) => sim.with_entity(uid, |sim, i| sim.set_entity_slot(i, slot, Some(st))) == Some(true),
    }
}

/// The stack in the slot becomes `st` without `SlotAccess.set`: no block or entity notices.
/// Nothing in an empty slot can change.
fn change(sim: &mut Sim, holder: Holder, slot: i32, st: Stack) {
    if is_empty(&st) {
        return;
    }
    let uid = match holder {
        Holder::Block(cont) => return sim.put_stack(cont, slot as usize, Some(st)),
        Holder::Entity(uid) => uid,
    };
    sim.with_entity(uid, |sim, i| match equipment_slot(slot) {
        Some(at) if sim.is_living(i) && !(sim.is_player(i) && at == Slot::MainHand) => {
            sim.living_mut(i).equipment[at as usize] = Some(st);
        }
        _ if matches!(sim.entities[i].kind, EntityKind::Attached(_)) => sim.set_frame_item(i, Some(st), false),
        _ => _ = sim.set_entity_slot(i, slot, Some(st)),
    });
}

/// `SlotCollection.itemCopies`.
pub(super) fn copies(sim: &mut Sim, slots: &Slots) -> Vec<Stack> {
    match slots {
        Slots::Of(all) => all.iter().map(|&(h, k)| read(sim, h, k)).collect(),
        Slots::Concat(terms) => terms.iter().flat_map(|t| copies(sim, t)).collect(),
        Slots::Filtered(of, want) => {
            let mut all = copies(sim, of);
            all.retain(|st| sim.item_predicate(want, st));
            all
        }
        Slots::Limited(of, limit) => copies(sim, of).into_iter().take(*limit).collect(),
        Slots::Contents(of, key) => {
            let all = copies(sim, of);
            all.iter().flat_map(|st| sim.contents_of(st, key)).map(|st| st.unwrap_or_else(empty)).collect()
        }
    }
}

/// `SlotCollection.replaceSlotItems` and `modifySlots`: how many slots took what was set. A filter
/// or a limit asks before those around it do.
pub(super) fn run(sim: &mut Sim, slots: &Slots, select: Select, act: &mut Act) -> i32 {
    match slots {
        Slots::Of(all) => {
            let mut set = 0;
            for &(holder, slot) in all {
                if !act.goes_on() {
                    break;
                }
                let st = read(sim, holder, slot);
                if !select(sim, &st) {
                    continue;
                }
                match act.step(sim, st) {
                    Step::Set(st) => set += write(sim, holder, slot, st) as i32,
                    Step::Change(st) => change(sim, holder, slot, st),
                }
            }
            set
        }
        Slots::Concat(terms) => terms.iter().map(|t| run(sim, t, select, act)).sum(),
        Slots::Filtered(of, want) => {
            run(sim, of, &mut |sim, st| sim.item_predicate(want, st) && select(sim, st), act)
        }
        Slots::Limited(of, limit) => {
            let mut met = 0;
            let mut first = |sim: &mut Sim, st: &Stack| {
                met += 1;
                met <= *limit && select(sim, st)
            };
            run(sim, of, &mut first, act)
        }
        Slots::Contents(of, key) => {
            let mut set = 0;
            let mut within = |sim: &mut Sim, mut st: Stack| {
                set += run_contents(sim, &mut st, key, select, act);
                Step::Change(st)
            };
            run(sim, of, &mut |_, _| true, &mut Act::Modify(&mut within));
            set
        }
    }
}

/// `ComponentSlotCollection`: the same in the component `key` of `st`, which has it after that.
/// `GrowableMutableContainer` adds slots for the items that are left.
fn run_contents(sim: &mut Sim, st: &mut Stack, key: &str, select: Select, act: &mut Act) -> i32 {
    let bundle = short(key) == "bundle_contents";
    let mut items: Vec<Stack> = sim.contents_of(st, key).into_iter().map(|s| s.unwrap_or_else(empty)).collect();
    if bundle && sim.bundle_weight(&items).is_none() {
        items.clear();
    }
    let mut set = 0;
    for k in 0..items.len() {
        if !act.goes_on() {
            break;
        }
        let there = items[k].clone();
        if !select(sim, &there) {
            continue;
        }
        match act.step(sim, there) {
            Step::Set(new) if !bundle || fits(sim, &items, Some(k), &new) => {
                items[k] = new;
                set += 1;
            }
            Step::Set(_) => {}
            Step::Change(new) if is_empty(&items[k]) => drop(new),
            Step::Change(new) => items[k] = new,
        }
    }
    if let Act::Replace(new) = act {
        let most = match short(key) {
            "container" => 256,
            "charged_projectiles" => 1024,
            _ => usize::MAX,
        };
        while new.has_next()
            && items.len() < most
            && (!bundle || sim.bundle_weight(&held(&items)).is_some_and(|(n, d)| n < d))
            && select(sim, &empty())
            && (short(key) == "container" || new.find_next_non_empty())
            && (!bundle || fits(sim, &items, None, &new.peek()))
        {
            items.push(new.next());
            set += 1;
        }
    }
    if bundle && set > 0 {
        merge_identical(&mut items);
    }
    save(st, key, &items);
    set
}

fn held(items: &[Stack]) -> Vec<Stack> {
    items.iter().filter(|s| !is_empty(s)).cloned().collect()
}

/// `BundleContents.Mutable.getWeightWithAddedItems`: whether a bundle holds `new` in place of what
/// is at `at`, or besides the rest.
fn fits(sim: &Sim, items: &[Stack], at: Option<usize>, new: &Stack) -> bool {
    if is_empty(new) {
        return true;
    }
    let mut all = items.to_vec();
    match at {
        Some(k) => all[k] = new.clone(),
        None => all.push(new.clone()),
    }
    sim.fits_in_bundle(new) && sim.bundle_weight(&held(&all)).is_some_and(|(n, d)| n <= d)
}

/// `mergeIdenticalStacks`: a stack goes into the next one like it.
fn merge_identical(items: &mut Vec<Stack>) {
    let mut k = 0;
    while k < items.len() {
        let st = items[k].clone();
        let like = (k + 1..items.len()).find(|&j| st.max > 1 && items[j].same_kind(&st));
        if let Some(j) = like.filter(|_| !is_empty(&st)) {
            items[j].count += st.count;
        }
        if is_empty(&st) || like.is_some() {
            items.remove(k);
        } else {
            k += 1;
        }
    }
}

/// `toImmutable`, and `ItemStack.set` of the component.
fn save(st: &mut Stack, key: &str, items: &[Stack]) {
    let saved = items.iter().enumerate().filter(|(_, s)| !is_empty(s)).map(|(k, s)| {
        let item = crate::held::template_to_nbt(s);
        if short(key) != "container" {
            return item;
        }
        Nbt::Compound([("slot".to_string(), Nbt::Int(k as i32)), ("item".to_string(), item)].into())
    });
    let saved: Vec<Nbt> = saved.collect();
    if is_empty(st) {
        return;
    }
    // A stack whose item carries the empty component stays plain with it.
    if saved.is_empty() && crate::component_check::empty_default(&st.item, key).is_some() {
        remove_component(st, key);
    } else {
        set_component(st, key, Nbt::List(saved));
    }
}

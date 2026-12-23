//! What a dispenser and a dropper do with the item they fire, as `DispenserBlock.dispenseFrom`: the
//! behaviours the item's `dispense_behavior` lists are tried in turn (`DispenseBehavior.dispense`).
//! Here: placed blocks, buckets, bottles, carved pumpkins, wither skulls, bone meal, containers and
//! the plain throw; the others are in their own files (`dispense_behaviors.rs`, `projectile.rs`,
//! `tnt.rs`, `fire.rs`, `minecart.rs`, `boat.rs`).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::fluids::FluidKind;
use crate::level::{UPDATE_LIMIT, flag};
use crate::vibration::{Context, GameEvent};
use crate::world::{Data, Inventory, Stack};
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use serde_json::Value;

/// `BlockSource`: the dispenser that fires, and the slot it fires from.
#[derive(Clone, Copy)]
pub(crate) struct Firing {
    pos: Pos,
    facing: Dir,
    slot: usize,
}

/// `DispenseBehavior.DispenseResult`.
pub(crate) enum Dispensed {
    /// It did something and leaves this in the slot.
    Success(Stack),
    /// The next behaviour is tried.
    Failure,
    /// `StoppingFailure`: it did nothing and no other behaviour is tried.
    Stop,
}

/// The type of a behaviour without its namespace.
pub(crate) fn behavior_type(behavior: &Value) -> &str {
    behavior.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:")
}

impl Sim {
    fn dispenser_inv(&self, pos: Pos) -> Option<&Inventory> {
        match self.bes.get(pos).map(|b| &b.data) {
            Some(Data::Container(i)) => Some(i),
            _ => None,
        }
    }

    fn dispenser_set(&mut self, pos: Pos, slot: usize, st: Option<Stack>) {
        if let Some(Some(Data::Container(i))) = self.bes.get_mut(pos).map(|b| Some(&mut b.data)) {
            i.items[slot] = st.filter(|s| s.count > 0);
        }
        self.block_entity_changed(pos);
    }

    /// `DispenserBlockEntity.getRandomSlot(level.getRandom())`: each full slot in turn replaces
    /// the pick with odds of one in how many full slots there have been, so every full slot is as
    /// likely.
    pub(crate) fn random_slot(&mut self, pos: Pos, full: &[bool]) -> Option<usize> {
        let mut pick = None;
        let mut odds = 1;
        for (i, _) in full.iter().enumerate().filter(|(_, f)| **f) {
            if self.random.next_int(odds) == 0 {
                pick = Some(i);
            }
            odds += 1;
        }
        if odds > 2 {
            self.chance(pos, "the slot it fires from is drawn");
        }
        pick
    }

    /// `DispenserBlock.dispenseFrom`, for a dropper as well: one item of a slot drawn by chance goes
    /// through its behaviours, and what they leave is put back in the slot either way.
    pub(crate) fn dispenser_fire(&mut self, s: StateId, pos: Pos) {
        // `DispenserBlockEntity.getRandomSlot` draws its loot table first.
        self.unpack_container_loot(pos, None);
        let Some(inv) = self.dispenser_inv(pos) else { return };
        let full: Vec<bool> = inv.items.iter().map(Option::is_some).collect();
        let Some(slot) = self.random_slot(pos, &full) else {
            // An empty one clicks.
            self.game_event_at(GameEvent::BlockActivate, pos, Context::state(s));
            return;
        };
        let st = self.dispenser_inv(pos).and_then(|i| i.items[slot].clone()).expect("a full slot");
        let from = Firing { pos, facing: self.p.dir(s, P::Facing), slot };
        let behaviors = if self.p.info(s).is_a("DropperBlock") {
            self.named_behaviors("minecraft:dropper")
        } else {
            self.dispense_methods(&st)
        };
        let left = self.dispense(&behaviors, from, st);
        self.dispenser_set(pos, slot, Some(left));
    }

    /// `DispenserBlock.getDispenseMethods`: the behaviours of the stack's `dispense_behavior`, which
    /// names a list of the registry or holds its own; none without it.
    pub(crate) fn dispense_methods(&self, st: &Stack) -> Vec<Value> {
        match self.stack_component(st, "minecraft:dispense_behavior") {
            Some(Value::String(id)) => self.named_behaviors(&id),
            Some(Value::Array(own)) => own,
            _ => Vec::new(),
        }
    }

    fn named_behaviors(&self, id: &str) -> Vec<Value> {
        let id = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        self.p.data.dispense_behaviors.get(&id).and_then(Value::as_array).cloned().unwrap_or_default()
    }

    /// `DispenseBehavior.dispense`: the first behaviour that does something, or that rules out the
    /// ones after it, ends it. Returns what stays in the slot.
    fn dispense(&mut self, behaviors: &[Value], from: Firing, st: Stack) -> Stack {
        for b in behaviors {
            match self.dispense_execute(b, from, &st) {
                Dispensed::Success(left) => {
                    self.dispense_success_sound(b);
                    return left;
                }
                Dispensed::Stop => return st,
                Dispensed::Failure => {}
            }
        }
        st
    }

    /// `DispenseBehavior.playSuccessSound`, as far as the level's generator goes.
    fn dispense_success_sound(&mut self, behavior: &Value) {
        match behavior_type(behavior) {
            // RANDOM: `FlintAndSteelItem.playSound`: the pitch, `level.getRandom().nextFloat()`.
            "ignite" => _ = self.random.next_float(),
            "shoot_projectile" => {
                // RANDOM: `sound.volume().sample(random)`, then `sound.pitch().sample(random)`.
                for k in ["volume", "pitch"] {
                    if let Some(v) = behavior.get("sound").and_then(|s| s.get(k)) {
                        self.float_provider(v, crate::enchant::Rng::Level);
                    }
                }
            }
            _ => {}
        }
    }

    /// `DispenseBehavior.execute` of each type in `DispenseBehaviorTypes`.
    fn dispense_execute(&mut self, behavior: &Value, from: Firing, st: &Stack) -> Dispensed {
        let Firing { pos, facing, .. } = from;
        let front = pos.offset(facing);
        let mut st = st.clone();
        let done = match behavior_type(behavior) {
            "drop_item" => {
                self.throw_item(Self::dispense_position(pos, facing), facing, Stack { count: 1, ..st.clone() });
                st.count -= 1;
                true
            }
            "insert_into_container" => return self.dispense_into_container(from, st),
            "place_block" => self.dispense_block(front, facing, &mut st),
            "empty_bucket" => {
                let emptied = self.dispense_filled_bucket(front, &st);
                return if emptied { self.consume_with_remainder(from, st, "minecraft:bucket") } else { Dispensed::Failure };
            }
            "fill_bucket" => {
                let Some(filled) = self.pickup(front) else { return Dispensed::Failure };
                self.game_event_at(GameEvent::FluidPickup, front, Context::default());
                return self.consume_with_remainder(from, st, filled);
            }
            "fill_bottle" => return self.dispense_bottle(from, st),
            "convert_to_mud" => {
                let done = self.dispense_potion(pos, front, &st);
                return if done { self.consume_with_remainder(from, st, "minecraft:glass_bottle") } else { Dispensed::Failure };
            }
            "spawn_golem_from_carved_pumpkin" => self.dispense_pumpkin(front, &mut st),
            "spawn_wither_from_wither_skeleton_skull" => self.dispense_skull(front, facing, &mut st),
            "grow_plant" => {
                // `BoneMealItem.growCrop`, else `growWaterPlant`; one is used up either way.
                let grown = self.grow_crop(front) || self.grow_water_plant(front, None);
                st.count -= grown as u32;
                grown
            }
            "equip" => self.dispense_equipment(front, &mut st),
            "equip_sulfur_cube" => self.dispense_into_sulfur_cube(front, &mut st),
            "equip_chest" => self.dispense_chest(front, &mut st),
            "charge_respawn_anchor" => return self.dispense_glowstone(front, st),
            "ignite" => self.dispense_flint(pos, facing, &mut st),
            "spawn_tnt" => self.dispense_tnt(front, &mut st),
            "shear" => self.dispense_shears(pos, front, &mut st),
            "brush_armadillo" => self.dispense_brush(pos, front, &mut st),
            "place_armor_stand" => {
                self.dispense_armor_stand(front, facing, &mut st);
                true
            }
            "spawn_mob" => self.dispense_spawn_egg(pos, facing, &mut st),
            "place_minecart" => {
                let placed = self.stack_entity_type(&st).is_some_and(|id| self.dispense_minecart(pos, facing, &id, &st));
                st.count -= placed as u32;
                placed
            }
            "place_boat" => {
                let placed = self.stack_entity_type(&st).is_some_and(|id| self.dispense_boat(pos, facing, &id, &st));
                st.count -= placed as u32;
                placed
            }
            "shoot_projectile" => self.dispense_projectile(behavior, pos, facing, &mut st),
            "transform_block" => self.dispense_transform(behavior, pos, facing, &mut st),
            other => {
                self.note(pos, format!("fires with the behaviour {other}, which is not simulated"));
                false
            }
        };
        if done { Dispensed::Success(st) } else { Dispensed::Failure }
    }

    /// `TypedEntityData.getType`: the entity type the stack's `entity_data` names.
    pub(crate) fn stack_entity_type(&self, st: &Stack) -> Option<String> {
        let data = self.stack_component(st, "minecraft:entity_data")?;
        let id = data.get("id")?.as_str()?;
        let full = if id.contains(':') { id.to_string() } else { format!("minecraft:{id}") };
        self.p.data.entities.iter().any(|(e, _)| *e == full).then_some(full)
    }

    /// `InsertIntoContainerDispenseBehavior`: into a container in front; a full one keeps the item
    /// from being thrown.
    fn dispense_into_container(&mut self, from: Firing, st: Stack) -> Dispensed {
        let Some(to) = self.container_at(from.pos.offset(from.facing)) else { return Dispensed::Failure };
        let one = Stack { count: 1, ..st.clone() };
        if self.insert_from_dispenser(from.pos, to, one, from.facing.opposite()) {
            Dispensed::Success(Stack { count: st.count - 1, ..st })
        } else {
            Dispensed::Stop
        }
    }

    /// `FillBottleDispenseBehavior`: honey out of a full beehive, or water.
    fn dispense_bottle(&mut self, from: Firing, st: Stack) -> Dispensed {
        let front = from.pos.offset(from.facing);
        let f = self.get(front);
        let honey = self.p.data.get(f, "honey_level").and_then(|l| l.parse::<i32>().ok());
        if self.p.info(f).has_tag("minecraft:beehives") && self.p.info(f).is_a("BeehiveBlock") && honey.is_some_and(|l| l >= 5) {
            // `releaseBeesAndResetHoneyLevel(level, state, target, null, BEE_RELEASED)`.
            self.set_block(front, self.p.data.with(f, "honey_level", "0"), flag::ALL);
            self.beehive_empty(front, f, None, crate::mob::kinds::BeeRelease::BeeReleased);
            self.game_event_at(GameEvent::FluidPickup, from.pos, Context::default());
            return self.consume_with_remainder(from, st, "minecraft:honey_bottle");
        }
        if self.fluid_at(front).is_none_or(|w| w.kind != FluidKind::Water) {
            return Dispensed::Failure;
        }
        // `PotionContents.createItemStack(POTION, WATER)`, saved in the potion's short form.
        let max = self.p.data.item("minecraft:potion").map_or(1, |i| i.max_stack);
        let components = Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}".to_string());
        let water = Stack { item: "minecraft:potion".to_string(), count: 1, max, components };
        self.game_event_at(GameEvent::FluidPickup, from.pos, Context::default());
        self.consume_with(from, st, water)
    }

    /// `SpawnGolemFromCarvedPumpkinDispenseBehavior`: a carved pumpkin where it makes a golem.
    fn dispense_pumpkin(&mut self, front: Pos, st: &mut Stack) -> bool {
        if !self.is_air(self.get(front)) || !self.can_spawn_golem(front) {
            return false;
        }
        let b = self.p.data.block_index("minecraft:carved_pumpkin").expect("carved pumpkin");
        self.set_block(front, self.p.default_of(b), flag::ALL);
        self.game_event_at(GameEvent::BlockPlace, front, Context::default());
        st.count -= 1;
        true
    }

    /// `SpawnWitherFromWitherSkeletonSkullDispenseBehavior`: a skull where it makes a wither.
    fn dispense_skull(&mut self, front: Pos, facing: Dir, st: &mut Stack) -> bool {
        if !self.is_air(self.get(front)) || !self.can_spawn_wither(front) {
            return false;
        }
        let b = self.p.data.block_index("minecraft:wither_skeleton_skull").expect("wither skull");
        let rotation = crate::placing::direction_segment(facing);
        let skull = self.p.data.with(self.p.default_of(b), "rotation", &rotation.to_string());
        self.set_block(front, skull, flag::ALL);
        self.game_event_at(GameEvent::BlockPlace, front, Context::default());
        self.try_spawn_wither(front);
        st.count -= 1;
        true
    }

    /// `PlaceBlockDispenseBehavior`: the block goes in front as `BlockItem.place` puts it, clicked on
    /// the side away from the dispenser, or on top when there is a block below.
    fn dispense_block(&mut self, front: Pos, facing: Dir, st: &mut Stack) -> bool {
        let Some(block) = self.held_block(Some(st)) else { return false };
        let info = self.p.info(self.p.default_of(block));
        // `GameMasterBlockItem` places nothing for no player, and `getNearestLookingVerticalDirection`
        // fails without one.
        if info.is_a("GameMasterBlock") || info.is_a("PointedDripstoneBlock") {
            return false;
        }
        let clicked = if self.is_air(self.get(front.below())) { facing } else { Dir::Up };
        let placed = self.place_directional(block, front, facing, clicked, st);
        st.count -= placed as u32;
        placed
    }

    /// The filled bucket behaviour: the bucket is emptied in front (`emptyContents`): water or
    /// lava poured, powder snow placed in air, a mob bucket's water poured (with no
    /// `fluid_place`, its own sound instead) and its mob let out (`checkExtraContent`); a sulfur
    /// cube bucket holds no water. Returns whether it was emptied, which no other item can be.
    fn dispense_filled_bucket(&mut self, front: Pos, st: &Stack) -> bool {
        let item = st.item.trim_start_matches("minecraft:").to_string();
        let emptied = match item.as_str() {
            "water_bucket" | "lava_bucket" => {
                let kind = if item == "water_bucket" { FluidKind::Water } else { FluidKind::Lava };
                let done = self.empty_bucket(front, kind, None).is_some();
                if done && !self.evaporates(kind) {
                    // `BucketItem.playEmptySound`.
                    self.game_event_at(GameEvent::FluidPlace, front, Context::default());
                }
                done
            }
            "powder_snow_bucket" => {
                // `SolidBucketItem.emptyContents`.
                let done = self.in_bounds(front) && self.is_air(self.get(front));
                if done {
                    let b = self.p.data.block_index("minecraft:powder_snow").expect("powder snow");
                    self.set_block(front, self.p.data.blocks[b as usize].default_state, flag::ALL);
                    self.game_event_at(GameEvent::FluidPlace, front, Context::default());
                }
                done
            }
            // `MobBucketItem.emptyContents` with no fluid: only its sound.
            "sulfur_cube_bucket" => true,
            i if i.ends_with("_bucket") && i != "milk_bucket" => self.empty_bucket(front, FluidKind::Water, None).is_some(),
            // Not a `DispensibleContainerItem`.
            _ => return false,
        };
        if emptied {
            self.mob_bucket_spawn(st, front);
        }
        emptied
    }

    /// `consumeWithRemainder` with one `remainder` with no components of its own.
    fn consume_with_remainder(&mut self, from: Firing, st: Stack, remainder: &str) -> Dispensed {
        let remainder = self.stack_of(remainder);
        self.consume_with(from, st, remainder)
    }

    /// `DispenseBehavior.consumeWithRemainder`: the used item turns into `rem`, which goes back into
    /// the dispenser (`DispenserBlockEntity.insertItem`), or else out of it, when more are left.
    fn consume_with(&mut self, from: Firing, st: Stack, rem: Stack) -> Dispensed {
        let Firing { pos, facing, slot } = from;
        if st.count <= 1 {
            return Dispensed::Success(rem);
        }
        let left = Stack { count: st.count - 1, ..st };
        self.dispenser_set(pos, slot, Some(left.clone()));
        let spot = self.dispenser_inv(pos).and_then(|inv| {
            inv.items.iter().position(|i| i.as_ref().is_none_or(|t| t.same_kind(&rem) && t.count < t.max.min(99)))
        });
        match spot {
            Some(i) => {
                let now = self.dispenser_inv(pos).and_then(|inv| inv.items[i].as_ref()).map_or(0, |t| t.count);
                self.dispenser_set(pos, i, Some(Stack { count: now + 1, ..rem }));
            }
            None => self.throw_item(Self::dispense_position(pos, facing), facing, rem),
        }
        Dispensed::Success(self.dispenser_inv(pos).and_then(|i| i.items[slot].clone()).unwrap_or(left))
    }

    /// `WATER_EVAPORATES` for a fluid out of a bucket.
    pub(crate) fn evaporates(&self, kind: FluidKind) -> bool {
        kind == FluidKind::Water && self.dimension_type().water_evaporates
    }

    /// `BucketItem.emptyContents`: pours a source block at `at`, or into a block that takes water.
    /// A player has clicked the face `clicked`; where nothing fits, and where a sneaking player
    /// does not pour into the block itself, it goes beside that face. Returns where it went.
    pub(crate) fn empty_bucket(&mut self, at: Pos, kind: FluidKind, clicked: Option<(Pos, Dir)>) -> Option<Pos> {
        let s = self.get(at);
        let info = self.p.info(s);
        let may_replace = self.can_be_replaced_by_fluid(s);
        let container = kind == FluidKind::Water && info.is_a("LiquidBlockContainer");
        // `LiquidBlockContainer.canPlaceLiquid`, waterlogged already or not.
        let takes = container
            && match info.declarer("canPlaceLiquid") {
                Some("SlabBlock") => self.p.data.get(s, "type") != Some("double"),
                Some("BarrierBlock") => self.actor().is_some_and(|i| self.is_creative(i)),
                Some("KelpBlock" | "KelpPlantBlock" | "SeagrassBlock" | "TallSeagrassBlock") => false,
                _ => info.is_a("SimpleWaterloggedBlock"),
            };
        let sneaks = clicked.is_some() && self.actor_sneaks();
        if !(self.is_air(s) || (may_replace || takes) && !sneaks) {
            let (pos, face) = clicked?;
            return self.empty_bucket(pos.offset(face), kind, None);
        }
        if self.evaporates(kind) {
            if !self.in_bounds(at) {
                return None;
            }
            // RANDOM: the sound's pitch, `random.nextFloat() - random.nextFloat()`.
            self.random.next_float();
            self.random.next_float();
            return Some(at);
        }
        if container {
            let water = crate::fluids::Fluid { kind: FluidKind::Water, source: true, amount: 8, falling: false };
            self.place_liquid(at, s, water);
            return Some(at);
        }
        // `liquid()`, which a bubble column is as well.
        let liquid = self.p.kind(s) == Kind::Liquid || info.is_a("BubbleColumnBlock");
        if may_replace && !liquid && !self.is_air(s) {
            self.destroy_block(at, true, UPDATE_LIMIT);
        }
        let source = if kind == FluidKind::Water { self.p.t.water } else { self.p.t.lava };
        let source = self.p.data.blocks[source as usize].default_state;
        // The state from before, whose own source lets the same fluid be poured again.
        let was_source = self.fluid(s).is_some_and(|f| f.source);
        (self.set_block(at, source, flag::ALL | flag::IMMEDIATE) || was_source).then_some(at)
    }

    /// `BucketPickup.pickupBlock`: takes a source in front, returning the filled bucket.
    pub(crate) fn pickup(&mut self, at: Pos) -> Option<&'static str> {
        let s = self.get(at);
        let info = self.p.info(s);
        if self.p.kind(s) == Kind::Liquid {
            let f = self.fluid(s)?;
            if !f.source {
                return None;
            }
            self.set_block(at, self.air(), flag::ALL | flag::IMMEDIATE);
            return Some(if f.kind == FluidKind::Water { "minecraft:water_bucket" } else { "minecraft:lava_bucket" });
        }
        // `BarrierBlock.pickupBlock`: for a creative player only.
        if info.is_a("BarrierBlock") && !self.actor().is_some_and(|i| self.is_creative(i)) {
            return None;
        }
        if info.is_a("SimpleWaterloggedBlock") && self.p.has(s, P::Waterlogged) {
            if !self.p.flag(s, P::Waterlogged) {
                return None;
            }
            let dry = self.p.with_flag(s, P::Waterlogged, false);
            self.set_block(at, dry, flag::ALL);
            if !self.can_survive(dry, at) {
                self.destroy_block(at, true, UPDATE_LIMIT);
            }
            return Some("minecraft:water_bucket");
        }
        if info.is_a("BubbleColumnBlock") {
            self.set_block(at, self.air(), flag::ALL | flag::IMMEDIATE);
            return Some("minecraft:water_bucket");
        }
        if info.is_a("PowderSnowBlock") {
            self.set_block(at, self.air(), flag::ALL | flag::IMMEDIATE);
            return Some("minecraft:powder_snow_bucket");
        }
        if info.is_a("BucketPickup") {
            self.note(at, "a bucket picks something up here that the simulator does not copy");
        }
        None
    }
}

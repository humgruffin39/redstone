//! What a dispenser does with the item it fires, as `DispenserBlock.dispenseFrom` picks it: the
//! `dispense_behavior` element the item's component names. Here: shulker
//! boxes, buckets, bottles, carved pumpkins, wither skulls, bone meal and the plain throw; the
//! others are in their own files (`dispense_behaviors.rs`, `projectile.rs`, `tnt.rs`,
//! `fire.rs`, `minecart.rs`, `boat.rs`).

use crate::Sim;
use crate::blocks::{Kind, P};
use crate::fluids::FluidKind;
use crate::level::{UPDATE_LIMIT, flag};
use crate::vibration::{Context, GameEvent};
use crate::world::{Data, Inventory, Stack};
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, path};
use rdk_core::{Dir, Pos};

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

    /// `DispenserBlock.dispenseFrom` for a dispenser (droppers have their own).
    pub(crate) fn dispenser_fire(&mut self, s: StateId, pos: Pos) {
        // `DispenserBlockEntity.getRandomSlot` draws its loot table first.
        self.unpack_container_loot(pos, None);
        let Some(inv) = self.dispenser_inv(pos) else { return };
        let full: Vec<bool> = inv.items.iter().map(Option::is_some).collect();
        let Some(slot) = self.random_slot(pos, &full) else {
            // An empty dispenser clicks.
            self.game_event_at(GameEvent::BlockActivate, pos, Context::state(s));
            return;
        };
        let st = self.dispenser_inv(pos).and_then(|i| i.items[slot].clone()).expect("a full slot");
        let facing = self.p.dir(s, P::Facing);
        let front = pos.offset(facing);
        let how = self.p.data.item(&st.item).map_or_else(String::new, |i| i.dispense.clone());
        let how = how.trim_start_matches("minecraft:");
        let item = st.item.trim_start_matches("minecraft:").to_string();
        let item = item.as_str();
        let mut st = st;
        let left = if how == "shulker_box" {
            if self.dispenser_place(front, facing, &st) { Some(Stack { count: st.count - 1, ..st }) } else { Some(st) }
        } else if how == "filled_bucket" {
            self.dispense_filled_bucket(pos, slot, front, st)
        } else if item == "glass_bottle" {
            let f = self.get(front);
            let honey = self.p.data.get(f, "honey_level").and_then(|l| l.parse::<i32>().ok());
            if self.p.info(f).has_tag("minecraft:beehives") && self.p.info(f).is_a("BeehiveBlock") && honey.is_some_and(|l| l >= 5) {
                // `releaseBeesAndResetHoneyLevel(level, state, target, null, BEE_RELEASED)`.
                self.set_block(front, self.p.data.with(f, "honey_level", "0"), flag::ALL);
                self.beehive_empty(front, f, None, crate::mob::kinds::BeeRelease::BeeReleased);
                self.game_event_at(GameEvent::FluidPickup, pos, Context::default());
                self.consume_with_remainder(pos, slot, st, "minecraft:honey_bottle")
            } else if self.fluid_at(front).is_some_and(|w| w.kind == FluidKind::Water) {
                // `PotionContents.createItemStack(POTION, WATER)`, saved in the potion's short form.
                let max = self.p.data.item("minecraft:potion").map_or(1, |i| i.max_stack);
                let components = Some("{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}".to_string());
                let water = Stack { item: "minecraft:potion".to_string(), count: 1, max, components };
                self.game_event_at(GameEvent::FluidPickup, pos, Context::default());
                self.consume_with(pos, slot, st, water)
            } else {
                self.thrown(pos, st)
            }
        } else if item == "bucket" {
            match self.pickup(front) {
                Some(filled) => {
                    self.game_event_at(GameEvent::FluidPickup, front, Context::default());
                    self.consume_with_remainder(pos, slot, st, filled)
                }
                None => self.thrown(pos, st),
            }
        } else if item == "carved_pumpkin" {
            if self.is_air(self.get(front)) && self.can_spawn_golem(front) {
                let b = self.p.data.block_index("minecraft:carved_pumpkin").expect("carved pumpkin");
                self.set_block(front, self.p.data.blocks[b as usize].default_state, flag::ALL);
                self.game_event_at(GameEvent::BlockPlace, front, Context::default());
                Some(Stack { count: st.count - 1, ..st })
            } else {
                // `EquipmentDispenseItemBehavior.dispenseEquipment`, and nothing is thrown.
                self.dispense_equipment(front, &mut st);
                Some(st)
            }
        } else if item == "tnt" {
            self.dispense_tnt(front, st)
        } else if item == "bone_meal" {
            // `growCrop`, else `growWaterPlant`; one is used up either way, none when neither.
            if self.grow_crop(front) || self.grow_water_plant(front, None) {
                Some(Stack { count: st.count - 1, ..st })
            } else {
                Some(st)
            }
        } else if item == "flint_and_steel" {
            self.dispense_flint(pos, facing, st)
        } else if item == "wither_skeleton_skull" {
            if self.is_air(self.get(front)) && self.can_spawn_wither(front) {
                // `RotationSegment.convertToSegment`: sixteenths of a turn from south, 0 up or down.
                let rotation = match facing {
                    Dir::South | Dir::Up | Dir::Down => 0,
                    Dir::West => 4,
                    Dir::North => 8,
                    Dir::East => 12,
                };
                let b = self.p.data.block_index("minecraft:wither_skeleton_skull").expect("wither skull");
                let skull = self.p.data.with(self.p.default_of(b), "rotation", &rotation.to_string());
                self.set_block(front, skull, flag::ALL);
                self.game_event_at(GameEvent::BlockPlace, front, Context::default());
                self.try_spawn_wither(front);
                Some(Stack { count: st.count - 1, ..st })
            } else {
                // `EquipmentDispenseItemBehavior.dispenseEquipment`, and nothing is thrown.
                self.dispense_equipment(front, &mut st);
                Some(st)
            }
        } else if how == "minecart" {
            // With no rail to put it on, it is thrown out as `DefaultDispenseItemBehavior` would.
            if self.dispense_minecart(pos, facing, &st) {
                Some(Stack { count: st.count - 1, ..st })
            } else {
                self.thrown(pos, st)
            }
        } else if how == "boat" {
            if self.dispense_boat(pos, facing, &st) {
                Some(Stack { count: st.count - 1, ..st })
            } else {
                self.thrown(pos, st)
            }
        } else if matches!(how, "default_projectile" | "thrown_potion" | "fire_charge" | "wind_charge" | "firework_rocket") {
            self.dispense_projectile(pos, facing, st)
        } else if item == "armor_stand" {
            self.dispense_armor_stand(pos, facing, st)
        } else if item == "chest" {
            self.dispense_chest(pos, facing, st)
        } else if item == "glowstone" {
            self.dispense_glowstone(pos, facing, st)
        } else if item == "shears" {
            self.dispense_shears(pos, facing, st)
        } else if item == "brush" {
            self.dispense_brush(pos, facing, st)
        } else if item == "honeycomb" {
            self.dispense_honeycomb(pos, facing, st)
        } else if item == "potion" {
            self.dispense_potion(pos, facing, slot, st)
        } else if how == "equipment" {
            if self.dispense_equipment(front, &mut st) { Some(st) } else { self.thrown(pos, st) }
        } else if how == "default" && self.p.data.item(&st.item).is_some_and(|i| i.tags.iter().any(|t| t == "minecraft:sulfur_cube_swallowable")) {
            if self.dispense_into_sulfur_cube(front, &mut st) { Some(st) } else { self.thrown(pos, st) }
        } else if how == "spawn_egg" {
            self.dispense_spawn_egg(pos, facing, st)
        } else if matches!(how, "default" | "") {
            self.thrown(pos, st)
        } else {
            self.note(pos, format!("fires {item}; what that does is not simulated"));
            Some(st)
        };
        if self.dispenser_inv(pos).is_some_and(|i| i.items[slot].as_ref() != left.as_ref()) {
            self.dispenser_set(pos, slot, left);
        }
    }

    /// `DefaultDispenseItemBehavior.execute`, as the behaviours that fall back on it call it.
    pub(crate) fn dispense_thrown(&mut self, pos: Pos, st: Stack) -> Option<Stack> {
        self.thrown(pos, st)
    }

    /// `consumeWithRemainder`, as the behaviours elsewhere call it.
    pub(crate) fn dispense_consume_with_remainder(&mut self, pos: Pos, slot: usize, st: Stack, remainder: &str) -> Option<Stack> {
        self.consume_with_remainder(pos, slot, st, remainder)
    }

    /// The filled bucket behaviour: the bucket is emptied in front (`emptyContents`): water or
    /// lava poured, powder snow placed in air, a mob bucket's water poured (with no
    /// `fluid_place`, its own sound instead) and its mob let out (`checkExtraContent`); a sulfur
    /// cube bucket holds no water. It leaves an empty bucket; when it cannot be emptied it is
    /// thrown. Returns what stays in the slot.
    fn dispense_filled_bucket(&mut self, pos: Pos, slot: usize, front: Pos, st: Stack) -> Option<Stack> {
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
            _ => self.empty_bucket(front, FluidKind::Water, None).is_some(),
        };
        if !emptied {
            return self.thrown(pos, st);
        }
        self.mob_bucket_spawn(&st, front);
        self.consume_with_remainder(pos, slot, st, "minecraft:bucket")
    }

    /// `DefaultDispenseItemBehavior.execute`: one item flies out.
    fn thrown(&mut self, pos: Pos, st: Stack) -> Option<Stack> {
        let facing = self.p.dir(self.get(pos), P::Facing);
        let at = Self::dispense_position(pos, facing);
        self.throw_item(at, facing, Stack { count: 1, ..st.clone() });
        Some(Stack { count: st.count - 1, ..st })
    }

    /// `consumeWithRemainder`: the used item turns into `remainder`, which goes back into the
    /// dispenser (`insertItem`) when more of the item are left.
    fn consume_with_remainder(&mut self, pos: Pos, slot: usize, st: Stack, remainder: &str) -> Option<Stack> {
        let max = self.p.data.item(remainder).map_or(64, |i| i.max_stack);
        let rem = Stack { item: remainder.to_string(), count: 1, max, components: None };
        self.consume_with(pos, slot, st, rem)
    }

    fn consume_with(&mut self, pos: Pos, slot: usize, st: Stack, rem: Stack) -> Option<Stack> {
        if st.count <= 1 {
            return Some(rem);
        }
        let left = Stack { count: st.count - 1, ..st };
        self.dispenser_set(pos, slot, Some(left.clone()));
        let inv = self.dispenser_inv(pos).expect("dispenser").clone();
        let spot = (0..inv.items.len()).find(|&i| match &inv.items[i] {
            None => true,
            Some(t) => t.same_kind(&rem) && t.count < t.max.min(99),
        });
        match spot {
            Some(i) => {
                let now = inv.items[i].as_ref().map_or(0, |t| t.count);
                self.dispenser_set(pos, i, Some(Stack { count: now + 1, ..rem }));
            }
            None => {
                let facing = self.p.dir(self.get(pos), P::Facing);
                let at = Self::dispense_position(pos, facing);
                self.throw_item(at, facing, rem);
            }
        }
        self.dispenser_inv(pos).and_then(|i| i.items[slot].clone())
    }

    /// `ShulkerBoxDispenseBehavior`: places the box in front, facing away from the dispenser, or
    /// up when there is a block below where it lands.
    fn dispenser_place(&mut self, at: Pos, facing: Dir, st: &Stack) -> bool {
        let Some(block) = self.p.data.item(&st.item).and_then(|i| i.block.clone()) else { return false };
        let Some(b) = self.p.data.block_index(&block) else { return false };
        // `DirectionalPlaceContext.canPlace`.
        if !self.replaceable_by(self.get(at), &crate::placing::Ctx::directional(at)) {
            return false;
        }
        let clicked = if self.is_air(self.get(at.below())) { facing } else { Dir::Up };
        let state = self.p.with_dir(self.p.data.blocks[b as usize].default_state, P::Facing, clicked);
        if !self.can_survive(state, at)
            || !self.unobstructed(state, at)
            || !self.set_block(at, state, flag::ALL | flag::IMMEDIATE)
        {
            return false;
        }
        let items = st.components.as_deref().and_then(|c| from_snbt(c).ok());
        if let Some(Nbt::List(list)) = items.as_ref().and_then(|c| path(c, &["minecraft:container"])) {
            let stacks: Vec<(usize, Stack)> = list
                .iter()
                .filter_map(|e| {
                    let slot = match path(e, &["slot"]) {
                        Some(Nbt::Int(n)) => *n as usize,
                        Some(Nbt::Byte(n)) => *n as usize,
                        _ => return None,
                    };
                    Some((slot, self.contained_stack(path(e, &["item"])?)?))
                })
                .collect();
            if let Some(Data::Container(inv)) = self.bes.get_mut(at).map(|b| &mut b.data) {
                for (slot, s) in stacks {
                    if let Some(x) = inv.items.get_mut(slot) {
                        *x = Some(s);
                    }
                }
            }
            self.block_entity_changed(at);
        }
        // `BlockItem.place`, with no player.
        let placed = self.get(at);
        self.game_event_at(GameEvent::BlockPlace, at, Context::state(placed));
        true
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

//! A player entity using what it holds on nothing in particular (`ServerPlayerGameMode.useItem`
//! and each item's `Item.use`): buckets and boats by where it looks, thrown items, bows,
//! crossbows and tridents, food and drink, and armour put on from the hand.

use crate::Sim;
use crate::actor::UseResult;
use crate::entity::{CollCtx, EntityKind};
use crate::fluids::FluidKind;
use crate::held::component;
use crate::living::{EffectInstance, Slot, component_removed};
use crate::mob::using::{consumable, crossbow_charge_duration, crossbow_charged, use_duration};
use crate::outline::PickFluid;
use crate::projectile::{Pickup, Throwable};
use crate::shooter::{Aim, view_vector};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::nbt::Nbt;

/// `FoodProperties` of each food: its nutrition and saturation modifier.
fn food_of(item: &str) -> Option<(i32, f32)> {
    Some(match item.trim_start_matches("minecraft:") {
        "apple" => (4, 0.3),
        "baked_potato" | "bread" | "cooked_cod" | "cooked_rabbit" => (5, 0.6),
        "beef" | "porkchop" | "rabbit" => (3, 0.3),
        "beetroot" => (1, 0.6),
        "beetroot_soup" | "mushroom_stew" | "suspicious_stew" => (6, 0.6),
        "carrot" => (3, 0.6),
        "chicken" | "melon_slice" | "mutton" | "poisonous_potato" => (2, 0.3),
        "chorus_fruit" => (4, 0.3),
        "cod" | "cookie" | "salmon" | "sweet_berries" | "glow_berries" => (2, 0.1),
        "cooked_beef" | "cooked_porkchop" => (8, 0.8),
        "cooked_chicken" => (6, 0.6),
        "cooked_mutton" | "cooked_salmon" => (6, 0.8),
        "dried_kelp" | "potato" => (1, 0.3),
        "enchanted_golden_apple" | "golden_apple" => (4, 1.2),
        "golden_carrot" => (6, 1.2),
        "honey_bottle" => (6, 0.1),
        "pufferfish" | "tropical_fish" => (1, 0.1),
        "pumpkin_pie" => (8, 0.3),
        "rabbit_stew" => (10, 0.6),
        "rotten_flesh" => (4, 0.1),
        "spider_eye" => (2, 0.8),
        _ => return None,
    })
}

/// The `USE_REMAINDER` `Items` gives an item.
fn default_use_remainder(item: &str) -> Option<&'static str> {
    match item.trim_start_matches("minecraft:") {
        "mushroom_stew" | "rabbit_stew" | "beetroot_soup" | "suspicious_stew" => Some("minecraft:bowl"),
        "milk_bucket" => Some("minecraft:bucket"),
        "potion" | "honey_bottle" => Some("minecraft:glass_bottle"),
        _ => None,
    }
}

/// The ticks an item rests after a use with the `USE_COOLDOWN` `Items` gives it.
fn default_use_cooldown(item: &str) -> Option<i32> {
    match item.trim_start_matches("minecraft:") {
        "ender_pearl" | "chorus_fruit" => Some(20),
        "wind_charge" => Some(10),
        _ => None,
    }
}

/// Whether `Item.use` with this result counts the item as used: not one that is held in use for
/// something, which counts once that is done, nor those that count only some uses.
fn counts_at_once(st: &Stack, result: UseResult) -> bool {
    // A spyglass and a horn count as they start to be used.
    let starts = matches!(st.item.as_str(), "minecraft:spyglass" | "minecraft:goat_horn");
    if result != UseResult::Success && !(starts && result.consumes_action()) {
        return false;
    }
    let late = matches!(
        st.item.trim_start_matches("minecraft:"),
        "bow" | "crossbow" | "trident" | "shield" | "brush" | "powder_snow_bucket" | "ender_eye" | "fishing_rod" | "carrot_on_a_stick" | "warped_fungus_on_a_stick"
    );
    !late && !st.item.ends_with("bundle") && !consumable(st) && !st.item.ends_with("_spear")
}

/// `BowItem.getPowerForTime`.
fn bow_power(held: i32) -> f32 {
    let pow = held as f32 / 20.0;
    ((pow * pow + pow * 2.0) / 3.0).min(1.0)
}

/// Whether the item is in `minecraft:arrows`.
fn is_arrow_item(item: &str) -> bool {
    matches!(item, "minecraft:arrow" | "minecraft:tipped_arrow" | "minecraft:spectral_arrow")
}

impl Sim {
    /// A player entity's right click with what `hand` holds that met no block
    /// (`ServerGamePacketListenerImpl.handleUseItem`): the item's own use, the way the player
    /// looks. A success swings the arm.
    pub fn player_use_item(&mut self, player: u64, hand: Slot) -> UseResult {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.is_alive(i)) else {
            return UseResult::Pass;
        };
        let Some(held) = self.living(i).item(hand).cloned().filter(|s| s.count > 0) else { return UseResult::Pass };
        if self.is_spectator(i) || self.player_on_cooldown(i, &held) {
            return UseResult::Pass;
        }
        let result = self.acting_as(player, hand, |sim| sim.use_in_air(i, hand, &held));
        let Some(i) = self.index_of(player) else { return result };
        if counts_at_once(&held, result) {
            self.award_used(i, &held.item);
        }
        if result.consumes_action() && use_duration(&held) <= 0 {
            self.after_use_side_effects(i, hand, &held);
        }
        if result == UseResult::Success {
            self.player_swing_and_reset(i);
        }
        result
    }

    /// `ServerboundPlayerActionPacket.RELEASE_USE_ITEM`: a player lets go of the item it is
    /// using, which looses a bow or throws a trident.
    pub fn player_release_item(&mut self, player: u64) -> bool {
        let Some(i) = self.index_of(player).filter(|&i| self.is_player(i) && self.mob_is_using_item(i)) else {
            return false;
        };
        self.mob_release_using_item(i);
        true
    }

    /// `UseCooldown.ticks` of a stack: its own component's seconds, or its item's.
    fn use_cooldown_ticks(&self, st: &Stack) -> Option<i32> {
        if let Some(c) = self.item_component(st, "minecraft:use_cooldown") {
            let seconds = c.get("seconds").and_then(serde_json::Value::as_f64)? as f32;
            return Some((seconds * 20.0) as i32);
        }
        default_use_cooldown(&st.item).filter(|_| !component_removed(st, "minecraft:use_cooldown"))
    }

    /// `UseCooldown.apply`.
    pub(crate) fn apply_use_cooldown(&mut self, i: usize, used: &Stack) {
        if let Some(ticks) = self.use_cooldown_ticks(used) {
            let group = self.cooldown_group(used);
            if let Some(p) = self.living_mut(i).player.as_mut() {
                p.cooldowns.add(&group, ticks);
            }
        }
    }

    /// `ItemStack.applyAfterUseComponentSideEffects` for player `i`, whose `hand` held `used`
    /// before the use: what the item leaves behind, then its cooldown.
    pub(crate) fn after_use_side_effects(&mut self, i: usize, hand: Slot, used: &Stack) {
        self.convert_into_remainder(i, hand, used);
        self.apply_use_cooldown(i, used);
    }

    /// `UseRemainder.convertIntoRemainder` for player `i`: a use that took from the stack `used`
    /// leaves the remainder in the emptied hand, else in the inventory.
    pub(crate) fn convert_into_remainder(&mut self, i: usize, hand: Slot, used: &Stack) {
        let left = self.living(i).item(hand).map_or(0, |s| s.count);
        if left >= used.count || self.is_creative(i) {
            return;
        }
        let Some(rest) = self.use_remainder(used) else { return };
        if left == 0 {
            self.living_mut(i).equipment[hand as usize] = Some(rest);
        } else {
            self.player_add_or_drop(i, rest);
        }
    }

    /// `UseRemainder.convertInto` of a stack: its own component's, or its item's.
    pub(crate) fn use_remainder(&self, st: &Stack) -> Option<Stack> {
        const KEY: &str = "minecraft:use_remainder";
        match component(Some(st), KEY) {
            Some(Nbt::String(id)) => Some(self.stack_of(&crate::living::full_id(&id))),
            Some(template) => self.stack_from_nbt(&template),
            None if component_removed(st, KEY) => None,
            None => default_use_remainder(&st.item).map(|id| self.stack_of(id)),
        }
    }

    /// `Item.use` of the acting player `i`'s stack `held`.
    fn use_in_air(&mut self, i: usize, hand: Slot, held: &Stack) -> UseResult {
        let id = held.item.trim_start_matches("minecraft:");
        let here = self.entities[i].block_pos();
        match id {
            "bucket" => self.use_bucket(i, held, None),
            "water_bucket" => self.use_bucket(i, held, Some(FluidKind::Water)),
            "lava_bucket" => self.use_bucket(i, held, Some(FluidKind::Lava)),
            // `MobBucketItem`: water, but for a sulfur cube's, which holds none.
            "sulfur_cube_bucket" => self.use_bucket(i, held, None),
            _ if id.ends_with("_bucket") && !matches!(id, "powder_snow_bucket" | "milk_bucket") => {
                self.use_bucket(i, held, Some(FluidKind::Water))
            }
            _ if crate::boat::is_boat(&held.item) => self.use_boat(i, held),
            _ if id.ends_with("_spawn_egg") => self.use_spawn_egg(i, held),
            "glass_bottle" => self.use_glass_bottle(i),
            "snowball" => self.use_throwable(i, held, Throwable::Snowball, 0.0, 1.5),
            "ice_ball" => self.use_throwable(i, held, Throwable::IceBall, 0.0, 1.5),
            "egg" | "blue_egg" | "brown_egg" => self.use_throwable(i, held, Throwable::Egg, 0.0, 1.5),
            "ender_pearl" => self.use_throwable(i, held, Throwable::EnderPearl, 0.0, 1.5),
            "experience_bottle" => self.use_throwable(i, held, Throwable::ExperienceBottle, -20.0, 0.7),
            "splash_potion" => self.use_throwable(i, held, Throwable::SplashPotion, -20.0, 0.5),
            "lingering_potion" => self.use_throwable(i, held, Throwable::LingeringPotion, -20.0, 0.5),
            "wind_charge" => self.use_wind_charge(i),
            "bow" => {
                if !self.is_creative(i) && self.player_projectile(i, false).is_none() {
                    return UseResult::Fail;
                }
                self.mob_start_using_item(i, hand);
                UseResult::Consume
            }
            "crossbow" => self.use_crossbow(i, hand, held),
            "trident" => {
                if self.next_damage_will_break(held)
                    || self.trident_spin_strength(i, held) > 0.0 && !self.is_in_water_or_rain(i)
                {
                    return UseResult::Fail;
                }
                self.mob_start_using_item(i, hand);
                UseResult::Consume
            }
            "goat_horn" => {
                // `InstrumentItem.use`; every goat horn plays for seven seconds and does not wear.
                self.mob_start_using_item(i, hand);
                let (at, uid) = (self.entities[i].pos, self.entities[i].uid);
                self.game_event(GameEvent::InstrumentPlay, at, Context::of(Some(Source::Entity(uid)), None));
                let group = self.cooldown_group(held);
                if let Some(p) = self.living_mut(i).player.as_mut() {
                    p.cooldowns.add(&group, 140);
                }
                UseResult::Consume
            }
            "spyglass" => {
                self.mob_start_using_item(i, hand);
                UseResult::Consume
            }
            "writable_book" | "written_book" => {
                self.note(here, "opens a book, whose screen is not simulated");
                UseResult::Success
            }
            // `KnowledgeBookItem.use`: it teaches nothing if any of its recipes is not there.
            "knowledge_book" => {
                let ids: Vec<String> = match component(Some(held), "minecraft:recipes") {
                    Some(Nbt::List(l)) => l
                        .iter()
                        .filter_map(|v| if let Nbt::String(id) = v { Some(crate::living::full_id(id)) } else { None })
                        .collect(),
                    _ => Vec::new(),
                };
                self.hand_consume(1);
                let data = &self.p.data;
                let there = |id: &String| {
                    data.learnable.contains_key(id)
                        || data.recipes.iter().any(|r| r.id == *id)
                        || data.brewing.iter().any(|r| r.id == *id)
                };
                if ids.is_empty() || !ids.iter().all(there) {
                    return UseResult::Fail;
                }
                let uid = self.entities[i].uid;
                self.change_recipes(uid, &ids, true);
                UseResult::Success
            }
            // `PlaceOnFluidBlockItem.use`: over the block or still fluid it looks at.
            "lily_pad" | "frogspawn" => {
                let hit = self.player_pov_hit(i, PickFluid::SourceOnly);
                if hit.miss {
                    return self.item_use_components(i, hand, held);
                }
                let facing = self.actor_facing();
                self.block_item_use_on(hit.pos.above(), held, hit.dir, hit.loc, facing)
            }
            "firework_rocket" => self.use_firework_gliding(i, held),
            "fishing_rod" => self.use_fishing_rod(i, hand, held),
            "warped_fungus_on_a_stick" | "carrot_on_a_stick" => self.use_food_on_a_stick(i, hand, held),
            "ender_eye" => {
                let hit = self.player_pov_hit(i, PickFluid::None);
                if !hit.miss && self.p.info(self.get(hit.pos)).is_a("EndPortalFrameBlock") {
                    return UseResult::Pass;
                }
                self.mob_start_using_item(i, hand);
                self.note(here, "an ender eye finds no stronghold, as the simulator knows of no structures");
                UseResult::Consume
            }
            _ if id == "bundle" || id.ends_with("_bundle") => {
                self.mob_start_using_item(i, hand);
                UseResult::Success
            }
            "map" => {
                let player = self.entities[i].uid;
                self.use_empty_map(player, hand).into()
            }
            _ => self.item_use_components(i, hand, held),
        }
    }

    /// `Item.use`: what the item's components make of it.
    fn item_use_components(&mut self, i: usize, hand: Slot, held: &Stack) -> UseResult {
        if consumable(held) {
            return self.start_consuming(held);
        }
        if let Some(slot) = crate::mob::equipment::equippable_slot(&held.item).filter(|_| swappable(&held.item)) {
            return self.swap_with_equipment(i, hand, held, slot);
        }
        if self.item_component(held, "minecraft:blocks_attacks").is_some() || self.is_kinetic_weapon(held) {
            self.mob_start_using_item(i, hand);
            return UseResult::Consume;
        }
        UseResult::Pass
    }

    /// `Equippable.swapWithEquipmentSlot`.
    fn swap_with_equipment(&mut self, i: usize, hand: Slot, held: &Stack, slot: Slot) -> UseResult {
        if !self.living_can_use_slot(i, slot) || !self.equippable_allows(held, i) {
            return UseResult::Pass;
        }
        let worn = self.living(i).item(slot).cloned().filter(|s| s.count > 0);
        let creative = self.is_creative(i);
        let bound = worn.as_ref().is_some_and(|w| self.ench_has(w, "minecraft:prevent_armor_change"));
        if bound && !creative || worn.as_ref().is_some_and(|w| crate::mob::inventory::same_item_same_components(w, held)) {
            return UseResult::Fail;
        }
        let one = Stack { count: 1, ..held.clone() };
        if held.count <= 1 {
            let to_hand = match worn {
                Some(w) => Some(w),
                None => creative.then(|| held.clone()),
            };
            self.living_mut(i).equipment[hand as usize] = to_hand;
            self.put_on(i, slot, one);
        } else {
            self.player_consume(i, hand, 1);
            self.put_on(i, slot, one);
            if let Some(w) = worn {
                self.player_add_or_drop(i, w);
            }
        }
        UseResult::Success
    }

    /// `Player.setItemSlot`.
    fn put_on(&mut self, i: usize, slot: Slot, st: Stack) {
        let old = self.living_mut(i).equipment[slot as usize].replace(st.clone());
        self.living_on_equip_item(i, slot, old.as_ref(), Some(&st));
    }

    /// `BucketItem.use`: a filled bucket is emptied where the player looks and an empty one
    /// fills from the source it looks at. `content` is `None` for a bucket without a fluid.
    fn use_bucket(&mut self, i: usize, held: &Stack, content: Option<FluidKind>) -> UseResult {
        // `getFluidContext`.
        let hit = self.player_pov_hit(i, if held.item == "minecraft:bucket" { PickFluid::SourceOnly } else { PickFluid::None });
        if hit.miss {
            return UseResult::Pass;
        }
        let (pos, beside) = (hit.pos, hit.pos.offset(hit.dir));
        // `Level.mayInteract`.
        if !self.border.contains_block(pos) || !self.may_use_item_at(i, beside, hit.dir, held) {
            return UseResult::Fail;
        }
        if held.item == "minecraft:bucket" {
            let Some(filled) = self.pickup(pos) else { return UseResult::Fail };
            self.player_event(GameEvent::FluidPickup, pos, None);
            let filled = self.stack_of(filled);
            self.hand_fill(filled, true);
            return UseResult::Success;
        }
        let container = self.p.info(self.get(pos)).is_a("LiquidBlockContainer");
        let at = if container && content == Some(FluidKind::Water) { pos } else { beside };
        let mob_bucket = !matches!(held.item.as_str(), "minecraft:water_bucket" | "minecraft:lava_bucket");
        if let Some(kind) = content {
            let Some(poured) = self.empty_bucket(at, kind, Some((pos, hit.dir))) else { return UseResult::Fail };
            // `playEmptySound`: a mob bucket's makes no game event.
            if !mob_bucket && !self.evaporates(kind) {
                self.player_event(GameEvent::FluidPlace, poured, None);
            }
        }
        if mob_bucket {
            self.mob_bucket_spawn(held, at);
        }
        // `getEmptySuccessItem`: a creative player keeps the bucket it holds.
        if !self.is_creative(i) {
            let empty = self.stack_of("minecraft:bucket");
            self.hand_fill(empty, true);
        }
        UseResult::Success
    }

    /// `BottleItem.use`: fills with the dragon's breath of a cloud by the player, or with the water
    /// source it looks at.
    fn use_glass_bottle(&mut self, i: usize) -> UseResult {
        let area = crate::mob::sensing::inflate(&self.entities[i].aabb(), 2.0, 2.0, 2.0);
        let of_dragon = |o: Option<u64>| {
            let o = o.and_then(|u| self.index_of(u));
            o.is_some_and(|o| self.is_living(o) && self.living(o).id == "minecraft:ender_dragon")
        };
        let cloud = self
            .entities_in(&area, |e| e.alive && matches!(e.kind, EntityKind::AreaEffectCloud(_)) && of_dragon(e.owner))
            .first()
            .copied();
        let by = Some(self.actor_source());
        if let Some(c) = cloud {
            if let EntityKind::AreaEffectCloud(c) = &mut self.entities[c].kind {
                c.radius = (c.radius - 0.5).clamp(0.0, 32.0);
            }
            let at = self.entities[i].pos;
            self.game_event(GameEvent::FluidPickup, at, Context::of(by, None));
            let breath = self.stack_of("minecraft:dragon_breath");
            self.hand_fill(breath, true);
            return UseResult::Success;
        }
        let hit = self.player_pov_hit(i, PickFluid::SourceOnly);
        let water = !hit.miss && self.fluid_at(hit.pos).is_some_and(|f| f.kind == FluidKind::Water);
        if !water || !self.border.contains_block(hit.pos) {
            return UseResult::Pass;
        }
        self.game_event_at(GameEvent::FluidPickup, hit.pos, Context::of(by, None));
        let water = "{\"minecraft:potion_contents\":{potion:\"minecraft:water\"}}";
        let bottle = Stack { components: Some(water.into()), ..self.stack_of("minecraft:potion") };
        self.hand_fill(bottle, true);
        UseResult::Success
    }

    /// `BoatItem.use`: the boat goes where the player looks, water and lava included, unless an
    /// entity is at its eyes or the boat would not fit.
    fn use_boat(&mut self, i: usize, held: &Stack) -> UseResult {
        let hit = self.player_pov_hit(i, PickFluid::Any);
        if hit.miss {
            return UseResult::Pass;
        }
        let (x_rot, y_rot) = (self.living(i).x_rot, self.living(i).y_rot);
        let [x, _, z] = self.entities[i].pos;
        let eye = [x, self.eye_y(i), z];
        let v = view_vector(x_rot, y_rot).map(|c| c * 5.0);
        let b = self.entities[i].aabb();
        let area = std::array::from_fn(|k| {
            if k < 3 { b[k] + v[k].min(0.0) - 1.0 } else { b[k] + v[k - 3].max(0.0) + 1.0 }
        });
        let near = self.entities_in(&area, |_| true);
        // `getPickRadius` is 0 but for hurting projectiles' one.
        let in_the_way = near.into_iter().filter(|&j| j != i && self.pickable(j)).any(|j| {
            let grow = if crate::projectile::is_projectile(&self.entities[j]) { 1.0 } else { 0.0 };
            let b = self.entities[j].aabb();
            (0..3).all(|k| eye[k] >= b[k] - grow && eye[k] < b[k + 3] + grow)
        });
        if in_the_way {
            return UseResult::Pass;
        }
        // `getBoat` makes it and gives it the item's data, which may move it, before the look round.
        let l = hit.loc;
        let Some(boat) = self.summon_boat(&held.item, l, y_rot) else { return UseResult::Fail };
        let b = self.index_of(boat).expect("the new boat");
        self.apply_stack_config(b, held);
        self.boat_mut_at(b).y_rot = y_rot;
        // `noCollision(boat, boat.getBoundingBox())`: a boat also bumps into what can be pushed.
        let bb = self.entities[b].aabb();
        let ctx = CollCtx { bottom: bb[1], ..crate::projectile::empty_ctx() };
        let mut near = self.entities_in(&bb, |e| crate::entity::can_be_collided_with(e, None) || self.pushable(e));
        near.retain(|&j| j != b);
        if !self.colliders(&bb, &ctx).is_empty() || !near.is_empty() || !self.world_border().contains_box(&bb) {
            self.discard_new(&[boat]);
            return UseResult::Fail;
        }
        let uid = self.entities[i].uid;
        self.game_event(GameEvent::EntityPlace, l, Context::of(Some(Source::Entity(uid)), None));
        self.hand_consume(1);
        UseResult::Success
    }

    /// `SpawnEggItem.use`: a mob goes in the fluid source the player looks at; a click on a
    /// block was `useOn`'s.
    fn use_spawn_egg(&mut self, i: usize, held: &Stack) -> UseResult {
        let hit = self.player_pov_hit(i, PickFluid::SourceOnly);
        if hit.miss {
            return UseResult::Pass;
        }
        let Some(kind) = self.spawn_egg_type(held).filter(|k| self.type_can_spawn(k)) else { return UseResult::Fail };
        if !self.p.info(self.get(hit.pos)).is_a("LiquidBlock") {
            return UseResult::Pass;
        }
        if !self.border.contains_block(hit.pos) || !self.may_use_item_at(i, hit.pos, hit.dir, held) {
            return UseResult::Fail;
        }
        self.spawn_egg_mob(&kind, held, hit.pos, false, false)
    }

    /// `Projectile.spawnProjectileFromRotation` for player `i`'s new projectile `k`.
    fn shoot_from_player(&mut self, i: usize, k: usize, item: &Stack, y_offset: f32, power: f32) {
        let (x_rot, y_rot) = (self.living(i).x_rot, self.living(i).y_rot);
        self.shoot_from_rotation(k, i, x_rot, y_rot, y_offset, power, 1.0);
        self.projectile_spawned(k, item);
        let at = self.entities[i].block_pos();
        self.chance(at, "a player throws something whose spread is drawn by chance");
    }

    /// The `use` of a `ThrowableItemProjectile`'s item.
    fn use_throwable(&mut self, i: usize, held: &Stack, what: Throwable, y_offset: f32, power: f32) -> UseResult {
        // RANDOM: 0.4F / (level.getRandom().nextFloat() * 0.4F + 0.8F), the throw's pitch.
        self.random.next_float();
        let k = self.new_thrown(i, what, Stack { count: 1, ..held.clone() });
        self.shoot_from_player(i, k, held, y_offset, power);
        self.hand_consume(1);
        UseResult::Success
    }

    /// `WindChargeItem.use`: from the player's eyes; its sound is drawn after the throw.
    fn use_wind_charge(&mut self, i: usize) -> UseResult {
        let [x, _, z] = self.entities[i].pos;
        let at = [x, self.eye_y(i), z];
        let kind = EntityKind::WindCharge { acceleration: 0.0, no_deflect: 5, breeze: false };
        let k = self.add_entity(kind, at, [0.0; 3]);
        self.set_projectile_owner(k, Some(i));
        let st = self.stack_of("minecraft:wind_charge");
        self.shoot_from_player(i, k, &st, 0.0, 1.5);
        // RANDOM: 0.4F / (level.getRandom().nextFloat() * 0.4F + 0.8F), the throw's pitch.
        self.random.next_float();
        self.hand_consume(1);
        UseResult::Success
    }

    // Bows, crossbows and tridents.

    /// `Player.getProjectile(weapon)`: what the weapon would shoot, and the inventory slot it is
    /// in; a creative player without any has a plain arrow of no slot.
    pub(crate) fn player_projectile(&self, i: usize, crossbow: bool) -> Option<(Option<usize>, Stack)> {
        // `ProjectileWeaponItem.getHeldProjectile`: a crossbow takes held rockets too.
        let selected = self.player_state(i).map_or(0, |p| p.inventory.selected);
        for (slot, at) in [(Slot::OffHand, 40), (Slot::MainHand, selected)] {
            if let Some(s) = self.living(i).item(slot).filter(|s| s.count > 0)
                && (is_arrow_item(&s.item) || crossbow && s.item == "minecraft:firework_rocket")
            {
                return Some((Some(at), s.clone()));
            }
        }
        (0..43)
            .find_map(|k| self.inv_get(i, k).filter(|s| s.count > 0 && is_arrow_item(&s.item)).map(|s| (Some(k), s)))
            .or_else(|| self.is_creative(i).then(|| (None, self.stack_of("minecraft:arrow"))))
    }

    /// `CrossbowItem.use`: a charged crossbow shoots, else it starts to charge if there is
    /// something to load.
    fn use_crossbow(&mut self, i: usize, hand: Slot, held: &Stack) -> UseResult {
        if crossbow_charged(held) {
            let mut weapon = held.clone();
            let projectiles = crate::shooter::charged_projectiles(&weapon);
            crate::mob::using::set_crossbow_charged(&mut weapon, false);
            self.living_mut(i).equipment[hand as usize] = Some(weapon);
            // `getShootingPower`.
            let rocket = projectiles.iter().any(|p| p.item == "minecraft:firework_rocket");
            let power = if rocket { 1.6 } else { 3.15 };
            self.weapon_shoot(i, hand, &projectiles, power, 1.0, true, Aim::Crossbow(None));
            // `performShooting` asks the weapon after it has worn.
            self.award_used_left(i, hand);
            return UseResult::Consume;
        }
        if self.player_projectile(i, true).is_none() {
            return UseResult::Fail;
        }
        self.mob_start_using_item(i, hand);
        UseResult::Consume
    }

    /// `ItemStack.releaseUsing` for player `i`, letting go of `held` after `time` ticks. A
    /// crossbow loads while it is used and does nothing here.
    pub(crate) fn player_release_using(&mut self, i: usize, hand: Slot, held: &Stack, time: i32) {
        let released = match held.item.as_str() {
            "minecraft:bow" => self.release_bow(i, hand, held, time),
            "minecraft:trident" => self.release_trident(i, hand, held, time),
            "minecraft:crossbow" => {
                // RANDOM: the charge time is worked out again, `getPowerForTime`.
                let full = time >= crossbow_charge_duration(self, i, Some(held));
                let charged = component(Some(held), "minecraft:charged_projectiles");
                full && matches!(charged, Some(Nbt::List(l)) if !l.is_empty())
            }
            _ => false,
        };
        if released {
            if held.item != "minecraft:crossbow" {
                self.award_used(i, &held.item);
            }
            self.after_use_side_effects(i, hand, held);
        }
    }

    /// `BowItem.releaseUsing`: whether it shot.
    fn release_bow(&mut self, i: usize, hand: Slot, bow: &Stack, time: i32) -> bool {
        if self.player_projectile(i, false).is_none() {
            return false;
        }
        let pow = bow_power(time);
        if (pow as f64) < 0.1 {
            return false;
        }
        let drawn = self.draw_projectiles(i, bow, false);
        if !drawn.is_empty() {
            self.weapon_shoot(i, hand, &drawn, pow * 3.0, 1.0, pow == 1.0, Aim::Rotation);
        }
        // RANDOM: 1.0F / (level.getRandom().nextFloat() * 0.4F + 1.2F) + pow * 0.5F, the pitch.
        self.random.next_float();
        true
    }

    /// `ItemStack.nextDamageWillBreak`.
    pub(crate) fn next_damage_will_break(&self, st: &Stack) -> bool {
        let max = self.max_damage(&st);
        crate::mob::equipment::damageable(self, st) && self.damage_value(st) >= max - 1
    }

    /// `EnchantmentHelper.getTridentSpinAttackStrength` (riptide).
    fn trident_spin_strength(&mut self, i: usize, st: &Stack) -> f32 {
        self.ench_unfiltered(st, "minecraft:trident_spin_attack_strength", i, 0.0).max(0.0)
    }

    /// `TridentItem.releaseUsing`: thrown after half a second, or with riptide in water or rain
    /// the player is flung along with it. Whether it went.
    fn release_trident(&mut self, i: usize, hand: Slot, held: &Stack, time: i32) -> bool {
        if time < 10 {
            return false;
        }
        let spin = self.trident_spin_strength(i, held);
        if spin > 0.0 && (!self.is_in_water_or_rain(i) || self.entities[i].vehicle.is_some())
            || self.next_damage_will_break(held)
        {
            return false;
        }
        // `hurtWithoutBreaking(1, player)`.
        let mut worn = held.clone();
        let at = self.entities[i].pos;
        let wears = crate::mob::equipment::damageable(self, held) && !self.is_creative(i);
        let amount = if wears { self.ench_durability_change(held, 1, at) } else { 0 };
        let max = self.max_damage(&held);
        if amount != 0 {
            let d = (self.damage_value(held) + amount).min(max - 1);
            self.set_damage_value(&mut worn, d);
            self.living_mut(i).equipment[hand as usize] = Some(worn.clone());
        }
        if spin == 0.0 {
            // `consumeAndReturn(1, player)`.
            let thrown = Stack { count: 1, ..worn };
            self.player_consume(i, hand, 1);
            let k = self.new_trident(i, thrown.clone());
            self.shoot_from_player(i, k, &thrown, 0.0, 2.5);
            if self.is_creative(i)
                && let EntityKind::Arrow { pickup, .. } = &mut self.entities[k].kind
            {
                *pickup = Pickup::CreativeOnly;
            }
            return true;
        }
        // The push is worked out in floats.
        let (x_rot, y_rot) = (self.living(i).x_rot, self.living(i).y_rot);
        let r = std::f32::consts::PI / 180.0;
        let (sin, cos) = (crate::placing::sin, crate::placing::cos);
        let xd = -sin((y_rot * r) as f64) * cos((x_rot * r) as f64);
        let yd = -sin((x_rot * r) as f64);
        let zd = cos((y_rot * r) as f64) * cos((x_rot * r) as f64);
        let dist = (xd * xd + yd * yd + zd * zd).sqrt();
        let push = [xd, yd, zd].map(|c| (c * (spin / dist)) as f64);
        self.entity_push_by(i, push);
        // `startAutoSpinAttack(20, 8.0F, itemStack)`.
        if let Some(p) = self.living_mut(i).player.as_mut() {
            p.spin_attack = Some((20, 8.0, worn));
        }
        self.player_remove_shoulder_entities(i);
        if self.entities[i].on_ground {
            self.entity_move(i, [0.0, 1.1999999f32 as f64, 0.0]);
        }
        true
    }

    /// `BundleItem.dropContent`: throws the first stack out of the bundle in `hand`.
    pub(crate) fn drop_from_bundle(&mut self, i: usize, hand: Slot) {
        const KEY: &str = "minecraft:bundle_contents";
        let Some(mut bundle) = self.living(i).item(hand).cloned() else { return };
        let Some(Nbt::List(mut items)) = crate::loot::component(&bundle, KEY).filter(|l| matches!(l, Nbt::List(l) if !l.is_empty()))
        else {
            return;
        };
        let first = self.contained_stack(&items.remove(0));
        let id = bundle.item.clone();
        crate::bundle::set_saved_contents(&mut bundle, items);
        self.living_mut(i).equipment[hand as usize] = Some(bundle);
        if let Some(st) = first {
            self.bundle_sound();
            self.player_drop(i, st, true);
            self.bundle_sound();
            self.award_used(i, &id);
        }
    }

    // Eating and drinking.

    /// `Consumable.onConsume` when player `i` has eaten or drunk the stack in `hand`, then what
    /// the item leaves behind and its cooldown (`applyAfterUseComponentSideEffects`).
    pub(crate) fn player_finish_consuming(&mut self, i: usize, hand: Slot) {
        let Some(st) = self.living(i).item(hand).cloned() else { return };
        let id = st.item.trim_start_matches("minecraft:").to_string();
        let drink = matches!(id.as_str(), "potion" | "milk_bucket" | "ominous_bottle" | "honey_bottle");
        self.consume_sounds(i, drink, 16);
        self.award_used(i, &st.item);
        if let Some((nutrition, saturation)) = food_of(&st.item) {
            let r = &mut self.entities[i].random;
            // RANDOM: `FoodProperties.onConsume`: random.triangle(1.0F, 0.4F), the eating pitch.
            r.triangle_f(1.0, 0.4);
            // RANDOM: Mth.randomBetween(random, 0.9F, 1.0F), the burp's pitch.
            r.next_float();
            self.player_eat(i, nutrition, saturation);
        }
        self.consume_effects(i, &st, &id);
        self.entity_event(i, if drink { GameEvent::Drink } else { GameEvent::Eat }, None);
        self.player_consume(i, hand, 1);
        self.after_use_side_effects(i, hand, &st);
    }

    /// `Consumable.emitParticlesAndSounds`, on the user's generator: only food has particles.
    pub(crate) fn consume_sounds(&mut self, i: usize, drink: bool, particles: i32) {
        let r = &mut self.entities[i].random;
        if drink {
            // RANDOM: `Mth.randomBetween(random, 0.9F, 1.0F)`, the drinking pitch.
            r.next_float();
            return;
        }
        for _ in 0..particles * 4 {
            // RANDOM: `LivingEntity.spawnItemParticles`: four `nextFloat`s for each.
            r.next_float();
        }
        // RANDOM: `random.nextBoolean() ? 0.5F : 1.0F`, the eating volume.
        r.next_bool();
        // RANDOM: `random.triangle(1.0F, 0.2F)`, the eating pitch.
        r.triangle_f(1.0, 0.2);
    }

    /// The effects of the item `st`: its potion's, stew's or bottle's, then its own
    /// `onConsumeEffects`.
    fn consume_effects(&mut self, i: usize, st: &Stack, id: &str) {
        match id {
            "potion" => {
                // `PotionContents.applyToLivingEntity`.
                let scale = crate::shooter::potion_duration_scale(st);
                for mut e in crate::shooter::potion_effects(st) {
                    if crate::living::tables::EFFECTS.iter().any(|x| x.id == e.id && x.instantaneous) {
                        self.instantaneous_effect(Some(i), Some(i), i, e.id, e.amplifier, 1.0);
                    } else {
                        // `withScaledDuration`.
                        if e.duration != -1 {
                            e.duration = ((e.duration as f32 * scale).floor() as i32).max(1);
                        }
                        self.living_add_effect(i, e);
                    }
                }
            }
            "suspicious_stew" => {
                let uid = self.entities[i].uid;
                for (effect, duration) in crate::mob::kinds::fox::stew_effects(st) {
                    self.add_effect(uid, &effect, duration, 0);
                }
            }
            "ominous_bottle" => {
                // `OminousBottleAmplifier.onConsume`.
                let amplifier = match crate::loot::component(st, "minecraft:ominous_bottle_amplifier") {
                    Some(Nbt::Int(n)) => n,
                    Some(Nbt::Byte(n)) => n as i32,
                    _ => 0,
                };
                let mut e = EffectInstance::new("minecraft:bad_omen", 120000, amplifier);
                e.visible = false;
                self.living_add_effect(i, e);
            }
            "milk_bucket" => {
                self.living_remove_all_effects(i);
            }
            "honey_bottle" => {
                self.living_remove_effect(i, "minecraft:poison");
            }
            "chorus_fruit" => {
                self.consume_teleport_randomly(i);
            }
            _ => {
                if let Some((probability, effects)) = crate::mob::kinds::fox::food_effects(id) {
                    // RANDOM: `user.getRandom().nextFloat() >= this.probability`.
                    if self.entities[i].random.next_float() < probability {
                        for &(effect, duration, amplifier) in effects {
                            self.living_add_effect(i, EffectInstance::new(effect, duration, amplifier));
                        }
                    }
                }
            }
        }
    }
}

/// `Equippable.swappable`: heads, carved pumpkins and shields stay in the hand.
fn swappable(item: &str) -> bool {
    !(item == "minecraft:carved_pumpkin"
        || item == "minecraft:shield"
        || item.ends_with("_skull")
        || item.ends_with("_head"))
}

#[cfg(test)]
mod tests {
    use crate::{PlayerOptions, Rules, Sim};
    use rdk_core::data::GameData;
    use std::sync::Arc;

    /// `Consumable.emitParticlesAndSounds`: a drink draws its pitch alone, and food its particles,
    /// then its volume and its pitch.
    #[test]
    fn a_drink_draws_one_number_and_food_its_particles_first() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = Arc::new(GameData::from_json(&text).expect("game data"));
        let rules = Rules::detect(&data);
        let mut sim = Sim::new(data, rules);
        let player = sim.add_player([0.5, 1.0, 0.5], &PlayerOptions::default());
        let i = sim.index_of(player).expect("the player");

        let mut want = sim.entities[i].random.clone();
        sim.consume_sounds(i, true, 5);
        want.next_float();
        assert_eq!(sim.entities[i].random.clone().next_long(), want.clone().next_long());

        sim.consume_sounds(i, false, 5);
        for _ in 0..20 {
            want.next_float();
        }
        want.next_bool();
        want.triangle_f(1.0, 0.2);
        assert_eq!(sim.entities[i].random.next_long(), want.next_long());
    }
}

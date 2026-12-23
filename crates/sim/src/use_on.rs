//! What an item does to the block it is used on once the block passes the click on:
//! `ItemStack.useOn` and each item class's `useOn`. The bench player and player entities share it.

use crate::Sim;
use crate::actor::UseResult;
use crate::entity::EntityKind;
use crate::held::{component, edit_components, water_potion};
use crate::level::{UPDATE_LIMIT, flag};
use crate::living::{LivingOptions, Slot};
use crate::mob::SpawnReason;
use crate::mob::item_spawn::FromItem;
use crate::placing::{Click, Ctx};
use crate::vibration::{Context, GameEvent};
use crate::world::Stack;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt, to_snbt};
use rdk_core::{Dir, Pos};

/// The items that are `SolidBucketItem`s, with the block they hold.
const POWDER_SNOW_BUCKET: &str = "minecraft:powder_snow_bucket";

impl Sim {
    /// The click `UseOnContext` holds: with a player entity's own view angles, or with the bench
    /// player's, who looks straight toward `facing`.
    pub(crate) fn use_click(&self, pos: Pos, face: Dir, hit: [f64; 3], facing: Dir) -> Click {
        let sneak = self.actor_sneaks();
        Click { clicked: pos, face, hit, look: facing, pitch: 0.0, sneak, supported: true, rot: self.actor_rotation() }
    }

    /// `ItemStack.useOn` for the acting player's stack `held`. A creative player's stack keeps its
    /// count (`ServerPlayerGameMode.useItemOn`), so `shrink` is written as `consume` here.
    pub(crate) fn item_use_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        let id = held.item.trim_start_matches("minecraft:");
        match id {
            // `BoneMealItem.useOn`.
            "bone_meal" => {
                let used = self.bone_meal_use_on(pos, face);
                if used {
                    self.hand_consume(1);
                }
                return used.into();
            }
            "honeycomb" => {
                let used = self.honeycomb_use_on(pos, Some(self.actor_source()));
                if used {
                    self.hand_consume(1);
                }
                return used.into();
            }
            "flint_and_steel" => return self.flint_use_on(pos, face),
            "fire_charge" => return self.fire_charge_use_on(pos, face),
            "firework_rocket" => return self.firework_use_on(held, face, hit),
            "end_crystal" => return self.end_crystal_use_on(pos),
            "ender_eye" => return self.ender_eye_use_on(pos),
            "armor_stand" => return self.armor_stand_use_on(pos, held, face, hit, facing),
            "brush" => return self.use_brush_on(),
            "shears" => return self.shears_use_on(pos),
            "potion" => return self.potion_use_on(pos, held, face),
            "compass" => return self.compass_use_on(pos, held),
            "debug_stick" => return self.debug_stick_use_on(pos, held),
            // `PlaceOnWaterBlockItem.useOn`.
            "lily_pad" | "frogspawn" => return UseResult::Pass,
            // `MapItem.useOn`.
            "filled_map" => {
                if self.p.info(self.get(pos)).has_tag("minecraft:banners") {
                    return if self.map_toggle_banner(held, pos) == Some(false) {
                        UseResult::Fail
                    } else {
                        UseResult::Success
                    };
                }
                return UseResult::Pass;
            }
            _ => {}
        }
        if id.ends_with("minecart") {
            let used = self.use_minecart_stack(pos, held);
            if used {
                let below = self.get(pos.below());
                self.player_event(GameEvent::EntityPlace, pos, Some(below));
                self.hand_consume(1);
            }
            return if used { UseResult::Success } else { UseResult::Fail };
        }
        if id.ends_with("_spawn_egg") {
            return self.spawn_egg_use_on(pos, held, face);
        }
        if let Some(used) = self.attached_item_use_on(pos, held, face, hit, facing) {
            return used;
        }
        for (tag, transform) in [
            ("minecraft:axes", Sim::axe_transform as fn(&Sim, Pos, StateId, Dir) -> Option<Transform>),
            ("minecraft:shovels", Sim::shovel_transform),
            ("minecraft:hoes", Sim::hoe_transform),
        ] {
            if self.held_tagged(Some(held), tag) {
                return self.transform_block(pos, face, transform);
            }
        }
        if self.held_block(Some(held)).is_some() {
            return self.block_item_use_on(pos, held, face, hit, facing);
        }
        UseResult::Pass
    }

    // Blocks.

    /// `BlockItem.useOn`: the block is placed, or else a block item that is food is eaten.
    /// `SolidBucketItem.useOn` leaves an empty bucket.
    pub(crate) fn block_item_use_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        let click = self.use_click(pos, face, hit, facing);
        let result = self.block_item_place(held, &click);
        if result.consumes_action() {
            return result;
        }
        if crate::mob::using::consumable(held) {
            return self.start_consuming(held);
        }
        result
    }

    /// `BlockItem.place` with the acting player's stack.
    pub(crate) fn block_item_place(&mut self, held: &Stack, click: &Click) -> UseResult {
        let Some(block) = self.held_block(Some(held)) else { return UseResult::Fail };
        // `GameMasterBlockItem.getPlacementState`.
        if self.p.info(self.p.default_of(block)).is_a("GameMasterBlock") && !self.actor_game_master() {
            return UseResult::Fail;
        }
        if self.place_held_click(block, click, Some(held)).is_none() {
            return UseResult::Fail;
        }
        if held.item == POWDER_SNOW_BUCKET {
            self.hand_consume(1);
            if !self.actor_creative() {
                let empty = self.stack_of("minecraft:bucket");
                self.hand_set(Some(empty));
            }
        } else {
            self.hand_consume(1);
        }
        UseResult::Success
    }

    /// What `BlockItem.place` gives the block it put down before `setPlacedBy`: the state
    /// properties of the item's `BLOCK_STATE`, then its `BLOCK_ENTITY_DATA` and its other
    /// components in the block entity. Returns the state it has then.
    pub(crate) fn apply_item_to_placed(&mut self, pos: Pos, placed: StateId, held: &Stack) -> StateId {
        let comps = match held.components.as_deref().and_then(|c| from_snbt(c).ok()) {
            Some(Nbt::Compound(m)) => m,
            _ => return placed,
        };
        let mut s = placed;
        // `updateBlockStateFromTag`.
        if let Some(Nbt::Compound(props)) = comps.get("minecraft:block_state") {
            for (k, v) in props {
                if let Nbt::String(v) = v
                    && self.p.data.get(s, k).is_some()
                {
                    s = self.p.data.with(s, k, v);
                }
            }
            if s != placed {
                self.set_block(pos, s, flag::CLIENTS);
            }
        }
        if self.bes.get(pos).is_none() {
            return s;
        }
        // `updateCustomBlockEntityTag`: only data of the same block entity type, and the types of `BlockEntityType.OP_ONLY_CUSTOM_DATA` need an
        // operator.
        let info = self.p.info(s);
        let op_only = info.is_a("CommandBlock")
            || info.is_a("LecternBlock")
            || info.is_a("SignBlock")
            || info.is_a("SpawnerBlock")
            || info.is_a("TrialSpawnerBlock");
        if let Some(Nbt::Compound(data)) = comps.get("minecraft:block_entity_data")
            && !info.is_a("SignBlock")
            && matches!(data.get("id"), Some(Nbt::String(id)) if *id == self.block_entity_type(s))
            && (!op_only || self.actor_game_master())
        {
            // `TypedEntityData.loadInto`: merged into all that the new block entity saves, and
            // loaded only when that changes something.
            let old = self.bes.get(pos).map(|be| self.saved_block_entity_data(be, s)).unwrap_or_default();
            let mut tag = Nbt::Compound(old.clone());
            crate::commands::merge_into(&mut tag, &Nbt::Compound(data.clone()));
            let Nbt::Compound(mut tag) = tag else { return s };
            tag.remove("id");
            tag.remove("components");
            let record = data.contains_key("RecordItem");
            if tag.iter().any(|(k, v)| old.get(k) != Some(v)) {
                self.load_block_entity_placed(pos, tag);
            }
            // `JukeboxBlock.setPlacedBy`.
            if record && self.p.info(s).is_a("JukeboxBlock") {
                s = self.p.data.with(s, "has_record", "true");
                self.set_block(pos, s, flag::CLIENTS);
            }
        }
        // `updateBlockEntityComponents`: `applyComponentsFromItemStack`, then `setChanged`.
        self.block_entity_take_components(pos, &comps);
        self.block_entity_changed(pos);
        s
    }

    /// `BlockEntity.applyImplicitComponents` of the block entity at `pos`.
    fn block_entity_take_components(&mut self, pos: Pos, comps: &std::collections::HashMap<String, Nbt>) {
        let get = |k: &str| comps.get(&format!("minecraft:{k}"));
        if let Some(Nbt::List(list)) = get("container") {
            let stacks: Vec<(i32, Stack)> = list
                .iter()
                .filter_map(|e| {
                    let Nbt::Compound(m) = e else { return None };
                    Some((crate::spawner::nbt_int(m.get("slot")?)?, self.contained_stack(m.get("item")?)?))
                })
                .collect();
            let container = matches!(self.bes.get(pos).map(|b| &b.data), Some(crate::world::Data::Container(_)));
            for (slot, st) in stacks {
                if container {
                    if let Some(crate::world::Data::Container(inv)) = self.bes.get_mut(pos).map(|b| &mut b.data)
                        && let Some(x) = inv.items.get_mut(slot as usize)
                    {
                        *x = Some(st);
                    }
                } else if self.p.info(self.get(pos)).is_a("DecoratedPotBlock") {
                    self.set_be_tag(pos, "item", Some(crate::held::stack_to_nbt(&st)));
                } else {
                    self.put_in_slot(pos, slot, Some(&st));
                }
            }
        }
        // `RandomizableContainer`'s `CONTAINER_LOOT`.
        if let Some(Nbt::Compound(m)) = get("container_loot") {
            self.set_be_tag(pos, "LootTable", m.get("loot_table").cloned());
            self.set_be_tag(pos, "LootTableSeed", Some(m.get("seed").cloned().unwrap_or(Nbt::Long(0))));
        }
        if let Some(name) = get("custom_name") {
            self.set_be_name(pos, Some(name.clone()));
        }
        for (component, tag) in [
            ("lock", "lock"),
            ("bees", "bees"),
            ("pot_decorations", "sherds"),
            ("banner_patterns", "patterns"),
            ("note_block_sound", "note_block_sound"),
            ("profile", "profile"),
        ] {
            if let Some(v) = get(component) {
                self.set_be_tag(pos, tag, Some(v.clone()));
            }
        }
    }

    /// `Consumable.startConsuming`: the player starts to eat or drink, if it may eat now.
    pub(crate) fn start_consuming(&mut self, held: &Stack) -> UseResult {
        let (Some(a), Some(i)) = (self.acting, self.actor()) else { return UseResult::Fail };
        // `canConsume`: `Player.canEat(food.canAlwaysEat())` for food.
        if crate::mob::using::needs_hunger(held) && !self.actor_hungry() {
            return UseResult::Fail;
        }
        self.mob_start_using_item(i, a.hand);
        UseResult::Consume
    }

    // Tools.

    /// `BlockTransformer.transformBlock` of an axe, a shovel or a hoe, whose rules `rule` holds:
    /// what falls out, one point of wear, the new block and its game event.
    fn transform_block(
        &mut self,
        pos: Pos,
        face: Dir,
        rule: fn(&Sim, Pos, StateId, Dir) -> Option<Transform>,
    ) -> UseResult {
        // `playerHasBlockingItemUseIntent`: a shield in the off hand goes up instead.
        if let Some(i) = self.actor()
            && !self.actor_off_hand()
            && !self.actor_sneaks()
            && self
                .living(i)
                .item(Slot::OffHand)
                .is_some_and(|s| s.count > 0 && self.item_component(s, "minecraft:blocks_attacks").is_some())
        {
            return UseResult::Pass;
        }
        let old = self.get(pos);
        let Some(t) = rule(self, pos, old, face) else { return UseResult::Pass };
        let new = if t.reshape { self.update_from_neighbour_shapes(t.state, pos) } else { t.state };
        if let Some(item) = t.drop {
            let st = self.stack_of(item);
            self.pop_resource_from_face(pos, face, st);
        }
        self.hand_hurt(1);
        self.set_block(pos, new, flag::ALL | flag::IMMEDIATE);
        self.player_event(GameEvent::BlockChange, pos, Some(new));
        if self.p.info(old).is_a("CopperChestBlock") && self.p.data.get(old, "type").is_some_and(|t| t != "single") {
            let other = pos.offset(self.chest_partner_dir(old));
            self.player_event(GameEvent::BlockChange, other, Some(self.get(other)));
        }
        UseResult::Success
    }

    /// `BlockTransformers.SHOVEL`: a dirt path, under air and not from below.
    fn shovel_transform(&self, pos: Pos, s: StateId, face: Dir) -> Option<Transform> {
        (face != Dir::Down
            && self.p.info(s).has_tag("minecraft:turns_into_dirt_path")
            && self.is_air(self.get(pos.above())))
        .then(|| self.transform_to("minecraft:dirt_path"))?
    }

    /// `BlockTransformers.HOE`: farmland, or dirt from coarse dirt, under air and not from below;
    /// dirt from rooted dirt anywhere, with its roots out of the face clicked.
    fn hoe_transform(&self, pos: Pos, s: StateId, face: Dir) -> Option<Transform> {
        let info = self.p.info(s);
        if face != Dir::Down && self.is_air(self.get(pos.above())) {
            if info.has_tag("minecraft:turns_into_farmland") {
                return self.transform_to("minecraft:farmland");
            }
            if info.id == "minecraft:coarse_dirt" {
                return self.transform_to("minecraft:dirt");
            }
        }
        if info.id == "minecraft:rooted_dirt" {
            // The `till_rooted_dirt` loot table gives one and draws nothing.
            let t = self.transform_to("minecraft:dirt")?;
            return Some(Transform { drop: Some("minecraft:hanging_roots"), ..t });
        }
        None
    }

    /// `BlockTransformers.AXE`: bark comes off, then copper goes a stage back, then wax comes off.
    /// Copper doors and chests do not take a shape from their neighbours.
    fn axe_transform(&self, _pos: Pos, s: StateId, _face: Dir) -> Option<Transform> {
        let info = self.p.info(s);
        let name = info.id.trim_start_matches("minecraft:");
        let bark = ["_log", "_wood", "_stem", "_hyphae"].iter().any(|e| name.ends_with(e)) || name == "bamboo_block";
        if bark && let Some(b) = self.p.data.block_index(&format!("minecraft:stripped_{name}")) {
            return Some(Transform { state: self.with_properties_of(b, s), reshape: true, drop: None });
        }
        let state = self.copper_previous(s).or_else(|| self.wax_off(s).map(|b| self.with_properties_of(b, s)))?;
        let reshape = !info.is_a("DoorBlock") && !info.is_a("CopperChestBlock");
        Some(Transform { state, reshape, drop: None })
    }

    fn transform_to(&self, id: &str) -> Option<Transform> {
        let state = self.p.default_of(self.p.data.block_index(id)?);
        Some(Transform { state, reshape: true, drop: None })
    }

    /// `Block.popResourceFromFace`: the item pops out of the middle of a face.
    pub(crate) fn pop_resource_from_face(&mut self, pos: Pos, face: Dir, st: Stack) {
        let v = face.vec();
        let step = [v.x as f64, v.y as f64, v.z as f64];
        let half = 0.25f32 as f64 / 2.0;
        // RANDOM: `Mth.nextDouble(random, -0.25, 0.25)` for each axis along the face.
        let mut at = [pos.x as f64, pos.y as f64, pos.z as f64];
        for k in 0..3 {
            at[k] +=
                0.5 + if step[k] == 0.0 { -0.25 + self.random.next_double() * 0.5 } else { step[k] * (0.5 + half) };
        }
        at[1] -= half;
        // RANDOM: `Mth.nextDouble(random, -0.1, 0.1)` for x and z, `(0.0, 0.1)` for y.
        let vx = if step[0] == 0.0 { -0.1 + self.random.next_double() * 0.2 } else { step[0] * 0.1 };
        let vy = if step[1] == 0.0 { self.random.next_double() * 0.1 } else { step[1] * 0.1 + 0.1 };
        let vz = if step[2] == 0.0 { -0.1 + self.random.next_double() * 0.2 } else { step[2] * 0.1 };
        self.chance(pos, "a dropped item appears at a place drawn by chance");
        if st.count == 0 || !self.rule_on("block_drops", true) {
            return;
        }
        let i = self.spawn_item_moving(at, st, [vx, vy, vz]);
        if let EntityKind::Item { pickup_delay, .. } = &mut self.entities[i].kind {
            *pickup_delay = 10;
        }
    }

    /// `ShearsItem.useOn`: a growing plant's tip stops growing.
    fn shears_use_on(&mut self, pos: Pos) -> UseResult {
        let s = self.get(pos);
        if !self.p.info(s).is_a("GrowingPlantHeadBlock") || self.p.data.get(s, "age") == Some("25") {
            return UseResult::Pass;
        }
        let grown = self.p.data.with(s, "age", "25");
        self.set_block(pos, grown, flag::ALL);
        self.player_event(GameEvent::BlockChange, pos, Some(grown));
        self.hand_hurt(1);
        UseResult::Success
    }

    // Fire.

    /// `CampfireBlock.canLight`, `CandleBlock.canLight` or `CandleCakeBlock.canLight`.
    pub(crate) fn can_light(&self, s: StateId) -> bool {
        let info = self.p.info(s);
        let off = |k: &str| self.p.data.get(s, k) == Some("false");
        (info.has_tag("minecraft:campfires") || info.has_tag("minecraft:candles")) && off("lit") && off("waterlogged")
            || info.has_tag("minecraft:candle_cakes") && off("lit")
    }

    /// `FlintAndSteelItem.useOn`: lights a campfire or candle, or fire against the face clicked.
    fn flint_use_on(&mut self, pos: Pos, face: Dir) -> UseResult {
        let s = self.get(pos);
        if self.can_light(s) {
            // RANDOM: the sound's pitch, `level.getRandom().nextFloat() * 0.4F + 0.8F`.
            self.random.next_float();
            self.set_block(pos, self.p.data.with(s, "lit", "true"), flag::ALL | flag::IMMEDIATE);
            self.player_event(GameEvent::BlockChange, pos, None);
            self.hand_hurt(1);
            return UseResult::Success;
        }
        let at = pos.offset(face);
        if !self.fire_can_be_placed(at, true) {
            return UseResult::Fail;
        }
        // RANDOM: the sound's pitch, `level.getRandom().nextFloat() * 0.4F + 0.8F`.
        self.random.next_float();
        if let Some(fire) = self.fire_state(at) {
            self.set_block(at, fire, flag::ALL | flag::IMMEDIATE);
        }
        self.player_event(GameEvent::BlockPlace, pos, None);
        self.hand_hurt(1);
        UseResult::Success
    }

    /// `FireChargeItem.useOn`.
    fn fire_charge_use_on(&mut self, pos: Pos, face: Dir) -> UseResult {
        let s = self.get(pos);
        let light = self.can_light(s);
        let at = if light { pos } else { pos.offset(face) };
        if !light && !self.fire_can_be_placed(at, true) {
            return UseResult::Fail;
        }
        // RANDOM: the sound's pitch, `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
        self.random.next_float();
        self.random.next_float();
        if light {
            self.set_block(at, self.p.data.with(s, "lit", "true"), flag::ALL);
            self.player_event(GameEvent::BlockChange, at, None);
        } else {
            if let Some(fire) = self.fire_state(at) {
                self.set_block(at, fire, flag::ALL);
            }
            self.player_event(GameEvent::BlockPlace, at, None);
        }
        self.hand_consume(1);
        UseResult::Success
    }

    // Entities.

    /// `FireworkRocketItem.useOn`: a rocket goes off a little out from the face clicked. (A player
    /// gliding keeps it.)
    fn firework_use_on(&mut self, held: &Stack, face: Dir, hit: [f64; 3]) -> UseResult {
        if self.actor().is_some_and(|p| self.is_gliding(p)) {
            return UseResult::Pass;
        }
        let v = face.vec();
        let at = [hit[0] + v.x as f64 * 0.15, hit[1] + v.y as f64 * 0.15, hit[2] + v.z as f64 * 0.15];
        let i = self.new_firework(held.clone(), at);
        if let EntityKind::Firework { at_angle, .. } = &mut self.entities[i].kind {
            *at_angle = false;
        }
        if let Some(owner) = self.actor() {
            self.set_projectile_owner(i, Some(owner));
        }
        self.projectile_spawned(i, held);
        self.hand_consume(1);
        UseResult::Success
    }

    /// `EndCrystalItem.useOn`: on obsidian or bedrock with two empty blocks above.
    fn end_crystal_use_on(&mut self, pos: Pos) -> UseResult {
        let id = self.p.info(self.get(pos)).id.as_str();
        if id != "minecraft:obsidian" && id != "minecraft:bedrock" {
            return UseResult::Fail;
        }
        let above = pos.above();
        let (x, y, z) = (above.x as f64, above.y as f64, above.z as f64);
        let room = [x, y, z, x + 1.0, y + 2.0, z + 1.0];
        if !self.is_air(self.get(above)) || self.any_entity_in(&room) {
            return UseResult::Fail;
        }
        let uid = self.summon_end_crystal([x + 0.5, y, z + 0.5]);
        if let Some(i) = self.index_of(uid)
            && let EntityKind::EndCrystal { show_bottom, .. } = &mut self.entities[i].kind
        {
            *show_bottom = false;
        }
        self.player_event(GameEvent::EntityPlace, above, None);
        self.dragon_fight_try_respawn();
        self.hand_consume(1);
        UseResult::Success
    }

    /// `!level.getEntities(null, box).isEmpty()`: anything but a spectator.
    fn any_entity_in(&self, area: &[f64; 6]) -> bool {
        self.entities_in(area, |_| true).into_iter().any(|j| !self.is_spectator(j))
    }

    /// `EnderEyeItem.useOn`: an eye goes in an end portal frame, and the last one opens the portal.
    fn ender_eye_use_on(&mut self, pos: Pos) -> UseResult {
        let s = self.get(pos);
        if self.p.info(s).id != "minecraft:end_portal_frame" || self.p.data.get(s, "eye") == Some("true") {
            return UseResult::Pass;
        }
        let filled = self.p.data.with(s, "eye", "true");
        self.push_entities_up(s, filled, pos);
        self.set_block(pos, filled, flag::CLIENTS);
        self.update_neighbour_for_output_signal(pos, self.block(filled));
        self.hand_consume(1);
        if let Some(corner) = self.find_end_portal(pos)
            && let Some(portal) = self.p.data.block_index("minecraft:end_portal").map(|b| self.p.default_of(b))
        {
            for x in 0..3 {
                for z in 0..3 {
                    let at = Pos::new(corner.x - 3 + x, corner.y, corner.z - 3 + z);
                    self.destroy_block(at, true, UPDATE_LIMIT);
                    self.set_block(at, portal, flag::CLIENTS);
                }
            }
        }
        UseResult::Success
    }

    /// `ArmorStandItem.useOn`: a stand where a block would go, with room for it, turned to the
    /// player in steps of an eighth.
    fn armor_stand_use_on(&mut self, pos: Pos, held: &Stack, face: Dir, hit: [f64; 3], facing: Dir) -> UseResult {
        if face == Dir::Down {
            return UseResult::Fail;
        }
        let click = self.use_click(pos, face, hit, facing);
        let probe = Ctx { click, pos, replace_clicked: true, item: held.item.clone() };
        let at = if self.replaceable_by(self.get(pos), &probe) { pos } else { pos.offset(face) };
        let (x, y, z) = (at.x as f64 + 0.5, at.y as f64, at.z as f64 + 0.5);
        let half = 0.5f32 as f64 / 2.0;
        let area = [x - half, y, z - half, x + half, y + 1.975f32 as f64, z + half];
        if !self.no_collision(&area, &crate::mob::control::empty_ctx()) || self.any_entity_in(&area) {
            return UseResult::Fail;
        }
        let Some(i) = self
            .summon_living("minecraft:armor_stand", [x, y + 1.0, z], &LivingOptions::default())
            .and_then(|uid| self.index_of(uid))
        else {
            return UseResult::Fail;
        };
        // `EntityType.create(.., tryMoveDown = true, movedUp = true)`.
        let up = self.spawn_y_offset(at, true, &self.entities[i].aabb());
        self.set_entity_pos(i, [x, y + up, z]);
        self.entities[i].old_pos = self.entities[i].pos;
        // RANDOM: `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`, a yaw set again below.
        self.random.next_float();
        self.apply_stack_config(i, held);
        let turned = crate::minecart::wrap_degrees(click.rotation().0 - 180.0);
        let yaw = ((turned + 22.5) / 45.0).floor() * 45.0;
        let l = self.living_mut(i);
        l.y_rot = yaw;
        l.y_rot_o = yaw;
        l.x_rot = 0.0;
        let p = self.entities[i].pos;
        self.game_event(GameEvent::EntityPlace, p, Context::of(Some(self.actor_source()), None));
        self.hand_consume(1);
        UseResult::Success
    }

    /// `SpawnEggItem.useOn`: a spawner takes the egg's type; else the mob comes out at the block
    /// clicked if it has no collision, or at the one next to it.
    fn spawn_egg_use_on(&mut self, pos: Pos, held: &Stack, face: Dir) -> UseResult {
        let Some(type_id) = self.spawn_egg_type(held) else { return UseResult::Fail };
        if !self.type_can_spawn(&type_id) {
            return UseResult::Fail;
        }
        let s = self.get(pos);
        let class = |c: &str| self.bes.get(pos).is_some() && self.p.info(s).is_a(c);
        let (spawner, trial) = (class("SpawnerBlock"), class("TrialSpawnerBlock"));
        if spawner || trial {
            if !self.rule_on("spawner_blocks_work", true) {
                return UseResult::Fail;
            }
            // An operator's egg gives its `ENTITY_DATA` as well (`Spawner.setEntityData`).
            let extra = if self.actor_operator() { crate::mob::item_spawn::entity_data(held) } else { None };
            let extra = extra.unwrap_or_else(|| Nbt::Compound(Default::default()));
            if trial {
                self.trial_set_entity(pos, &type_id, &extra);
            } else {
                self.spawner_set_entity(pos, &type_id, &extra);
            }
            self.player_event(GameEvent::BlockChange, pos, None);
            self.hand_consume(1);
            return UseResult::Success;
        }
        let open = self.collision_boxes(s, pos, &crate::mob::control::empty_ctx()).is_empty();
        let at = if open { pos } else { pos.offset(face) };
        self.spawn_egg_mob(&type_id, held, at, true, !open && face == Dir::Up)
    }

    /// `SpawnEggItem.spawnMob`.
    pub(crate) fn spawn_egg_mob(
        &mut self,
        type_id: &str,
        held: &Stack,
        at: Pos,
        try_move_down: bool,
        moved_up: bool,
    ) -> UseResult {
        let made = self.spawn_mob_from_item(
            type_id,
            at,
            SpawnReason::SpawnItemUse,
            try_move_down,
            moved_up,
            FromItem::Egg(held),
        );
        if made.is_none() {
            self.note(at, format!("a spawn egg would make {type_id} here, which the simulator cannot summon"));
            return UseResult::Fail;
        }
        self.hand_consume(1);
        self.player_event(GameEvent::EntityPlace, at, None);
        UseResult::Success
    }

    /// `EntityType.canSpawn(level)`.
    pub(crate) fn type_can_spawn(&self, type_id: &str) -> bool {
        self.difficulty_id() != 0 || !crate::mob::ai::not_in_peaceful(type_id)
    }

    // The rest.

    /// `PotionItem.useOn`: a water bottle turns dirt into mud, but not from below.
    fn potion_use_on(&mut self, pos: Pos, held: &Stack, face: Dir) -> UseResult {
        if face == Dir::Down
            || !self.p.info(self.get(pos)).has_tag("minecraft:convertible_to_mud")
            || !water_potion(Some(held))
        {
            return UseResult::Pass;
        }
        let bottle = self.stack_of("minecraft:glass_bottle");
        self.hand_fill(bottle, true);
        // RANDOM: five splashes, each at an x and a z from `level.getRandom().nextDouble()`.
        for _ in 0..10 {
            self.random.next_double();
        }
        self.game_event_at(GameEvent::FluidPlace, pos, Context::default());
        if let Some(mud) = self.p.data.block_index("minecraft:mud") {
            self.set_block(pos, self.p.default_of(mud), flag::ALL);
        }
        UseResult::Success
    }

    /// `CompassItem.useOn`: the compass points to the lodestone from then on.
    fn compass_use_on(&mut self, pos: Pos, held: &Stack) -> UseResult {
        if self.p.info(self.get(pos)).id != "minecraft:lodestone" {
            return UseResult::Pass;
        }
        let mut comps = match held.components.as_deref().and_then(|c| from_snbt(c).ok()) {
            Some(Nbt::Compound(m)) => m,
            _ => Default::default(),
        };
        let target = [
            ("dimension".to_string(), Nbt::String(self.dimension().id().to_string())),
            ("pos".to_string(), Nbt::IntArray(rdk_core::nbt::IntArray::new(vec![pos.x, pos.y, pos.z]))),
        ];
        let tracker = [("target".to_string(), Nbt::Compound(target.into_iter().collect()))];
        comps.insert("minecraft:lodestone_tracker".to_string(), Nbt::Compound(tracker.into_iter().collect()));
        let tracking = Stack { count: 1, components: Some(to_snbt(&Nbt::Compound(comps))), ..held.clone() };
        if !self.actor_creative() && held.count == 1 {
            self.hand_set(Some(tracking));
        } else {
            self.hand_consume(1);
            self.actor_give(tracking);
        }
        UseResult::Success
    }

    /// `DebugStickItem.useOn`: an operator cycles one property of the block, the first unless the
    /// stick has another chosen for it.
    fn debug_stick_use_on(&mut self, pos: Pos, held: &Stack) -> UseResult {
        let Some((props, at)) = self.debug_stick_property(pos, held) else { return UseResult::Fail };
        let s = self.get(pos);
        let (key, values) = &props[at.unwrap_or(0)];
        let now = self.p.data.get(s, key).and_then(|v| values.iter().position(|x| x == v)).unwrap_or(0);
        let n = values.len();
        let next = if self.actor_sneaks() { (now + n - 1) % n } else { (now + 1) % n };
        let to = self.p.data.with(s, key, &values[next]);
        self.set_block(pos, to, flag::CLIENTS | flag::KNOWN_SHAPE);
        UseResult::Success
    }

    /// `DebugStickItem.canDestroyBlock`: hitting a block with the stick chooses the next of its
    /// properties to cycle, the last one before it for a crouching player.
    pub(crate) fn debug_stick_choose(&mut self, pos: Pos, held: &Stack) {
        let Some((props, at)) = self.debug_stick_property(pos, held) else { return };
        let n = props.len();
        let next = match (at, self.actor_sneaks()) {
            (Some(at), true) => (at + n - 1) % n,
            (Some(at), false) => (at + 1) % n,
            (None, true) => n - 1,
            (None, false) => 0,
        };
        let id = self.p.info(self.get(pos)).id.clone();
        let stick = edit_components(held, |m| {
            let mut chosen = match m.remove("minecraft:debug_stick_state") {
                Some(Nbt::Compound(c)) => c,
                _ => Default::default(),
            };
            chosen.insert(id, Nbt::String(props[next].0.clone()));
            m.insert("minecraft:debug_stick_state".to_string(), Nbt::Compound(chosen));
        });
        self.hand_set(Some(stick));
    }

    /// The properties of the block at `pos`, with their values, and which the stick has chosen;
    /// `None` for one without any or a player who is no operator.
    fn debug_stick_property(&self, pos: Pos, held: &Stack) -> Option<(Vec<(String, Vec<String>)>, Option<usize>)> {
        if !self.actor_game_master() {
            return None;
        }
        let info = self.p.info(self.get(pos));
        let chosen = match component(Some(held), "minecraft:debug_stick_state") {
            Some(Nbt::Compound(m)) => match m.get(&info.id) {
                Some(Nbt::String(k)) => Some(k.clone()),
                _ => None,
            },
            _ => None,
        };
        // `StateDefinition.getProperties` is sorted by name.
        let mut props: Vec<_> = info.props.iter().cloned().collect();
        props.sort_by(|a, b| a.0.cmp(&b.0));
        let at = props.iter().position(|p| chosen.as_ref() == Some(&p.0));
        (!props.is_empty()).then_some((props, at))
    }
}

/// What a tool's `BlockTransformer` makes of a block.
struct Transform {
    state: StateId,
    /// `updateFromNeighbors`.
    reshape: bool,
    /// The item its loot table gives, out of the face clicked.
    drop: Option<&'static str>,
}

//! Block entities and entities as the game saves them (`BlockEntity.saveWithFullMetadata`,
//! `Entity.saveWithoutId`): what a loot condition, a structure block or `/data` reads. A block
//! entity's tag holds the fields the simulator keeps there; this adds the ones it keeps beside
//! the tag, and the defaults of a block entity that was never given a tag.

use crate::Sim;
use crate::entity::EntityKind;
use crate::vibration::{Source, VibrationInfo};
use crate::world::{BlockEntity, Data};
use rdk_core::{Dir, Pos};
use rdk_core::data::StateId;
use rdk_core::nbt::{IntArray, Nbt, from_snbt};
use std::collections::HashMap;

type Map = HashMap<String, Nbt>;

/// A list of doubles, as `Vec3.CODEC` writes a place.
pub(crate) fn vec3(v: [f64; 3]) -> Nbt {
    Nbt::List(v.iter().map(|c| rdk_core::nbt::double(*c)).collect())
}

/// `BlockPos.CODEC`.
pub(crate) fn block_pos(p: Pos) -> Nbt {
    Nbt::IntArray(rdk_core::nbt::IntArray::new(vec![p.x, p.y, p.z]))
}

pub(crate) fn flag(on: bool) -> Nbt {
    Nbt::Byte(on as i8)
}

/// What a new block entity of a type saves, beside what its block or the simulator says.
fn defaults(kind: &str) -> &'static str {
    match kind {
        "sign" | "hanging_sign" => {
            r#"{front_text:{color:"black",has_glowing_text:0b,messages:["","","",""]},back_text:{color:"black",has_glowing_text:0b,messages:["","","",""]},is_waxed:0b}"#
        }
        "command_block" => r#"{Command:"",SuccessCount:0,TrackOutput:1b,UpdateLastExecution:1b,powered:0b,conditionMet:0b}"#,
        "structure_block" => {
            r#"{name:"",author:"",metadata:"",posX:0,posY:1,posZ:0,sizeX:0,sizeY:0,sizeZ:0,rotation:"NONE",mirror:"NONE",mode:"LOAD",ignoreEntities:1b,strict:0b,powered:0b,showair:0b,showboundingbox:1b,integrity:1.0f,seed:0L}"#
        }
        "jigsaw" => {
            r#"{name:"minecraft:empty",target:"minecraft:empty",pool:"minecraft:empty",final_state:"minecraft:air",joint:"rollable",placement_priority:0,selection_priority:0}"#
        }
        "test_block" => r#"{mode:"start",message:"",powered:0b}"#,
        "test_instance_block" => {
            r#"{data:{size:[I;0,0,0],rotation:"none",ignore_entities:0b,status:"cleared"}}"#
        }
        "beehive" => "{bees:[]}",
        "campfire" => "{Items:[],CookingTimes:[I;0,0,0,0],CookingTotalTimes:[I;0,0,0,0]}",
        "chiseled_bookshelf" => "{Items:[],last_interacted_slot:-1}",
        "shelf" => "{Items:[],align_items_to_bottom:0b}",
        "beacon" => "{Levels:0}",
        "mob_spawner" => {
            "{Delay:20s,MinSpawnDelay:200s,MaxSpawnDelay:800s,SpawnCount:4s,MaxNearbyEntities:6s,RequiredPlayerRange:16s,SpawnRange:4s,SpawnPotentials:[]}"
        }
        "end_gateway" => "{Age:0L}",
        "sculk_catalyst" => "{cursors:[]}",
        "potent_sulfur" => "{countdown:0}",
        _ => "{}",
    }
}

/// `ContainerEntity.addChestVehicleSaveData`: the loot table not yet drawn, or the items.
pub(crate) fn put_slots(m: &mut Map, inv: &crate::world::Inventory, loot: Option<&(String, i64)>) {
    if let Some((table, seed)) = loot {
        m.insert("LootTable".into(), Nbt::String(table.clone()));
        if *seed != 0 {
            m.insert("LootTableSeed".into(), Nbt::Long(*seed));
        }
        return;
    }
    let items = inv.items.iter().enumerate();
    let items = items.filter_map(|(k, st)| st.as_ref().map(|st| crate::cook::stack_nbt(st, Some(k as i8)))).collect();
    m.insert("Items".into(), Nbt::List(items));
}

impl Sim {
    /// The id of the `BlockEntityType` a block's block entity has.
    pub(crate) fn block_entity_type(&self, s: StateId) -> String {
        let info = self.p.info(s);
        let is = |c: &str| info.is_a(c);
        let kind = if is("TrappedChestBlock") {
            "trapped_chest"
        } else if is("ChestBlock") {
            "chest"
        } else if is("CeilingHangingSignBlock") || is("WallHangingSignBlock") {
            "hanging_sign"
        } else if is("SignBlock") {
            "sign"
        } else if is("AbstractSkullBlock") {
            "skull"
        } else if is("AbstractBannerBlock") {
            "banner"
        } else if is("CommandBlock") {
            "command_block"
        } else if is("ShulkerBoxBlock") {
            "shulker_box"
        } else if is("CampfireBlock") {
            "campfire"
        } else if is("BeehiveBlock") {
            "beehive"
        } else if is("ShelfBlock") {
            "shelf"
        } else if is("BrushableBlock") {
            "brushable_block"
        } else if is("CopperGolemStatueBlock") {
            "copper_golem_statue"
        } else if is("SpawnerBlock") {
            "mob_spawner"
        } else if is("MovingPistonBlock") {
            "piston"
        } else {
            return info.id.clone();
        };
        format!("minecraft:{kind}")
    }

    /// `VibrationInfo.CODEC`.
    fn saved_vibration(&self, v: &VibrationInfo) -> Nbt {
        let mut m: Map = [
            ("game_event".to_string(), Nbt::String(format!("minecraft:{}", v.event.name()))),
            ("distance".to_string(), rdk_core::nbt::float(v.distance)),
            ("pos".to_string(), vec3(v.pos)),
        ]
        .into();
        if let Some(Source::Entity(uid) | Source::Retained { uid, .. } | Source::Broken { uid, .. }) = v.source {
            m.insert("source".into(), self.saved_uuid(uid));
        }
        if let Some(uid) = v.owner {
            m.insert("projectile_owner".into(), self.saved_uuid(uid));
        }
        Nbt::Compound(m)
    }

    /// `VibrationSystem.Data.CODEC`.
    pub(crate) fn saved_listening(&self, l: &crate::vibration::Listening) -> Nbt {
        let mut selector: Map = [("tick".to_string(), Nbt::Long(-1))].into();
        if let Some((v, tick)) = &l.candidate {
            selector.insert("event".into(), self.saved_vibration(v));
            selector.insert("tick".into(), Nbt::Long(*tick));
        }
        let mut data: Map =
            [("selector".to_string(), Nbt::Compound(selector)), ("event_delay".to_string(), Nbt::Int(l.travel))].into();
        if let Some(v) = &l.current {
            data.insert("event".into(), self.saved_vibration(v));
        }
        Nbt::Compound(data)
    }

    /// `BlockEntity.saveWithoutMetadata` of a block entity in state `s`.
    pub(crate) fn saved_block_entity_data(&self, be: &BlockEntity, s: StateId) -> Map {
        let id = self.block_entity_type(s);
        let kind = id.trim_start_matches("minecraft:");
        let mut m = match from_snbt(defaults(kind)) {
            Ok(Nbt::Compound(m)) => m,
            _ => Map::new(),
        };
        if kind == "command_block" {
            m.insert("auto".into(), flag(self.p.info(s).field_bool("automatic").unwrap_or(false)));
        }
        // A new one takes the mode of its block; loading leaves these without the key.
        let mode = match (kind, &be.nbt) {
            ("structure_block", None) => self.p.data.get(s, "mode").map(str::to_uppercase),
            ("test_block", None) => self.p.data.get(s, "mode").map(str::to_string),
            ("structure_block", Some(_)) => Some("DATA".to_string()),
            ("test_block", Some(_)) => Some("fail".to_string()),
            _ => None,
        };
        m.extend(mode.map(|mode| ("mode".to_string(), Nbt::String(mode))));
        if let Some(Nbt::Compound(tag)) = &be.nbt {
            // `getBooleanOr` reads any number, and `putBoolean` writes a byte.
            m = tag.iter().fold(m, |mut m, (k, v)| {
                let v = match m.get(k) {
                    Some(Nbt::Byte(or)) => rdk_core::nbt::byte_value(v).map_or(Nbt::Byte(*or), |b| flag(b != 0)),
                    _ => v.clone(),
                };
                m.insert(k.clone(), v);
                m
            });
        }
        if kind == "command_block" {
            // `BaseCommandBlock.save`: `LastExecution` only while it is updated and is not -1.
            let input = crate::load::Input(&m);
            let last = input.long("LastExecution").filter(|&n| n != -1 && input.flag_or("UpdateLastExecution", true));
            match last {
                Some(n) => _ = m.insert("LastExecution".into(), Nbt::Long(n)),
                None => _ = m.remove("LastExecution"),
            }
        }
        if let Some(creaking) = self.saved_heart_creaking(be.uid) {
            m.remove("creaking");
            m.extend(creaking.map(|id| ("creaking".to_string(), id)));
        }
        for k in ["id", "x", "y", "z"] {
            m.remove(k);
        }
        m.entry("components".into()).or_insert_with(|| Nbt::Compound(Map::new()));
        match &be.data {
            Data::Comparator { output } => _ = m.insert("OutputSignal".into(), Nbt::Int(*output)),
            Data::Moving(v) => {
                m.insert("blockState".into(), self.saved_state(v.moved));
                // `Direction.LEGACY_ID_CODEC`.
                m.insert("facing".into(), Nbt::Byte(v.dir as i8));
                m.insert("progress".into(), rdk_core::nbt::float(v.progress_o));
                m.insert("extending".into(), flag(v.extending));
                m.insert("source".into(), flag(v.source));
            }
            Data::Container(inv) => {
                let mut put = |k: &str, v: Nbt| _ = m.insert(k.to_string(), v);
                match kind {
                    "hopper" => put("TransferCooldown", Nbt::Int(inv.cooldown)),
                    "crafter" => {
                        put("crafting_ticks_remaining", Nbt::Int(inv.crafting_ticks));
                        let off: Vec<i32> = (0..9).filter(|i| inv.disabled & (1 << i) != 0).collect();
                        put("disabled_slots", Nbt::IntArray(rdk_core::nbt::IntArray::new(off)));
                        let on = self.p.data.get(s, "triggered") == Some("true");
                        put("triggered", Nbt::Int(on as i32));
                    }
                    "brewing_stand" => {
                        put("BrewTime", Nbt::Int(inv.brew.time));
                        put("total_brew_time", Nbt::Int(inv.brew.total_time));
                        put("Fuel", Nbt::Int(inv.brew.fuel));
                        put("total_fuel", Nbt::Int(inv.brew.total_fuel));
                        put("speed_multiplier", rdk_core::nbt::float(inv.brew.speed));
                    }
                    "furnace" | "smoker" | "blast_furnace" => {
                        put("cooking_time_spent", Nbt::Int(inv.cook.spent));
                        put("cooking_total_time", Nbt::Int(inv.cook.total));
                        put("lit_time_remaining", Nbt::Int(inv.cook.lit));
                        put("lit_total_time", Nbt::Int(inv.cook.lit_total));
                        put("speed_multiplier", rdk_core::nbt::float(inv.cook.speed));
                        let used = inv.cook.used.iter().map(|(k, n)| (k.clone(), Nbt::Int(*n))).collect();
                        put("RecipesUsed", Nbt::Compound(used));
                    }
                    _ => {}
                }
                m.remove("Items");
                // `trySaveLootTable`: a table not yet drawn stands in for the items.
                let items: Vec<Nbt> = inv
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, st)| st.as_ref().map(|st| crate::cook::stack_nbt(st, Some(i as i8))))
                    .collect();
                if !m.contains_key("LootTable") && (kind != "shulker_box" || !items.is_empty()) {
                    m.insert("Items".into(), Nbt::List(items));
                }
            }
            Data::Gateway { .. } | Data::Other => {}
            Data::Listener(l) => {
                let level = if kind == "sculk_shrieker" { "warning_level" } else { "last_vibration_frequency" };
                m.insert(level.into(), Nbt::Int(l.level));
                m.insert("listener".into(), self.saved_listening(l));
            }
        }
        m
    }

    /// `BlockEntity.saveWithFullMetadata`: the data with the type's id and the place.
    pub(crate) fn saved_block_entity(&self, be: &BlockEntity, s: StateId, pos: Pos) -> Nbt {
        let mut m = self.saved_block_entity_data(be, s);
        m.insert("id".into(), Nbt::String(self.block_entity_type(s)));
        for (k, v) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
            m.insert(k.into(), Nbt::Int(v));
        }
        Nbt::Compound(m)
    }

    /// `BlockState.CODEC`: the block's id alone for its default state, otherwise with its
    /// properties.
    pub(crate) fn saved_state(&self, s: StateId) -> Nbt {
        let info = self.p.info(s);
        if self.p.data.block_index(&info.id).is_some_and(|b| self.p.default_of(b) == s) {
            return Nbt::String(info.id.clone());
        }
        let mut m: Map = [("id".to_string(), Nbt::String(info.id.clone()))].into();
        if !info.props.is_empty() {
            let props = info.props.iter().filter_map(|(k, _)| Some((k.clone(), Nbt::String(self.p.data.get(s, k)?.to_string()))));
            m.insert("properties".into(), Nbt::Compound(props.collect()));
        }
        Nbt::Compound(m)
    }

    /// `Entity.saveWithoutId`: every field but those `unsaved_keys` names. What reads a field out
    /// of it asks that too, and notes one the simulator does not write.
    pub(crate) fn saved_entity(&self, j: usize) -> Nbt {
        let e = &self.entities[j];
        let mut m = Map::new();
        let mut put = |k: &str, v: Nbt| _ = m.insert(k.to_string(), v);
        let vehicle = e.vehicle.and_then(|u| self.index_of(u)).map(|v| self.entities[v].pos);
        put("Pos", vec3(vehicle.map_or(e.pos, |v| [v[0], e.pos[1], v[2]])));
        put("Motion", vec3(e.vel));
        let (_, x_rot) = self.entity_rot(j);
        let y_rot = self.entity_y_rot(j);
        put("Rotation", Nbt::List(vec![rdk_core::nbt::float(y_rot), rdk_core::nbt::float(x_rot)]));
        put("fall_distance", rdk_core::nbt::double(e.fall_distance));
        put("Fire", Nbt::Short(e.fire as i16));
        put("Air", Nbt::Short(if self.is_living(j) { self.living(j).air as i16 } else { 300 }));
        put("OnGround", flag(e.on_ground));
        put("Invulnerable", flag(e.invulnerable || self.is_living(j) && self.living(j).invulnerable));
        for (k, set) in [("NoGravity", e.no_gravity), ("Silent", e.silent)] {
            if set {
                put(k, flag(true));
            }
        }
        put("PortalCooldown", Nbt::Int(e.portal_cooldown));
        if e.ticks_frozen > 0 {
            put("TicksFrozen", Nbt::Int(e.ticks_frozen));
        }
        if e.invulnerable_time > 0 {
            put("invulnerable_time", Nbt::Int(e.invulnerable_time));
        }
        put("UUID", crate::trial_spawner::uuid_nbt(e.uid));
        match &e.kind {
            EntityKind::Item { stack, age, pickup_delay } => {
                put("Health", Nbt::Short(e.health as i16));
                put("Age", Nbt::Short(*age as i16));
                put("PickupDelay", Nbt::Short(*pickup_delay as i16));
                if let Some(uid) = e.owner {
                    put("Thrower", self.saved_uuid(uid));
                }
                if let Some(uid) = e.target {
                    put("Owner", self.saved_uuid(uid));
                }
                if stack.count > 0 {
                    put("Item", crate::held::stack_to_nbt(stack));
                }
            }
            EntityKind::PrimedTnt { fuse, power, .. } => {
                put("fuse", Nbt::Short(*fuse as i16));
                let tnt = self.p.data.block_index("minecraft:tnt").map(|b| self.p.default_of(b));
                if let Some(s) = tnt.filter(|_| !e.rest.contains_key("block_state")) {
                    put("block_state", self.saved_state(s));
                }
                if *power != 4.0 {
                    put("explosion_power", rdk_core::nbt::float(*power));
                }
                if let Some(uid) = e.owner {
                    put("owner", self.saved_uuid(uid));
                }
            }
            EntityKind::FallingBlock { state, time, cancel_drop, hurts } => {
                put("BlockState", self.saved_state(*state));
                put("Time", Nbt::Int(*time));
                put("DropItem", flag(true));
                put("HurtEntities", flag(hurts.is_some()));
                put("FallHurtAmount", rdk_core::nbt::float(hurts.map_or(0.0, |h| h.0)));
                put("FallHurtMax", Nbt::Int(hurts.map_or(40, |h| h.1)));
                put("CancelDrop", flag(*cancel_drop));
            }
            EntityKind::Living(l) => {
                if l.silent {
                    put("Silent", flag(true));
                }
                if l.no_gravity {
                    put("NoGravity", flag(true));
                }
                if l.ticks_frozen > 0 {
                    put("TicksFrozen", Nbt::Int(l.ticks_frozen));
                }
                put("Health", rdk_core::nbt::float(l.health));
                put("HurtTime", Nbt::Short(l.hurt_time as i16));
                put("DeathTime", Nbt::Short(l.death_time as i16));
                put("AbsorptionAmount", rdk_core::nbt::float(l.absorption));
                put("FallFlying", flag(false));
                put("Brain", self.saved_brain(l.mob.as_ref().and_then(|m| m.brain.as_ref())));
                put("current_impulse_context_reset_grace_time", Nbt::Int(l.impulse_grace));
                if let Some(p) = l.impulse_pos {
                    put("current_explosion_impact_pos", vec3(p));
                }
                if l.waypoint_icon != Default::default() {
                    let mut icon = Map::from([("style".to_string(), Nbt::String(l.waypoint_icon.style.clone()))]);
                    icon.extend(l.waypoint_icon.colour.map(|c| ("color".to_string(), Nbt::Int(c))));
                    put("locator_bar_icon", Nbt::Compound(icon));
                }
                if let Some(p) = l.sleeping {
                    put("sleeping_pos", block_pos(p));
                }
                if let Some(a) = &l.armor_stand {
                    for (k, on) in [
                        ("Invisible", a.invisible),
                        ("Small", a.small),
                        ("ShowArms", a.show_arms),
                        ("NoBasePlate", a.no_base_plate),
                    ] {
                        put(k, flag(on));
                    }
                    put("DisabledSlots", Nbt::Int(a.disabled_slots));
                    if a.marker {
                        put("Marker", flag(true));
                    }
                }
                if let Some(q) = &l.mannequin {
                    put("immovable", flag(q.immovable));
                }
                put("attributes", l.attributes.saved());
                if let Some(u) = l.last_hurt_by_player {
                    put("last_hurt_by_player", self.saved_uuid(u));
                    put("last_hurt_by_player_memory_time", Nbt::Int(l.last_hurt_by_player_time));
                }
                if let Some(u) = l.last_hurt_by_mob {
                    put("last_hurt_by_mob", self.saved_uuid(u));
                    put("ticks_since_last_hurt_by_mob", Nbt::Int(e.ticks.wrapping_sub(l.last_hurt_by_mob_time) as i32));
                }
                if !l.effects.is_empty() {
                    put("active_effects", Nbt::List(l.effects.iter().map(saved_effect).collect()));
                }
                let worn: Map = crate::living::Slot::ALL
                    .iter()
                    .filter_map(|&s| {
                        let st = l.item(s).filter(|st| st.count > 0)?;
                        Some((s.name().to_string(), crate::held::stack_to_nbt(st)))
                    })
                    .collect();
                if !worn.is_empty() {
                    put("equipment", Nbt::Compound(worn));
                }
                if let Some(p) = &l.player {
                    // `Inventory.save`: the slots of its own, without what is worn.
                    let held = (0..p.inventory.items.len()).filter_map(|k| Some((k, self.inv_get(j, k)?)));
                    let items = held.map(|(k, st)| crate::cook::stack_nbt(&st, Some(k as i8))).collect();
                    put("Inventory", Nbt::List(items));
                    put("SelectedItemSlot", Nbt::Int(p.inventory.selected as i32));
                }
                if let Some(mob) = &l.mob {
                    put("CanPickUpLoot", flag(mob.can_pick_up_loot));
                    put("PersistenceRequired", flag(mob.persistent));
                    if mob.no_ai {
                        put("NoAI", flag(true));
                    }
                    put("LeftHanded", flag(mob.left_handed));
                    if let Some((table, seed)) = &mob.death_loot {
                        put("DeathLootTable", Nbt::String(table.clone()));
                        if *seed != 0 {
                            put("DeathLootTableSeed", Nbt::Long(*seed));
                        }
                    }
                    if mob.home_radius >= 0 {
                        put("home_radius", Nbt::Int(mob.home_radius));
                        put("home_pos", block_pos(mob.home));
                    }
                    // `DropChances.CODEC`: the slots that are not at 0.085.
                    let chances: Map = crate::living::Slot::ALL
                        .iter()
                        .filter(|&&s| mob.drop_chances[s as usize] != 0.085)
                        .map(|&s| (s.name().to_string(), rdk_core::nbt::float(mob.drop_chances[s as usize])))
                        .collect();
                    if !chances.is_empty() {
                        put("drop_chances", Nbt::Compound(chances));
                    }
                    for (k, v) in self.saved_mob(j).into_iter().chain(self.saved_mob_type(j)) {
                        put(k, v);
                    }
                }
                if let Some(d) = self.entity_villager_data(j) {
                    put("VillagerData", crate::mob::kinds::villager::villager_data_nbt(&d));
                }
            }
            EntityKind::Minecart(c) => {
                c.save(&mut m);
                // `firstTick`, whatever the key says.
                m.insert("HasTicked".into(), flag(self.entities[j].first_tick));
            }
            EntityKind::Boat(b) => {
                if let Some(inv) = &b.items {
                    put_slots(&mut m, inv, b.loot.as_ref());
                }
            }
            _ => self.saved_other(j, &mut m),
        }
        if let Some(uid) = self.leash_holder(j) {
            // `LeashData.CODEC`: a knot by its fence, anything else by its UUID.
            let knot = self.index_of(uid).and_then(|h| match &self.entities[h].kind {
                EntityKind::Attached(a) if matches!(a.kind, crate::attached::AttachedKind::LeashKnot) => Some(a.pos),
                _ => None,
            });
            let held = || Nbt::Compound([("UUID".to_string(), self.saved_uuid(uid))].into());
            m.insert("leash".into(), knot.map_or_else(held, block_pos));
        } else if let Some(leash) = e.saved_leash {
            let leash = match leash {
                crate::leash::SavedLeash::Holder(uid) => Nbt::Compound([("UUID".to_string(), self.saved_uuid(uid))].into()),
                crate::leash::SavedLeash::Knot(pos) => block_pos(pos),
            };
            m.insert("leash".into(), leash);
        }
        if !e.tags.is_empty() {
            m.insert("Tags".into(), Nbt::List(e.tags.iter().map(|t| Nbt::String(t.clone())).collect()));
        }
        for (k, v) in &e.rest {
            if k == "UUID" || !m.contains_key(k) {
                m.insert(k.clone(), v.clone());
            }
        }
        let riders: Vec<Nbt> = e
            .passengers
            .iter()
            .filter_map(|&u| self.index_of(u))
            .filter(|&r| !self.is_player(r))
            .map(|r| {
                let mut t = self.saved_entity(r);
                if let Nbt::Compound(t) = &mut t {
                    t.insert("id".into(), Nbt::String(self.entity_type_id(r)));
                }
                t
            })
            .collect();
        if !riders.is_empty() {
            m.insert("Passengers".into(), Nbt::List(riders));
        }
        Nbt::Compound(m)
    }

    /// What `Animal`, `TamableAnimal` and the types the loader reads add to a mob's data.
    fn saved_mob(&self, j: usize) -> Vec<(&'static str, Nbt)> {
        let mob = self.mob(j);
        let id = self.entity_type_id(j);
        let mut out = Vec::new();
        if mob.ageable && mob.kind.can_be_a_baby() {
            out.push(("Age", Nbt::Int(mob.age)));
            out.push(("ForcedAge", Nbt::Int(mob.forced_age)));
            out.push(("AgeLocked", flag(mob.age_locked)));
        }
        if self.entity_is_class(j, "Zombie") || ["minecraft:piglin", "minecraft:zoglin"].contains(&&*id) {
            out.push(("IsBaby", flag(self.living(j).is_baby())));
        }
        if self.raider(j).is_some_and(|r| r.johnny) {
            out.push(("Johnny", flag(true)));
        }
        if self.entity_is_class(j, "Animal") {
            out.push(("InLove", Nbt::Int(mob.in_love)));
            if let Some(uid) = mob.love_cause {
                out.push(("LoveCause", self.saved_uuid(uid)));
            }
        }
        if self.entity_is_class(j, "TamableAnimal") {
            if let Some(uid) = mob.owner {
                out.push(("Owner", self.saved_uuid(uid)));
            }
            out.push(("Sitting", flag(mob.ordered_to_sit)));
        }
        if self.entity_is_class(j, "AbstractCubeMob") {
            let size = self.cube_size_by_id(self.entities[j].uid).unwrap_or(1);
            out.push(("Size", Nbt::Int(size - 1)));
        }
        if let Some(c) = self.mob_ext::<crate::mob::kinds::CreeperExt>(j) {
            out.push(("powered", flag(c.powered)));
            out.push(("Fuse", Nbt::Short(c.max_swell as i16)));
            out.push(("ExplosionRadius", Nbt::Byte(c.explosion_radius as i8)));
            out.push(("ignited", flag(c.ignited)));
        }
        if let Some(g) = self.mob_ext::<crate::mob::kinds::GhastExt>(j) {
            out.push(("ExplosionPower", Nbt::Byte(g.explosion_power as i8)));
        }
        if let Some(w) = self.mob_ext::<crate::mob::kinds::SheepExt>(j) {
            out.push(("Sheared", flag(w.sheared)));
            out.push(("Color", Nbt::Byte(w.color as i8)));
        }
        out
    }

    /// The UUID entity `uid` is saved with.
    pub(crate) fn saved_uuid(&self, uid: u64) -> Nbt {
        let mut levels = std::iter::once(self).chain(self.other_levels());
        let own = levels.find_map(|s| s.index_of(uid).map(|i| &s.entities[i])).and_then(|e| e.rest.get("UUID").cloned());
        let met = || self.uuids.iter().find(|(_, u)| **u == uid).map(|(k, _)| Nbt::IntArray(IntArray::new(k.to_vec())));
        own.or_else(met).unwrap_or_else(|| crate::trial_spawner::uuid_nbt(uid))
    }

    /// `addAdditionalSaveData` of the entities without a living body that are not written above.
    fn saved_other(&self, j: usize, m: &mut Map) {
        let e = &self.entities[j];
        let stack = |st: &crate::world::Stack| crate::held::stack_to_nbt(st);
        let mut put = |k: &str, v: Nbt| _ = m.insert(k.to_string(), v);
        let mut projectile = true;
        match &e.kind {
            EntityKind::Arrow { spectral, trident, stack: st, in_ground, life, shake, pickup, last_state, extra, .. } => {
                put("life", Nbt::Short(*life as i16));
                if let Some(s) = last_state {
                    put("inBlockState", self.saved_state(*s));
                }
                put("shake", Nbt::Byte(*shake as i8));
                put("inGround", flag(*in_ground));
                put("pickup", Nbt::Byte(match pickup {
                    crate::projectile::Pickup::Disallowed => 0,
                    crate::projectile::Pickup::Allowed => 1,
                    crate::projectile::Pickup::CreativeOnly => 2,
                }));
                put("damage", rdk_core::nbt::double(extra.base_damage));
                put("crit", flag(extra.crit));
                put("PierceLevel", Nbt::Byte(extra.pierce_level as i8));
                put("item", stack(st));
                if let Some(w) = &extra.weapon {
                    put("weapon", stack(w));
                }
                if *spectral {
                    put("Duration", Nbt::Int(extra.glow_duration));
                }
                if let Some(t) = trident {
                    put("DealtDamage", flag(t.dealt_damage));
                }
            }
            EntityKind::Thrown { stack: st, .. } => put("Item", stack(st)),
            EntityKind::SmallFireball { stack: st, acceleration } => {
                put("Item", stack(st));
                put("acceleration_power", rdk_core::nbt::double(*acceleration));
            }
            EntityKind::LargeFireball { acceleration, power } => {
                put("ExplosionPower", Nbt::Byte(*power as i8));
                put("acceleration_power", rdk_core::nbt::double(*acceleration));
            }
            EntityKind::DragonFireball { acceleration } | EntityKind::WindCharge { acceleration, .. } => {
                put("acceleration_power", rdk_core::nbt::double(*acceleration));
            }
            EntityKind::WitherSkull { acceleration, dangerous } => {
                put("dangerous", flag(*dangerous));
                put("acceleration_power", rdk_core::nbt::double(*acceleration));
            }
            // What it is stuck to is not saved.
            EntityKind::Firework { stack: st, life, lifetime, at_angle, attached: _ } => {
                put("Life", Nbt::Int(*life));
                put("LifeTime", Nbt::Int(*lifetime));
                put("FireworksItem", stack(st));
                put("ShotAtAngle", flag(*at_angle));
            }
            EntityKind::ShulkerBullet(b) => {
                if let Some(t) = b.target {
                    put("Target", self.saved_uuid(t));
                }
                if let Some(d) = b.dir {
                    put("Dir", Nbt::Byte(d as i8));
                }
                put("Steps", Nbt::Int(b.steps));
                for (k, v) in ["TXD", "TYD", "TZD"].iter().zip(b.target_delta) {
                    put(k, rdk_core::nbt::double(v));
                }
            }
            EntityKind::LlamaSpit | EntityKind::FishingBobber(_) => {}
            kind => {
                projectile = false;
                match kind {
                    EntityKind::EyeOfEnder { stack: st, .. } => put("Item", stack(st)),
                    EntityKind::ExperienceOrb { value, count, age, .. } => {
                        put("Health", Nbt::Short(e.health as i16));
                        put("Age", Nbt::Short(*age as i16));
                        put("Value", Nbt::Short(*value as i16));
                        put("Count", Nbt::Int(*count));
                    }
                    EntityKind::AreaEffectCloud(c) => {
                        put("Age", Nbt::Int(e.ticks as i32));
                        put("Duration", Nbt::Int(c.duration));
                        put("WaitTime", Nbt::Int(c.wait_time));
                        put("ReapplicationDelay", Nbt::Int(c.reapplication_delay));
                        put("DurationOnUse", Nbt::Int(c.duration_on_use));
                        put("RadiusOnUse", rdk_core::nbt::float(c.radius_on_use));
                        put("RadiusPerTick", rdk_core::nbt::float(c.radius_per_tick));
                        put("Radius", rdk_core::nbt::float(c.radius));
                        if let Some(o) = c.owner {
                            put("Owner", self.saved_uuid(o));
                        }
                        if let Some(p) = c.potion.as_deref().and_then(|p| from_snbt(p).ok()) {
                            put("potion_contents", p);
                        }
                        if c.potion_duration_scale != 1.0 {
                            put("potion_duration_scale", rdk_core::nbt::float(c.potion_duration_scale));
                        }
                    }
                    EntityKind::EndCrystal { show_bottom, beam_target, invulnerable, .. } => {
                        put("ShowBottom", flag(*show_bottom));
                        if let Some(b) = beam_target {
                            put("beam_target", block_pos(*b));
                        }
                        if *invulnerable {
                            put("Invulnerable", flag(true));
                        }
                    }
                    EntityKind::EvokerFangs { warmup, owner, .. } => {
                        put("Warmup", Nbt::Int(*warmup));
                        if let Some(o) = owner {
                            put("Owner", self.saved_uuid(*o));
                        }
                    }
                    EntityKind::OminousItemSpawner { stack: st, spawn_after } => {
                        if let Some(st) = st {
                            put("item", stack(st));
                        }
                        put("spawn_item_after_ticks", Nbt::Long(*spawn_after));
                    }
                    EntityKind::Interaction { width, height, response, attack, interaction } => {
                        put("width", rdk_core::nbt::float(*width));
                        put("height", rdk_core::nbt::float(*height));
                        for (k, action) in [("attack", attack), ("interaction", interaction)] {
                            if let Some((player, at)) = action {
                                let action = [("player", self.saved_uuid(*player)), ("timestamp", Nbt::Long(*at))];
                                put(k, Nbt::Compound(action.map(|(k, v)| (k.to_string(), v)).into()));
                            }
                        }
                        put("response", flag(*response));
                    }
                    EntityKind::Display(shown) => match shown {
                        crate::still::Shown::Block(s) => put("block_state", self.saved_state(*s)),
                        crate::still::Shown::Item(Some(st)) => put("item", stack(st)),
                        crate::still::Shown::Item(None) => {}
                        crate::still::Shown::Text(t) => {
                            put("text", from_snbt(t).ok().filter(|v| matches!(v, Nbt::Compound(_) | Nbt::List(_)))
                                .unwrap_or_else(|| Nbt::String(t.clone())));
                        }
                    },
                    EntityKind::Attached(a) => {
                        use crate::attached::AttachedKind;
                        put("block_pos", block_pos(a.pos));
                        put("Invulnerable", flag(a.invulnerable));
                        match &a.kind {
                            AttachedKind::ItemFrame { item, rotation, drop_chance, fixed, invisible, .. } => {
                                if let Some(st) = item {
                                    put("Item", stack(st));
                                }
                                put("ItemRotation", Nbt::Byte(*rotation as i8));
                                put("ItemDropChance", rdk_core::nbt::float(*drop_chance));
                                put("Facing", Nbt::Byte(a.facing as i8));
                                put("Invisible", flag(*invisible));
                                put("Fixed", flag(*fixed));
                            }
                            AttachedKind::Painting { variant, .. } => {
                                let k = [Dir::South, Dir::West, Dir::North, Dir::East].iter().position(|d| *d == a.facing);
                                put("facing", Nbt::Byte(k.unwrap_or(0) as i8));
                                let own = variant.contains(':');
                                put("variant", Nbt::String(if own { variant.clone() } else { format!("minecraft:{variant}") }));
                            }
                            AttachedKind::LeashKnot => {}
                            AttachedKind::Cushion { color } => put("color", Nbt::String(color.clone())),
                        }
                    }
                    _ => {}
                }
            }
        }
        if projectile {
            if let Some(o) = e.owner {
                put("Owner", self.saved_uuid(o));
            }
            if e.left_owner {
                put("LeftOwner", flag(true));
            }
            put("HasBeenShot", flag(e.has_been_shot));
        }
    }
}

/// `MobEffectInstance.CODEC`: what is not its default.
fn saved_effect(e: &crate::living::EffectInstance) -> Nbt {
    let mut m: Map = [("id".to_string(), Nbt::String(e.id.to_string()))].into();
    if e.amplifier != 0 {
        m.insert("amplifier".into(), Nbt::Byte(e.amplifier as i8));
    }
    if e.duration != 0 {
        m.insert("duration".into(), Nbt::Int(e.duration));
    }
    if e.ambient {
        m.insert("ambient".into(), flag(true));
    }
    if !e.visible {
        m.insert("show_particles".into(), flag(false));
    }
    m.insert("show_icon".into(), flag(e.show_icon));
    if let Some(h) = &e.hidden {
        m.insert("hidden_effect".into(), saved_effect(h));
    }
    Nbt::Compound(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdk_core::nbt::path;

    fn new_sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        Sim::new(data.clone(), crate::Rules::detect(&data))
    }

    /// `BrewingStandBlockEntity.serverTick` keeps what the fuel began at, which
    /// `saveAdditional` writes.
    #[test]
    fn a_brewing_stand_saves_what_its_fuel_began_at() {
        let mut sim = new_sim();
        let pos = Pos::new(1, 2, 3);
        let s = sim.p.data.block_index("minecraft:brewing_stand").map(|b| sim.p.default_of(b)).unwrap();
        sim.put(pos, s);
        let powder = sim.stack_of("minecraft:blaze_powder");
        let Some(Data::Container(inv)) = sim.bes.get_mut(pos).map(|b| &mut b.data) else { panic!() };
        inv.items[4] = Some(powder);
        let uses = sim.p.data.item("minecraft:blaze_powder").and_then(|i| i.brewing_fuel).expect("a fuel").0;
        sim.brewing_tick(pos, s);
        let m = sim.saved_block_entity_data(sim.bes.get(pos).unwrap(), s);
        assert_eq!((&m["Fuel"], &m["total_fuel"], &m["total_brew_time"]), (&Nbt::Int(uses), &Nbt::Int(uses), &Nbt::Int(0)));
    }

    const HERE: Pos = Pos::new(0, 2, 0);

    fn put(sim: &mut Sim, pos: Pos, block: &str) {
        let s = sim.p.data.id_of(&rdk_core::BlockState::parse(block).unwrap()).unwrap();
        sim.put(pos, s);
    }

    fn block_tag(sim: &Sim, pos: Pos) -> Map {
        sim.saved_block_entity_data(sim.bes.get(pos).unwrap(), sim.get(pos))
    }

    /// `JigsawBlockEntity.loadAdditional`: `getDefaultJointType` without a joint, or with one
    /// that is no joint.
    #[test]
    fn a_jigsaw_without_a_joint_takes_its_blocks() {
        for (side, tag, want) in [
            ("north_up", "{}", "aligned"),
            ("up_north", "{}", "rollable"),
            ("down_east", "{joint:\"odd\"}", "rollable"),
            ("east_up", "{joint:\"rollable\"}", "rollable"),
        ] {
            let mut sim = new_sim();
            put(&mut sim, HERE, &format!("jigsaw[orientation={side}]"));
            sim.load_block_entity(HERE, from_snbt(tag).unwrap());
            assert_eq!(block_tag(&sim, HERE)["joint"], Nbt::String(want.into()), "{side} {tag}");
        }
    }

    /// `tryLoadLootTable`: a container with a loot table does not read its items; a furnace has
    /// no loot table.
    #[test]
    fn a_loot_table_comes_before_the_items() {
        let items = "Items:[{Slot:0b,id:\"minecraft:stone\",count:1}]";
        let filled = |block: &str, tag: String| {
            let mut sim = new_sim();
            put(&mut sim, HERE, block);
            sim.load_block_entity(HERE, from_snbt(&tag).unwrap());
            let Some(Data::Container(inv)) = sim.bes.get(HERE).map(|b| &b.data) else { panic!("{block}") };
            inv.items.iter().any(Option::is_some)
        };
        let table = "LootTable:\"minecraft:chests/simple_dungeon\"";
        for block in ["chest", "barrel", "hopper", "dispenser", "shulker_box"] {
            assert!(filled(block, format!("{{{items}}}")), "{block}");
            assert!(!filled(block, format!("{{{items},{table}}}")), "{block}");
        }
        assert!(filled("furnace", format!("{{{items},{table}}}")));
    }

    /// `setDirection` turns a frame and a painting over the saved `Rotation`, and
    /// `from3DDataValue` and `from2DDataValue` wrap what is out of range.
    #[test]
    fn hanging_entities_turn_with_their_side() {
        for (tag, key, side, rot) in [
            ("{id:item_frame,Facing:3b}", "Facing", 3, [0.0, 0.0]),
            ("{id:item_frame,Facing:4b}", "Facing", 4, [90.0, 0.0]),
            ("{id:item_frame,Facing:1b}", "Facing", 1, [0.0, -90.0]),
            ("{id:item_frame}", "Facing", 0, [0.0, 90.0]),
            ("{id:item_frame,Facing:8b}", "Facing", 2, [180.0, 0.0]),
            ("{id:item_frame,Facing:-3b}", "Facing", 3, [0.0, 0.0]),
            ("{id:painting,variant:kebab,facing:5b}", "facing", 1, [90.0, 0.0]),
            ("{id:painting,variant:kebab,facing:-1b}", "facing", 1, [90.0, 0.0]),
            ("{id:painting,variant:kebab}", "facing", 0, [0.0, 0.0]),
        ] {
            let mut sim = new_sim();
            let mut tag_with = from_snbt(tag).unwrap();
            let Nbt::Compound(m) = &mut tag_with else { panic!() };
            m.insert("Rotation".into(), from_snbt("[45f,0f]").unwrap());
            m.insert("block_pos".into(), block_pos(HERE));
            let uid = sim.load_entity(&tag_with, Some([0.5, 2.5, 0.5])).expect(tag);
            let Nbt::Compound(m) = sim.saved_entity(sim.index_of(uid).unwrap()) else { panic!() };
            assert_eq!(m[key], Nbt::Byte(side), "{tag}");
            assert_eq!(m["Rotation"], Nbt::List(rot.map(Nbt::Float).to_vec()), "{tag}");
        }
    }

    /// `TypedEntityData.loadInto` merges into what the new block entity saves, so keys the item
    /// leaves out keep the block's own, and `CommandBlock.setPlacedBy` leaves them.
    #[test]
    fn an_item_with_data_keeps_the_blocks_own_defaults() {
        let place = |item: &str, data: &str| {
            let mut sim = new_sim();
            put(&mut sim, HERE, "stone");
            sim.player.game_master = true;
            let mut stack = sim.held(item);
            stack.components = Some(format!("{{\"minecraft:block_entity_data\":{data}}}"));
            assert!(sim.use_item_on(HERE, &stack, Dir::Up, [0.5, 3.0, 0.5], Dir::North), "{item}");
            block_tag(&sim, HERE.above())
        };
        let m = place("chain_command_block", "{id:\"minecraft:command_block\",Command:\"say hi\"}");
        assert_eq!((&m["auto"], &m["Command"]), (&Nbt::Byte(1), &Nbt::String("say hi".into())));
        let m = place("command_block", "{id:\"minecraft:command_block\",Command:\"say hi\"}");
        assert_eq!(m["auto"], Nbt::Byte(0));
        let m = place("command_block", "{id:\"minecraft:command_block\",auto:1b}");
        assert_eq!(m["auto"], Nbt::Byte(1));
        let m = place("structure_block", "{id:\"minecraft:structure_block\",name:\"minecraft:a\"}");
        assert_eq!((&m["mode"], &m["name"]), (&Nbt::String("LOAD".into()), &Nbt::String("minecraft:a".into())));
    }

    /// `restoreLeashFromSave`: by UUID once the holder is there, or by a knot made on the fence;
    /// without its holder the entity drops a lead after 100 ticks.
    #[test]
    fn a_saved_leash_finds_its_holder() {
        let mut sim = new_sim();
        let load = |sim: &mut Sim, tag: &str, x: f64| sim.load_entity(&from_snbt(tag).unwrap(), Some([x, 2.0, 0.5])).unwrap();
        let cow = load(&mut sim, "{id:cow,NoAI:1b,NoGravity:1b,leash:{UUID:[I;1,2,3,4]}}", 0.5);
        let boat = load(&mut sim, "{id:oak_boat,NoGravity:1b,leash:[I;2,2,0]}", 1.5);
        let lost = load(&mut sim, "{id:pig,NoAI:1b,NoGravity:1b,leash:{UUID:[I;9,9,9,9]}}", 3.5);
        let saved = |sim: &Sim, uid| path(&sim.saved_entity(sim.index_of(uid).unwrap()), &["leash"]).cloned();
        let held_by = |n| from_snbt(&format!("{{UUID:[I;{n}]}}")).ok();
        assert_eq!(saved(&sim, cow), held_by("1,2,3,4"));
        assert_eq!(saved(&sim, boat), Some(block_pos(Pos::new(2, 2, 0))));
        put(&mut sim, Pos::new(2, 2, 0), "oak_fence");
        sim.run(1);
        assert_eq!(sim.leash_holder_of(cow), None);
        assert!(sim.leash_holder_of(boat).is_some());
        let holder = load(&mut sim, "{id:sheep,UUID:[I;1,2,3,4],NoAI:1b,NoGravity:1b}", 1.5);
        sim.run(1);
        assert_eq!(sim.leash_holder_of(cow), Some(holder));
        assert_eq!(saved(&sim, cow), held_by("1,2,3,4"));
        assert_eq!(saved(&sim, boat), Some(block_pos(Pos::new(2, 2, 0))));
        let leads = |sim: &Sim| {
            let lead = |e: &&crate::Entity| matches!(&e.kind, EntityKind::Item { stack, .. } if stack.item == "minecraft:lead");
            sim.entities.iter().filter(lead).count()
        };
        sim.run(90);
        assert_eq!((leads(&sim), saved(&sim, lost)), (0, held_by("9,9,9,9")));
        sim.run(12);
        assert_eq!((leads(&sim), saved(&sim, lost)), (1, None));
    }
}

//! Block entities and entities as the game saves them (`BlockEntity.saveWithFullMetadata`,
//! `Entity.saveWithoutId`): what a loot condition, a structure block or `/data` reads. A block
//! entity's tag holds the fields the simulator keeps there; this adds the ones it keeps beside
//! the tag, and the defaults of a block entity that was never given a tag.

use crate::Sim;
use crate::entity::EntityKind;
use crate::vibration::{Source, VibrationInfo};
use crate::world::{BlockEntity, Data};
use rdk_core::Pos;
use rdk_core::data::StateId;
use rdk_core::nbt::{Nbt, from_snbt};
use std::collections::HashMap;

type Map = HashMap<String, Nbt>;

/// A list of doubles, as `Vec3.CODEC` writes a place.
pub(crate) fn vec3(v: [f64; 3]) -> Nbt {
    Nbt::List(v.iter().map(|c| Nbt::Double(*c)).collect())
}

/// `BlockPos.CODEC`.
fn block_pos(p: Pos) -> Nbt {
    Nbt::IntArray(rdk_core::nbt::IntArray::new(vec![p.x, p.y, p.z]))
}

fn flag(on: bool) -> Nbt {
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
            ("distance".to_string(), Nbt::Float(v.distance)),
            ("pos".to_string(), vec3(v.pos)),
        ]
        .into();
        if let Some(Source::Entity(uid) | Source::Retained { uid, .. }) = v.source {
            m.insert("source".into(), crate::trial_spawner::uuid_nbt(uid));
        }
        if let Some(uid) = v.owner {
            m.insert("projectile_owner".into(), crate::trial_spawner::uuid_nbt(uid));
        }
        Nbt::Compound(m)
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
        if let Some(Nbt::Compound(tag)) = &be.nbt {
            m.extend(tag.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        for k in ["id", "x", "y", "z"] {
            m.remove(k);
        }
        m.entry("components".into()).or_insert_with(|| Nbt::Compound(Map::new()));
        match &be.data {
            Data::Comparator { output } => _ = m.insert("OutputSignal".into(), Nbt::Int(*output)),
            Data::Moving(v) => {
                m.insert("blockState".into(), self.saved_state(v.moved));
                m.insert("facing".into(), Nbt::Int(v.dir as i32));
                m.insert("progress".into(), Nbt::Float(v.progress_o));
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
                        put("Fuel", Nbt::Int(inv.brew.fuel));
                        put("speed_multiplier", Nbt::Float(inv.brew.speed));
                    }
                    "furnace" | "smoker" | "blast_furnace" => {
                        put("cooking_time_spent", Nbt::Int(inv.cook.spent));
                        put("cooking_total_time", Nbt::Int(inv.cook.total));
                        put("lit_time_remaining", Nbt::Int(inv.cook.lit));
                        put("lit_total_time", Nbt::Int(inv.cook.lit_total));
                        put("speed_multiplier", Nbt::Float(inv.cook.speed));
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
                let mut selector: Map = [("tick".to_string(), Nbt::Long(-1))].into();
                if let Some((v, tick)) = &l.candidate {
                    selector.insert("event".into(), self.saved_vibration(v));
                    selector.insert("tick".into(), Nbt::Long(*tick));
                }
                let mut data: Map = [
                    ("selector".to_string(), Nbt::Compound(selector)),
                    ("event_delay".to_string(), Nbt::Int(l.travel)),
                ]
                .into();
                if let Some(v) = &l.current {
                    data.insert("event".into(), self.saved_vibration(v));
                }
                m.insert("listener".into(), Nbt::Compound(data));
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

    /// `Entity.saveWithoutId`: the fields every entity has and those of the kinds the simulator
    /// writes out here; a mob's own beyond `Mob` and `AgeableMob` are not among them.
    pub(crate) fn saved_entity(&self, j: usize) -> Nbt {
        let e = &self.entities[j];
        let mut m = Map::new();
        let mut put = |k: &str, v: Nbt| _ = m.insert(k.to_string(), v);
        let vehicle = e.vehicle.and_then(|u| self.index_of(u)).map(|v| self.entities[v].pos);
        put("Pos", vec3(vehicle.map_or(e.pos, |v| [v[0], e.pos[1], v[2]])));
        put("Motion", vec3(e.vel));
        let (y_rot, x_rot) = self.entity_rot(j);
        put("Rotation", Nbt::List(vec![Nbt::Float(y_rot), Nbt::Float(x_rot)]));
        put("fall_distance", Nbt::Double(e.fall_distance));
        put("Fire", Nbt::Short(e.fire as i16));
        put("Air", Nbt::Short(if self.is_living(j) { self.living(j).air as i16 } else { 300 }));
        put("OnGround", flag(e.on_ground));
        put("Invulnerable", flag(self.is_living(j) && self.living(j).invulnerable));
        put("PortalCooldown", Nbt::Int(e.portal_cooldown));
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
                    put("Thrower", crate::trial_spawner::uuid_nbt(uid));
                }
                if stack.count > 0 {
                    put("Item", crate::held::stack_to_nbt(stack));
                }
            }
            EntityKind::PrimedTnt { fuse, power, .. } => {
                put("fuse", Nbt::Short(*fuse as i16));
                let tnt = self.p.data.block_index("minecraft:tnt").map(|b| self.p.default_of(b));
                if let Some(s) = tnt {
                    put("block_state", self.saved_state(s));
                }
                if *power != 4.0 {
                    put("explosion_power", Nbt::Float(*power));
                }
                if let Some(uid) = e.owner {
                    put("owner", crate::trial_spawner::uuid_nbt(uid));
                }
            }
            EntityKind::FallingBlock { state, time, cancel_drop, hurts } => {
                put("BlockState", self.saved_state(*state));
                put("Time", Nbt::Int(*time));
                put("DropItem", flag(true));
                put("HurtEntities", flag(hurts.is_some()));
                put("FallHurtAmount", Nbt::Float(hurts.map_or(0.0, |h| h.0)));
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
                put("Health", Nbt::Float(l.health));
                put("HurtTime", Nbt::Short(l.hurt_time as i16));
                put("DeathTime", Nbt::Short(l.death_time as i16));
                put("AbsorptionAmount", Nbt::Float(l.absorption));
                put("FallFlying", flag(false));
                if let Some(p) = l.sleeping {
                    put("sleeping_pos", block_pos(p));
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
                if let Some(mob) = &l.mob {
                    put("CanPickUpLoot", flag(mob.can_pick_up_loot));
                    put("PersistenceRequired", flag(mob.persistent));
                    if mob.no_ai {
                        put("NoAI", flag(true));
                    }
                }
                if let Some(d) = self.entity_villager_data(j) {
                    let data = [
                        ("type".to_string(), Nbt::String(format!("minecraft:{}", d.kind.name()))),
                        ("profession".to_string(), Nbt::String(format!("minecraft:{}", d.profession.name()))),
                        ("level".to_string(), Nbt::Int(d.level)),
                    ];
                    put("VillagerData", Nbt::Compound(data.into()));
                }
            }
            _ => {}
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

//! Entities made and changed from saved data: `EntityType.loadEntityRecursive`, `Entity.load` and
//! the `readAdditionalSaveData` of the kinds the simulator has. Structures, `/summon` and
//! `/data ... entity` use it. What an entity saves is written in the `saved` module.
//!
//! A key the game only shows or keeps (`CustomName`, `data`, a display's look) is kept in
//! [`Entity::rest`](crate::entity::Entity) and saved again. A key that would change what the
//! entity does, but that is not read here, is kept too and noted. What older versions and servers
//! with mods left behind is dropped, as the game reads and saves none of it.

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{LivingOptions, Modifier, Operation, Slot, WaypointIcon};
use crate::mob::MobOptions;
use crate::projectile::{Pickup, Throwable};
use crate::still::{Cloud, Shown};
use crate::world::{Inventory, Stack};
use rdk_core::nbt::{Nbt, byte_value, long_value, short_value};
use rdk_core::{Dir, Pos};
use std::collections::HashMap;

/// `NumericTag.intValue`.
pub(crate) use rdk_core::nbt::int_value as int;

pub(crate) type Map = HashMap<String, Nbt>;

/// `ValueInput` over a compound: the typed reads with their defaults.
pub(crate) struct Input<'a>(pub(crate) &'a Map);

impl Input<'_> {
    /// `NumericTag.asNumber`, as a double.
    pub(crate) fn number(&self, k: &str) -> Option<f64> {
        number(self.0.get(k)?)
    }

    /// `getInt`: `NumericTag.intValue`, which floors a fraction.
    pub(crate) fn int(&self, k: &str) -> Option<i32> {
        int(self.0.get(k)?)
    }

    pub(crate) fn int_or(&self, k: &str, or: i32) -> i32 {
        self.int(k).unwrap_or(or)
    }

    /// `getShortOr`.
    pub(crate) fn short_or(&self, k: &str, or: i16) -> i32 {
        self.0.get(k).and_then(short_value).unwrap_or(or) as i32
    }

    /// `getByteOr`.
    pub(crate) fn byte_or(&self, k: &str, or: i8) -> i32 {
        self.0.get(k).and_then(byte_value).unwrap_or(or) as i32
    }

    pub(crate) fn long(&self, k: &str) -> Option<i64> {
        long_value(self.0.get(k)?)
    }

    pub(crate) fn float_or(&self, k: &str, or: f32) -> f32 {
        match self.0.get(k) {
            Some(Nbt::Float(f)) => *f,
            Some(v) => number(v).map_or(or, |n| n as f32),
            None => or,
        }
    }

    fn double_or(&self, k: &str, or: f64) -> f64 {
        self.number(k).unwrap_or(or)
    }

    /// `getBooleanOr`: any number whose byte is not 0.
    pub(crate) fn flag_or(&self, k: &str, or: bool) -> bool {
        self.0.get(k).and_then(byte_value).map_or(or, |n| n != 0)
    }

    pub(crate) fn flag(&self, k: &str) -> bool {
        self.flag_or(k, false)
    }

    pub(crate) fn text(&self, k: &str) -> Option<&str> {
        match self.0.get(k)? {
            Nbt::String(s) => Some(s),
            _ => None,
        }
    }

    /// An `Identifier` without the `minecraft:` it may have.
    fn name(&self, k: &str) -> Option<&str> {
        self.text(k).map(|s| s.trim_start_matches("minecraft:"))
    }

    /// `Vec3.CODEC` or `Vec2.CODEC`: a list of exactly `N` numbers.
    pub(crate) fn numbers<const N: usize>(&self, k: &str) -> Option<[f64; N]> {
        let Nbt::List(l) = self.0.get(k)? else { return None };
        let v: Vec<f64> = l.iter().map(number).collect::<Option<_>>()?;
        v.try_into().ok()
    }

    /// `DyeColor.LEGACY_ID_CODEC`: by a byte, white for one that is no dye.
    pub(crate) fn dye(&self, k: &str, or: &'static str) -> &'static str {
        self.int(k).map_or(or, |n| COLORS.get(n as i8 as usize).copied().unwrap_or(COLORS[0]))
    }

    /// `BlockPos.CODEC`.
    pub(crate) fn block_pos(&self, k: &str) -> Option<Pos> {
        block_pos(self.0.get(k)?)
    }
}

pub(crate) fn number(v: &Nbt) -> Option<f64> {
    Some(match v {
        Nbt::Byte(n) => *n as f64,
        Nbt::Short(n) => *n as f64,
        Nbt::Int(n) => *n as f64,
        Nbt::Long(n) => *n as f64,
        Nbt::Float(n) => *n as f64,
        Nbt::Double(n) => *n,
        _ => return None,
    })
}

/// The ids of entities known only by their UUID start here, out of reach of the counter.
const ABSENT: u64 = 1 << 40;

/// `UUIDUtil.CODEC`: an int array of four.
pub(crate) fn uuid(v: &Nbt) -> Option<[i32; 4]> {
    let Nbt::IntArray(a) = v else { return None };
    a.iter().copied().collect::<Vec<_>>().try_into().ok()
}

/// `BlockPos.CODEC` over `NbtOps`: an int array, or a list, of three.
pub(crate) fn block_pos(v: &Nbt) -> Option<Pos> {
    let n: Vec<i32> = match v {
        Nbt::IntArray(a) => a.iter().copied().collect(),
        Nbt::List(l) => l.iter().map(int).collect::<Option<_>>()?,
        _ => return None,
    };
    match n[..] {
        [x, y, z] => Some(Pos::new(x, y, z)),
        _ => None,
    }
}

/// Keys every entity reads here.
const COMMON: &[&str] = &[
    "id", "Pos", "Motion", "Rotation", "fall_distance", "Fire", "Air", "OnGround", "Invulnerable", "invulnerable_time",
    "PortalCooldown", "Silent", "NoGravity", "TicksFrozen", "Tags", "Passengers",
];

/// Keys that change nothing the simulator would do otherwise.
const SHOWN: &[&str] = &[
    "UUID", "CustomName", "CustomNameVisible", "Glowing", "HasVisualFire", "data", "LeftHanded",
    // `Display`: how it is drawn.
    "transformation", "interpolation_duration", "start_interpolation", "teleport_duration", "billboard", "view_range",
    "shadow_radius", "shadow_strength", "glow_color_override", "brightness", "item_display", "line_width",
    "text_opacity", "background", "shadow", "see_through", "default_background", "alignment",
    // Armor stands and mannequins, minecarts, primed TNT, fireballs, clouds, crystals.
    "Pose", "profile", "hidden_layers", "main_hand", "hide_description", "description", "DisplayState", "DisplayOffset",
    "block_state", "Item", "width", "height", "custom_particle", "beam_target", "SoundEvent", "TrackOutput", "LastOutput",
];

/// What older versions wrote, and Forge, NeoForge, Paper and Litematica add: no class of the game
/// reads these names, and no data fixer does either.
const GONE: &[&str] = &[
    "HurtByTimestamp", "TransferCooldown", "Leashed", "AngryAt", "Anger", "Angry", "AttackTime", "Dimension",
    "ShotFromCrossbow", "PlayerSpawned", "Riches", "Willing", "WorldUUIDLeast", "WorldUUIDMost", "RideCount",
    "ForgeCaps", "ForgeData", "NeoForgeData", "CanUpdate", "UpdateBlocked", "Lifespan", "LastEntityID", "entityId",
    "AABB",
];

/// Whether nothing in the game knows the key `k`: one of [`GONE`], or a mod's or a server's with its
/// name in front (`forge:spawn_type`, `Paper.Origin`), which no key of an entity in the game has.
fn is_gone(k: &str) -> bool {
    GONE.contains(&k) || k.contains([':', '.'])
}

/// Whether a key the game always saves holds what an entity has anyway.
fn is_default(k: &str, v: &Nbt) -> bool {
    match (k, v) {
        ("FallFlying", v) => number(v) == Some(0.0),
        _ => false,
    }
}

impl Sim {
    /// `EntityReference.read`: the entity a saved UUID stands for. An entity that is not in the
    /// level has an id too, once [`Sim::meet_uuids`] has seen the data.
    pub(crate) fn entity_by_uuid(&self, v: &Nbt) -> Option<u64> {
        let levels = std::iter::once(self).chain(self.other_levels());
        let own = levels.flat_map(|s| s.entities.iter()).find(|e| e.alive && e.rest.get("UUID") == Some(v)).map(|e| e.uid);
        own.or_else(|| crate::trial_spawner::uuid_uid(v)).or_else(|| self.uuids.get(&uuid(v)?).copied())
    }

    /// Gives every UUID in `v` that names no entity of the level an id to be referred to by: an
    /// owner who is away stays the owner. The entity takes that id if it is loaded later.
    pub(crate) fn meet_uuids(&mut self, v: &Nbt) {
        match v {
            Nbt::Compound(m) => {
                for (_, v) in m.iter().filter(|(k, _)| !matches!(k.as_str(), "UUID" | "Passengers")) {
                    self.meet_uuids(v);
                }
            }
            Nbt::List(l) => l.iter().for_each(|v| self.meet_uuids(v)),
            v => {
                if let Some(k) = uuid(v)
                    && self.entity_by_uuid(v).is_none()
                {
                    self.uuids.insert(k, ABSENT + self.uuids.len() as u64);
                }
            }
        }
    }

    /// `BlockState.CODEC` over what `saved_state` writes. The game reads the older `Name` and
    /// `Properties` only through its data fixer.
    pub(crate) fn state_from_nbt(&self, v: &Nbt) -> Option<rdk_core::data::StateId> {
        let (id, props) = match v {
            Nbt::String(id) => (id, None),
            Nbt::Compound(m) => match m.get("id").or_else(|| m.get("Name"))? {
                Nbt::String(id) => (id, m.get("properties").or_else(|| m.get("Properties"))),
                _ => return None,
            },
            _ => return None,
        };
        let full = if id.contains(':') { id.clone() } else { format!("minecraft:{id}") };
        let mut s = self.p.default_of(self.p.data.block_index(&full)?);
        if let Some(Nbt::Compound(m)) = props {
            for (k, v) in m {
                let Nbt::String(v) = v else { continue };
                if self.p.info(s).props.iter().any(|(p, vs)| p == k && vs.iter().any(|x| x == v)) {
                    s = self.p.data.with(s, k, v);
                }
            }
        }
        Some(s)
    }

    /// `EntityType.loadEntityRecursive`: the entity `tag` saves, its passengers riding it, added
    /// to the level; `at` replaces the place of each.
    /// `None` when `id` names nothing that can be made.
    pub fn load_entity(&mut self, tag: &Nbt, at: Option<[f64; 3]>) -> Option<u64> {
        let Nbt::Compound(m) = tag else { return None };
        self.load_entity_at(m, at)
    }

    /// What entity `uid` saves (`Entity.saveWithoutId`), as `/data get entity` shows it.
    pub fn entity_data(&self, uid: u64) -> Option<Nbt> {
        self.index_of(uid).map(|i| self.saved_entity(i))
    }

    /// The type of entity `uid`, such as `minecraft:zombie`.
    pub fn entity_type(&self, uid: u64) -> Option<String> {
        self.index_of(uid).map(|i| self.entity_type_id(i))
    }

    /// What the block entity at `pos` saves (`BlockEntity.saveWithFullMetadata`), as
    /// `/data get block` shows it.
    pub fn block_entity_data(&self, pos: Pos) -> Option<Nbt> {
        self.bes.get(pos).map(|be| self.saved_block_entity(be, self.get(pos), pos))
    }

    pub(crate) fn load_entity_at(&mut self, m: &Map, at: Option<[f64; 3]>) -> Option<u64> {
        let input = Input(m);
        let id = input.name("id")?.to_string();
        let pos = at.unwrap_or_else(|| input.numbers::<3>("Pos").unwrap_or([0.0; 3]));
        let i = self.make_entity(&id, pos, m)?;
        let met = m.get("UUID").and_then(uuid).and_then(|k| self.uuids.get(&k).copied());
        if let Some(met) = met.filter(|u| self.index_of(*u).is_none()) {
            self.entities[i].number = Some(self.entities[i].uid);
            self.entities.renumber(i, met);
        }
        let uid = self.entities[i].uid;
        self.read_entity(i, m);
        if at.is_some() {
            // `BlockAttachedEntity.setPos` keeps only the block; the place is worked out from it.
            if matches!(self.entities[i].kind, EntityKind::Attached(_)) {
                self.attached_set_pos(i, pos);
            } else {
                self.set_entity_pos(i, pos);
            }
            let pos = self.entities[i].pos;
            self.entities[i].old_pos = pos;
        }
        if let Some(Nbt::List(riders)) = m.get("Passengers") {
            for r in riders {
                let Nbt::Compound(r) = r else { continue };
                let Some(p) = self.load_entity_at(r, at) else { continue };
                // `startRiding(entity, true, false)`.
                if let (Some(p), Some(v)) = (self.index_of(p), self.index_of(uid)) {
                    self.entity_start_riding_with(p, v, true, false);
                }
            }
        }
        // An item entity with no item is discarded as it is read.
        self.index_of(uid).map(|_| uid)
    }

    /// `EntityType.create` and `restoreFrom` for an entity that comes from another level: what
    /// `m` saves of it under a new `Entity.getId` and the UUID it had. Returns its index.
    pub(crate) fn restore_entity(&mut self, id: &str, m: &Map, uid: u64) -> Option<usize> {
        let at = Input(m).numbers::<3>("Pos")?;
        if let Some(id) = self.crossing_ids.pop_front() {
            self.next_entity_id(id);
        }
        let i = self.make_entity(id.trim_start_matches("minecraft:"), at, m)?;
        self.entities[i].number = Some(self.entities[i].uid);
        self.entities.renumber(i, uid);
        self.read_entity(i, m);
        self.index_of(uid)
    }

    /// `EntityType.create`: a new entity of type `id` as its constructor leaves it. A hanging
    /// entity is made with what it hangs on, which its box is worked out from.
    fn make_entity(&mut self, id: &str, at: [f64; 3], m: &Map) -> Option<usize> {
        let full = format!("minecraft:{id}");
        let stack = |sim: &Sim, item: &str| sim.stack_of(&format!("minecraft:{item}"));
        let still = [0.0; 3];
        if self.type_classes(&full).iter().any(|c| c == "Mob") {
            // `load` sets the yaw to the saved one or 0: the constructor's draw does not stay.
            let opts = MobOptions { reason: None, ..Default::default() };
            let uid = self.summon_mob(&full, at, &opts)?;
            return self.index_of(uid);
        }
        let kind = match id {
            "item" => {
                let stack = Stack { item: "minecraft:air".into(), count: 0, max: 64, components: None };
                EntityKind::Item { stack, age: 0, pickup_delay: 0 }
            }
            "tnt" => EntityKind::PrimedTnt { fuse: 80, power: 4.0, by_player: false },
            "falling_block" => {
                let state = self.default_by_id("minecraft:sand")?;
                EntityKind::FallingBlock { state, time: 0, cancel_drop: false, hurts: None }
            }
            "experience_orb" => EntityKind::ExperienceOrb { value: 0, count: 1, age: 0, following: None },
            "arrow" | "spectral_arrow" | "trident" => EntityKind::Arrow {
                spectral: id == "spectral_arrow",
                trident: (id == "trident").then_some(crate::Trident { loyalty: 0, dealt_damage: false }),
                stack: stack(self, id),
                in_ground: false,
                in_ground_time: 0,
                life: 0,
                shake: 0,
                pickup: Pickup::Disallowed,
                last_state: None,
                extra: Default::default(),
            },
            "snowball" => EntityKind::Thrown { what: Throwable::Snowball, stack: stack(self, id) },
            "ice_ball" => EntityKind::Thrown { what: Throwable::IceBall, stack: stack(self, id) },
            "egg" => EntityKind::Thrown { what: Throwable::Egg, stack: stack(self, id) },
            "ender_pearl" => EntityKind::Thrown { what: Throwable::EnderPearl, stack: stack(self, id) },
            "experience_bottle" => EntityKind::Thrown { what: Throwable::ExperienceBottle, stack: stack(self, id) },
            "splash_potion" => EntityKind::Thrown { what: Throwable::SplashPotion, stack: stack(self, id) },
            "lingering_potion" => EntityKind::Thrown { what: Throwable::LingeringPotion, stack: stack(self, id) },
            "small_fireball" => EntityKind::SmallFireball { stack: stack(self, "fire_charge"), acceleration: 0.1 },
            "fireball" => EntityKind::LargeFireball { acceleration: 0.1, power: 1 },
            "dragon_fireball" => EntityKind::DragonFireball { acceleration: 0.1 },
            "wither_skull" => EntityKind::WitherSkull { acceleration: 0.1, dangerous: false },
            "wind_charge" => EntityKind::WindCharge { acceleration: 0.0, no_deflect: 5, breeze: false },
            "breeze_wind_charge" => EntityKind::WindCharge { acceleration: 0.0, no_deflect: 0, breeze: true },
            "firework_rocket" => {
                EntityKind::Firework { stack: stack(self, id), life: 0, lifetime: 0, at_angle: false, attached: None }
            }
            "llama_spit" => EntityKind::LlamaSpit,
            "area_effect_cloud" => EntityKind::AreaEffectCloud(Box::default()),
            "evoker_fangs" => EntityKind::EvokerFangs { warmup: 0, life: 22, sent_spike: false, owner: None },
            "ominous_item_spawner" => EntityKind::OminousItemSpawner { stack: None, spawn_after: 0 },
            "marker" => EntityKind::Marker,
            "interaction" => EntityKind::Interaction {
                width: 1.0,
                height: 1.0,
                response: false,
                attack: None,
                interaction: None,
            },
            "block_display" => EntityKind::Display(Shown::Block(self.default_by_id("minecraft:air")?)),
            "item_display" => EntityKind::Display(Shown::Item(None)),
            "text_display" => EntityKind::Display(Shown::Text(String::new())),
            // `BlockAttachedEntity`: at `block_pos` when that is within 16 blocks of `Pos`.
            "item_frame" | "glow_item_frame" | "painting" | "leash_knot" | "cushion" => {
                let cell = Pos::new(at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32);
                let near = |p: &Pos| {
                    let d = *p - cell;
                    let (x, y, z) = (d.x as f64, d.y as f64, d.z as f64);
                    x * x + y * y + z * z < 256.0
                };
                let block = Input(m).block_pos("block_pos").filter(near).unwrap_or(cell);
                let mut tag = m.clone();
                tag.insert("block_pos".into(), crate::saved::block_pos(block));
                tag.insert("Pos".into(), crate::saved::vec3(at));
                // Down when missing (`Direction.LEGACY_ID_CODEC`), as `load_attached` reads it.
                let uid = self.load_attached(&Nbt::Compound(tag))?;
                return self.index_of(uid);
            }
            _ => {
                let uid = if crate::minecart::CartKind::from_id(&full).is_some() {
                    self.summon_minecart(&full, at, still)
                } else if crate::boat::is_boat(&full) {
                    self.summon_boat(&full, at, 0.0)
                } else {
                    match id {
                        "end_crystal" => Some(self.summon_end_crystal(at)),
                        "eye_of_ender" => Some(self.summon_eye_of_ender(at, still, None)),
                        "shulker_bullet" => Some(self.summon_shulker_bullet(at, still, None)),
                        "lightning_bolt" => Some(self.summon_lightning(at, false)),
                        _ => self.summon_living(&full, at, &LivingOptions::default()),
                    }
                }?;
                return self.index_of(uid);
            }
        };
        let i = self.add_entity(kind, at, still);
        if matches!(id, "area_effect_cloud" | "ominous_item_spawner" | "marker" | "interaction") || id.ends_with("_display") {
            self.entities[i].no_physics = true;
        }
        Some(i)
    }

    /// `Entity.load` of entity `i`, new or already in the level: what every entity reads, then
    /// what its kind does.
    pub(crate) fn read_entity(&mut self, i: usize, m: &Map) {
        for v in m.iter().filter(|(k, _)| !matches!(k.as_str(), "UUID" | "Passengers")).map(|(_, v)| v) {
            self.meet_uuids(v);
        }
        let input = Input(m);
        let motion = input.numbers::<3>("Motion").unwrap_or([0.0; 3]);
        if motion.iter().all(|v| v.is_finite()) {
            self.entities[i].vel = motion.map(|v| if v.abs() > 10.0 { 0.0 } else { v });
        }
        if let Some(p) = input.numbers::<3>("Pos")
            && !matches!(self.entities[i].kind, EntityKind::Attached(_))
        {
            let p = [
                p[0].clamp(-3.0000512E7, 3.0000512E7),
                p[1].clamp(-2.0E7, 2.0E7),
                p[2].clamp(-3.0000512E7, 3.0000512E7),
            ];
            self.set_entity_pos(i, p);
            self.entities[i].old_pos = p;
        }
        let rot = input.numbers::<2>("Rotation").unwrap_or([0.0; 2]).map(|v| v as f32);
        // `setYRot` and `setXRot` keep each within a turn, and the pitch within a quarter.
        self.set_entity_rot(i, rot[0] % 360.0, (rot[1] % 360.0).clamp(-90.0, 90.0));
        let tags = match m.get("Tags") {
            Some(Nbt::List(l)) => {
                l.iter().filter_map(|t| if let Nbt::String(s) = t { Some(s.clone()) } else { None }).collect()
            }
            _ => Vec::new(),
        };
        let e = &mut self.entities[i];
        e.last_known_pos = None;
        e.fall_distance = input.double_or("fall_distance", 0.0);
        e.fire = input.short_or("Fire", 0);
        e.on_ground = input.flag("OnGround");
        e.invulnerable_time = input.int_or("invulnerable_time", 0);
        e.portal_cooldown = input.int_or("PortalCooldown", 0);
        e.tags.clear();
        for t in tags {
            if !e.tags.contains(&t) {
                e.tags.push(t);
            }
        }
        let mut read: Vec<&str> = COMMON.to_vec();
        if self.is_living(i) {
            read.extend(self.read_living(i, m));
        } else {
            read.extend(self.read_other(i, m));
            // An attached entity and an end crystal keep their own.
            let own = matches!(self.entities[i].kind, EntityKind::Attached(_) | EntityKind::EndCrystal { .. });
            let e = &mut self.entities[i];
            e.invulnerable = input.flag("Invulnerable") && !own;
            e.no_gravity = input.flag("NoGravity");
            e.silent = input.flag("Silent");
            e.ticks_frozen = input.int_or("TicksFrozen", 0);
        }
        if self.leashable(i) {
            self.read_leash(i, m.get("leash"));
            read.push("leash");
        }
        let mut rest: Map = m.iter().filter(|(k, _)| !read.contains(&k.as_str()) && !is_gone(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut odd: Vec<&String> =
            rest.iter().filter(|(k, v)| !SHOWN.contains(&k.as_str()) && !is_default(k, v) && self.entities[i].rest.get(*k) != Some(v)).map(|(k, _)| k).collect();
        odd.sort();
        for k in odd {
            self.note_unread(i, k);
        }
        // A killer bunny names itself as it is read.
        if self.is_mob(i) && let Some(name) = self.entities[i].rest.remove("CustomName") {
            rest.insert("CustomName".into(), name);
        }
        self.entities[i].rest = rest;
    }

    /// Names the player entity `uid`, as its account would: what a structure block it places
    /// remembers, and what a command finds it by. A player is `Player` until named.
    pub fn set_player_name(&mut self, uid: u64, name: &str) {
        self.player_names.insert(uid, name.to_string());
    }

    /// `Entity.getPlainTextName`: a player's name, the text of a custom name, or the type's.
    pub(crate) fn entity_plain_name(&self, i: usize) -> Option<String> {
        if self.is_player(i) {
            let name = self.player_names.get(&self.entities[i].uid);
            return Some(name.cloned().unwrap_or_else(|| "Player".into()));
        }
        match self.entities[i].rest.get("CustomName")? {
            Nbt::String(s) => Some(s.clone()),
            Nbt::Compound(m) => Input(m).text("text").map(str::to_string),
            _ => None,
        }
    }

    fn note_unread(&mut self, i: usize, key: &str) {
        let (at, id) = (self.entities[i].block_pos(), self.entity_type_id(i));
        self.note(at, format!("{id} is loaded with `{key}`, which the simulator keeps but does not follow"));
    }

    /// `setYRot`, `setXRot`, `setOldPosAndRot`, `setYHeadRot` and `setYBodyRot`.
    pub(crate) fn set_entity_rot(&mut self, i: usize, y_rot: f32, x_rot: f32) {
        // `snapTo`'s head turn comes before the body's: a type that keeps its head near its body
        // measures it against the body as it was.
        let head = self.is_mob(i) && self.mob_kind(i).clamps_y_head_rot();
        let max = if head { self.mob_max_head_y_rot(i) } else { 0.0 };
        self.entities[i].rot = [y_rot, x_rot];
        match &mut self.entities[i].kind {
            EntityKind::Living(l) => {
                l.y_rot = y_rot;
                l.y_rot_o = y_rot;
                l.x_rot = x_rot;
                l.x_rot_o = x_rot;
                let body = l.y_body_rot;
                l.y_head_rot = if head {
                    let d = crate::mob::util::wrap_degrees(y_rot - body).clamp(-max, max);
                    crate::mob::util::wrap_degrees(body + d)
                } else {
                    y_rot
                };
                l.y_head_rot_o = l.y_head_rot;
                l.y_body_rot = y_rot;
                l.y_body_rot_o = y_rot;
            }
            EntityKind::Boat(b) => b.y_rot = y_rot,
            EntityKind::Minecart(c) => c.set_y_rot(y_rot),
            EntityKind::Attached(a) => (a.y_rot, a.x_rot) = (y_rot, x_rot),
            _ => {}
        }
    }

    /// `LivingEntity.readAdditionalSaveData` and its overrides; returns the keys read.
    fn read_living(&mut self, i: usize, m: &Map) -> Vec<&'static str> {
        let input = Input(m);
        let mut read = vec![
            "Health", "HurtTime", "DeathTime", "AbsorptionAmount", "sleeping_pos", "active_effects", "equipment",
            "attributes", "last_hurt_by_player", "last_hurt_by_player_memory_time", "last_hurt_by_mob",
            "ticks_since_last_hurt_by_mob", "Brain", "current_impulse_context_reset_grace_time",
            "current_explosion_impact_pos", "locator_bar_icon",
        ];
        let by = |k: &str| m.get(k).and_then(|v| self.entity_by_uuid(v));
        let (by_player, by_mob) = (by("last_hurt_by_player"), by("last_hurt_by_mob"));
        let ticks = self.entities[i].ticks;
        let is_mob = self.is_mob(i);
        if self.entity_is_class(i, "AbstractCubeMob") {
            read.push("Size");
            // `setSize(Size + 1, false)`, before the attributes and health are read.
            self.cube_set_size(i, input.int_or("Size", 0).wrapping_add(1), false);
        }
        let max_air = if is_mob { self.mob_kind(i).max_air_supply() } else { 300 };
        let equipment: Vec<(Slot, Stack)> = match m.get("equipment") {
            Some(Nbt::Compound(worn)) => worn
                .iter()
                .filter_map(|(k, v)| Some((Slot::parse(k)?, self.stack_from_nbt(v)?)))
                .collect(),
            _ => Vec::new(),
        };
        let mut effects = match m.get("active_effects") {
            Some(Nbt::List(l)) => l.iter().filter_map(effect_from_nbt).collect(),
            _ => Vec::new(),
        };
        effects.sort_by_key(|e| crate::living::effect_rank(e.id));
        let l = self.living_mut(i);
        l.air = input.int_or("Air", max_air);
        l.invulnerable = input.flag("Invulnerable");
        l.silent = input.flag("Silent");
        l.no_gravity = input.flag("NoGravity");
        l.ticks_frozen = input.int_or("TicksFrozen", 0);
        l.absorption = input.float_or("AbsorptionAmount", 0.0).max(0.0);
        if let Some(Nbt::List(packed)) = m.get("attributes") {
            for a in packed {
                let Nbt::Compound(a) = a else { continue };
                let a = Input(a);
                let Some(id) = a.name("id").map(|n| format!("minecraft:{n}")) else { continue };
                l.attributes.set_base(&id, a.double_or("base", 0.0));
                let Some(Nbt::List(mods)) = a.0.get("modifiers") else { continue };
                for md in mods {
                    let Nbt::Compound(md) = md else { continue };
                    let md = Input(md);
                    let (Some(name), Some(op)) = (md.text("id"), md.text("operation")) else { continue };
                    let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
                    let modifier = Modifier { id: name, amount: md.double_or("amount", 0.0), op: Operation::parse(op) };
                    l.attributes.add_modifier(&id, modifier);
                }
            }
        }
        // Put straight into `activeEffects`: what they did to the attributes is saved with those.
        l.effects = effects;
        let max = l.attributes.value("minecraft:max_health") as f32;
        l.set_health(input.float_or("Health", max));
        l.hurt_time = input.short_or("HurtTime", 0);
        l.death_time = input.short_or("DeathTime", 0);
        l.impulse_grace = input.int_or("current_impulse_context_reset_grace_time", 0);
        l.impulse_pos = input.numbers::<3>("current_explosion_impact_pos");
        l.waypoint_icon = match m.get("locator_bar_icon") {
            Some(Nbt::Compound(icon)) if matches!(icon.get("style"), Some(Nbt::String(_))) => {
                let icon = Input(icon);
                let style = crate::living::full_id(icon.text("style").unwrap_or_default());
                // `ARGB.colorFromFloat` of a colour written as three floats.
                let parts = icon.numbers::<3>("color").map(|c| c.map(|v| (v as f32 * 255.0).floor() as i32));
                let parts = parts.map(|c| c.iter().fold(-1, |colour, part| colour << 8 | part));
                WaypointIcon { style, colour: icon.0.get("color").and_then(number).map(|n| n as i32).or(parts) }
            }
            _ => WaypointIcon::default(),
        };
        l.last_hurt_by_player = by_player;
        l.last_hurt_by_player_time = input.int_or("last_hurt_by_player_memory_time", 0);
        l.last_hurt_by_mob = by_mob;
        l.last_hurt_by_mob_time = ticks.wrapping_sub(input.int_or("ticks_since_last_hurt_by_mob", 0) as u32);
        l.equipment = Default::default();
        for (slot, st) in equipment {
            l.equipment[slot as usize] = Some(st);
        }
        l.sleeping = input.block_pos("sleeping_pos");
        if l.sleeping.is_some() && !self.entities[i].first_tick {
            // `setPosToBed`, for one already in the level; a new one looks for its bed in its tick.
            self.settle_sleeper(i);
        }
        // `makeBrain(packed)`: a new brain, whose sensors draw their delays again.
        if is_mob && let Some(Nbt::Compound(b)) = m.get("Brain")
            && b.contains_key("memories")
        {
            let at = self.entities[i].block_pos();
            let packed = self.packed_brain(&m["Brain"], at);
            if let Some(mut brain) = self.mob_kind(i).make_brain(self, i) {
                brain.unpack(packed);
                self.mob_mut(i).brain = Some(brain);
            }
        }
        if let Some(a) = &mut self.living_mut(i).armor_stand {
            a.invisible = input.flag("Invisible");
            a.small = input.flag("Small");
            a.show_arms = input.flag("ShowArms");
            a.disabled_slots = input.int_or("DisabledSlots", 0);
            a.no_base_plate = input.flag("NoBasePlate");
            a.marker = input.flag("Marker");
            read.extend(["Invisible", "Small", "ShowArms", "DisabledSlots", "NoBasePlate", "Marker"]);
            let physics = self.living(i).has_physics();
            self.entities[i].no_physics = !physics;
        }
        if let Some(q) = &mut self.living_mut(i).mannequin {
            q.immovable = input.flag("immovable");
            read.push("immovable");
        }
        if is_mob {
            read.extend(self.read_mob(i, m));
        }
        read
    }

    /// `Mob.readAdditionalSaveData`, `AgeableMob`'s, `Animal`'s and `TamableAnimal`'s, and those
    /// of the types copied here; returns the keys read.
    fn read_mob(&mut self, i: usize, m: &Map) -> Vec<&'static str> {
        let input = Input(m);
        let mut read = vec!["CanPickUpLoot", "PersistenceRequired", "NoAI", "drop_chances", "home_radius", "home_pos", "LeftHanded", "DeathLootTable", "DeathLootTableSeed"];
        // `Entity.load` calls `setCustomName`, with none for a tag without it.
        self.mob_mut(i).named = false;
        self.entities[i].rest.remove("CustomName");
        if let Some(name) = m.get("CustomName") {
            self.mob_set_custom_name(i, name);
        }
        // `Vindicator.readAdditionalSaveData`, after the name: only its own key makes it one.
        if self.living(i).type_id() == "minecraft:vindicator"
            && let Some(r) = self.raider_mut(i)
        {
            r.johnny = input.flag("Johnny");
            read.push("Johnny");
        }
        let kind = self.mob_kind(i);
        let id = self.living(i).id.clone();
        let piglin = self.entity_is_class(i, "AbstractPiglin");
        let mob = self.mob_mut(i);
        mob.can_pick_up_loot = input.flag_or("CanPickUpLoot", piglin);
        mob.persistent = input.flag("PersistenceRequired");
        mob.no_ai = input.flag("NoAI");
        mob.left_handed = input.flag("LeftHanded");
        // `DropChances.CODEC`: by slot, 0.085 for one not named.
        mob.drop_chances = [0.085; 8];
        if let Some(Nbt::Compound(chances)) = m.get("drop_chances") {
            for (k, v) in chances {
                if let (Some(slot), Some(v)) = (Slot::parse(k), number(v)) {
                    mob.drop_chances[slot as usize] = v as f32;
                }
            }
        }
        mob.death_loot = input.text("DeathLootTable").map(|t| (t.to_string(), input.long("DeathLootTableSeed").unwrap_or(0)));
        mob.home_radius = input.int_or("home_radius", -1);
        if mob.home_radius >= 0 {
            mob.home = input.block_pos("home_pos").unwrap_or(Pos::new(0, 0, 0));
        }
        let ageable = mob.ageable;
        if ageable && !kind.can_be_a_baby() {
            // `AgeableMob` neither reads nor saves the age of what is never a baby.
            read.extend(["Age", "ForcedAge", "AgeLocked"]);
        }
        if ageable && kind.can_be_a_baby() {
            self.mob_set_age(i, input.int_or("Age", 0));
            let mob = self.mob_mut(i);
            mob.forced_age = input.int_or("ForcedAge", 0);
            mob.age_locked = input.flag("AgeLocked");
            read.extend(["Age", "ForcedAge", "AgeLocked"]);
        }
        if self.entity_is_class(i, "Zombie") || ["minecraft:piglin", "minecraft:zoglin"].contains(&&*id) {
            kind.set_baby(self, i, input.flag("IsBaby"));
            read.push("IsBaby");
        }
        if self.entity_is_class(i, "Animal") {
            let cause = m.get("LoveCause").and_then(|v| self.entity_by_uuid(v));
            let mob = self.mob_mut(i);
            mob.in_love = input.int_or("InLove", 0);
            mob.love_cause = cause;
            read.extend(["InLove", "LoveCause"]);
        }
        if self.entity_is_class(i, "TamableAnimal") {
            let owner = m.get("Owner").and_then(|v| self.entity_by_uuid(v));
            let sits = input.flag("Sitting");
            let mob = self.mob_mut(i);
            mob.owner = owner;
            mob.ordered_to_sit = sits;
            self.set_in_sitting_pose(i, sits);
            // `setTame`, whose side effects come only for one that is not.
            if id == "minecraft:wolf" && owner.is_none() {
                self.wolf_taming_side_effects(i);
            }
            if id == "minecraft:cat" {
                self.cat_reassess_tame_goals(i);
            }
            read.extend(["Owner", "Sitting"]);
        }
        if let Some(c) = self.mob_ext_mut::<crate::mob::kinds::CreeperExt>(i) {
            c.powered = input.flag("powered");
            c.max_swell = input.short_or("Fuse", 30);
            c.explosion_radius = input.byte_or("ExplosionRadius", 3);
            c.ignited |= input.flag("ignited");
            read.extend(["powered", "Fuse", "ExplosionRadius", "ignited"]);
        }
        if let Some(g) = self.mob_ext_mut::<crate::mob::kinds::GhastExt>(i) {
            g.explosion_power = input.byte_or("ExplosionPower", 1);
            read.push("ExplosionPower");
        }
        if id == "minecraft:sheep" {
            let color = input.dye("Color", "white");
            let uid = self.entities[i].uid;
            self.set_sheep_wool(uid, color, input.flag("Sheared"));
            read.extend(["Color", "Sheared"]);
        }
        read.extend(self.read_mob_type(i, m));
        // A villager's new brain comes once its data is read.
        kind.loaded(self, i);
        read
    }

    /// `readAdditionalSaveData` of the entities without a living body; returns the keys read.
    fn read_other(&mut self, i: usize, m: &Map) -> Vec<&'static str> {
        let input = Input(m);
        let uuid = |k: &str| m.get(k).and_then(|v| self.entity_by_uuid(v));
        let owner = uuid("Owner");
        let stack = |k: &str| m.get(k).and_then(|v| self.stack_from_nbt(v)).filter(|s| s.count > 0);
        let state = |k: &str| m.get(k).and_then(|v| self.state_from_nbt(v));
        let default_item = |item: &str| self.stack_of(item);
        const PROJECTILE: [&str; 3] = ["Owner", "LeftOwner", "HasBeenShot"];
        let mut read: Vec<&'static str> = Vec::new();
        // `Projectile`'s own, set once the kind's are.
        let mut projectile = true;
        let loaded = match &self.entities[i].kind {
            EntityKind::Minecart(_) | EntityKind::Boat(_) => {
                let slots = |inv: &mut Inventory| {
                    inv.items.iter_mut().for_each(|s| *s = None);
                    if let (None, Some(Nbt::List(items))) = (input.text("LootTable"), m.get("Items")) {
                        for it in items {
                            let Nbt::Compound(t) = it else { continue };
                            let slot = Input(t).int_or("Slot", 0) as u8 as usize;
                            if let (Some(st), Some(s)) = (self.stack_from_nbt(it), inv.items.get_mut(slot)) {
                                *s = Some(st);
                            }
                        }
                    }
                };
                let loot = input.text("LootTable").map(|t| (t.to_string(), input.long("LootTableSeed").unwrap_or(0)));
                let mut kind = self.entities[i].kind.clone();
                match &mut kind {
                    EntityKind::Minecart(c) => read.extend(c.read(&input, slots, loot)),
                    EntityKind::Boat(b) => {
                        if let Some(inv) = &mut b.items {
                            slots(inv);
                            b.loot = loot;
                            read.extend(["Items", "LootTable", "LootTableSeed"]);
                        }
                    }
                    _ => {}
                }
                if matches!(kind, EntityKind::Minecart(_)) {
                    // `AbstractMinecart.readAdditionalSaveData`: despite its name the key holds
                    // `firstTick`, which is false without it.
                    self.entities[i].first_tick = input.flag("HasTicked");
                    read.push("HasTicked");
                }
                projectile = false;
                kind
            }
            EntityKind::Item { .. } => {
                read.extend(["Health", "Age", "PickupDelay", "Thrower", "Owner", "Item"]);
                let thrower = uuid("Thrower");
                let held = stack("Item");
                let e = &mut self.entities[i];
                e.health = input.short_or("Health", 5);
                e.owner = thrower;
                e.target = owner;
                e.alive = held.is_some();
                let Some(stack) = held else { return read };
                e.kind = EntityKind::Item {
                    stack,
                    age: input.short_or("Age", 0),
                    pickup_delay: input.short_or("PickupDelay", 0),
                };
                return read;
            }
            EntityKind::PrimedTnt { .. } => {
                read.extend(["fuse", "explosion_power", "owner"]);
                let owner = uuid("owner");
                let by_player = owner.and_then(|u| self.index_of(u)).is_some_and(|o| self.is_player(o));
                let e = &mut self.entities[i];
                e.owner = owner;
                e.kind = EntityKind::PrimedTnt {
                    fuse: input.short_or("fuse", 80),
                    power: input.float_or("explosion_power", 4.0).clamp(0.0, 128.0),
                    by_player,
                };
                return read;
            }
            EntityKind::FallingBlock { .. } => {
                read.extend(["BlockState", "Time", "HurtEntities", "FallHurtAmount", "FallHurtMax", "CancelDrop"]);
                let sand = self.default_by_id("minecraft:sand").unwrap_or(0);
                let state = state("BlockState").unwrap_or(sand);
                let anvil = self.p.info(state).has_tag("minecraft:anvil");
                let hurts = input
                    .flag_or("HurtEntities", anvil)
                    .then(|| (input.float_or("FallHurtAmount", 0.0), input.int_or("FallHurtMax", 40)));
                if input.flag_or("DropItem", true) {
                    read.push("DropItem");
                }
                projectile = false;
                EntityKind::FallingBlock { state, time: input.int_or("Time", 0), cancel_drop: input.flag("CancelDrop"), hurts }
            }
            EntityKind::ExperienceOrb { following, .. } => {
                read.extend(["Health", "Age", "Value", "Count"]);
                projectile = false;
                let kind = EntityKind::ExperienceOrb {
                    value: input.short_or("Value", 0),
                    count: input.int("Count").filter(|n| *n > 0).unwrap_or(1),
                    age: input.short_or("Age", 0),
                    following: *following,
                };
                self.entities[i].health = input.short_or("Health", 5);
                kind
            }
            EntityKind::Arrow { spectral, trident, extra, in_ground_time, .. } => {
                read.extend(["life", "inBlockState", "shake", "inGround", "damage", "pickup", "crit", "PierceLevel", "item", "weapon"]);
                let default = if trident.is_some() { "trident" } else if *spectral { "spectral_arrow" } else { "arrow" };
                let item = stack("item").unwrap_or_else(|| default_item(&format!("minecraft:{default}")));
                let mut extra = extra.clone();
                extra.base_damage = input.double_or("damage", 2.0);
                extra.crit = input.flag("crit");
                extra.pierce_level = input.byte_or("PierceLevel", 0) as u8;
                extra.weapon = stack("weapon");
                if *spectral {
                    extra.glow_duration = input.int_or("Duration", 200);
                    read.push("Duration");
                }
                let trident = trident.as_ref().map(|_| {
                    read.push("DealtDamage");
                    let level = crate::loot::enchantment_level(Some(&item), "minecraft:loyalty").clamp(0, 127);
                    crate::Trident { loyalty: level, dealt_damage: input.flag("DealtDamage") }
                });
                EntityKind::Arrow {
                    spectral: *spectral,
                    trident,
                    stack: item,
                    in_ground: input.flag("inGround"),
                    in_ground_time: *in_ground_time,
                    life: input.short_or("life", 0),
                    shake: input.byte_or("shake", 0) & 255,
                    // `Pickup.LEGACY_CODEC`: by ordinal.
                    pickup: match input.int_or("pickup", 0) as i8 {
                        1 => Pickup::Allowed,
                        2 => Pickup::CreativeOnly,
                        _ => Pickup::Disallowed,
                    },
                    last_state: state("inBlockState"),
                    extra,
                }
            }
            EntityKind::Thrown { what, .. } => {
                read.push("Item");
                let id = self.entity_type_id(i);
                EntityKind::Thrown { what: *what, stack: stack("Item").unwrap_or_else(|| default_item(&id)) }
            }
            EntityKind::SmallFireball { .. } => {
                read.extend(["Item", "acceleration_power"]);
                EntityKind::SmallFireball {
                    stack: stack("Item").unwrap_or_else(|| default_item("minecraft:fire_charge")),
                    acceleration: input.double_or("acceleration_power", 0.1),
                }
            }
            EntityKind::LargeFireball { .. } => {
                read.extend(["ExplosionPower", "acceleration_power"]);
                EntityKind::LargeFireball {
                    acceleration: input.double_or("acceleration_power", 0.1),
                    power: input.byte_or("ExplosionPower", 1),
                }
            }
            EntityKind::DragonFireball { .. } => {
                read.push("acceleration_power");
                EntityKind::DragonFireball { acceleration: input.double_or("acceleration_power", 0.1) }
            }
            EntityKind::WitherSkull { .. } => {
                read.extend(["dangerous", "acceleration_power"]);
                EntityKind::WitherSkull {
                    acceleration: input.double_or("acceleration_power", 0.1),
                    dangerous: input.flag("dangerous"),
                }
            }
            // The constructor's 0 does not outlast `AbstractHurtingProjectile`'s default.
            EntityKind::WindCharge { no_deflect, breeze, .. } => {
                read.push("acceleration_power");
                EntityKind::WindCharge {
                    acceleration: input.double_or("acceleration_power", 0.1),
                    no_deflect: *no_deflect,
                    breeze: *breeze,
                }
            }
            EntityKind::Firework { .. } => {
                read.extend(["Life", "LifeTime", "FireworksItem", "ShotAtAngle"]);
                EntityKind::Firework {
                    attached: None,
                    stack: stack("FireworksItem").unwrap_or_else(|| default_item("minecraft:firework_rocket")),
                    life: input.int_or("Life", 0),
                    lifetime: input.int_or("LifeTime", 0),
                    at_angle: input.flag("ShotAtAngle"),
                }
            }
            EntityKind::ShulkerBullet(b) => {
                read.extend(["Steps", "Target", "TXD", "TYD", "TZD", "Dir"]);
                let mut b = b.clone();
                b.steps = input.int_or("Steps", 0);
                b.target_delta = ["TXD", "TYD", "TZD"].map(|k| input.double_or(k, 0.0));
                b.dir = input.int("Dir").filter(|d| (0..6).contains(d)).map(|d| Dir::from_index(d as usize));
                b.target = uuid("Target");
                EntityKind::ShulkerBullet(b)
            }
            EntityKind::EyeOfEnder { target, life, survive, .. } => {
                read.push("Item");
                projectile = false;
                EntityKind::EyeOfEnder {
                    stack: stack("Item").unwrap_or_else(|| default_item("minecraft:ender_eye")),
                    target: *target,
                    life: *life,
                    survive: *survive,
                }
            }
            EntityKind::AreaEffectCloud(c) => {
                read.extend([
                    "Age", "Duration", "WaitTime", "ReapplicationDelay", "DurationOnUse", "RadiusOnUse", "RadiusPerTick",
                    "Radius", "Owner", "potion_contents", "potion_duration_scale",
                ]);
                projectile = false;
                let cloud = Cloud {
                    radius: input.float_or("Radius", 3.0).clamp(0.0, 32.0),
                    radius_on_use: input.float_or("RadiusOnUse", 0.0),
                    radius_per_tick: input.float_or("RadiusPerTick", 0.0),
                    duration: input.int_or("Duration", -1),
                    duration_on_use: input.int_or("DurationOnUse", 0),
                    wait_time: input.int_or("WaitTime", 20),
                    reapplication_delay: input.int_or("ReapplicationDelay", 20),
                    potion: m.get("potion_contents").map(rdk_core::nbt::to_snbt),
                    potion_duration_scale: input.float_or("potion_duration_scale", 1.0),
                    waiting: c.waiting,
                    owner,
                    victims: c.victims.clone(),
                };
                self.entities[i].ticks = input.int_or("Age", 0) as u32;
                EntityKind::AreaEffectCloud(Box::new(cloud))
            }
            EntityKind::EndCrystal { time, .. } => {
                read.push("ShowBottom");
                projectile = false;
                let beam_target = match input.0.get("beam_target") {
                    Some(Nbt::IntArray(v)) if v.len() == 3 => Some(Pos::new(v[0], v[1], v[2])),
                    _ => None,
                };
                read.push("beam_target");
                EntityKind::EndCrystal {
                    time: *time,
                    show_bottom: input.flag_or("ShowBottom", true),
                    beam_target,
                    invulnerable: input.flag_or("Invulnerable", false),
                }
            }
            EntityKind::EvokerFangs { life, sent_spike, .. } => {
                read.extend(["Warmup", "Owner"]);
                projectile = false;
                EntityKind::EvokerFangs { warmup: input.int_or("Warmup", 0), life: *life, sent_spike: *sent_spike, owner }
            }
            EntityKind::OminousItemSpawner { .. } => {
                read.extend(["item", "spawn_item_after_ticks"]);
                projectile = false;
                let spawn_after = input.long("spawn_item_after_ticks").unwrap_or(0);
                EntityKind::OminousItemSpawner { stack: stack("item"), spawn_after }
            }
            EntityKind::Interaction { .. } => {
                read.extend(["width", "height", "response", "attack", "interaction"]);
                projectile = false;
                // `Interaction.PlayerAction.CODEC`.
                let action = |k: &str| match m.get(k) {
                    Some(Nbt::Compound(a)) => Some((self.entity_by_uuid(a.get("player")?)?, Input(a).long("timestamp")?)),
                    _ => None,
                };
                EntityKind::Interaction {
                    width: input.float_or("width", 1.0),
                    height: input.float_or("height", 1.0),
                    response: input.flag("response"),
                    attack: action("attack"),
                    interaction: action("interaction"),
                }
            }
            EntityKind::Display(shown) => {
                projectile = false;
                EntityKind::Display(match shown {
                    Shown::Block(_) => {
                        read.push("block_state");
                        let air = self.default_by_id("minecraft:air").unwrap_or(0);
                        Shown::Block(state("block_state").unwrap_or(air))
                    }
                    Shown::Item(_) => {
                        read.push("item");
                        Shown::Item(stack("item"))
                    }
                    Shown::Text(old) => {
                        read.push("text");
                        Shown::Text(match m.get("text") {
                            Some(Nbt::String(s)) => s.clone(),
                            Some(v) => rdk_core::nbt::to_snbt(v),
                            None => old.clone(),
                        })
                    }
                })
            }
            EntityKind::Attached(_) => {
                self.read_attached(i, m);
                return vec![
                    "block_pos", "Item", "ItemRotation", "ItemDropChance", "Facing", "Fixed", "Invisible", "facing", "variant",
                    "color",
                ];
            }
            EntityKind::Marker | EntityKind::LightningBolt { .. } => return read,
            EntityKind::LlamaSpit | EntityKind::FishingBobber(_) => self.entities[i].kind.clone(),
            EntityKind::Living(_) => return read,
        };
        let e = &mut self.entities[i];
        e.kind = loaded;
        if projectile {
            e.owner = owner;
            e.left_owner = input.flag("LeftOwner");
            e.has_been_shot = input.flag("HasBeenShot");
            read.extend(PROJECTILE);
        }
        read
    }
}

/// `DyeColor`, by id.
const COLORS: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue",
    "brown", "green", "red", "black",
];

/// The id of a `DyeColor`.
pub(crate) fn color_id(name: &str) -> usize {
    COLORS.iter().position(|c| *c == name).unwrap_or(0)
}

/// `MobEffectInstance.CODEC`.
fn effect_from_nbt(v: &Nbt) -> Option<crate::living::EffectInstance> {
    let Nbt::Compound(m) = v else { return None };
    let input = Input(m);
    let id = crate::living::effect_id(input.name("id")?)?;
    let mut e = crate::living::EffectInstance::new(id, input.int_or("duration", 0), input.int_or("amplifier", 0) & 255);
    e.ambient = input.flag("ambient");
    e.visible = input.flag_or("show_particles", true);
    e.show_icon = input.flag_or("show_icon", e.visible);
    e.hidden = m.get("hidden_effect").and_then(effect_from_nbt).map(Box::new);
    Some(e)
}

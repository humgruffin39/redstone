//! Living entities, as `LivingEntity` runs them on the server: health and hurting, armor,
//! attributes and their modifiers, mob effects, equipment, drowning, suffocating, freezing,
//! burning, falling, jumping and walking (`travel`), pushing each other and cramming, dying and
//! dropping loot, and riding vehicles. Two kinds are copied whole: `ArmorStand` and `Mannequin`.
//! Mobs run their AI from `crate::mob`, which holds a [`MobState`] in [`Living::mob`] for every
//! type whose classes include `Mob`; players are living entities with a
//! [`PlayerState`](crate::mob::PlayerState) in [`Living::player`].
//!
//! # Hooks for mobs
//!
//! - `Sim::living_server_ai_step` is `LivingEntity.serverAiStep`, run from `aiStep` when the
//!   entity has effective AI: `Mob.serverAiStep`.
//! - `living_tick` runs `Mob.tick`'s own parts before and after, `Mob.baseTick` after the base
//!   tick, and `Mob.tickHeadTurn` in place of the body turn; `ai_step` runs `Monster.aiStep`
//!   before and `Mob`, `AgeableMob` and `Animal`'s `aiStep` after.
//! - `living_hurt` sends a mob's `hurtServer` to its kind and a player's to `Player.hurtServer`;
//!   `actuallyHurt` and `playHurtSound` call back into the mob.
//! - Per-type sounds (`getHurtSound`, `getDeathSound`, `getVoicePitch`) are drawn in `damage.rs`.
//!
//! Every place in the simulator that once knew only items, falling blocks, minecarts and boats
//! now also sees living entities: pressure plates and tripwires, cactus, berry bushes, magma,
//! wither roses, campfires, powder snow, slime and beds, farmland and turtle eggs, explosions,
//! boats and minecarts picking them up.

mod armor_stand;
mod attributes;
pub(crate) mod blocking;
mod damage;
mod effects;
mod reward;
mod riding;
mod sleep;
pub(crate) mod tables;
mod tick;
mod travel;
pub(crate) use travel::{input_vector, offset as moved_box};

pub(crate) use armor_stand::{ignores_block_triggers, piston_ignores};
pub(crate) use riding::{NOT_SAVED, y_rot_vec};
pub(crate) use sleep::look_at_yaw;
pub use attributes::{AttributeMap, Modifier, Operation};
pub use blocking::ItemCooldowns;
pub(crate) use blocking::component_removed;
pub use damage::DamageSource;
pub(crate) use damage::damage_type;
pub use effects::EffectInstance;
pub(crate) use effects::rank as effect_rank;

use crate::Sim;
use crate::entity::EntityKind;
use crate::mob::PlayerPose;
use crate::world::Stack;
use rdk_core::Pos;
use tables::TypeInfo;

/// `EquipmentSlot`, in its declared order (`EquipmentSlot.VALUES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    MainHand,
    OffHand,
    Feet,
    Legs,
    Chest,
    Head,
    Body,
    Saddle,
}

impl Slot {
    pub const ALL: [Slot; 8] =
        [Slot::MainHand, Slot::OffHand, Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head, Slot::Body, Slot::Saddle];

    pub fn name(self) -> &'static str {
        match self {
            Slot::MainHand => "mainhand",
            Slot::OffHand => "offhand",
            Slot::Feet => "feet",
            Slot::Legs => "legs",
            Slot::Chest => "chest",
            Slot::Head => "head",
            Slot::Body => "body",
            Slot::Saddle => "saddle",
        }
    }

    pub fn parse(s: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|k| k.name() == s)
    }

    /// `EquipmentSlot.isArmor`: the humanoid and animal armor slots.
    pub fn is_armor(self) -> bool {
        matches!(self, Slot::Feet | Slot::Legs | Slot::Chest | Slot::Head | Slot::Body)
    }

    /// Whether an `EquipmentSlotGroup` by name covers this slot.
    pub(crate) fn in_group(self, group: &str) -> bool {
        match group {
            "any" => true,
            "armor" => self.is_armor(),
            "hand" => matches!(self, Slot::MainHand | Slot::OffHand),
            g => g == self.name(),
        }
    }
}

/// `ArmorStand`'s own state: its client flags, `invisible`, `disabledSlots` and `lastHit`.
#[derive(Clone, Debug, Default)]
pub struct ArmorStandState {
    pub small: bool,
    pub show_arms: bool,
    pub no_base_plate: bool,
    pub marker: bool,
    pub invisible: bool,
    pub disabled_slots: i32,
    pub last_hit: i64,
}

/// `Mannequin`'s own state: `immovable`.
#[derive(Clone, Debug, Default)]
pub struct MannequinState {
    pub immovable: bool,
}

/// `Waypoint.Icon`: how the locator bar shows an entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaypointIcon {
    pub style: String,
    pub colour: Option<i32>,
}

impl Default for WaypointIcon {
    fn default() -> WaypointIcon {
        WaypointIcon { style: "minecraft:default".to_string(), colour: None }
    }
}

pub use crate::mob::MobState;

/// A `LivingEntity`, as the entity kind `EntityKind::Living`.
#[derive(Clone, Debug)]
pub struct Living {
    /// The entity type id, such as `minecraft:armor_stand`.
    pub id: String,
    pub attributes: AttributeMap,
    /// `activeEffects`, kept in registry order.
    pub effects: Vec<EffectInstance>,
    /// `EntityEquipment`, by [`Slot`] order.
    pub equipment: [Option<Stack>; 8],
    /// `lastEquipmentItems`, for `detectEquipmentUpdates`.
    last_equipment: [Option<Stack>; 8],
    /// `DATA_HEALTH_ID` and `absorptionAmount`.
    pub health: f32,
    pub absorption: f32,
    /// `airSupply`.
    pub air: i32,
    pub hurt_time: i32,
    pub hurt_duration: i32,
    pub death_time: i32,
    /// `invulnerableTime` in older names: `damageCooldownTime`.
    pub damage_cooldown: i32,
    /// The item being used (`useItem`, `useItemRemaining` and the hand): see
    /// [`crate::mob::using`].
    pub using: Option<crate::mob::using::UsingItem>,
    /// `lastHurt`.
    pub last_hurt: f32,
    /// `dead`.
    pub dead: bool,
    /// `lastHurtByMob` and its timestamp.
    pub last_hurt_by_mob: Option<u64>,
    pub(crate) last_hurt_by_mob_time: u32,
    /// `lastHurtByPlayer` and `lastHurtByPlayerMemoryTime`.
    pub(crate) last_hurt_by_player: Option<u64>,
    pub(crate) last_hurt_by_player_time: i32,
    /// `wasExperienceConsumed`: a sculk catalyst took its experience as it died.
    pub(crate) experience_consumed: bool,
    /// `lastDamageSource` and its game time.
    pub last_damage: Option<(String, u64)>,
    /// The `getEntity()` of `lastDamageSource`.
    pub last_damage_by: Option<u64>,
    /// `noActionTime`.
    pub no_action_time: i32,
    /// `yRot`, `xRot` and their old values, `yBodyRot`, `yHeadRot` and theirs.
    pub y_rot: f32,
    pub x_rot: f32,
    pub(crate) y_rot_o: f32,
    pub(crate) x_rot_o: f32,
    pub y_body_rot: f32,
    pub(crate) y_body_rot_o: f32,
    pub y_head_rot: f32,
    pub(crate) y_head_rot_o: f32,
    /// The yaw the constructor drew, before any saved rotation: what controls made in the
    /// constructor see (`AbstractCubeMob.CubeMobMoveControl`).
    pub(crate) ctor_y_rot: f32,
    /// The input `travel` takes, which an AI sets: `xxa`, `yya`, `zza`, `jumping`, `speed`.
    pub xxa: f32,
    pub yya: f32,
    pub zza: f32,
    pub jumping: bool,
    /// `discardFriction`: the air and the ground do not slow it (a long jump).
    pub discard_friction: bool,
    pub speed: f32,
    pub(crate) no_jump_delay: i32,
    /// `TicksFrozen`, `isInPowderSnow` and `wasInPowderSnow`.
    pub ticks_frozen: i32,
    pub(crate) in_powder_snow: bool,
    pub(crate) was_in_powder_snow: bool,
    /// `lastPos`, for `onChangedBlock`.
    last_pos: Option<Pos>,
    /// `lastClimbablePos`.
    pub(crate) last_climbable: Option<Pos>,
    /// `arrowCount`, `removeArrowTime`, `stingerCount`, `removeStingerTime`.
    pub arrows: i32,
    remove_arrow_time: i32,
    /// `currentImpulseImpactPos` and `currentImpulseContextResetGraceTime`: the place falls
    /// count from after a smash or a wind charge, and the ticks it is kept for at least.
    pub(crate) impulse_pos: Option<[f64; 3]>,
    pub(crate) impulse_grace: i32,
    /// `locatorBarIcon`, and whether a command had the level's waypoints take the entity in.
    pub waypoint_icon: WaypointIcon,
    pub(crate) waypoint_tracked: bool,
    /// `recentKineticEnemies`: what a spear held out has hit, and at which game time.
    pub(crate) recent_kinetic: Option<Vec<(u64, i64)>>,
    pub stingers: i32,
    remove_stinger_time: i32,
    /// `NoGravity`, `Invulnerable` (permanent) and `Silent`.
    pub no_gravity: bool,
    pub invulnerable: bool,
    pub silent: bool,
    /// The type's dimensions, attachments and tags.
    pub(crate) info: &'static TypeInfo,
    /// `getScale` as of the last `refreshDimensions`.
    pub(crate) scale: f32,
    pub armor_stand: Option<ArmorStandState>,
    pub mannequin: Option<MannequinState>,
    /// What a `Mob` keeps: see the module documentation.
    pub mob: Option<Box<MobState>>,
    /// What a `Player` keeps.
    pub player: Option<crate::mob::PlayerState>,
    /// `SLEEPING_POS_ID`: the bed slept in, with `Pose.SLEEPING`.
    pub sleeping: Option<Pos>,
    /// `activeLocationDependentEnchantments`: the `location_changed` effects that are on, as
    /// the slot, the enchantment and the effect's place in its list.
    pub(crate) location_effects: Vec<(Slot, String, usize)>,
}

/// What `summon_living` sets on a new living entity besides its type and place, as the NBT of a
/// `/summon` would.
#[derive(Clone, Debug, Default)]
pub struct LivingOptions {
    /// `Rotation[0]`: without it the entity keeps the yaw its constructor drew.
    pub y_rot: Option<f32>,
    pub vel: [f64; 3],
    pub health: Option<f32>,
    pub no_gravity: bool,
    pub invulnerable: bool,
    pub silent: bool,
    /// `Fire` ticks.
    pub fire: i32,
    pub equipment: Vec<(Slot, Stack)>,
    /// Effects as (id, duration, amplifier).
    pub effects: Vec<(String, i32, i32)>,
    /// Armor stands: `Small`, `ShowArms`, `NoBasePlate`, `Marker`, `Invisible`, `DisabledSlots`.
    pub small: bool,
    pub show_arms: bool,
    pub no_base_plate: bool,
    pub marker: bool,
    pub invisible: bool,
    pub disabled_slots: i32,
    /// Mannequins: `immovable`.
    pub immovable: bool,
}

/// The type table entry for an entity type id.
pub(crate) fn type_info(id: &str) -> Option<&'static TypeInfo> {
    let full = full_id(id);
    tables::TYPES.iter().find(|t| t.id == full)
}

pub(crate) fn full_id(id: &str) -> String {
    format!("minecraft:{}", id.trim_start_matches("minecraft:"))
}

/// The registered id of a mob effect, given without `minecraft:`.
pub(crate) fn effect_id(name: &str) -> Option<&'static str> {
    tables::EFFECTS.iter().find(|e| e.id == full_id(name)).map(|e| e.id)
}

/// Whether an entity type is in an entity type tag (`EntityType.is(TagKey)`).
pub(crate) fn type_in_tag(id: &str, tag: &str) -> bool {
    tables::ENTITY_TAGS.iter().any(|(t, ids)| *t == tag && ids.contains(&id))
}

/// Whether a damage type is in a damage type tag (`DamageSource.is(TagKey)`).
pub(crate) fn damage_in_tag(kind: &str, tag: &str) -> bool {
    tables::DAMAGE_TAGS.iter().any(|(t, ids)| *t == tag && ids.contains(&kind))
}

impl std::fmt::Debug for TypeInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

impl Living {
    /// The entity type's id, such as `minecraft:pig`.
    pub fn type_id(&self) -> &'static str {
        self.info.id
    }

    pub(crate) fn new(info: &'static TypeInfo, classes: &[String]) -> Living {
        let attributes = AttributeMap::new(info);
        let health = attributes.value("minecraft:max_health") as f32;
        let is = |c: &str| classes.iter().any(|k| k == c);
        Living {
            id: info.id.to_string(),
            attributes,
            effects: Vec::new(),
            equipment: Default::default(),
            last_equipment: Default::default(),
            health,
            absorption: 0.0,
            air: 300,
            hurt_time: 0,
            hurt_duration: 0,
            death_time: 0,
            damage_cooldown: 0,
            using: None,
            last_hurt: 0.0,
            dead: false,
            last_hurt_by_mob: None,
            last_hurt_by_mob_time: 0,
            last_hurt_by_player: None,
            last_hurt_by_player_time: 0,
            experience_consumed: false,
            last_damage: None,
            last_damage_by: None,
            no_action_time: 0,
            y_rot: 0.0,
            x_rot: 0.0,
            y_rot_o: 0.0,
            x_rot_o: 0.0,
            y_body_rot: 0.0,
            y_body_rot_o: 0.0,
            y_head_rot: 0.0,
            y_head_rot_o: 0.0,
            ctor_y_rot: 0.0,
            xxa: 0.0,
            yya: 0.0,
            zza: 0.0,
            jumping: false,
            discard_friction: false,
            speed: 0.0,
            no_jump_delay: 0,
            ticks_frozen: 0,
            in_powder_snow: false,
            was_in_powder_snow: false,
            last_pos: None,
            last_climbable: None,
            arrows: 0,
            remove_arrow_time: 0,
            impulse_pos: None,
            impulse_grace: 0,
            waypoint_icon: WaypointIcon::default(),
            waypoint_tracked: false,
            recent_kinetic: None,
            stingers: 0,
            remove_stinger_time: 0,
            no_gravity: false,
            invulnerable: false,
            silent: false,
            info,
            scale: 1.0,
            armor_stand: is("ArmorStand").then(ArmorStandState::default),
            mannequin: is("Mannequin").then(MannequinState::default),
            mob: is("Mob").then(|| {
                let kind = crate::mob::kinds::kind_of(info.id);
                let baby = Sim::mob_baby_dims(kind, info.width, info.height, info.eye_height);
                Box::new(MobState::new(kind, is("AgeableMob"), baby))
            }),
            player: None,
            sleeping: None,
            location_effects: Vec::new(),
        }
    }

    /// `getMaxHealth`.
    pub fn max_health(&self) -> f32 {
        self.attributes.value("minecraft:max_health") as f32
    }

    /// `getMaxAbsorption`.
    pub fn max_absorption(&self) -> f32 {
        self.attributes.value("minecraft:max_absorption") as f32
    }

    /// `isDeadOrDying`.
    pub fn dead_or_dying(&self) -> bool {
        self.health <= 0.0 || self.dead
    }

    /// `hasEffect`.
    pub fn has_effect(&self, id: &str) -> bool {
        self.effect(id).is_some()
    }

    /// `getEffect`.
    pub fn effect(&self, id: &str) -> Option<&EffectInstance> {
        self.effects.iter().find(|e| e.id == id)
    }

    /// `getItemBySlot`.
    pub fn item(&self, slot: Slot) -> Option<&Stack> {
        self.equipment[slot as usize].as_ref().filter(|s| s.count > 0)
    }

    /// `ArmorStand.isMarker`.
    pub(crate) fn is_marker(&self) -> bool {
        self.armor_stand.as_ref().is_some_and(|a| a.marker)
    }

    /// `ArmorStand.hasPhysics`: an armor stand that is a marker or has no gravity does not move.
    pub(crate) fn has_physics(&self) -> bool {
        self.armor_stand.is_none() || !self.is_marker() && !self.no_gravity
    }

    /// `isBaby`: a small armor stand counts as one.
    pub fn is_baby(&self) -> bool {
        self.armor_stand.as_ref().is_some_and(|a| a.small) || self.mob.as_ref().is_some_and(|m| m.is_baby())
    }

    /// `setHealth`.
    pub(crate) fn set_health(&mut self, health: f32) {
        self.health = health.clamp(0.0, self.max_health());
    }

    /// `setAbsorptionAmount`, through `internalSetAbsorptionAmount`.
    pub(crate) fn set_absorption(&mut self, v: f32) {
        self.absorption = v.clamp(0.0, self.max_absorption());
    }

    /// `getDimensions(getPose())`: width and height.
    pub(crate) fn size(&self) -> (f32, f32) {
        let (w, h, _) = self.dimensions();
        (w, h)
    }

    /// The width and height of a player in `pose`; others have their own.
    pub(crate) fn size_in(&self, pose: PlayerPose) -> (f32, f32) {
        if self.player.is_none() {
            return self.size();
        }
        let (w, h, _) = pose.dimensions();
        (w * self.scale, h * self.scale)
    }

    /// `getEyeHeight`.
    pub(crate) fn eye_height(&self) -> f32 {
        self.dimensions().2
    }

    /// `LivingEntity.getDimensions(pose)`: `getDefaultDimensions(pose).scale(getScale())`, which
    /// leaves fixed dimensions alone. Width, height and eye height.
    fn dimensions(&self) -> (f32, f32, f32) {
        let ((w, h, eye), fixed) = self.default_dimensions();
        if fixed { (w, h, eye) } else { (w * self.scale, h * self.scale, eye * self.scale) }
    }

    /// Whether the dimensions of its pose are made without a `VEHICLE` attachment: `Avatar.POSES`
    /// gives one only to a standing or crouching avatar, and `SLEEPING_DIMENSIONS` has none.
    pub(crate) fn sits_on_its_feet(&self) -> bool {
        self.sleeping.is_some()
            || self.mannequin.is_some() && self.dead
            || self.player.as_ref().is_some_and(|p| !matches!(p.pose, PlayerPose::Standing | PlayerPose::Crouching))
    }

    /// `getDefaultDimensions(pose)`, and whether they are `EntityDimensions.fixed`: a marker is
    /// nothing, a small armor stand half the size, and a dying mannequin a small box
    /// (`Avatar.POSES`).
    fn default_dimensions(&self) -> ((f32, f32, f32), bool) {
        let info = self.info;
        if let Some(a) = &self.armor_stand {
            if a.marker {
                return ((0.0, 0.0, 0.0), true);
            }
            if a.small {
                // `getDimensions().scale(0.5F)`.
                return ((info.width * 0.5, info.height * 0.5, 0.9875), false);
            }
        }
        // `Pose.SLEEPING`: `SLEEPING_DIMENSIONS`.
        if self.sleeping.is_some() {
            return ((0.2, 0.2, 0.2), true);
        }
        if self.mannequin.is_some() && self.dead {
            // `Pose.DYING` keeps `Avatar.DEFAULT_EYE_HEIGHT`.
            return ((0.2, 0.2, info.eye_height), true);
        }
        if let Some(p) = &self.player {
            return (p.pose.dimensions(), false);
        }
        let Some(m) = &self.mob else { return ((info.width, info.height, info.eye_height), false) };
        if let Some(d) = m.dims_override {
            return (d, false);
        }
        let base = if m.is_baby() {
            // A type whose size changes otherwise changes the baby's too (a long jumping goat).
            m.baby_dims
        } else {
            // Scaled by a type that scales its own (a salmon's size, a pufferfish's puff).
            let s = m.kind.dims_scale(m);
            (info.width * s, info.height * s, info.eye_height * s)
        };
        (m.kind.dims(m, base), m.kind.dims_fixed(m))
    }
}

impl Sim {
    /// Summons a living entity of the type `id` at `at`, as `/summon` with the options' NBT;
    /// returns its entity id, or `None` for a type that is not living.
    pub fn summon_living(&mut self, id: &str, at: [f64; 3], opts: &LivingOptions) -> Option<u64> {
        let full = full_id(id);
        let classes = self.p.data.entities.iter().find(|(e, _)| *e == full).map(|(_, c)| c.clone())?;
        if !classes.iter().any(|c| c == "LivingEntity") || classes.iter().any(|c| c == "Player") {
            return None;
        }
        let info = type_info(&full)?;
        let mut l = Living::new(info, &classes);
        if let Some(a) = &mut l.armor_stand {
            a.small = opts.small;
            a.show_arms = opts.show_arms;
            a.no_base_plate = opts.no_base_plate;
            a.marker = opts.marker;
            a.invisible = opts.invisible;
            a.disabled_slots = opts.disabled_slots;
        }
        if let Some(m) = &mut l.mannequin {
            m.immovable = opts.immovable;
        }
        l.no_gravity = opts.no_gravity;
        l.invulnerable = opts.invulnerable;
        l.silent = opts.silent;
        for (slot, st) in &opts.equipment {
            l.equipment[*slot as usize] = Some(st.clone());
        }
        let i = self.add_entity(EntityKind::Living(Box::new(l)), at, opts.vel);
        if classes.iter().any(|c| c == "Mob") {
            // The `Entity` constructor's `defineSynchedData`, before the yaw.
            let kind = self.mob_kind(i);
            kind.define_synched_data(self, i);
        }
        let clamp_head = (self.is_mob(i) && self.mob_kind(i).clamps_y_head_rot()).then(|| self.mob_max_head_y_rot(i));
        // `LivingEntity`'s constructor: `setYRot(random.nextFloat() * 360.0F)`.
        let yaw = self.entities[i].random.next_float() * 360.0;
        let l = self.living_mut(i);
        l.y_rot = yaw;
        l.y_head_rot = yaw;
        l.ctor_y_rot = yaw;
        if let Some(y) = opts.y_rot {
            // `readAdditionalSaveData` then `snapTo`, and an armor stand's `setYBodyRot`.
            l.y_rot = y;
            l.y_rot_o = y;
            l.y_head_rot = y;
            l.y_head_rot_o = y;
            l.y_body_rot = y;
            l.y_body_rot_o = y;
            // `snapTo`'s `setYHeadRot` comes before `setYBodyRot`: a type that keeps its head
            // near its body measures it against the body as it was, facing 0.
            if let Some(max) = clamp_head {
                l.y_head_rot = crate::mob::util::wrap_degrees(y).clamp(-max, max);
            }
        }
        // `ArmorStand.readAdditionalSaveData`: `noPhysics = !hasPhysics()`.
        if l.armor_stand.is_some() {
            let np = !l.has_physics();
            self.entities[i].no_physics = np;
        }
        self.entities[i].fire = opts.fire;
        for (eid, duration, amp) in &opts.effects {
            if let Some(name) = tables::EFFECTS.iter().find(|e| e.id == full_id(eid)).map(|e| e.id) {
                self.living_add_effect(i, EffectInstance::new(name, *duration, *amp));
            }
        }
        // Equipment read from NBT is in place before the first tick, whose
        // `detectEquipmentUpdates` adds its attribute modifiers.
        if let Some(h) = opts.health {
            self.living_mut(i).set_health(h);
        }
        if classes.iter().any(|c| c == "Mob") {
            // The rest of the constructors: brain, goals, the type's own.
            self.mob_construct(i);
        }
        self.chance(self.entities[i].block_pos(), "a summoned living entity faces a direction drawn by chance");
        Some(self.entities[i].uid)
    }

    /// The yaw and pitch of `Entity.snapTo` for living entity `i` just made: its head and body stay
    /// as the constructor left them.
    pub(crate) fn snap_rot(&mut self, i: usize, y_rot: f32, x_rot: f32) {
        let l = self.living_mut(i);
        (l.y_rot, l.y_rot_o) = (y_rot, y_rot);
        l.x_rot = (x_rot % 360.0).clamp(-90.0, 90.0);
        l.x_rot_o = l.x_rot;
    }

    /// A living entity's state, by its id.
    pub fn living_by_id(&self, uid: u64) -> Option<&Living> {
        self.entities.iter().find(|e| e.uid == uid && e.alive).and_then(|e| match &e.kind {
            EntityKind::Living(l) => Some(&**l),
            _ => None,
        })
    }

    /// A living entity's state to change, by its id.
    pub fn living_by_id_mut(&mut self, uid: u64) -> Option<&mut Living> {
        self.entities.iter_mut().find(|e| e.uid == uid && e.alive).and_then(|e| match &mut e.kind {
            EntityKind::Living(l) => Some(&mut **l),
            _ => None,
        })
    }

    /// The entities riding the entity `uid`, first the one in front.
    pub fn passengers_of(&self, uid: u64) -> Vec<u64> {
        self.entities.iter().find(|e| e.uid == uid).map_or(Vec::new(), |e| e.passengers.clone())
    }

    /// The vehicle the entity `uid` rides.
    pub fn vehicle_of(&self, uid: u64) -> Option<u64> {
        self.entities.iter().find(|e| e.uid == uid).and_then(|e| e.vehicle)
    }

    /// `Entity.startRiding(vehicle)`: the entity `passenger` gets in or on `vehicle`, if it may.
    pub fn start_riding(&mut self, passenger: u64, vehicle: u64) -> bool {
        let (Some(p), Some(v)) = (self.index_of(passenger), self.index_of(vehicle)) else { return false };
        self.entity_start_riding(p, v, false)
    }

    /// `Entity.stopRiding`: the entity `passenger` gets off what it rides.
    pub fn stop_riding(&mut self, passenger: u64) {
        if let Some(i) = self.index_of(passenger) {
            self.entity_stop_riding(i);
        }
    }

    /// Gives a living entity a mob effect, as `/effect give` does (`addEffect`).
    pub fn add_effect(&mut self, uid: u64, id: &str, duration: i32, amplifier: i32) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !matches!(self.entities[i].kind, EntityKind::Living(_)) {
            return false;
        }
        let Some(name) = tables::EFFECTS.iter().find(|e| e.id == full_id(id)).map(|e| e.id) else { return false };
        self.living_add_effect(i, EffectInstance::new(name, duration, amplifier))
    }

    /// Takes a mob effect off a living entity, as `/effect clear` does (`removeEffect`).
    pub fn remove_effect(&mut self, uid: u64, id: &str) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        if !self.is_living(i) {
            return false;
        }
        self.living_remove_effect(i, &full_id(id))
    }

    /// Hurts an entity as `/damage` does, with a damage type and no attacker.
    pub fn damage_entity(&mut self, uid: u64, kind: &str, amount: f32) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        let Some(kind) = damage::damage_type(kind) else { return false };
        self.hurt(i, kind, amount)
    }

    /// The index of the living (not removed) entity `uid`.
    pub(crate) fn index_of(&self, uid: u64) -> Option<usize> {
        self.entities.alive(uid)
    }

    pub(crate) fn living(&self, i: usize) -> &Living {
        match &self.entities[i].kind {
            EntityKind::Living(l) => l,
            _ => panic!("entity {i} is not living"),
        }
    }

    pub(crate) fn living_mut(&mut self, i: usize) -> &mut Living {
        match &mut self.entities[i].kind {
            EntityKind::Living(l) => l,
            _ => panic!("entity {i} is not living"),
        }
    }

    pub(crate) fn is_living(&self, i: usize) -> bool {
        matches!(self.entities[i].kind, EntityKind::Living(_))
    }

    /// `Entity.is(TagKey<EntityType>)` for any entity the simulator has.
    pub(crate) fn entity_type_is(&self, i: usize, tag: &str) -> bool {
        type_in_tag(&self.entity_type_id(i), tag)
    }

    /// The entity type id of entity `i`.
    pub(crate) fn entity_type_id(&self, i: usize) -> String {
        use crate::projectile::Throwable;
        match &self.entities[i].kind {
            EntityKind::Living(l) => l.id.clone(),
            EntityKind::Boat(b) => b.id.clone(),
            EntityKind::Minecart(c) => c.kind.id().to_string(),
            EntityKind::FallingBlock { .. } => "minecraft:falling_block".into(),
            EntityKind::Item { .. } => "minecraft:item".into(),
            EntityKind::PrimedTnt { .. } => "minecraft:tnt".into(),
            EntityKind::Arrow { trident: Some(_), .. } => "minecraft:trident".into(),
            EntityKind::Arrow { spectral, .. } => {
                if *spectral {
                    "minecraft:spectral_arrow".into()
                } else {
                    "minecraft:arrow".into()
                }
            }
            EntityKind::SmallFireball { .. } => "minecraft:small_fireball".into(),
            EntityKind::WindCharge { breeze: true, .. } => "minecraft:breeze_wind_charge".into(),
            EntityKind::WindCharge { .. } => "minecraft:wind_charge".into(),
            EntityKind::LargeFireball { .. } => "minecraft:fireball".into(),
            EntityKind::DragonFireball { .. } => "minecraft:dragon_fireball".into(),
            EntityKind::WitherSkull { .. } => "minecraft:wither_skull".into(),
            EntityKind::ShulkerBullet(_) => "minecraft:shulker_bullet".into(),
            EntityKind::LlamaSpit => "minecraft:llama_spit".into(),
            EntityKind::EyeOfEnder { .. } => "minecraft:eye_of_ender".into(),
            EntityKind::FishingBobber(_) => "minecraft:fishing_bobber".into(),
            EntityKind::Firework { .. } => "minecraft:firework_rocket".into(),
            EntityKind::Thrown { what, .. } => match what {
                Throwable::Snowball => "minecraft:snowball".into(),
                Throwable::IceBall => "minecraft:ice_ball".into(),
                Throwable::Egg => "minecraft:egg".into(),
                Throwable::EnderPearl => "minecraft:ender_pearl".into(),
                Throwable::ExperienceBottle => "minecraft:experience_bottle".into(),
                Throwable::SplashPotion => "minecraft:splash_potion".into(),
                Throwable::LingeringPotion => "minecraft:lingering_potion".into(),
            },
            EntityKind::Attached(a) => a.type_id().into(),
            EntityKind::ExperienceOrb { .. } => "minecraft:experience_orb".into(),
            EntityKind::AreaEffectCloud(_) => "minecraft:area_effect_cloud".into(),
            EntityKind::LightningBolt { .. } => "minecraft:lightning_bolt".into(),
            EntityKind::EndCrystal { .. } => "minecraft:end_crystal".into(),
            EntityKind::EvokerFangs { .. } => "minecraft:evoker_fangs".into(),
            EntityKind::OminousItemSpawner { .. } => "minecraft:ominous_item_spawner".into(),
            EntityKind::Marker => "minecraft:marker".into(),
            EntityKind::Interaction { .. } => "minecraft:interaction".into(),
            EntityKind::Display(crate::still::Shown::Block(_)) => "minecraft:block_display".into(),
            EntityKind::Display(crate::still::Shown::Item(_)) => "minecraft:item_display".into(),
            EntityKind::Display(crate::still::Shown::Text(_)) => "minecraft:text_display".into(),
        }
    }

    /// `LivingEntity.dropExperience`'s `ExperienceOrb.award`.
    pub(crate) fn drop_experience(&mut self, at: [f64; 3], amount: i32) {
        self.award_experience(at, amount);
    }
}

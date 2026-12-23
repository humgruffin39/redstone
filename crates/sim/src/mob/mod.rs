#![allow(clippy::neg_cmp_op_on_partial_ord)]
//! Mobs: `Mob`, `PathfinderMob`, `AgeableMob`, `Animal`, `TamableAnimal`, `Monster` and
//! `NeutralMob`, with the two ways the game drives them: goal selectors (`Goal`, `GoalSelector`)
//! and brains (`Brain`, sensors, behaviors). Every random draw is the game's, from the same
//! generator (the entity's own or the level's), in the same order.
//!
//! # Layout
//!
//! - [`MobState`] (here) is what a `Mob` keeps beyond `LivingEntity`. Every living entity whose
//!   classes include `Mob` gets one in [`Living::mob`](crate::living::Living::mob).
//! - `ai.rs`: the hooks `LivingEntity` calls (`Mob.tick`, `baseTick`, `aiStep`,
//!   `serverAiStep`, `checkDespawn`, hurting), `doHurtTarget`, and navigation helpers.
//! - `classes.rs`: `AgeableMob`, `Animal`, `TamableAnimal`, `Monster`, `NeutralMob`.
//! - `control.rs`: move, look, jump and body rotation controls.
//! - `sensing.rs`: line of sight, `TargetingConditions` and the entity queries goals use.
//! - `goal.rs`: `Goal`, `GoalSelector`; `goals/`: the common goals.
//! - `brain/`: `Brain`, memories, sensors, activities and behaviors.
//! - `player.rs`: a minimal `Player` entity mobs can see and target.
//! - `using.rs`: a mob using the item in its hand (`startUsingItem` and the rest).
//! - `kinds/`: one file per mob family, and the registry.
//!
//! # Adding a mob
//!
//! A mob type is a unit struct implementing [`MobKind`] in its own file under `kinds/`, plus one
//! line in `kinds::kind_of`. The trait's defaults already behave as `Mob` and, by the type's
//! classes in the game data, as `PathfinderMob`, `AgeableMob`, `Animal` or `Monster`; a kind
//! overrides only what its Java class overrides:
//!
//! - `register_goals` adds goals with `sim.mob_mut(i).goals.add(priority, goal)` (and
//!   `.targets` for the target selector), in the order of `registerGoals`;
//! - or `make_brain` returns a [`brain::Brain`] (its sensors' start delays are drawn here, from
//!   the entity's generator, as `Brain` does in the constructor) and `custom_server_ai_step`
//!   ticks it, as `customServerAiStep` does;
//! - `construct` draws what the subclass constructor draws, after goals or brain;
//! - `finalize_spawn` draws what `finalizeSpawn` draws before or after calling
//!   [`Sim::mob_finalize_spawn`];
//! - per-type state goes in an [`MobExt`] made by `new_ext`, read with [`Sim::mob_ext`].
//!
//! Mob types without a kind run as a plain `Mob` with no goals: they stand, turn their heads
//! back to their bodies, and draw for ambient sounds as the game does, but do nothing else; the
//! simulator notes that their AI is not copied.

pub(crate) mod ai;
pub mod brain;
mod classes;
pub mod container;
pub mod control;
pub mod equipment;
pub mod inventory;
pub mod goal;
pub mod goals;
pub mod group;
pub(crate) mod item_spawn;
pub mod kinds;
mod player;
pub(crate) mod melee;
mod player_attack;
mod player_glide;
mod player_move;
pub(crate) mod player_sleep;
mod player_items;
pub mod sensing;
pub mod spawn_util;
pub mod using;
pub mod util;

pub use classes::is_neutral_mob;
pub use control::{BodyRotationControl, LookControl, LookKind, MoveControl, MoveKind, Operation};
pub use goal::{Flags, Goal, GoalSelector, Selector, WrappedGoal};
pub use player::{PlayerInput, PlayerOptions, PlayerPose, PlayerState};
pub use sensing::{EntityFilter, Sensing, Targeting};

use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::path::{NavKind, Navigation, PathType};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;
use std::fmt::Debug;

/// `EntitySpawnReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnReason {
    Natural,
    ChunkGeneration,
    Spawner,
    Structure,
    Breeding,
    MobSummoned,
    Jockey,
    Event,
    Conversion,
    Reinforcement,
    Triggered,
    Bucket,
    SpawnItemUse,
    Command,
    Dispenser,
    Patrol,
    TrialSpawner,
    Load,
    DimensionTravel,
}

/// Per-type state a [`MobKind`] keeps on its mobs.
pub trait MobExt: Send + Debug + Any + MobExtClone {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub trait MobExtClone {
    fn box_clone(&self) -> Box<dyn MobExt>;
}

impl<T: MobExt + Clone> MobExtClone for T {
    fn box_clone(&self) -> Box<dyn MobExt> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn MobExt> {
    fn clone(&self) -> Box<dyn MobExt> {
        self.box_clone()
    }
}

/// What a `Mob` keeps beyond `LivingEntity`.
#[derive(Clone, Debug)]
pub struct MobState {
    /// The type's behaviour, from [`kinds::kind_of`].
    pub kind: &'static dyn MobKind,
    /// `goalSelector` and `targetSelector`.
    pub goals: GoalSelector,
    pub targets: GoalSelector,
    pub look: LookControl,
    pub move_control: MoveControl,
    /// `JumpControl.jump`.
    pub jump: bool,
    pub body: BodyRotationControl,
    pub sensing: Sensing,
    /// `navigation`; taken out while the path finder runs.
    pub nav: Option<Navigation>,
    /// `pathfindingMalus`, set by the constructors.
    pub malus: [Option<f32>; 27],
    /// `target`, by entity id.
    pub target: Option<u64>,
    /// `ambientSoundTime`.
    pub ambient_sound_time: i32,
    /// `overrideLookControl`: something turned the mob this tick, so its controls leave its
    /// rotation alone.
    pub override_look_control: bool,
    /// `persistenceRequired`.
    pub persistent: bool,
    /// `hasCustomName`; the name itself is not kept.
    pub named: bool,
    /// `canPickUpLoot`.
    pub can_pick_up_loot: bool,
    /// `dropChances`, by [`Slot`] order.
    pub drop_chances: [f32; 8],
    /// `isLeftHanded`.
    pub left_handed: bool,
    /// `isAggressive`.
    pub aggressive: bool,
    /// `isNoAi`.
    pub no_ai: bool,
    /// `getLeashHolder`, by entity id.
    pub leash_holder: Option<u64>,
    /// `homePosition` and `homeRadius` (`restrictTo`), radius -1 for none.
    pub home: Pos,
    pub home_radius: i32,
    /// How many running goals are `PanicGoal`s, for `isPanicking`.
    pub(crate) panic_goals: u32,
    /// `lastHurtMob`, set by `doHurtTarget`.
    pub last_hurt_mob: Option<u64>,
    /// `lastHurtMobTimestamp`: the `tickCount` when `lastHurtMob` was set.
    pub last_hurt_mob_timestamp: u32,
    /// `AgeableMob`: whether the type is one, its `age`, `forcedAge`, `forcedAgeTimer`,
    /// `ageLocked` and `ageLockParticleTimer`.
    pub ageable: bool,
    pub age: i32,
    pub forced_age: i32,
    pub forced_age_timer: i32,
    pub age_locked: bool,
    pub age_lock_particle_timer: i32,
    /// The size as a baby: width, height and eye height.
    pub(crate) baby_dims: (f32, f32, f32),
    /// `Animal.inLove` and `loveCause`.
    pub in_love: i32,
    pub love_cause: Option<u64>,
    /// `TamableAnimal`: owner, `orderedToSit` and `isInSittingPose`.
    pub owner: Option<u64>,
    pub ordered_to_sit: bool,
    pub sitting: bool,
    /// `NeutralMob`: `persistentAngerEndTime` (game time, -1 for none) and
    /// `persistentAngerTarget`.
    pub anger_end_time: i64,
    pub anger_target: Option<u64>,
    /// `AbstractSchoolingFish.leader` and `schoolSize`, for `FollowFlockLeaderGoal`.
    pub school_leader: Option<u64>,
    pub school_size: i32,
    /// `Llama.caravanHead` and `caravanTail`, for `LlamaFollowCaravanGoal`.
    pub caravan_head: Option<u64>,
    pub caravan_tail: Option<u64>,
    /// The brain, for mobs that have one.
    pub brain: Option<brain::Brain>,
    /// Dimensions (width, height, eye height) that replace the type's and the baby's, for
    /// types whose `getDefaultDimensions` reads their own state (a cube mob's size).
    pub dims_override: Option<(f32, f32, f32)>,
    /// The kind's own state.
    pub ext: Option<Box<dyn MobExt>>,
    /// `isBaby` of a type that keeps it as a flag rather than an age (`Zombie`).
    pub flag_baby: bool,
    /// `lootTable` and `lootTableSeed`: what it drops instead of its type's.
    pub death_loot: Option<(String, i64)>,
    /// The `VibrationSystem.Data` of a type that listens for vibrations (an allay, a warden).
    pub vibration: Option<crate::vibration::Listening>,
}

impl MobState {
    pub(crate) fn new(kind: &'static dyn MobKind, ageable: bool, baby_dims: (f32, f32, f32)) -> MobState {
        MobState {
            kind,
            goals: GoalSelector::default(),
            targets: GoalSelector::default(),
            look: LookControl::new(kind.look_kind()),
            move_control: MoveControl::new(kind.move_kind()),
            jump: false,
            body: BodyRotationControl::default(),
            sensing: Sensing::default(),
            nav: None,
            malus: [None; 27],
            target: None,
            ambient_sound_time: 0,
            override_look_control: false,
            persistent: false,
            can_pick_up_loot: false,
            // `DropChances.DEFAULT`.
            drop_chances: [0.085; 8],
            left_handed: false,
            aggressive: false,
            no_ai: false,
            named: false,
            leash_holder: None,
            home: Pos::ZERO,
            home_radius: -1,
            panic_goals: 0,
            last_hurt_mob: None,
            last_hurt_mob_timestamp: 0,
            ageable,
            age: 0,
            forced_age: 0,
            forced_age_timer: 0,
            age_locked: false,
            age_lock_particle_timer: 0,
            baby_dims,
            in_love: 0,
            love_cause: None,
            owner: None,
            ordered_to_sit: false,
            sitting: false,
            anger_end_time: -1,
            anger_target: None,
            school_leader: None,
            school_size: 1,
            caravan_head: None,
            caravan_tail: None,
            brain: None,
            dims_override: None,
            ext: None,
            flag_baby: false,
            death_loot: None,
            vibration: kind.vibration_radius().map(|_| Default::default()),
        }
    }

    /// `AgeableMob.isBaby`: never for a type that cannot be one (`canBeABaby`).
    pub fn is_baby(&self) -> bool {
        self.ageable && self.age < 0 && self.kind.can_be_a_baby() || self.flag_baby
    }

    /// `Mob.setPathfindingMalus`.
    pub fn set_malus(&mut self, t: PathType, cost: f32) {
        self.malus[t as usize] = Some(cost);
    }

    /// `hasHome`.
    pub fn has_home(&self) -> bool {
        self.home_radius != -1
    }

    /// `restrictTo`.
    pub fn restrict_to(&mut self, at: Pos, radius: i32) {
        self.home = at;
        self.home_radius = radius;
    }

    /// `clearHome`.
    pub fn clear_home(&mut self) {
        self.home_radius = -1;
    }
}

/// How one mob type behaves: the overrides its Java class makes. Every method has the default
/// `Mob` (or, by the type's classes, `PathfinderMob`, `AgeableMob`, `Animal`, `Monster`)
/// behaviour; see the module documentation.
pub trait MobKind: Debug + Sync {
    /// The constructors' `registerGoals`.
    fn register_goals(&self, _sim: &mut Sim, _i: usize) {}

    /// `makeBrain`, for a mob driven by a brain.
    fn make_brain(&self, _sim: &mut Sim, _i: usize) -> Option<brain::Brain> {
        None
    }

    /// What the type's own constructor does after `Mob`'s: malus settings, draws.
    fn construct(&self, _sim: &mut Sim, _i: usize) {}

    /// `createNavigation`.
    fn nav_kind(&self) -> NavKind {
        NavKind::Ground
    }

    /// Which `MoveControl` the constructor makes.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Default
    }

    /// Which `LookControl` the constructor makes.
    fn look_kind(&self) -> LookKind {
        LookKind::Default { reset_x_rot: true }
    }

    /// `finalizeSpawn`.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.mob_finalize_spawn(i, reason);
    }

    /// `getAmbientSoundInterval`: 80, or 120 for an `Animal`.
    fn ambient_sound_interval(&self, sim: &Sim, i: usize) -> i32 {
        if sim.entity_is_class(i, "Animal") { 120 } else { 80 }
    }

    /// Whether `getAmbientSound` is not null now, which decides whether `makeSound` draws a
    /// pitch.
    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `customServerAiStep`, after the type's classes' own (`Animal` resets love first).
    fn custom_server_ai_step(&self, _sim: &mut Sim, _i: usize) {}

    /// The type's `tick` before `super.tick()`.
    fn tick_pre(&self, _sim: &mut Sim, _i: usize) {}

    /// The type's `tick` after `super.tick()` (after `Mob.tick`'s control flags).
    fn tick_post(&self, _sim: &mut Sim, _i: usize) {}

    /// The type's `aiStep` before `super.aiStep()`.
    fn ai_step_pre(&self, _sim: &mut Sim, _i: usize) {}

    /// The type's `aiStep` after its classes' own.
    fn ai_step_post(&self, _sim: &mut Sim, _i: usize) {}

    /// `hurtServer`.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        sim.living_hurt_server(i, src, amount)
    }

    /// What `actuallyHurt` does before `LivingEntity.actuallyHurt`, beyond `Animal.resetLove`.
    fn on_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) {}

    /// What the type's `actuallyHurt` does after calling `super.actuallyHurt`.
    fn after_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) {}

    /// `getWalkTargetValue`.
    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        sim.default_walk_target_value(i, pos)
    }

    /// `getMaxHeadYRot`.
    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        75.0
    }

    /// `getMaxHeadXRot`.
    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        40.0
    }

    /// `getHeadRotSpeed`.
    fn head_rot_speed(&self, _sim: &Sim, _i: usize) -> f32 {
        10.0
    }

    /// `Animal.isFood`.
    fn is_food(&self, _sim: &Sim, _stack: &Stack) -> bool {
        false
    }

    /// `Animal.isFood` of mob `i`, for a type whose food depends on the mob (a wild nautilus
    /// takes only what tames it); [`MobKind::is_food`] by default.
    fn is_food_of(&self, sim: &Sim, _i: usize, stack: &Stack) -> bool {
        self.is_food(sim, stack)
    }

    /// `Mob.sunProtectionSlot`: the slot whose item shades it from the sun.
    fn sun_protection_slot(&self) -> Slot {
        Slot::Head
    }

    /// The type's own `canAttack`, before `LivingEntity.canAttack`.
    fn can_attack(&self, _sim: &Sim, _i: usize, _target: usize) -> bool {
        true
    }

    /// `removeWhenFarAway`: an `Animal` or an `AbstractGolem` never is.
    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !sim.entity_is_class(i, "Animal") && !sim.entity_is_class(i, "AbstractGolem")
    }

    /// `getBreedOffspring`: makes the child (with its constructor's draws) and returns its index.
    fn breed_offspring(&self, _sim: &mut Sim, _i: usize, _partner: usize) -> Option<usize> {
        None
    }

    /// `onPathfindingStart`: whether water costs nothing while a walking search runs (a
    /// sniffer on fire or in water).
    fn water_free_while_pathing(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `AgeableMob.getBabyStartAge`.
    fn baby_start_age(&self) -> i32 {
        -24000
    }

    /// A type's own `spawnChildFromBreeding` (a frog becomes pregnant instead): true when it
    /// handled it.
    fn spawn_child_from_breeding(&self, _sim: &mut Sim, _i: usize, _partner: usize) -> bool {
        false
    }

    /// `AgeableMob.canBeABaby`: false for the types that are never babies (a camel husk, a
    /// zombie nautilus), whose age then means only the breeding cooldown.
    fn can_be_a_baby(&self) -> bool {
        true
    }

    /// `canAddPassenger(passenger)` of a mob: by default `Entity`'s, no passenger yet.
    fn can_add_passenger(&self, sim: &Sim, i: usize, _passenger: usize) -> bool {
        sim.entities[i].passengers.is_empty()
    }

    /// The type's own `addPassenger` after `Entity.addPassenger` has seated the rider.
    fn after_add_passenger(&self, _sim: &mut Sim, _i: usize) {}

    /// The type's own `removePassenger` after `Entity.removePassenger` has freed the seat.
    fn after_remove_passenger(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's own `startRiding` does before `Entity.startRiding`.
    fn before_start_riding(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's own `stopRiding` does after `LivingEntity.stopRiding`.
    fn after_stop_riding(&self, _sim: &mut Sim, _i: usize) {}

    /// `getAgeScale` for a baby.
    fn age_scale(&self) -> f32 {
        0.5
    }

    /// The baby's dimensions, when the type gives its own rather than a scaled adult's: width,
    /// height, eye height.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        None
    }

    /// A [`MoveKind::Custom`] move control's `tick`.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_move_tick(i);
    }

    /// A [`LookKind::Custom`] look control's `tick`.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_look_tick(i, true);
    }

    /// Whether `tickHeadTurn` runs the body rotation control (`createBodyControl`'s).
    fn body_control_enabled(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `Mob.tickHeadTurn`: the body rotation control's `clientTick`, or a type's own control
    /// (`Phantom.PhantomBodyRotationControl`).
    fn body_tick(&self, sim: &mut Sim, i: usize) {
        if self.body_control_enabled(sim, i) {
            sim.body_rotation_tick(i);
        }
    }

    /// `NeutralMob.startPersistentAngerTimer`: each neutral type draws how long from its own
    /// range.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "this neutral mob's anger time is not copied");
    }

    /// What the type's `die` does before `LivingEntity.die` (a villager tells witnesses and
    /// gives up its points of interest).
    fn died(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource) {}

    /// The end of the type's `readAdditionalSaveData`, for a mob summoned with data (a villager
    /// rebuilds its brain).
    fn loaded(&self, _sim: &mut Sim, _i: usize) {}

    /// `applyImplicitComponent` for one of the type's own components on the item it came from
    /// (a bucket's or a spawn egg's variant), by its id: whether the type takes it.
    fn apply_item_component(&self, _sim: &mut Sim, _i: usize, _key: &str, _value: &rdk_core::nbt::Nbt) -> bool {
        false
    }

    /// `Bucketable.loadFromBucketTag` beyond `loadDefaultDataFromBucketTag`, then
    /// `setFromBucket(true)`, for a mob let out of a bucket.
    fn load_from_bucket(&self, _sim: &mut Sim, _i: usize, _tag: &std::collections::HashMap<String, rdk_core::nbt::Nbt>) {}

    /// What the type's `startSleeping` does after `LivingEntity.startSleeping` succeeds.
    fn started_sleeping(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's `stopSleeping` does after `LivingEntity.stopSleeping`.
    fn stopped_sleeping(&self, _sim: &mut Sim, _i: usize) {}

    /// `RangedAttackMob.performRangedAttack(target, power)`: what a ranged goal's shot does.
    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, _target: usize, _power: f32) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "this mob's ranged attack is not copied");
    }

    /// `CrossbowAttackMob.setChargingCrossbow`.
    fn set_charging_crossbow(&self, _sim: &mut Sim, _i: usize, _charging: bool) {}

    /// `Mob.ate`, which `EatBlockGoal` calls once the grass is eaten: an `eat` vibration.
    fn ate(&self, sim: &mut Sim, i: usize) {
        sim.mob_game_event(i, crate::vibration::GameEvent::Eat);
    }

    /// `TamableAnimal.wantsToAttack(target, owner)`, which the owner target goals ask.
    fn wants_to_attack(&self, _sim: &Sim, _i: usize, _target: usize, _owner: usize) -> bool {
        true
    }

    /// `TamableAnimal.canFlyToOwner`: whether it may teleport onto leaves.
    fn can_fly_to_owner(&self) -> bool {
        false
    }

    /// `ShoulderRidingEntity.canSitOnShoulder`: its ride cooldown is over.
    fn can_sit_on_shoulder(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `ShoulderRidingEntity.setEntityOnShoulder(player)`: whether it got on.
    fn set_entity_on_shoulder(&self, sim: &mut Sim, i: usize, _owner: usize) -> bool {
        let p = sim.entities[i].block_pos();
        sim.note(p, "only parrots sit on a player's shoulder");
        false
    }

    /// `Cat.isLying`, which `CatLieOnBlockGoal` reads.
    fn is_lying(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Cat.setLying`.
    fn set_lying(&self, _sim: &mut Sim, _i: usize, _lying: bool) {}

    /// `Wolf.setIsInterested`, which `BegGoal` sets.
    fn set_interested(&self, _sim: &mut Sim, _i: usize, _interested: bool) {}

    /// `AbstractVillager.getTradingPlayer`, by entity id.
    fn trading_player(&self, _sim: &Sim, _i: usize) -> Option<u64> {
        None
    }

    /// `AbstractVillager.setTradingPlayer(null)`.
    fn clear_trading_player(&self, _sim: &mut Sim, _i: usize) {}

    /// `Villager.getPlayerReputation(player)` of villager `i`, which `DefendVillageTargetGoal`
    /// asks.
    fn player_reputation(&self, _sim: &Sim, _i: usize, _player: usize) -> i32 {
        0
    }

    /// `Villager.wantsToSpawnGolem(gameTime)` of villager `i`, which
    /// `GolemRandomStrollInVillageGoal` asks.
    fn wants_to_spawn_golem(&self, _sim: &Sim, _i: usize, _game_time: u64) -> bool {
        false
    }

    /// `IronGolem.offerFlower`.
    fn offer_flower(&self, _sim: &mut Sim, _i: usize, _offer: bool) {}

    /// `Raider.hasActiveRaid`; false for a mob that is no raider.
    fn has_active_raid(&self, sim: &Sim, i: usize) -> bool {
        sim.raider(i).and_then(|r| r.raid).is_some_and(|k| sim.raid(k).active)
    }

    /// `AbstractSchoolingFish.getMaxSchoolSize`: `Mob.getMaxSpawnClusterSize`, 4, by default.
    fn max_school_size(&self) -> i32 {
        4
    }

    /// `AbstractHorse.isTamed`.
    fn horse_is_tamed(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `AbstractHorse.getTemper` and `getMaxTemper`.
    fn horse_temper(&self, _sim: &Sim, _i: usize) -> (i32, i32) {
        (0, 100)
    }

    /// `AbstractHorse.modifyTemper(amount)`.
    fn horse_modify_temper(&self, _sim: &mut Sim, _i: usize, _amount: i32) {}

    /// `AbstractHorse.tameWithName(player)`.
    fn horse_tame_with_name(&self, sim: &mut Sim, i: usize, _player: usize) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "taming a horse is not copied");
    }

    /// `AbstractHorse.makeMad`.
    fn horse_make_mad(&self, _sim: &mut Sim, _i: usize) {}

    /// `AbstractHorse.standIfPossible`.
    fn horse_stand_if_possible(&self, _sim: &mut Sim, _i: usize) {}

    /// `AbstractHorse.getAmbientStandInterval`.
    fn horse_ambient_stand_interval(&self) -> i32 {
        0
    }

    /// `isImmobile` of a mob, which `LivingEntity.aiStep` asks before the AI runs (horses and
    /// ravagers override it); by default `LivingEntity.isImmobile`, dead or dying.
    fn is_immobile(&self, sim: &Sim, i: usize) -> bool {
        sim.living(i).dead_or_dying()
    }

    /// `AbstractHorse.isMobControlled`, which `RunAroundLikeCrazyGoal` and `MountPanicGoal` ask.
    fn horse_is_mob_controlled(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Entity.updateSwimming`, in `baseTick`; only a drowned, a cat and an ocelot ever swim.
    fn update_swimming(&self, _sim: &mut Sim, _i: usize) {}

    /// `Entity.isSwimming`.
    fn is_swimming(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `getControllingPassenger` when it is a player, as an index. A vehicle a player steers is
    /// moved by that player's client: on the server its AI does not run (`isEffectiveAi` is
    /// false) and `travelRidden` runs instead of `travel`.
    fn controlling_player(&self, _sim: &Sim, _i: usize) -> Option<usize> {
        None
    }

    /// `LivingEntity.travelRidden` on the server, for a mob with a [`MobKind::controlling_player`].
    fn travel_ridden(&self, _sim: &mut Sim, _i: usize, _player: usize) {}

    /// The type's `onElasticLeashPull` after `Leashable`'s.
    fn on_elastic_leash_pull(&self, _sim: &mut Sim, _i: usize) {}

    /// `playAmbientSound`: by default `makeSound(getAmbientSound())`, which draws a pitch for a
    /// sound that is not null. Types whose `getAmbientSound` draws override this.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if self.has_ambient_sound(sim, i) {
            sim.voice_pitch(i);
        }
    }

    /// `VibrationSystem.User.getListenerRadius` of a type that listens for vibrations (its
    /// `DynamicGameEventListener` of a `VibrationSystem.Listener`); `None` for the rest.
    fn vibration_radius(&self) -> Option<i32> {
        None
    }

    /// `getListenableEvents`: whether the type's vibration listener hears `event`.
    fn listens_to(&self, _event: crate::vibration::GameEvent) -> bool {
        false
    }

    /// `VibrationSystem.User.canReceiveVibration`, given where the event came from.
    fn can_receive_vibration(
        &self,
        _sim: &Sim,
        _i: usize,
        _at: Pos,
        _event: crate::vibration::GameEvent,
        _ctx: crate::vibration::Context,
    ) -> bool {
        true
    }

    /// `VibrationSystem.User.onReceiveVibration`: `at` is where it came from, `distance` in
    /// whole blocks to where the listener is now; `info` holds the event, what made it and,
    /// for a projectile, its owner.
    fn on_receive_vibration(
        &self,
        _sim: &mut Sim,
        _i: usize,
        _at: Pos,
        _info: crate::vibration::VibrationInfo,
        _distance: f32,
    ) {
    }

    /// The radius of a game event listener the type has that is told of events at once
    /// (`DeliveryMode.UNSPECIFIED`, an allay's jukebox listener).
    fn direct_listener_radius(&self) -> Option<i32> {
        None
    }

    /// That listener's `handleGameEvent`.
    fn handle_game_event(&self, _sim: &mut Sim, _i: usize, _event: crate::vibration::GameEvent, _at: [f64; 3]) {}

    /// `canBeSeenAsEnemy` beyond `LivingEntity`'s: an axolotl playing dead is not.
    fn can_be_seen_as_enemy(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `Mob.usePlayerItem`: one of what the player holds is used up.
    fn use_player_item(&self, sim: &mut Sim, _i: usize, player: usize, hand: Slot) {
        sim.use_player_item(player, hand);
    }

    /// `Mob.onOffspringSpawnedFromEgg(spawner, offspring)`.
    fn offspring_from_egg(&self, _sim: &mut Sim, _i: usize, _player: usize, _baby: usize) {}

    /// `mobInteract(player, hand)`, as [`Sim::interact_mob`] runs it: whether the click was
    /// used. By default `Animal`'s (food makes an adult fall in love or a baby grow) or `Mob`'s
    /// (nothing).
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        sim.animal_mob_interact(i, player, hand)
    }

    /// A type's `actuallyHurt` that does not call `super` (a wolf's armor takes the hit): true
    /// when it handled the damage in full.
    fn replaces_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) -> bool {
        false
    }

    /// `Animal.canMate(partner)`; by default `Animal`'s: another of the same class, both in love.
    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        sim.animal_can_mate_default(i, partner)
    }

    /// `dropEquipment` on death, after the loot table and `Mob.dropCustomDeathLoot`: what the
    /// type keeps beyond its equipment slots (a horse's inventory and chest).
    fn drop_equipment(&self, _sim: &mut Sim, _i: usize) {}

    /// `defineSynchedData`'s draws, which the `Entity` constructor makes before `LivingEntity`
    /// draws the yaw (a zombie villager's profession). It may set the kind's state, which
    /// `new_ext` then does not replace.
    fn define_synched_data(&self, _sim: &mut Sim, _i: usize) {}

    /// `Entity.killedEntity`: whether the victim dies as usual (drops, `ENTITY_DIE`).
    fn killed_entity(&self, _sim: &mut Sim, _i: usize, _victim: usize, _src: &DamageSource) -> bool {
        true
    }

    /// `canFreeze`, before `LivingEntity.canFreeze`'s checks.
    fn can_freeze(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `canHoldItem`.
    fn can_hold_item(&self, _sim: &Sim, _i: usize, _stack: &Stack) -> bool {
        true
    }

    /// `canReplaceCurrentItem`.
    fn can_replace_current_item(&self, sim: &Sim, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
        sim.mob_can_replace_current_item(i, new, current, slot)
    }

    /// `getPreferredWeaponType`, an item tag.
    fn preferred_weapon_tag(&self, _sim: &Sim, _i: usize) -> Option<&'static str> {
        None
    }

    /// `onEquipItem` after an item went into a slot.
    fn on_equip_item(&self, _sim: &mut Sim, _i: usize, _slot: Slot) {}

    /// `setBaby`: an `AgeableMob`'s by default; `Mob`'s own does nothing.
    fn set_baby(&self, sim: &mut Sim, i: usize, baby: bool) {
        if sim.mob(i).ageable {
            sim.mob_set_baby(i, baby);
        }
    }

    /// `Zombie.canBreakDoors`, which conversions copy.
    fn can_break_doors(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Zombie.setCanBreakDoors`.
    fn set_can_break_doors(&self, _sim: &mut Sim, _i: usize, _can: bool) {}

    /// `HurtByTargetGoal.alertOther(other, hurtByMob)` of mob `i`'s goal.
    fn alert_other(&self, sim: &mut Sim, _i: usize, other: usize, hurt_by: Option<usize>) {
        sim.mob_set_target(other, hurt_by);
    }

    /// What the type's `dropAllDeathLoot` does before `LivingEntity.dropAllDeathLoot`.
    fn before_death_loot(&self, _sim: &mut Sim, _i: usize) {}

    /// `Llama.getStrength`, which a wolf asks before fleeing it.
    fn llama_strength(&self, _sim: &Sim, _i: usize) -> i32 {
        0
    }

    /// `Entity.omnidirectionalAirMover`: air drag slows its rise and fall as it does its
    /// sideways motion (0.91, not 0.98).
    fn omnidirectional_air_mover(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Whether the navigation ticks this tick (`PathNavigation.tick`, which a type's own
    /// navigation may skip).
    fn nav_ticks(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// The kind's own state for a new mob.
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        None
    }

    /// Whether the type's AI is copied; a type that is not gets a note when summoned.
    fn copied(&self) -> bool {
        true
    }

    /// `getAttackBoundingBox`'s horizontal inflation, `DEFAULT_ATTACK_REACH`.
    fn attack_reach(&self) -> f64 {
        (2.04f64).sqrt() - 0.6f32 as f64
    }

    /// Whether what [`MobKind::dims`] gives now is `EntityDimensions.fixed`, which the `scale`
    /// attribute does not change (a warden digging).
    fn dims_fixed(&self, _m: &MobState) -> bool {
        false
    }

    /// `LivingEntity.sanitizeScale`.
    fn sanitize_scale(&self, scale: f32) -> f32 {
        scale
    }

    /// The factor `getDefaultDimensions` scales an adult's size by (a salmon's size, a
    /// pufferfish's puff), read from the mob's own state.
    fn dims_scale(&self, _m: &MobState) -> f32 {
        1.0
    }

    /// `getMaxAirSupply`.
    fn max_air_supply(&self) -> i32 {
        300
    }

    /// `increaseAirSupply(currentSupply)`.
    fn increase_air_supply(&self, current: i32) -> i32 {
        (current + 4).min(self.max_air_supply())
    }

    /// The type's own `decreaseAirSupply`, in place of `LivingEntity`'s and its draw.
    fn decrease_air_supply(&self, _current: i32) -> Option<i32> {
        None
    }

    // The hooks below are for types that override `LivingEntity` or `Entity` methods rather
    // than `Mob` ones (the dragon, shulkers, phantoms, vexes, bats).

    /// A type's own `aiStep` that calls no `super.aiStep()` (`EnderDragon`): true when it ran in
    /// place of `LivingEntity.aiStep` and the classes' around it.
    fn ai_step(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// A type's own `tickDeath`: true when it ran in place of `LivingEntity.tickDeath`.
    fn tick_death(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `handleKillingBlow`, which `die` calls: by default the entity is `dead`.
    fn handle_killing_blow(&self, sim: &mut Sim, i: usize) {
        sim.living_mut(i).dead = true;
    }

    /// A type's own `travel`: true when it ran in place of `LivingEntity.travel`.
    fn travel(&self, _sim: &mut Sim, _i: usize, _input: [f64; 3]) -> bool {
        false
    }

    /// `travelInWater`, for a type that overrides it: returns false to run
    /// `LivingEntity.travelInWater`.
    fn travel_in_water(&self, _sim: &mut Sim, _i: usize, _input: [f64; 3]) -> bool {
        false
    }

    /// `jumpFromGround`, for a type that overrides it: returns false to run
    /// `LivingEntity.jumpFromGround`.
    fn jump_from_ground(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `jumpInLiquid(fluid)` in lava or water, for a type that overrides it: returns false for
    /// `LivingEntity`'s.
    fn jump_in_liquid(&self, _sim: &mut Sim, _i: usize, _lava: bool) -> bool {
        false
    }

    /// `onClimbable`, for a type that overrides it; `None` for `LivingEntity`'s.
    fn on_climbable(&self, _m: &MobState) -> Option<bool> {
        None
    }


    /// `getDefaultDimensions` from the type's width, height and eye height, for the types whose
    /// size changes (shulkers peeking, phantoms by size).
    fn dims(&self, _m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        base
    }

    /// `makeBoundingBox(position)`, for a type whose box is not its size around its feet.
    fn make_box(&self, _m: &MobState, _scale: f32, _at: [f64; 3]) -> Option<crate::entity::Aabb> {
        None
    }

    /// Whether its `push(x, y, z)` moves it now (a creaking that may not move is not pushed by
    /// explosions or throws).
    fn accepts_impulse(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `fireImmune` beyond the type's: a creaking bound to a heart.
    fn fire_immune(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// A home its path finder keeps to (`Creaking.HomeNodeEvaluator`): nothing more than 32 blocks
    /// from it, unless the mob is farther still.
    fn path_home(&self, _sim: &Sim, _i: usize) -> Option<Pos> {
        None
    }

    /// Whether `knockback` moves it now (`EnderDragon` takes none while sitting).
    fn takes_knockback(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// The type's own `knockback(power, xd, zd, source, damage, comesFromEffect)`: true when it
    /// ran in place of `LivingEntity.knockback`.
    #[allow(clippy::too_many_arguments)]
    fn knockback(
        &self,
        _sim: &mut Sim,
        _i: usize,
        _power: f64,
        _dir: [f64; 2],
        _src: &DamageSource,
        _damage: f32,
        _from_effect: bool,
    ) -> bool {
        false
    }

    /// What the type's `collectEquipmentChanges` does before `LivingEntity`'s, given the body
    /// item it last saw (a sulfur cube takes on the archetype of the block it swallowed).
    fn body_item_changed(&self, _sim: &mut Sim, _i: usize, _before: Option<&Stack>) {}

    /// What the type's `onChangedBlock` does after `LivingEntity`'s.
    fn changed_block(&self, _sim: &mut Sim, _i: usize) {}

    /// `maxUpStep`, for a type that overrides it; `None` for the `step_height` attribute.
    fn max_up_step(&self, _sim: &Sim, _i: usize) -> Option<f32> {
        None
    }

    /// What the type's `travelInFluid` does after `LivingEntity.travelInFluid`.
    fn after_travel_in_fluid(&self, _sim: &mut Sim, _i: usize) {}

    /// `isPushable`: whether other entities push it (`Bat` is never pushed, a warden not while
    /// it digs or emerges). `ridden` is `isVehicle`, and `base` what `LivingEntity`'s says.
    fn pushable(&self, _m: &MobState, _ridden: bool, base: bool) -> bool {
        base
    }

    /// The type's own `isInvulnerableTo`, before `Entity`'s (a warden digging or emerging).
    fn invulnerable_to(&self, _sim: &Sim, _i: usize, _src: &DamageSource) -> bool {
        false
    }

    /// `ignoreExplosion` (a warden digging or emerging).
    fn ignores_explosion(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `canRide(vehicle)` beyond the boarding cooldown: a warden never rides.
    fn can_ride(&self) -> bool {
        true
    }

    /// Whether its `pushEntities` pushes anything (`Bat` overrides it to nothing).
    fn pushes_entities(&self) -> bool {
        true
    }

    /// Whether its `push(Entity)` moves anything (`Shulker` overrides it to nothing).
    fn accepts_push(&self) -> bool {
        true
    }

    /// `canBeCollidedWith` while alive: other entities stand on and bump into it (`Shulker`).
    fn solid(&self, _m: &MobState, _ridden: bool, _other: Option<&crate::entity::Entity>) -> bool {
        false
    }

    /// `isIgnoringBlockTriggers` (`Bat`).
    fn ignores_block_triggers(&self) -> bool {
        false
    }

    /// `setYHeadRot` overridden to keep the head within `getMaxHeadYRot` of the body (a goat).
    fn clamps_y_head_rot(&self) -> bool {
        false
    }

    /// `Animal.playEatingSound`, when a player feeds it: nothing by default; `makeSound` draws
    /// the voice pitch, and a goat draws its pitch from the level's generator.
    fn play_eating_sound(&self, _sim: &mut Sim, _i: usize) {}

    /// What a type's `calculateFallDamage` takes off `LivingEntity`'s (a goat's 10).
    fn fall_damage_reduction(&self) -> i32 {
        0
    }

    /// The type's own `causeFallDamage`, in place of `LivingEntity`'s: whether it was hurt.
    fn own_fall_damage(
        &self,
        _sim: &mut Sim,
        _i: usize,
        _fall: f64,
        _modifier: f32,
        _src: &DamageSource,
    ) -> Option<bool> {
        None
    }

    /// Whether `checkFallDamage` runs (`Phantom` and `Bat` override it to nothing).
    fn checks_fall_damage(&self) -> bool {
        true
    }

    /// A type's own `checkFallDamage` before `Entity`'s: returns true when it handled it (a
    /// strider in lava resets its fall).
    fn check_fall_damage(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `canStandOnFluid` for lava, with a liquid collision shape half a block high
    /// (`getLiquidCollisionShape`): a strider walks on lava sources and does not swim in lava.
    fn stands_on_lava(&self) -> bool {
        false
    }

    /// `shouldPassengersInheritMalus`: a mob it carries and that steers it paths with its malus.
    fn passengers_inherit_malus(&self) -> bool {
        false
    }

    /// `getDismountLocationForPassenger`, for a type with its own; `None` takes `Entity`'s.
    fn dismount_location(&self, _sim: &mut Sim, _i: usize, _passenger: usize) -> Option<[f64; 3]> {
        None
    }

    /// `isSensitiveToWater`: hurt by water (and rain) in `LivingEntity.aiStep`.
    fn sensitive_to_water(&self) -> bool {
        false
    }

    /// `SkeletonHorse.setTrap(true)`, for the horse a thunderstorm's lightning brings
    /// (`ServerLevel.tickThunder`). Only a skeleton horse has a trap; it returns whether it set it.
    fn set_trap(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `Entity.isPickable` for a living entity of this type, which projectiles and the
    /// cursor can hit; the ender dragon says no (its parts are hit instead).
    fn is_pickable(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `Entity.deflection(projectile)`: how mob `i` turns projectile `projectile` aside instead
    /// of being hit. By default the types in `minecraft:deflects_projectiles` reverse it.
    fn deflection(&self, sim: &Sim, i: usize, _projectile: usize) -> crate::projectile::Deflection {
        if sim.entity_type_is(i, "minecraft:deflects_projectiles") {
            crate::projectile::Deflection::Reverse
        } else {
            crate::projectile::Deflection::None
        }
    }

    /// `Entity.projectileReceivesSideEffectsOnHit(wasHurt)`: whether an arrow or trident that
    /// hit mob `i` bounces back (an enderman lets it through unless it was hurt).
    fn projectile_receives_side_effects_on_hit(&self, _sim: &Sim, _i: usize, _was_hurt: bool) -> bool {
        true
    }

    /// `doHurtTarget`: by default `Mob.doHurtTarget` ([`Sim::mob_do_hurt_target_default`]).
    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        sim.mob_do_hurt_target_default(i, target)
    }

    /// `setTarget`: by default `Mob.setTarget` ([`Sim::mob_set_target_default`]).
    fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
        sim.mob_set_target_default(i, target);
    }

    /// `hasLineOfSight(target)`, which `Sensing` caches.
    fn has_line_of_sight(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.has_line_of_sight(i, target)
    }

    /// What the type's `dropCustomDeathLoot` adds after `Mob.dropCustomDeathLoot`, while
    /// `shouldDropLoot` holds.
    fn drop_custom_death_loot(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource) {}
    /// `thunderHit` of a type that overrides it, struck by the bolt `bolt`: returns whether it
    /// ran in place of `Entity.thunderHit` (fire and five damage), which a type that calls
    /// `super` runs itself ([`Sim::thunder_hit`]).
    fn thunder_hit(&self, _sim: &mut Sim, _i: usize, _bolt: u64) -> bool {
        false
    }

    /// The type's `getDamageAfterMagicAbsorb`, after `LivingEntity`'s.
    fn damage_after_magic_absorb(&self, _sim: &Sim, _i: usize, _src: &DamageSource, damage: f32) -> f32 {
        damage
    }

    /// Whether the type's `doPush(entity)` does anything to `other`.
    fn pushes(&self, _sim: &Sim, _other: usize) -> bool {
        true
    }

    /// What the type's `doPush(entity)` does before `Entity.doPush`.
    fn do_push(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    /// What the type's `doPush(entity)` does after `LivingEntity.doPush`.
    fn after_do_push(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    /// What the type's `causeFallDamage` does after `LivingEntity.causeFallDamage`.
    fn after_cause_fall_damage(&self, _sim: &mut Sim, _i: usize, _fall: f64) {}

    /// The type's own `getMaxFallDistance`, if it has one.
    fn max_fall_distance(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// Whether an effect may affect the type at all, asked before `LivingEntity.canBeAffected`.
    fn can_be_affected(&self, _sim: &Sim, _i: usize, _effect: &str) -> bool {
        true
    }

    /// `getVoicePitch`, for a type that fixes it (and draws nothing).
    fn fixed_voice_pitch(&self) -> Option<f32> {
        None
    }
    /// What `remove(reason)` does before `Entity.remove` (cube mobs split).
    fn on_remove(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's `push(Entity)` adds after `Entity.push`, when `other` pushes it.
    fn after_pushed_by(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    /// What the type's `baseTick` does after `Mob.baseTick`, given the air supply before it
    /// (`AgeableWaterCreature.handleAirSupply`).
    fn base_tick_post(&self, _sim: &mut Sim, _i: usize, _air_before: i32) {}

    /// `AbstractCubeMob.getSize`, for the `type_specific/cube_mob` loot predicate.
    fn cube_size(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// `ageBoundaryReached`: a baby grows up or an adult becomes a baby.
    fn age_boundary_reached(&self, _sim: &mut Sim, _i: usize) {}

    /// Whether the type's `ageBoundaryReached` runs `AgeableMob`'s (a goat's and a hoglin's do
    /// not), by which it gets off a boat it has grown too wide for.
    fn leaves_boat_when_grown(&self) -> bool {
        true
    }

    /// `isPushedByFluid`: false for a type the currents do not move.
    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `canBreatheUnderwater`, for a type that overrides it; `None` for the entity type tag.
    fn breathes_under_water(&self, _sim: &Sim, _i: usize) -> Option<bool> {
        None
    }

    /// The type's own `getFluidJumpThreshold` (a breeze's is its eye height).
    fn fluid_jump_threshold(&self, _sim: &Sim, _i: usize) -> Option<f64> {
        None
    }

    /// `getMovementEmission`: whether its steps make sounds and game events.
    fn movement_emission(&self) -> (bool, bool) {
        (true, true)
    }

    /// `flyDist += moved`, for a type whose `isFlapping` reads it.
    fn add_fly_dist(&self, _sim: &mut Sim, _i: usize, _moved: f32) {}

    /// `onFlap`, after `isFlapping` held over air.
    fn on_flap(&self, _sim: &mut Sim, _i: usize) {}

    /// `jumpControl.tick`: by default `JumpControl`'s.
    fn jump_control_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_jump_control_tick(i);
    }

    /// `moveControl.setWantedPosition(x, y, z, speed)`, which a type's own move control may
    /// override.
    fn set_wanted_position(&self, sim: &mut Sim, i: usize, at: [f64; 3], speed: f64) {
        sim.mob_mut(i).move_control.set_wanted_position(at[0], at[1], at[2], speed);
    }

    /// The multiplier the type's `getJumpPower` passes to `getJumpPower(multiplier)`.
    fn jump_power_scale(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    /// What the type's `jumpFromGround` does after `LivingEntity.jumpFromGround`.
    fn after_jump_from_ground(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's `positionRider(passenger)` does after `Entity.positionRider`.
    fn after_position_rider(&self, _sim: &mut Sim, _i: usize, _passenger: usize) {}

    /// What `entity_properties` loot conditions on `this` may read of the mob beyond its flags:
    /// its components (`minecraft:components`) and its type-specific predicate
    /// (`minecraft:type_specific/...`), as a predicate object it matches.
    fn loot_entity_data(&self, _sim: &Sim, _i: usize) -> Option<serde_json::Value> {
        None
    }

    /// `getWaterSlowDown`.
    fn water_slow_down(&self) -> f32 {
        0.8
    }

    /// `Entity.nextStep`: the next whole block walked, by default.
    fn next_step(&self, sim: &Sim, i: usize) -> f32 {
        sim.entities[i].move_dist as i32 as f32 + 1.0
    }

    /// `playAttackSound`, which `doHurtTarget` plays after a hit.
    fn play_attack_sound(&self, _sim: &mut Sim, _i: usize) {}

    /// Whether the navigation's `isStableDestination` takes only water (a turtle travelling).
    fn stable_destination_in_water(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Whether the navigation's `isStableDestination` also takes lava (`StriderPathNavigation`).
    fn stable_destination_in_lava(&self) -> bool {
        false
    }

    /// `Shearable.readyForShearing` and then `shear(level, source, tool)`: returns whether it was
    /// sheared. `tool` is the shears, for the loot tables that ask for it.
    fn shear(&self, _sim: &mut Sim, _i: usize, _tool: Option<&Stack>) -> bool {
        false
    }

    /// Whether `getTarget` is `getTargetFromBrain` (`ATTACK_TARGET`), as for piglins, hoglins
    /// and other brain mobs that fight.
    fn targets_from_brain(&self) -> bool {
        false
    }

    /// The vehicle the type's `startRiding` rides in place of `vehicle` (a baby piglin climbs to
    /// the top of a stack of riders on a hoglin): `vehicle` by default.
    fn vehicle_to_ride(&self, _sim: &Sim, _i: usize, vehicle: usize) -> usize {
        vehicle
    }

    /// `Animal.canFallInLove`: not in love already.
    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).in_love <= 0
    }

    /// `Mob.chargeSpeedModifier`: how fast a mob riding this one charges with a spear; 1 but
    /// for a camel's.
    fn charge_speed_modifier(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    /// `isFlapping`, which makes a `flap` game event when it moves over air.
    fn is_flapping(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `getLightLevelDependentMagicValue`, when the type fixes it (`Vex`).
    fn light_value(&self) -> Option<f32> {
        None
    }

    /// `setPos`: where the entity really goes when put at `at` (`Shulker` keeps to block
    /// centres), with what the type does on the way.
    fn set_pos(&self, _sim: &mut Sim, _i: usize, at: [f64; 3]) -> [f64; 3] {
        at
    }

    /// Whether `addEffect` takes effects at all (`EnderDragon` takes none).
    fn accepts_effects(&self) -> bool {
        true

    }

    /// The type's own `checkDespawn`: true when it replaces `Mob.checkDespawn`.
    fn check_despawn(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `requiresCustomPersistence`, beyond riding or a leash.
    fn requires_custom_persistence(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `canPickUpLoot`, for a type that overrides it (`Allay`); the mob's flag by default.
    fn can_pick_up_loot(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).can_pick_up_loot
    }

    /// `canUseSlot`: any slot by default.
    fn can_use_slot(&self, _sim: &Sim, _i: usize, _slot: Slot) -> bool {
        true
    }

    /// `canDispenserEquipIntoSlot`: `Mob`'s, whether it picks up loot.
    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, _slot: Slot) -> bool {
        self.can_pick_up_loot(sim, i)
    }

    /// `getPickupReach`: `ITEM_PICKUP_REACH`, 1 across and 0 up, by default.
    fn pickup_reach(&self) -> [f64; 3] {
        [1.0, 0.0, 1.0]
    }

    /// `wantsToPickUp(stack)`: by default `canHoldItem`.
    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        self.can_hold_item(sim, i, stack)
    }

    /// `pickUpItem(itemEntity)` for the item entity `item`, which `Mob.aiStep` calls for a mob
    /// that can pick up loot.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        sim.mob_pick_up_item_default(i, item);
    }

    /// What finishing the use of the item in hand does (`Item.finishUsingItem` and
    /// `LivingEntity.completeUsingItem`): true when the type copies it.
    fn finish_using_item(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// The type's `getAttackBoundingBox`, given `Mob`'s.
    fn attack_bounding_box(&self, _sim: &Sim, _i: usize, b: crate::entity::Aabb) -> crate::entity::Aabb {
        b
    }

    /// What the type's own `considersEntityAsAlly(other)` adds to `Entity`'s, which goes by teams.
    fn considers_entity_as_ally(&self, _sim: &Sim, _i: usize, _other: usize) -> bool {
        false
    }

    /// `Sheep.getColor` as a `DyeColor` id, for a sheep's kind; `None` for other types.
    fn sheep_color(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// `Sheep.setColor` with a `DyeColor` id.
    fn set_sheep_color(&self, _sim: &mut Sim, _i: usize, _color: i32) {}
}

/// Options for [`Sim::summon_mob`].
#[derive(Clone, Debug)]
pub struct MobOptions {
    /// The spawn reason `finalizeSpawn` gets; `None` skips `finalizeSpawn`, as `/summon` with
    /// NBT does.
    pub reason: Option<SpawnReason>,
    /// `Age` for an `AgeableMob`: negative for a baby. For a zombie or a piglin, a negative age
    /// stands for `IsBaby`.
    pub age: Option<i32>,
    /// `PersistenceRequired`.
    pub persistent: bool,
    /// `NoAI`.
    pub no_ai: bool,
    /// The plain living entity options (`Rotation`, `Health`, equipment...).
    pub living: crate::living::LivingOptions,
    /// Summoned with saved data: the type's `readAdditionalSaveData` runs (a villager makes a
    /// new brain).
    pub data: bool,
}

impl Default for MobOptions {
    fn default() -> MobOptions {
        MobOptions {
            reason: Some(SpawnReason::Command),
            age: None,
            persistent: false,
            no_ai: false,
            living: Default::default(),
            data: false,
        }
    }
}

impl Sim {
    /// The mob state of entity `i`; panics if it is not a mob.
    pub fn mob(&self, i: usize) -> &MobState {
        self.living(i).mob.as_deref().expect("entity is not a mob")
    }

    /// The mob state of entity `i` to change.
    pub fn mob_mut(&mut self, i: usize) -> &mut MobState {
        self.living_mut(i).mob.as_deref_mut().expect("entity is not a mob")
    }

    /// Whether entity `i` is a `Mob`.
    pub fn is_mob(&self, i: usize) -> bool {
        matches!(&self.entities[i].kind, EntityKind::Living(l) if l.mob.is_some())
    }

    /// A mob's state, by its id.
    pub fn mob_by_id(&self, uid: u64) -> Option<&MobState> {
        self.living_by_id(uid).and_then(|l| l.mob.as_deref())
    }

    /// A mob's state to change, by its id.
    pub fn mob_by_id_mut(&mut self, uid: u64) -> Option<&mut MobState> {
        self.living_by_id_mut(uid).and_then(|l| l.mob.as_deref_mut())
    }

    /// The index of entity `uid` in [`Sim::entities`], for the mob accessors.
    pub fn entity_index(&self, uid: u64) -> Option<usize> {
        self.index_of(uid)
    }

    /// A copy of entity `uid`'s own generator (`Entity.random`), for tests that follow its draws.
    pub fn entity_random(&self, uid: u64) -> Option<crate::LegacyRandom> {
        self.index_of(uid).map(|i| self.entities[i].random.clone())
    }

    /// A copy of the level's generator (`Level.random`), for tests that follow its draws.
    pub fn level_random(&self) -> crate::LegacyRandom {
        self.random.clone()
    }

    /// The kind of mob `i`.
    pub fn mob_kind(&self, i: usize) -> &'static dyn MobKind {
        self.mob(i).kind
    }

    /// The kind's own state of mob `i`, as type `T`.
    pub fn mob_ext<T: 'static>(&self, i: usize) -> Option<&T> {
        self.mob(i).ext.as_ref()?.as_any().downcast_ref::<T>()
    }

    /// The kind's own state of mob `i` to change, as type `T`.
    pub fn mob_ext_mut<T: 'static>(&mut self, i: usize) -> Option<&mut T> {
        self.mob_mut(i).ext.as_mut()?.as_any_mut().downcast_mut::<T>()
    }

    /// Summons a mob of type `id` at `at`, as `/summon` does: the entity's constructor (yaw,
    /// brain sensors, goals, the type's own draws), then, unless the options say otherwise,
    /// `finalizeSpawn` with the level's generator. Returns its entity id, or `None` for a type
    /// that is not a mob.
    pub fn summon_mob(&mut self, id: &str, at: [f64; 3], opts: &MobOptions) -> Option<u64> {
        let full = format!("minecraft:{}", id.trim_start_matches("minecraft:"));
        if !self.type_classes(&full).iter().any(|c| c == "Mob") {
            return None;
        }
        let uid = self.summon_living(&full, at, &opts.living)?;
        let i = self.index_of(uid)?;
        {
            let m = self.mob_mut(i);
            m.persistent = opts.persistent;
            m.no_ai = opts.no_ai;
        }
        if self.mob_kind(i).can_be_a_baby()
            && let Some(a) = opts.age
        {
            if self.mob(i).ageable {
                // `readAdditionalSaveData`'s `setAge`, which reaches the age boundary for a baby.
                self.mob_set_age(i, a);
            } else if self.entity_is_class(i, "Zombie") || self.entity_type_id(i) == "minecraft:piglin" {
                // `IsBaby` of a zombie or a piglin, which are no `AgeableMob`.
                let kind = self.mob_kind(i);
                kind.set_baby(self, i, a < 0);
            }
        }
        if opts.data {
            let kind = self.mob_kind(i);
            kind.loaded(self, i);
        }
        if let Some(reason) = opts.reason {
            let kind = self.mob_kind(i);
            self.outside_group(|sim| kind.finalize_spawn(sim, i, reason));
        }
        Some(uid)
    }

    /// The rest of `Mob`'s constructor, run by `summon_living` right after `LivingEntity`'s
    /// (whose yaw draw comes first): `makeBrain` with its sensors' draws, the controls and
    /// navigation, `registerGoals`, and the type's own constructor.
    pub(crate) fn mob_construct(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        // `DATA_AIR_SUPPLY_ID` starts at `getMaxAirSupply()`.
        self.living_mut(i).air = kind.max_air_supply();
        if let Some(b) = kind.make_brain(self, i) {
            self.mob_mut(i).brain = Some(b);
        }
        let pm = self.path_mob(i);
        let nav = Navigation::new(kind.nav_kind(), &pm);
        self.mob_mut(i).nav = Some(nav);
        if self.entity_is_class(i, "Animal") {
            // `Animal`'s constructor.
            let m = self.mob_mut(i);
            m.set_malus(PathType::FireInNeighbor, 16.0);
            m.set_malus(PathType::Fire, -1.0);
        }
        if self.mob(i).ext.is_none() {
            self.mob_mut(i).ext = kind.new_ext();
        }
        kind.register_goals(self, i);
        kind.construct(self, i);
        if !kind.copied() {
            let p = self.entities[i].block_pos();
            let id = self.living(i).id.clone();
            self.note(p, format!("{id}'s own AI is not copied: it runs as a plain mob with no goals"));
        }
    }

    /// `Mob.finalizeSpawn`, with `AgeableMob`'s part for an ageable mob: the follow range bonus
    /// and left-handedness from the level's generator.
    pub fn mob_finalize_spawn(&mut self, i: usize, _reason: SpawnReason) {
        if self.mob(i).ageable {
            self.ageable_finalize_spawn(i);
        }
        // RANDOM: `random.triangle(0.0, 0.11485000000000001)` on `level.getRandom()`.
        let bonus = self.random.triangle(0.0, 0.11485000000000001);
        let attrs = &mut self.living_mut(i).attributes;
        if attrs.has("minecraft:follow_range") {
            attrs.add_modifier(
                "minecraft:follow_range",
                crate::living::Modifier {
                    id: "minecraft:random_spawn_bonus".into(),
                    amount: bonus,
                    op: crate::living::Operation::AddMultipliedBase,
                },
            );
        }
        // RANDOM: `random.nextFloat() < 0.05F` on `level.getRandom()`.
        let left = self.random.next_float() < 0.05;
        self.mob_mut(i).left_handed = left;
        let p = self.entities[i].block_pos();
        self.chance(p, "a spawned mob's follow range and handedness are drawn by chance");
    }

    /// The baby size of type `id`.
    pub(crate) fn mob_baby_dims(kind: &dyn MobKind, info_w: f32, info_h: f32, info_eye: f32) -> (f32, f32, f32) {
        kind.baby_dims().unwrap_or_else(|| {
            let s = kind.age_scale();
            (info_w * s, info_h * s, info_eye * s)
        })
    }

    /// `PathfinderMob.isPanicking`: a running `PanicGoal`, or the brain's `IS_PANICKING`.
    pub fn is_panicking(&self, i: usize) -> bool {
        let m = self.mob(i);
        if let Some(b) = &m.brain {
            return b.has_memory(brain::Memory::IsPanicking);
        }
        m.panic_goals > 0
    }

    /// `Entity.gameEvent(event)`: a vibration where mob `i` is, from it.
    pub fn mob_game_event(&mut self, i: usize, event: crate::vibration::GameEvent) {
        let (uid, at) = (self.entities[i].uid, self.entities[i].pos);
        self.game_event(event, at, crate::vibration::Context::of(Some(crate::vibration::Source::Entity(uid)), None));
    }

    /// `getMoveControl().setWantedPosition(x, y, z, speed)` of mob `i`, through the type's
    /// override.
    pub fn mob_set_wanted_position(&mut self, i: usize, at: [f64; 3], speed: f64) {
        let i = self.mob_steered(i);
        let kind = self.mob_kind(i);
        kind.set_wanted_position(self, i, at, speed);
    }

    /// Player `player` uses `shears` on mob `uid` (`mobInteract` with shears): a `Shearable` mob
    /// that is ready is sheared, then a `shear` vibration comes from where the mob was, caused by
    /// the player. The shears wearing down is the caller's. Returns whether it was sheared.
    pub fn shear_mob(&mut self, uid: u64, player: Option<u64>, shears: Option<&Stack>) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.entities[i].alive && self.is_mob(i)) else { return false };
        let at = self.entities[i].pos;
        let kind = self.mob_kind(i);
        if !kind.shear(self, i, shears) {
            return false;
        }
        let source = player.or(Some(uid)).map(crate::vibration::Source::Entity);
        self.game_event(crate::vibration::GameEvent::Shear, at, crate::vibration::Context::of(source, None));
        true
    }

    /// `getTarget`, as an index.
    pub fn mob_target(&self, i: usize) -> Option<usize> {
        let target = if self.mob_kind(i).targets_from_brain() {
            // `getTargetFromBrain`: `ATTACK_TARGET`.
            self.brain_of(i).and_then(|b| b.get_entity(brain::Memory::AttackTarget))
        } else {
            self.mob(i).target
        };
        target.and_then(|u| self.met(u)).filter(|&j| self.is_valid_target(i, j))
    }

    /// `Mob.asValidTarget`: no creative or spectating player, and only what `canAttack` allows.
    fn is_valid_target(&self, i: usize, j: usize) -> bool {
        !self.is_creative(j) && !self.is_spectator(j) && self.can_attack(i, j)
    }

    /// `setTarget`, as the mob's type overrides it.
    pub fn mob_set_target(&mut self, i: usize, target: Option<usize>) {
        let kind = self.mob_kind(i);
        kind.set_target(self, i, target);
    }

    /// `Mob.setTarget`.
    pub fn mob_set_target_default(&mut self, i: usize, target: Option<usize>) {
        let uid = target.filter(|&j| self.is_valid_target(i, j)).map(|j| self.entities[j].uid);
        self.mob_mut(i).target = uid;
    }

    /// `getMaxHeadYRot`.
    pub fn mob_max_head_y_rot(&self, i: usize) -> f32 {
        self.mob_kind(i).max_head_y_rot(self, i)
    }

    /// `Mob.setYHeadRot`: as is, or for a type that keeps its head near its body, within
    /// `getMaxHeadYRot` of `yBodyRot`.
    pub fn mob_set_y_head_rot(&mut self, i: usize, v: f32) {
        let v = if self.mob_kind(i).clamps_y_head_rot() {
            let max = self.mob_max_head_y_rot(i);
            let body = self.living(i).y_body_rot;
            body + crate::mob::util::wrap_degrees(v - body).clamp(-max, max)
        } else {
            v
        };
        self.living_mut(i).y_head_rot = v;
    }

    /// `getMaxHeadXRot`.
    pub fn mob_max_head_x_rot(&self, i: usize) -> f32 {
        self.mob_kind(i).max_head_x_rot(self, i)
    }

    /// `getHeadRotSpeed`.
    pub fn mob_head_rot_speed(&self, i: usize) -> f32 {
        self.mob_kind(i).head_rot_speed(self, i)
    }

    /// `getItemBySlot(slot)` of any living entity, empty as `None`.
    pub fn item_in_slot(&self, i: usize, slot: Slot) -> Option<&Stack> {
        self.living(i).item(slot)
    }
}

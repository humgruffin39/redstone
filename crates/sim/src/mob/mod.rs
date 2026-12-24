#![allow(clippy::neg_cmp_op_on_partial_ord)]
//! Every random draw is the game's, from the same generator (the entity's own or the level's) and
//! in the same order. A mob type is a [`MobKind`] under `kinds/` with a line in `kinds::kind_of`,
//! and it overrides only what its Java class overrides.

pub(crate) mod ai;
pub mod brain;
mod classes;
pub mod container;
pub mod control;
pub mod equipment;
pub mod goal;
pub mod goals;
pub mod group;
pub mod inventory;
pub(crate) mod item_spawn;
pub mod kinds;
pub(crate) mod melee;
mod player;
mod player_attack;
mod player_glide;
mod player_items;
mod player_move;
pub(crate) mod player_sleep;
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

#[derive(Clone, Debug)]
pub struct MobState {
    pub kind: &'static dyn MobKind,
    pub goals: GoalSelector,
    pub targets: GoalSelector,
    pub look: LookControl,
    pub move_control: MoveControl,
    /// `JumpControl.jump`.
    pub jump: bool,
    pub body: BodyRotationControl,
    pub sensing: Sensing,
    /// Taken out while the path finder runs.
    pub nav: Option<Navigation>,
    pub malus: [Option<f32>; 27],
    pub target: Option<u64>,
    pub ambient_sound_time: i32,
    /// Something turned the mob this tick, so its controls leave its rotation alone.
    pub override_look_control: bool,
    pub persistent: bool,
    /// The name itself is not kept.
    pub named: bool,
    pub can_pick_up_loot: bool,
    /// In [`Slot`] order.
    pub drop_chances: [f32; 8],
    pub left_handed: bool,
    pub aggressive: bool,
    pub no_ai: bool,
    pub leash_holder: Option<u64>,
    /// `home_radius` is -1 when there is no home.
    pub home: Pos,
    pub home_radius: i32,
    /// The number of running `PanicGoal`s.
    pub(crate) panic_goals: u32,
    pub last_hurt_mob: Option<u64>,
    /// The `tickCount` when `last_hurt_mob` was set.
    pub last_hurt_mob_timestamp: u32,
    pub ageable: bool,
    pub age: i32,
    pub forced_age: i32,
    pub forced_age_timer: i32,
    pub age_locked: bool,
    pub age_lock_particle_timer: i32,
    /// Width, height and eye height.
    pub(crate) baby_dims: (f32, f32, f32),
    pub in_love: i32,
    pub love_cause: Option<u64>,
    pub owner: Option<u64>,
    pub ordered_to_sit: bool,
    pub sitting: bool,
    /// In game time, -1 for none.
    pub anger_end_time: i64,
    pub anger_target: Option<u64>,
    pub school_leader: Option<u64>,
    pub school_size: i32,
    pub caravan_head: Option<u64>,
    pub caravan_tail: Option<u64>,
    pub brain: Option<brain::Brain>,
    /// Width, height and eye height that replace the type's and the baby's.
    pub dims_override: Option<(f32, f32, f32)>,
    pub ext: Option<Box<dyn MobExt>>,
    /// For a type that keeps `isBaby` as a flag rather than an age, such as a zombie.
    pub flag_baby: bool,
    /// What it drops instead of its type's loot table, with the seed.
    pub death_loot: Option<(String, i64)>,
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

    pub fn is_baby(&self) -> bool {
        self.ageable && self.age < 0 && self.kind.can_be_a_baby() || self.flag_baby
    }

    pub fn set_malus(&mut self, t: PathType, cost: f32) {
        self.malus[t as usize] = Some(cost);
    }

    pub fn has_home(&self) -> bool {
        self.home_radius != -1
    }

    pub fn restrict_to(&mut self, at: Pos, radius: i32) {
        self.home = at;
        self.home_radius = radius;
    }

    pub fn clear_home(&mut self) {
        self.home_radius = -1;
    }
}

/// Every method defaults to what `Mob` does or, by the type's classes, `PathfinderMob`,
/// `AgeableMob`, `Animal` or `Monster`.
pub trait MobKind: Debug + Sync {
    fn register_goals(&self, _sim: &mut Sim, _i: usize) {}

    /// The sensors' start delays are drawn here, from the entity's generator.
    fn make_brain(&self, _sim: &mut Sim, _i: usize) -> Option<brain::Brain> {
        None
    }

    /// What the type's own constructor does after `Mob`'s.
    fn construct(&self, _sim: &mut Sim, _i: usize) {}

    fn nav_kind(&self) -> NavKind {
        NavKind::Ground
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Default
    }

    fn look_kind(&self) -> LookKind {
        LookKind::Default { reset_x_rot: true }
    }

    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        sim.mob_finalize_spawn(i, reason);
    }

    fn ambient_sound_interval(&self, sim: &Sim, i: usize) -> i32 {
        if sim.entity_is_class(i, "Animal") { 120 } else { 80 }
    }

    /// Whether `getAmbientSound` is not null now, which decides whether `makeSound` draws a pitch.
    fn has_ambient_sound(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// Runs after that of the type's classes.
    fn custom_server_ai_step(&self, _sim: &mut Sim, _i: usize) {}

    fn tick_pre(&self, _sim: &mut Sim, _i: usize) {}

    /// Runs after the control flags of `Mob.tick`.
    fn tick_post(&self, _sim: &mut Sim, _i: usize) {}

    fn ai_step_pre(&self, _sim: &mut Sim, _i: usize) {}

    fn ai_step_post(&self, _sim: &mut Sim, _i: usize) {}

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        sim.living_hurt_server(i, src, amount)
    }

    /// What `actuallyHurt` does before `LivingEntity.actuallyHurt`, beyond `Animal.resetLove`.
    fn on_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) {}

    fn after_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) {}

    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        sim.default_walk_target_value(i, pos)
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        75.0
    }

    fn max_head_x_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        40.0
    }

    fn head_rot_speed(&self, _sim: &Sim, _i: usize) -> f32 {
        10.0
    }

    fn is_food(&self, _sim: &Sim, _stack: &Stack) -> bool {
        false
    }

    /// For a type whose food depends on the mob: a wild nautilus takes only what tames it.
    fn is_food_of(&self, sim: &Sim, _i: usize, stack: &Stack) -> bool {
        self.is_food(sim, stack)
    }

    /// The slot whose item shades it from the sun.
    fn sun_protection_slot(&self) -> Slot {
        Slot::Head
    }

    /// Asked before `LivingEntity.canAttack`.
    fn can_attack(&self, _sim: &Sim, _i: usize, _target: usize) -> bool {
        true
    }

    fn removes_when_far_away(&self, sim: &Sim, i: usize, _dist_sqr: f64) -> bool {
        !sim.entity_is_class(i, "Animal") && !sim.entity_is_class(i, "AbstractGolem")
    }

    /// Makes the child, with its constructor's draws, and returns its index.
    fn breed_offspring(&self, _sim: &mut Sim, _i: usize, _partner: usize) -> Option<usize> {
        None
    }

    /// `onPathfindingStart`: whether water costs nothing while a walking search runs.
    fn water_free_while_pathing(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn baby_start_age(&self) -> i32 {
        -24000
    }

    /// Returns whether the type handled it, as a frog does by becoming pregnant.
    fn spawn_child_from_breeding(&self, _sim: &mut Sim, _i: usize, _partner: usize) -> bool {
        false
    }

    /// The age of a type that is never a baby means only the breeding cooldown.
    fn can_be_a_baby(&self) -> bool {
        true
    }

    fn can_add_passenger(&self, sim: &Sim, i: usize, _passenger: usize) -> bool {
        sim.entities[i].passengers.is_empty()
    }

    fn after_add_passenger(&self, _sim: &mut Sim, _i: usize) {}

    fn after_remove_passenger(&self, _sim: &mut Sim, _i: usize) {}

    fn before_start_riding(&self, _sim: &mut Sim, _i: usize) {}

    fn after_stop_riding(&self, _sim: &mut Sim, _i: usize) {}

    /// The scale of a baby.
    fn age_scale(&self) -> f32 {
        0.5
    }

    /// Width, height and eye height, for a type that does not scale the adult's.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        None
    }

    /// The `tick` of a [`MoveKind::Custom`] control.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_move_tick(i);
    }

    /// The `tick` of a [`LookKind::Custom`] control.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_look_tick(i, true);
    }

    /// Whether `tickHeadTurn` runs the body rotation control.
    fn body_control_enabled(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `Mob.tickHeadTurn`.
    fn body_tick(&self, sim: &mut Sim, i: usize) {
        if self.body_control_enabled(sim, i) {
            sim.body_rotation_tick(i);
        }
    }

    /// Each neutral type draws the time from its own range.
    fn start_persistent_anger_timer(&self, sim: &mut Sim, i: usize) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "this neutral mob's anger time is not copied");
    }

    /// What the type does before `LivingEntity.die`.
    fn died(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource) {}

    /// The end of the type's `readAdditionalSaveData`.
    fn loaded(&self, _sim: &mut Sim, _i: usize) {}

    /// `applyImplicitComponent`. Returns whether the type takes the component `key`.
    fn apply_item_component(&self, _sim: &mut Sim, _i: usize, _key: &str, _value: &rdk_core::nbt::Nbt) -> bool {
        false
    }

    /// What `loadFromBucketTag` does beyond `loadDefaultDataFromBucketTag`, then
    /// `setFromBucket(true)`.
    fn load_from_bucket(
        &self,
        _sim: &mut Sim,
        _i: usize,
        _tag: &std::collections::HashMap<String, rdk_core::nbt::Nbt>,
    ) {
    }

    fn started_sleeping(&self, _sim: &mut Sim, _i: usize) {}

    fn stopped_sleeping(&self, _sim: &mut Sim, _i: usize) {}

    fn perform_ranged_attack(&self, sim: &mut Sim, i: usize, _target: usize, _power: f32) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "this mob's ranged attack is not copied");
    }

    fn set_charging_crossbow(&self, _sim: &mut Sim, _i: usize, _charging: bool) {}

    fn ate(&self, sim: &mut Sim, i: usize) {
        sim.mob_game_event(i, crate::vibration::GameEvent::Eat);
    }

    fn wants_to_attack(&self, _sim: &Sim, _i: usize, _target: usize, _owner: usize) -> bool {
        true
    }

    /// Whether it may teleport onto leaves.
    fn can_fly_to_owner(&self) -> bool {
        false
    }

    fn can_sit_on_shoulder(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Returns whether it got on.
    fn set_entity_on_shoulder(&self, sim: &mut Sim, i: usize, _owner: usize) -> bool {
        let p = sim.entities[i].block_pos();
        sim.note(p, "only parrots sit on a player's shoulder");
        false
    }

    fn is_lying(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn set_lying(&self, _sim: &mut Sim, _i: usize, _lying: bool) {}

    fn set_interested(&self, _sim: &mut Sim, _i: usize, _interested: bool) {}

    fn trading_player(&self, _sim: &Sim, _i: usize) -> Option<u64> {
        None
    }

    fn clear_trading_player(&self, _sim: &mut Sim, _i: usize) {}

    fn player_reputation(&self, _sim: &Sim, _i: usize, _player: usize) -> i32 {
        0
    }

    fn wants_to_spawn_golem(&self, _sim: &Sim, _i: usize, _game_time: u64) -> bool {
        false
    }

    fn offer_flower(&self, _sim: &mut Sim, _i: usize, _offer: bool) {}

    fn has_active_raid(&self, sim: &Sim, i: usize) -> bool {
        sim.raider(i).and_then(|r| r.raid).is_some_and(|k| sim.raid(k).active)
    }

    /// `Mob.getMaxSpawnClusterSize` by default.
    fn max_school_size(&self) -> i32 {
        4
    }

    fn horse_is_tamed(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// The temper and its maximum.
    fn horse_temper(&self, _sim: &Sim, _i: usize) -> (i32, i32) {
        (0, 100)
    }

    fn horse_modify_temper(&self, _sim: &mut Sim, _i: usize, _amount: i32) {}

    fn horse_tame_with_name(&self, sim: &mut Sim, i: usize, _player: usize) {
        let p = sim.entities[i].block_pos();
        sim.note(p, "taming a horse is not copied");
    }

    fn horse_make_mad(&self, _sim: &mut Sim, _i: usize) {}

    fn horse_stand_if_possible(&self, _sim: &mut Sim, _i: usize) {}

    fn horse_ambient_stand_interval(&self) -> i32 {
        0
    }

    fn is_immobile(&self, sim: &Sim, i: usize) -> bool {
        sim.living(i).dead_or_dying()
    }

    fn horse_is_mob_controlled(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn update_swimming(&self, _sim: &mut Sim, _i: usize) {}

    fn is_swimming(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// The player that steers it, as an index. That player's client moves the vehicle, so on the
    /// server its AI does not run (`isEffectiveAi`) and `travelRidden` runs instead of `travel`.
    fn controlling_player(&self, _sim: &Sim, _i: usize) -> Option<usize> {
        None
    }

    /// Runs for a mob with a [`MobKind::controlling_player`].
    fn travel_ridden(&self, _sim: &mut Sim, _i: usize, _player: usize) {}

    /// Runs after `Leashable.onElasticLeashPull`.
    fn on_elastic_leash_pull(&self, _sim: &mut Sim, _i: usize) {}

    /// A type whose `getAmbientSound` draws overrides this.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if self.has_ambient_sound(sim, i) {
            sim.voice_pitch(i);
        }
    }

    /// `None` for a type that does not listen for vibrations.
    fn vibration_radius(&self) -> Option<i32> {
        None
    }

    fn listens_to(&self, _event: crate::vibration::GameEvent) -> bool {
        false
    }

    /// `at` is where the event came from.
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

    /// `at` is where it came from, and `distance` is in whole blocks to where the listener is now.
    fn on_receive_vibration(
        &self,
        _sim: &mut Sim,
        _i: usize,
        _at: Pos,
        _info: crate::vibration::VibrationInfo,
        _distance: f32,
    ) {
    }

    /// The radius of a listener that is told of events at once (`DeliveryMode.UNSPECIFIED`), such
    /// as an allay's for jukeboxes.
    fn direct_listener_radius(&self) -> Option<i32> {
        None
    }

    /// Runs for the listener of [`MobKind::direct_listener_radius`].
    fn handle_game_event(&self, _sim: &mut Sim, _i: usize, _event: crate::vibration::GameEvent, _at: [f64; 3]) {}

    /// What the type adds to `LivingEntity.canBeSeenAsEnemy`.
    fn can_be_seen_as_enemy(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    fn use_player_item(&self, sim: &mut Sim, _i: usize, player: usize, hand: Slot) {
        sim.use_player_item(player, hand);
    }

    fn offspring_from_egg(&self, _sim: &mut Sim, _i: usize, _player: usize, _baby: usize) {}

    /// Returns whether the click was used.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        sim.animal_mob_interact(i, player, hand)
    }

    /// For an `actuallyHurt` that does not call `super`. Returns whether it handled the damage in
    /// full.
    fn replaces_actually_hurt(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource, _damage: f32) -> bool {
        false
    }

    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        sim.animal_can_mate_default(i, partner)
    }

    /// What the type drops beyond its equipment slots, after the loot table and
    /// `Mob.dropCustomDeathLoot`.
    fn drop_equipment(&self, _sim: &mut Sim, _i: usize) {}

    /// Runs before `LivingEntity` draws the yaw. State that it sets in `ext` is not replaced by
    /// `new_ext`.
    fn define_synched_data(&self, _sim: &mut Sim, _i: usize) {}

    /// Returns whether the victim dies as usual, with drops and `ENTITY_DIE`.
    fn killed_entity(&self, _sim: &mut Sim, _i: usize, _victim: usize, _src: &DamageSource) -> bool {
        true
    }

    /// Asked before the checks of `LivingEntity.canFreeze`.
    fn can_freeze(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    fn can_hold_item(&self, _sim: &Sim, _i: usize, _stack: &Stack) -> bool {
        true
    }

    fn can_replace_current_item(&self, sim: &Sim, i: usize, new: &Stack, current: &Stack, slot: Slot) -> bool {
        sim.mob_can_replace_current_item(i, new, current, slot)
    }

    fn preferred_weapon_tag(&self, _sim: &Sim, _i: usize) -> Option<&'static str> {
        None
    }

    fn on_equip_item(&self, _sim: &mut Sim, _i: usize, _slot: Slot) {}

    fn set_baby(&self, sim: &mut Sim, i: usize, baby: bool) {
        if sim.mob(i).ageable {
            sim.mob_set_baby(i, baby);
        }
    }

    fn can_break_doors(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn set_can_break_doors(&self, _sim: &mut Sim, _i: usize, _can: bool) {}

    /// `HurtByTargetGoal.alertOther` of mob `i`'s goal.
    fn alert_other(&self, sim: &mut Sim, _i: usize, other: usize, hurt_by: Option<usize>) {
        sim.mob_set_target(other, hurt_by);
    }

    /// Runs before `LivingEntity.dropAllDeathLoot`.
    fn before_death_loot(&self, _sim: &mut Sim, _i: usize) {}

    fn llama_strength(&self, _sim: &Sim, _i: usize) -> i32 {
        0
    }

    /// Air drag slows its rise and fall as it does its sideways motion: 0.91, not 0.98.
    fn omnidirectional_air_mover(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Whether `PathNavigation.tick` runs this tick.
    fn nav_ticks(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        None
    }

    /// A type that is not copied gets a note when summoned.
    fn copied(&self) -> bool {
        true
    }

    /// `DEFAULT_ATTACK_REACH`, the horizontal inflation of `getAttackBoundingBox`.
    fn attack_reach(&self) -> f64 {
        (2.04f64).sqrt() - 0.6f32 as f64
    }

    /// Whether [`MobKind::dims`] now gives `EntityDimensions.fixed`, which the `scale` attribute
    /// does not change.
    fn dims_fixed(&self, _m: &MobState) -> bool {
        false
    }

    fn sanitize_scale(&self, scale: f32) -> f32 {
        scale
    }

    /// The factor that `getDefaultDimensions` scales an adult's size by.
    fn dims_scale(&self, _m: &MobState) -> f32 {
        1.0
    }

    fn max_air_supply(&self) -> i32 {
        300
    }

    fn increase_air_supply(&self, current: i32) -> i32 {
        (current + 4).min(self.max_air_supply())
    }

    /// `None` takes `LivingEntity.decreaseAirSupply`, with its draw.
    fn decrease_air_supply(&self, _current: i32) -> Option<i32> {
        None
    }

    /// Returns whether it ran in place of `LivingEntity.aiStep` and the classes' around it.
    fn ai_step(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// Returns whether it ran in place of `LivingEntity.tickDeath`.
    fn tick_death(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    fn handle_killing_blow(&self, sim: &mut Sim, i: usize) {
        sim.living_mut(i).dead = true;
    }

    /// Returns whether it ran in place of `LivingEntity.travel`.
    fn travel(&self, _sim: &mut Sim, _i: usize, _input: [f64; 3]) -> bool {
        false
    }

    /// Returns whether it ran in place of `LivingEntity.travelInWater`.
    fn travel_in_water(&self, _sim: &mut Sim, _i: usize, _input: [f64; 3]) -> bool {
        false
    }

    /// Returns whether it ran in place of `LivingEntity.jumpFromGround`.
    fn jump_from_ground(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// Returns whether it ran in place of `LivingEntity.jumpInLiquid`.
    fn jump_in_liquid(&self, _sim: &mut Sim, _i: usize, _lava: bool) -> bool {
        false
    }

    /// `None` takes `LivingEntity.onClimbable`.
    fn on_climbable(&self, _m: &MobState) -> Option<bool> {
        None
    }

    /// `base` is the type's width, height and eye height.
    fn dims(&self, _m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        base
    }

    /// For a type whose box is not its size around its feet.
    fn make_box(&self, _m: &MobState, _scale: f32, _at: [f64; 3]) -> Option<crate::entity::Aabb> {
        None
    }

    /// Whether `push(x, y, z)` moves it now.
    fn accepts_impulse(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// What the mob adds to its type's `fireImmune`.
    fn fire_immune(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Its path finder stays within 32 blocks of this, unless the mob is farther still.
    fn path_home(&self, _sim: &Sim, _i: usize) -> Option<Pos> {
        None
    }

    fn takes_knockback(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// Returns whether it ran in place of `LivingEntity.knockback`.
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

    /// Runs before `LivingEntity.collectEquipmentChanges`. `before` is the body item it last saw.
    fn body_item_changed(&self, _sim: &mut Sim, _i: usize, _before: Option<&Stack>) {}

    /// Runs after `LivingEntity.onChangedBlock`.
    fn changed_block(&self, _sim: &mut Sim, _i: usize) {}

    /// `None` takes the `step_height` attribute.
    fn max_up_step(&self, _sim: &Sim, _i: usize) -> Option<f32> {
        None
    }

    fn after_travel_in_fluid(&self, _sim: &mut Sim, _i: usize) {}

    /// `ridden` is `isVehicle`, and `base` is what `LivingEntity.isPushable` returns.
    fn pushable(&self, _m: &MobState, _ridden: bool, base: bool) -> bool {
        base
    }

    /// Asked before `Entity.isInvulnerableTo`.
    fn invulnerable_to(&self, _sim: &Sim, _i: usize, _src: &DamageSource) -> bool {
        false
    }

    fn ignores_explosion(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// What `canRide` asks beyond the boarding cooldown.
    fn can_ride(&self) -> bool {
        true
    }

    /// Whether its `pushEntities` pushes anything.
    fn pushes_entities(&self) -> bool {
        true
    }

    /// Whether its `push(Entity)` moves anything.
    fn accepts_push(&self) -> bool {
        true
    }

    /// `canBeCollidedWith` while alive: other entities stand on it and bump into it.
    fn solid(&self, _m: &MobState, _ridden: bool, _other: Option<&crate::entity::Entity>) -> bool {
        false
    }

    fn ignores_block_triggers(&self) -> bool {
        false
    }

    /// Whether `setYHeadRot` keeps the head within `getMaxHeadYRot` of the body.
    fn clamps_y_head_rot(&self) -> bool {
        false
    }

    /// `makeSound` draws the voice pitch, and a goat draws its pitch from the level's generator.
    fn play_eating_sound(&self, _sim: &mut Sim, _i: usize) {}

    /// What the type's `calculateFallDamage` takes off `LivingEntity`'s.
    fn fall_damage_reduction(&self) -> i32 {
        0
    }

    /// `Some` stands in for `LivingEntity.causeFallDamage` and says whether the mob was hurt.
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

    /// Whether `checkFallDamage` does anything.
    fn checks_fall_damage(&self) -> bool {
        true
    }

    /// Runs before `Entity.checkFallDamage`. Returns whether it took its place.
    fn check_fall_damage(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `canStandOnFluid` for lava, whose collision shape is then half a block high.
    fn stands_on_lava(&self) -> bool {
        false
    }

    /// Whether a mob that it carries and that steers it paths with its malus.
    fn passengers_inherit_malus(&self) -> bool {
        false
    }

    /// `None` takes `Entity.getDismountLocationForPassenger`.
    fn dismount_location(&self, _sim: &mut Sim, _i: usize, _passenger: usize) -> Option<[f64; 3]> {
        None
    }

    fn sensitive_to_water(&self) -> bool {
        false
    }

    /// Returns whether it set a trap, which only a skeleton horse has.
    fn set_trap(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// Whether projectiles and the cursor can hit it.
    fn is_pickable(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// How mob `i` turns the projectile aside instead of being hit.
    fn deflection(&self, sim: &Sim, i: usize, _projectile: usize) -> crate::projectile::Deflection {
        if sim.entity_type_is(i, "minecraft:deflects_projectiles") {
            crate::projectile::Deflection::Reverse
        } else {
            crate::projectile::Deflection::None
        }
    }

    /// Whether an arrow or trident that hit mob `i` bounces back.
    fn projectile_receives_side_effects_on_hit(&self, _sim: &Sim, _i: usize, _was_hurt: bool) -> bool {
        true
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, target: usize) -> bool {
        sim.mob_do_hurt_target_default(i, target)
    }

    fn set_target(&self, sim: &mut Sim, i: usize, target: Option<usize>) {
        sim.mob_set_target_default(i, target);
    }

    /// `Sensing` caches the result.
    fn has_line_of_sight(&self, sim: &Sim, i: usize, target: usize) -> bool {
        sim.has_line_of_sight(i, target)
    }

    /// Runs after `Mob.dropCustomDeathLoot`, only while `shouldDropLoot` holds.
    fn drop_custom_death_loot(&self, _sim: &mut Sim, _i: usize, _src: &DamageSource) {}
    /// Returns whether it ran in place of `Entity.thunderHit`. A type that calls `super` runs
    /// [`Sim::thunder_hit`] itself.
    fn thunder_hit(&self, _sim: &mut Sim, _i: usize, _bolt: u64) -> bool {
        false
    }

    /// Runs after `LivingEntity.getDamageAfterMagicAbsorb`.
    fn damage_after_magic_absorb(&self, _sim: &Sim, _i: usize, _src: &DamageSource, damage: f32) -> f32 {
        damage
    }

    /// Whether the type's `doPush` does anything to `other`.
    fn pushes(&self, _sim: &Sim, _other: usize) -> bool {
        true
    }

    /// Runs before `Entity.doPush`.
    fn do_push(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    /// Runs after `LivingEntity.doPush`.
    fn after_do_push(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    fn after_cause_fall_damage(&self, _sim: &mut Sim, _i: usize, _fall: f64) {}

    /// `None` for a type without its own.
    fn max_fall_distance(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// Asked before `LivingEntity.canBeAffected`.
    fn can_be_affected(&self, _sim: &Sim, _i: usize, _effect: &str) -> bool {
        true
    }

    /// For a type that fixes `getVoicePitch`, which then draws nothing.
    fn fixed_voice_pitch(&self) -> Option<f32> {
        None
    }
    /// Runs before `Entity.remove`.
    fn on_remove(&self, _sim: &mut Sim, _i: usize) {}

    /// Runs after `Entity.push` when `other` pushes it.
    fn after_pushed_by(&self, _sim: &mut Sim, _i: usize, _other: usize) {}

    /// `air_before` is the air supply before `Mob.baseTick`.
    fn base_tick_post(&self, _sim: &mut Sim, _i: usize, _air_before: i32) {}

    /// For the `type_specific/cube_mob` loot predicate.
    fn cube_size(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// A baby grows up or an adult becomes a baby.
    fn age_boundary_reached(&self, _sim: &mut Sim, _i: usize) {}

    /// Whether the type's `ageBoundaryReached` runs `AgeableMob`'s, which gets it off a boat it has
    /// grown too wide for.
    fn leaves_boat_when_grown(&self) -> bool {
        true
    }

    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        true
    }

    /// `None` takes the entity type tag.
    fn breathes_under_water(&self, _sim: &Sim, _i: usize) -> Option<bool> {
        None
    }

    /// `None` for a type without its own.
    fn fluid_jump_threshold(&self, _sim: &Sim, _i: usize) -> Option<f64> {
        None
    }

    /// Whether its steps make sounds, and whether they make game events.
    fn movement_emission(&self) -> (bool, bool) {
        (true, true)
    }

    /// For a type whose `isFlapping` reads `flyDist`.
    fn add_fly_dist(&self, _sim: &mut Sim, _i: usize, _moved: f32) {}

    /// Runs after `isFlapping` held over air.
    fn on_flap(&self, _sim: &mut Sim, _i: usize) {}

    fn jump_control_tick(&self, sim: &mut Sim, i: usize) {
        sim.default_jump_control_tick(i);
    }

    fn set_wanted_position(&self, sim: &mut Sim, i: usize, at: [f64; 3], speed: f64) {
        sim.mob_mut(i).move_control.set_wanted_position(at[0], at[1], at[2], speed);
    }

    /// What the type's `getJumpPower` passes to `getJumpPower(multiplier)`.
    fn jump_power_scale(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    fn after_jump_from_ground(&self, _sim: &mut Sim, _i: usize) {}

    fn after_position_rider(&self, _sim: &mut Sim, _i: usize, _passenger: usize) {}

    /// What `entity_properties` loot conditions on `this` may read beyond the mob's flags, as a
    /// predicate object it matches: `minecraft:components` and `minecraft:type_specific/...`.
    fn loot_entity_data(&self, _sim: &Sim, _i: usize) -> Option<serde_json::Value> {
        None
    }

    fn water_slow_down(&self) -> f32 {
        0.8
    }

    fn next_step(&self, sim: &Sim, i: usize) -> f32 {
        sim.entities[i].move_dist as i32 as f32 + 1.0
    }

    fn play_attack_sound(&self, _sim: &mut Sim, _i: usize) {}

    /// Whether `isStableDestination` takes only water.
    fn stable_destination_in_water(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// Whether `isStableDestination` also takes lava.
    fn stable_destination_in_lava(&self) -> bool {
        false
    }

    /// `readyForShearing` and then `shear`. Returns whether it was sheared. `tool` is for the loot
    /// tables that ask for it.
    fn shear(&self, _sim: &mut Sim, _i: usize, _tool: Option<&Stack>) -> bool {
        false
    }

    /// Whether `getTarget` is `getTargetFromBrain`.
    fn targets_from_brain(&self) -> bool {
        false
    }

    /// What `startRiding` rides in place of `vehicle`: a baby piglin climbs to the top of a stack
    /// of riders on a hoglin.
    fn vehicle_to_ride(&self, _sim: &Sim, _i: usize, vehicle: usize) -> usize {
        vehicle
    }

    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).in_love <= 0
    }

    /// How fast a mob that rides this one charges with a spear.
    fn charge_speed_modifier(&self, _sim: &Sim, _i: usize) -> f32 {
        1.0
    }

    /// It makes a `flap` game event when it moves over air.
    fn is_flapping(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `getLightLevelDependentMagicValue`, for a type that fixes it.
    fn light_value(&self) -> Option<f32> {
        None
    }

    /// Returns where the entity really goes when put at `at`.
    fn set_pos(&self, _sim: &mut Sim, _i: usize, at: [f64; 3]) -> [f64; 3] {
        at
    }

    fn accepts_effects(&self) -> bool {
        true
    }

    /// Returns whether it replaces `Mob.checkDespawn`.
    fn check_despawn(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// Beyond riding or a leash.
    fn requires_custom_persistence(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    fn can_pick_up_loot(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).can_pick_up_loot
    }

    fn can_use_slot(&self, _sim: &Sim, _i: usize, _slot: Slot) -> bool {
        true
    }

    fn can_dispenser_equip_into_slot(&self, sim: &Sim, i: usize, _slot: Slot) -> bool {
        self.can_pick_up_loot(sim, i)
    }

    /// Along x, y and z. The default is `ITEM_PICKUP_REACH`.
    fn pickup_reach(&self) -> [f64; 3] {
        [1.0, 0.0, 1.0]
    }

    fn wants_to_pick_up(&self, sim: &Sim, i: usize, stack: &Stack) -> bool {
        self.can_hold_item(sim, i, stack)
    }

    /// `item` is the index of the item entity.
    fn pick_up_item(&self, sim: &mut Sim, i: usize, item: usize) {
        sim.mob_pick_up_item_default(i, item);
    }

    /// `Item.finishUsingItem` and `LivingEntity.completeUsingItem`. Returns whether the type copies
    /// them.
    fn finish_using_item(&self, _sim: &mut Sim, _i: usize) -> bool {
        false
    }

    /// `b` is what `Mob.getAttackBoundingBox` gives.
    fn attack_bounding_box(&self, _sim: &Sim, _i: usize, b: crate::entity::Aabb) -> crate::entity::Aabb {
        b
    }

    /// What the type adds to `Entity.considersEntityAsAlly`, which goes by teams.
    fn considers_entity_as_ally(&self, _sim: &Sim, _i: usize, _other: usize) -> bool {
        false
    }

    /// A `DyeColor` id, or `None` for a mob that is no sheep.
    fn sheep_color(&self, _sim: &Sim, _i: usize) -> Option<i32> {
        None
    }

    /// `_color` is a `DyeColor` id.
    fn set_sheep_color(&self, _sim: &mut Sim, _i: usize, _color: i32) {}
}

#[derive(Clone, Debug)]
pub struct MobOptions {
    /// `None` skips `finalizeSpawn`, as `/summon` with NBT does.
    pub reason: Option<SpawnReason>,
    /// Negative for a baby. For a zombie or a piglin, a negative age stands for `IsBaby`.
    pub age: Option<i32>,
    pub persistent: bool,
    pub no_ai: bool,
    pub living: crate::living::LivingOptions,
    /// Whether the type's `readAdditionalSaveData` runs, as for a mob summoned with saved data.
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
    /// Panics if entity `i` is not a mob.
    pub fn mob(&self, i: usize) -> &MobState {
        self.living(i).mob.as_deref().expect("entity is not a mob")
    }

    /// Panics if entity `i` is not a mob.
    pub fn mob_mut(&mut self, i: usize) -> &mut MobState {
        self.living_mut(i).mob.as_deref_mut().expect("entity is not a mob")
    }

    pub fn is_mob(&self, i: usize) -> bool {
        matches!(&self.entities[i].kind, EntityKind::Living(l) if l.mob.is_some())
    }

    pub fn mob_by_id(&self, uid: u64) -> Option<&MobState> {
        self.living_by_id(uid).and_then(|l| l.mob.as_deref())
    }

    pub fn mob_by_id_mut(&mut self, uid: u64) -> Option<&mut MobState> {
        self.living_by_id_mut(uid).and_then(|l| l.mob.as_deref_mut())
    }

    pub fn entity_index(&self, uid: u64) -> Option<usize> {
        self.index_of(uid)
    }

    /// A copy, for tests that follow the entity's draws.
    pub fn entity_random(&self, uid: u64) -> Option<crate::LegacyRandom> {
        self.index_of(uid).map(|i| self.entities[i].random.clone())
    }

    /// A copy, for tests that follow the level's draws.
    pub fn level_random(&self) -> crate::LegacyRandom {
        self.random.clone()
    }

    pub fn mob_kind(&self, i: usize) -> &'static dyn MobKind {
        self.mob(i).kind
    }

    pub fn mob_ext<T: 'static>(&self, i: usize) -> Option<&T> {
        self.mob(i).ext.as_ref()?.as_any().downcast_ref::<T>()
    }

    pub fn mob_ext_mut<T: 'static>(&mut self, i: usize) -> Option<&mut T> {
        self.mob_mut(i).ext.as_mut()?.as_any_mut().downcast_mut::<T>()
    }

    /// As `/summon` does: the constructor draws first, and then `finalizeSpawn` with the level's
    /// generator. Returns `None` for a type that is not a mob.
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
                // `setAge` in `readAdditionalSaveData` reaches the age boundary for a baby.
                self.mob_set_age(i, a);
            } else if self.entity_is_class(i, "Zombie") || self.entity_type_id(i) == "minecraft:piglin" {
                // These have `IsBaby` and are no `AgeableMob`.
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

    /// Runs right after `LivingEntity`'s constructor, which draws the yaw. The brain's sensors draw
    /// next, then `registerGoals` and then the type's own constructor.
    pub(crate) fn mob_construct(&mut self, i: usize) {
        let kind = self.mob_kind(i);
        self.living_mut(i).air = kind.max_air_supply();
        if let Some(b) = kind.make_brain(self, i) {
            self.mob_mut(i).brain = Some(b);
        }
        let pm = self.path_mob(i);
        let nav = Navigation::new(kind.nav_kind(), &pm);
        self.mob_mut(i).nav = Some(nav);
        if self.entity_is_class(i, "Animal") {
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

    pub fn mob_finalize_spawn(&mut self, i: usize, _reason: SpawnReason) {
        if self.mob(i).ageable {
            self.ageable_finalize_spawn(i);
        }
        let (range, bonus_id) = ("minecraft:follow_range", "minecraft:random_spawn_bonus");
        if self.living(i).attributes.modifier(range, bonus_id).is_none() {
            let bonus = self.random.triangle(0.0, 0.11485000000000001);
            self.living_mut(i).attributes.add_modifier(
                range,
                crate::living::Modifier {
                    id: bonus_id.into(),
                    amount: bonus,
                    op: crate::living::Operation::AddMultipliedBase,
                },
            );
        }
        let left = self.random.next_float() < 0.05;
        self.mob_mut(i).left_handed = left;
        let p = self.entities[i].block_pos();
        self.chance(p, "a spawned mob's follow range and handedness are drawn by chance");
    }

    pub(crate) fn mob_baby_dims(kind: &dyn MobKind, info_w: f32, info_h: f32, info_eye: f32) -> (f32, f32, f32) {
        kind.baby_dims().unwrap_or_else(|| {
            let s = kind.age_scale();
            (info_w * s, info_h * s, info_eye * s)
        })
    }

    pub fn is_panicking(&self, i: usize) -> bool {
        let m = self.mob(i);
        if let Some(b) = &m.brain {
            return b.has_memory(brain::Memory::IsPanicking);
        }
        m.panic_goals > 0
    }

    pub fn mob_game_event(&mut self, i: usize, event: crate::vibration::GameEvent) {
        let (uid, at) = (self.entities[i].uid, self.entities[i].pos);
        self.game_event(event, at, crate::vibration::Context::of(Some(crate::vibration::Source::Entity(uid)), None));
    }

    pub fn mob_set_wanted_position(&mut self, i: usize, at: [f64; 3], speed: f64) {
        let i = self.mob_steered(i);
        let kind = self.mob_kind(i);
        kind.set_wanted_position(self, i, at, speed);
    }

    /// The vibration comes from where the mob was. The caller wears down the shears.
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

    pub fn mob_target(&self, i: usize) -> Option<usize> {
        let target = if self.mob_kind(i).targets_from_brain() {
            self.brain_of(i).and_then(|b| b.get_entity(brain::Memory::AttackTarget))
        } else {
            self.mob(i).target
        };
        target.and_then(|u| self.met(u)).filter(|&j| self.is_valid_target(i, j))
    }

    /// `Mob.asValidTarget`.
    fn is_valid_target(&self, i: usize, j: usize) -> bool {
        !self.is_creative(j) && !self.is_spectator(j) && self.can_attack(i, j)
    }

    pub fn mob_set_target(&mut self, i: usize, target: Option<usize>) {
        let kind = self.mob_kind(i);
        kind.set_target(self, i, target);
    }

    pub fn mob_set_target_default(&mut self, i: usize, target: Option<usize>) {
        let uid = target.filter(|&j| self.is_valid_target(i, j)).map(|j| self.entities[j].uid);
        self.mob_mut(i).target = uid;
    }

    pub fn mob_max_head_y_rot(&self, i: usize) -> f32 {
        self.mob_kind(i).max_head_y_rot(self, i)
    }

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

    pub fn mob_max_head_x_rot(&self, i: usize) -> f32 {
        self.mob_kind(i).max_head_x_rot(self, i)
    }

    pub fn mob_head_rot_speed(&self, i: usize) -> f32 {
        self.mob_kind(i).head_rot_speed(self, i)
    }

    pub fn item_in_slot(&self, i: usize, slot: Slot) -> Option<&Stack> {
        self.living(i).item(slot)
    }
}

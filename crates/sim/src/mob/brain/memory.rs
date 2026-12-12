//! Memories: `MemoryModuleType`, `MemoryStatus`, `MemorySlot` (a value with a time to live) and
//! the values brains remember (`WalkTarget`, `PositionTracker`, `NearestVisibleLivingEntities`,
//! `DamageSource`...). Entities are remembered by id.

use crate::Sim;
use rdk_core::Pos;

/// `MemoryModuleType`: the memories the ported brains use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Memory {
    /// `HURT_BY`: a [`HurtBy`].
    HurtBy,
    /// `HURT_BY_ENTITY`: an entity.
    HurtByEntity,
    /// `IS_PANICKING`: a flag.
    IsPanicking,
    /// `WALK_TARGET`: a [`WalkTarget`].
    WalkTarget,
    /// `LOOK_TARGET`: a [`PositionTracker`].
    LookTarget,
    /// `PATH`: that the brain follows a path (`MemoryValue::Path`).
    Path,
    /// `CANT_REACH_WALK_TARGET_SINCE`: a game time.
    CantReachWalkTargetSince,
    /// `NEAREST_LIVING_ENTITIES`: entities, nearest first.
    NearestLivingEntities,
    /// `NEAREST_VISIBLE_LIVING_ENTITIES`: a [`NearestVisible`].
    NearestVisibleLivingEntities,
    /// `NEAREST_VISIBLE_ADULT`: an entity.
    NearestVisibleAdult,
    /// `TEMPTING_PLAYER`: a player.
    TemptingPlayer,
    /// `TEMPTATION_COOLDOWN_TICKS`: a count.
    TemptationCooldownTicks,
    /// `GAZE_COOLDOWN_TICKS`: a count.
    GazeCooldownTicks,
    /// `BREED_TARGET`: an entity.
    BreedTarget,
    /// `DANGER_DETECTED_RECENTLY`: a flag.
    DangerDetectedRecently,
    /// `ATTACK_TARGET`: an entity.
    AttackTarget,
    /// `HOME`: a bed's head (`MemoryValue::Pos`, a `GlobalPos` in the one dimension simulated).
    Home,
    /// `JOB_SITE`: a position.
    JobSite,
    /// `POTENTIAL_JOB_SITE`: a position.
    PotentialJobSite,
    /// `MEETING_POINT`: a position.
    MeetingPoint,
    /// `SECONDARY_JOB_SITE`: positions.
    SecondaryJobSite,
    /// `VISIBLE_VILLAGER_BABIES`: entities.
    VisibleVillagerBabies,
    /// `NEAREST_PLAYERS`: players, nearest first.
    NearestPlayers,
    /// `NEAREST_VISIBLE_PLAYER`: a player.
    NearestVisiblePlayer,
    /// `NEAREST_VISIBLE_ATTACKABLE_PLAYER`: a player.
    NearestVisibleAttackablePlayer,
    /// `NEAREST_VISIBLE_ATTACKABLE_PLAYERS`: players.
    NearestVisibleAttackablePlayers,
    /// `ATTACK_COOLING_DOWN`: a flag.
    AttackCoolingDown,
    /// `INTERACTION_TARGET`: an entity.
    InteractionTarget,
    /// `RIDE_TARGET`: an entity.
    RideTarget,
    /// `DOORS_TO_CLOSE`: positions (a `Set<GlobalPos>`, kept in insertion order).
    DoorsToClose,
    /// `NEAREST_BED`: a position.
    NearestBed,
    /// `AVOID_TARGET`: an entity.
    AvoidTarget,
    /// `NEAREST_HOSTILE`: an entity.
    NearestHostile,
    /// `NEAREST_ATTACKABLE`: an entity.
    NearestAttackable,
    /// `HIDING_PLACE`: a position.
    HidingPlace,
    /// `HEARD_BELL_TIME`: a game time.
    HeardBellTime,
    /// `GOLEM_DETECTED_RECENTLY`: a flag.
    GolemDetectedRecently,
    /// `LAST_SLEPT`: a game time.
    LastSlept,
    /// `LAST_WOKEN`: a game time.
    LastWoken,
    /// `LAST_WORKED_AT_POI`: a game time.
    LastWorkedAtPoi,
    /// `NEAREST_VISIBLE_WANTED_ITEM`: an item entity.
    NearestVisibleWantedItem,
    /// `NEAREST_VISIBLE_NEMESIS`: a mob.
    NearestVisibleNemesis,
    /// `IS_IN_WATER`: `MemoryValue::Unit`.
    IsInWater,
    /// `IS_PREGNANT`: `MemoryValue::Unit`.
    IsPregnant,
    /// `ANGRY_AT`: an entity (a UUID in the game).
    AngryAt,
    /// `UNIVERSAL_ANGER`: a flag.
    UniversalAnger,
    /// `PACIFIED`: a flag.
    Pacified,
    /// `ITEM_PICKUP_COOLDOWN_TICKS`: a count.
    ItemPickupCooldownTicks,
    /// `CHARGE_COOLDOWN_TICKS`: a count.
    ChargeCooldownTicks,
    /// `ATTACK_TARGET_COOLDOWN`: a count.
    AttackTargetCooldown,
    /// `LONG_JUMP_COOLDOWN_TICKS`: a count.
    LongJumpCooldownTicks,
    /// `LONG_JUMP_MID_JUMP`: a flag.
    LongJumpMidJump,
    /// `RAM_COOLDOWN_TICKS`: a count.
    RamCooldownTicks,
    /// `RAM_TARGET`: a point (`MemoryValue::Vec3`).
    RamTarget,
    /// `PLAY_DEAD_TICKS`: a count.
    PlayDeadTicks,
    /// `HAS_HUNTING_COOLDOWN`: a flag.
    HasHuntingCooldown,
    /// `UNREACHABLE_TONGUE_TARGETS`: entities (UUIDs in the game).
    UnreachableTongueTargets,
    /// `LIKED_PLAYER`: a player (a UUID in the game).
    LikedPlayer,
    /// `LIKED_NOTEBLOCK_POSITION`: a position.
    LikedNoteblockPosition,
    /// `LIKED_NOTEBLOCK_COOLDOWN_TICKS`: a count.
    LikedNoteblockCooldownTicks,
    /// `SNIFFER_EXPLORED_POSITIONS`: positions, newest first.
    SnifferExploredPositions,
    /// `SNIFFER_SNIFFING_TARGET`: a position.
    SnifferSniffingTarget,
    /// `SNIFFER_DIGGING`: a flag.
    SnifferDigging,
    /// `SNIFFER_HAPPY`: a flag.
    SnifferHappy,
    /// `SNIFF_COOLDOWN`: `MemoryValue::Unit`.
    SniffCooldown,
    /// `ADMIRING_ITEM`: a flag.
    AdmiringItem,
    /// `ADMIRING_DISABLED`: a flag.
    AdmiringDisabled,
    /// `DISABLE_WALK_TO_ADMIRE_ITEM`: a flag.
    DisableWalkToAdmireItem,
    /// `TIME_TRYING_TO_REACH_ADMIRE_ITEM`: a count.
    TimeTryingToReachAdmireItem,
    /// `HUNTED_RECENTLY`: a flag.
    HuntedRecently,
    /// `CELEBRATE_LOCATION`: a position.
    CelebrateLocation,
    /// `DANCING`: a flag.
    Dancing,
    /// `NEAREST_VISIBLE_HUNTABLE_HOGLIN`: a hoglin.
    NearestVisibleHuntableHoglin,
    /// `NEAREST_VISIBLE_BABY_HOGLIN`: a hoglin.
    NearestVisibleBabyHoglin,
    /// `NEAREST_TARGETABLE_PLAYER_NOT_WEARING_GOLD`: a player.
    NearestTargetablePlayerNotWearingGold,
    /// `NEARBY_ADULT_PIGLINS`: piglins.
    NearbyAdultPiglins,
    /// `NEAREST_VISIBLE_ADULT_PIGLINS`: piglins.
    NearestVisibleAdultPiglins,
    /// `NEAREST_VISIBLE_ADULT_HOGLINS`: hoglins.
    NearestVisibleAdultHoglins,
    /// `NEAREST_VISIBLE_ADULT_PIGLIN`: a piglin.
    NearestVisibleAdultPiglin,
    /// `NEAREST_VISIBLE_ZOMBIFIED`: a zombified piglin or a zoglin.
    NearestVisibleZombified,
    /// `VISIBLE_ADULT_PIGLIN_COUNT`: a count.
    VisibleAdultPiglinCount,
    /// `VISIBLE_ADULT_HOGLIN_COUNT`: a count.
    VisibleAdultHoglinCount,
    /// `NEAREST_PLAYER_HOLDING_WANTED_ITEM`: a player.
    NearestPlayerHoldingWantedItem,
    /// `ATE_RECENTLY`: a flag.
    AteRecently,
    /// `NEAREST_REPELLENT`: a position.
    NearestRepellent,
    /// `SPEAR_FLEEING_TIME`: a count.
    SpearFleeingTime,
    /// `SPEAR_FLEEING_POSITION`: a point.
    SpearFleeingPosition,
    /// `SPEAR_CHARGE_POSITION`: a point.
    SpearChargePosition,
    /// `SPEAR_ENGAGE_TIME`: a count.
    SpearEngageTime,
    /// `SPEAR_STATUS`: a `SpearAttack.SpearStatus`, as its ordinal (see [`SpearStatus`]).
    SpearStatus,
    /// `RECENT_PROJECTILE`: a flag.
    RecentProjectile,
    /// `TOUCH_COOLDOWN`: a flag.
    TouchCooldown,
    /// `VIBRATION_COOLDOWN`: a flag.
    VibrationCooldown,
    /// `DIG_COOLDOWN`: a flag.
    DigCooldown,
    /// `IS_EMERGING`: a flag.
    IsEmerging,
    /// `ROAR_TARGET`: an entity.
    RoarTarget,
    /// `ROAR_SOUND_DELAY`: a flag.
    RoarSoundDelay,
    /// `ROAR_SOUND_COOLDOWN`: a flag.
    RoarSoundCooldown,
    /// `IS_SNIFFING`: a flag.
    IsSniffing,
    /// `DISTURBANCE_LOCATION`: a position.
    DisturbanceLocation,
    /// `SONIC_BOOM_COOLDOWN`: a flag.
    SonicBoomCooldown,
    /// `SONIC_BOOM_SOUND_COOLDOWN`: a flag.
    SonicBoomSoundCooldown,
    /// `SONIC_BOOM_SOUND_DELAY`: a flag.
    SonicBoomSoundDelay,
    /// `BREEZE_JUMP_COOLDOWN`: a flag.
    BreezeJumpCooldown,
    /// `BREEZE_SHOOT`: a flag.
    BreezeShoot,
    /// `BREEZE_SHOOT_CHARGING`: a flag.
    BreezeShootCharging,
    /// `BREEZE_SHOOT_RECOVERING`: a flag.
    BreezeShootRecovering,
    /// `BREEZE_SHOOT_COOLDOWN`: a flag.
    BreezeShootCooldown,
    /// `BREEZE_JUMP_INHALING`: a flag.
    BreezeJumpInhaling,
    /// `BREEZE_JUMP_TARGET`: a position.
    BreezeJumpTarget,
    /// `BREEZE_LEAVING_WATER`: a flag.
    BreezeLeavingWater,
    /// `TRANSPORT_ITEMS_COOLDOWN_TICKS`: ticks left.
    TransportItemsCooldownTicks,
    /// `VISITED_BLOCK_POSITIONS`: positions.
    VisitedBlockPositions,
    /// `UNREACHABLE_TRANSPORT_BLOCK_POSITIONS`: positions.
    UnreachableTransportBlockPositions,
}

/// `SpearAttack.SpearStatus`, kept in `SPEAR_STATUS` as its ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpearStatus {
    Approach = 0,
    Charging = 1,
    Retreat = 2,
}

impl Memory {
    /// How many there are, for the brain's table.
    pub const COUNT: usize = Memory::UnreachableTransportBlockPositions as usize + 1;

    /// Every memory, in declaration order.
    pub const ALL: [Memory; Memory::COUNT] = [
        Memory::HurtBy,
        Memory::HurtByEntity,
        Memory::IsPanicking,
        Memory::WalkTarget,
        Memory::LookTarget,
        Memory::Path,
        Memory::CantReachWalkTargetSince,
        Memory::NearestLivingEntities,
        Memory::NearestVisibleLivingEntities,
        Memory::NearestVisibleAdult,
        Memory::TemptingPlayer,
        Memory::TemptationCooldownTicks,
        Memory::GazeCooldownTicks,
        Memory::BreedTarget,
        Memory::DangerDetectedRecently,
        Memory::AttackTarget,
        Memory::Home,
        Memory::JobSite,
        Memory::PotentialJobSite,
        Memory::MeetingPoint,
        Memory::SecondaryJobSite,
        Memory::VisibleVillagerBabies,
        Memory::NearestPlayers,
        Memory::NearestVisiblePlayer,
        Memory::NearestVisibleAttackablePlayer,
        Memory::NearestVisibleAttackablePlayers,
        Memory::AttackCoolingDown,
        Memory::InteractionTarget,
        Memory::RideTarget,
        Memory::DoorsToClose,
        Memory::NearestBed,
        Memory::AvoidTarget,
        Memory::NearestHostile,
        Memory::NearestAttackable,
        Memory::HidingPlace,
        Memory::HeardBellTime,
        Memory::GolemDetectedRecently,
        Memory::LastSlept,
        Memory::LastWoken,
        Memory::LastWorkedAtPoi,
        Memory::NearestVisibleWantedItem,
        Memory::NearestVisibleNemesis,
        Memory::IsInWater,
        Memory::IsPregnant,
        Memory::AngryAt,
        Memory::UniversalAnger,
        Memory::Pacified,
        Memory::ItemPickupCooldownTicks,
        Memory::ChargeCooldownTicks,
        Memory::AttackTargetCooldown,
        Memory::LongJumpCooldownTicks,
        Memory::LongJumpMidJump,
        Memory::RamCooldownTicks,
        Memory::RamTarget,
        Memory::PlayDeadTicks,
        Memory::HasHuntingCooldown,
        Memory::UnreachableTongueTargets,
        Memory::LikedPlayer,
        Memory::LikedNoteblockPosition,
        Memory::LikedNoteblockCooldownTicks,
        Memory::SnifferExploredPositions,
        Memory::SnifferSniffingTarget,
        Memory::SnifferDigging,
        Memory::SnifferHappy,
        Memory::SniffCooldown,
        Memory::AdmiringItem,
        Memory::AdmiringDisabled,
        Memory::DisableWalkToAdmireItem,
        Memory::TimeTryingToReachAdmireItem,
        Memory::HuntedRecently,
        Memory::CelebrateLocation,
        Memory::Dancing,
        Memory::NearestVisibleHuntableHoglin,
        Memory::NearestVisibleBabyHoglin,
        Memory::NearestTargetablePlayerNotWearingGold,
        Memory::NearbyAdultPiglins,
        Memory::NearestVisibleAdultPiglins,
        Memory::NearestVisibleAdultHoglins,
        Memory::NearestVisibleAdultPiglin,
        Memory::NearestVisibleZombified,
        Memory::VisibleAdultPiglinCount,
        Memory::VisibleAdultHoglinCount,
        Memory::NearestPlayerHoldingWantedItem,
        Memory::AteRecently,
        Memory::NearestRepellent,
        Memory::SpearFleeingTime,
        Memory::SpearFleeingPosition,
        Memory::SpearChargePosition,
        Memory::SpearEngageTime,
        Memory::SpearStatus,
        Memory::RecentProjectile,
        Memory::TouchCooldown,
        Memory::VibrationCooldown,
        Memory::DigCooldown,
        Memory::IsEmerging,
        Memory::RoarTarget,
        Memory::RoarSoundDelay,
        Memory::RoarSoundCooldown,
        Memory::IsSniffing,
        Memory::DisturbanceLocation,
        Memory::SonicBoomCooldown,
        Memory::SonicBoomSoundCooldown,
        Memory::SonicBoomSoundDelay,
        Memory::BreezeJumpCooldown,
        Memory::BreezeShoot,
        Memory::BreezeShootCharging,
        Memory::BreezeShootRecovering,
        Memory::BreezeShootCooldown,
        Memory::BreezeJumpInhaling,
        Memory::BreezeJumpTarget,
        Memory::BreezeLeavingWater,
        Memory::TransportItemsCooldownTicks,
        Memory::VisitedBlockPositions,
        Memory::UnreachableTransportBlockPositions,
    ];

    /// `MemoryModuleType.canSerialize`: whether `Brain.pack` keeps it (it has a codec), so that
    /// it survives a brain being rebuilt (`Villager.refreshBrain`).
    pub fn can_serialize(self) -> bool {
        matches!(
            self,
            Memory::Home
                | Memory::VisitedBlockPositions
                | Memory::UnreachableTransportBlockPositions
                | Memory::JobSite
                | Memory::PotentialJobSite
                | Memory::MeetingPoint
                | Memory::GolemDetectedRecently
                | Memory::DangerDetectedRecently
                | Memory::LastSlept
                | Memory::LastWoken
                | Memory::LastWorkedAtPoi
                | Memory::TemptationCooldownTicks
                | Memory::GazeCooldownTicks
                | Memory::IsPanicking
                | Memory::IsInWater
                | Memory::IsPregnant
                | Memory::AngryAt
                | Memory::UniversalAnger
                | Memory::ItemPickupCooldownTicks
                | Memory::ChargeCooldownTicks
                | Memory::AttackTargetCooldown
                | Memory::LongJumpCooldownTicks
                | Memory::RamCooldownTicks
                | Memory::PlayDeadTicks
                | Memory::HasHuntingCooldown
                | Memory::LikedPlayer
                | Memory::LikedNoteblockPosition
                | Memory::LikedNoteblockCooldownTicks
                | Memory::SnifferExploredPositions
                | Memory::SniffCooldown
                | Memory::AdmiringItem
                | Memory::AdmiringDisabled
                | Memory::HuntedRecently
                | Memory::RecentProjectile
                | Memory::TouchCooldown
                | Memory::VibrationCooldown
                | Memory::DigCooldown
                | Memory::IsEmerging
                | Memory::RoarSoundDelay
                | Memory::RoarSoundCooldown
                | Memory::IsSniffing
                | Memory::SonicBoomCooldown
                | Memory::SonicBoomSoundCooldown
                | Memory::SonicBoomSoundDelay
                | Memory::BreezeJumpCooldown
                | Memory::BreezeShoot
                | Memory::BreezeShootCharging
                | Memory::BreezeShootRecovering
                | Memory::BreezeShootCooldown
                | Memory::BreezeJumpInhaling
                | Memory::BreezeJumpTarget
                | Memory::BreezeLeavingWater
        )
    }
}

/// `MemoryStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStatus {
    ValuePresent,
    ValueAbsent,
    Registered,
}

/// `PositionTracker`: `EntityTracker` or `BlockPosTracker`.
#[derive(Clone, Debug, PartialEq)]
pub enum PositionTracker {
    /// `EntityTracker(entity, trackEyeHeight, targetEyeHeight)`.
    Entity { uid: u64, track_eye: bool, target_eye: bool },
    /// `BlockPosTracker`: the block, and the point it was made from (its center for a block).
    Block { pos: Pos, center: [f64; 3] },
}

impl PositionTracker {
    /// `new EntityTracker(entity, trackEyeHeight)`.
    pub fn entity(uid: u64, track_eye: bool) -> PositionTracker {
        PositionTracker::Entity { uid, track_eye, target_eye: false }
    }

    /// `new BlockPosTracker(Vec3)`.
    pub fn point(at: [f64; 3]) -> PositionTracker {
        PositionTracker::Block { pos: crate::path::containing(at[0], at[1], at[2]), center: at }
    }

    /// `new BlockPosTracker(BlockPos)`.
    pub fn block(pos: Pos) -> PositionTracker {
        let center = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        PositionTracker::Block { pos, center }
    }

    /// `currentPosition`; an entity that is gone stays where the simulator last saw it, which
    /// is nowhere: the origin.
    pub fn current_position(&self, sim: &Sim) -> [f64; 3] {
        match *self {
            PositionTracker::Block { center, .. } => center,
            PositionTracker::Entity { uid, track_eye, .. } => {
                let Some(e) = sim.entities.iter().find(|e| e.uid == uid) else { return [0.0; 3] };
                if track_eye { [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]] } else { e.pos }
            }
        }
    }

    /// `currentBlockPosition`.
    pub fn current_block_position(&self, sim: &Sim) -> Pos {
        match *self {
            PositionTracker::Block { pos, .. } => pos,
            PositionTracker::Entity { uid, target_eye, .. } => {
                let Some(e) = sim.entities.iter().find(|e| e.uid == uid) else { return Pos::ZERO };
                if target_eye {
                    crate::path::containing(e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2])
                } else {
                    e.block_pos()
                }
            }
        }
    }

    /// `isVisibleBy(body)`: a block always is; a living entity while alive and in the body's
    /// `NEAREST_VISIBLE_LIVING_ENTITIES`.
    pub fn is_visible_by(&self, sim: &mut Sim, me: usize) -> bool {
        match *self {
            PositionTracker::Block { .. } => true,
            PositionTracker::Entity { uid, .. } => match sim.index_of(uid) {
                Some(j) if sim.is_living(j) => sim.is_alive(j) && sim.visible_contains(me, uid),
                Some(_) => true,
                // Gone: `isAlive` is false.
                None => false,
            },
        }
    }

    /// The entity tracked, if any.
    pub fn entity_uid(&self) -> Option<u64> {
        match *self {
            PositionTracker::Entity { uid, .. } => Some(uid),
            PositionTracker::Block { .. } => None,
        }
    }
}

/// `WalkTarget`.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkTarget {
    pub target: PositionTracker,
    pub speed: f32,
    pub close_enough: i32,
}

impl WalkTarget {
    /// `new WalkTarget(Vec3, speedModifier, closeEnoughDist)`: the block the point is in.
    pub fn to_point(at: [f64; 3], speed: f32, close_enough: i32) -> WalkTarget {
        WalkTarget { target: PositionTracker::block(crate::path::containing(at[0], at[1], at[2])), speed, close_enough }
    }
}

/// A remembered `DamageSource` (`HURT_BY`): its type and its `getEntity`.
#[derive(Clone, Debug, PartialEq)]
pub struct HurtBy {
    pub kind: String,
    pub causing: Option<u64>,
}

/// `NearestVisibleLivingEntities`: the nearby living entities, nearest first, and the cache of
/// `Sensor.isEntityTargetable` that each is tested against the first time it is asked about.
#[derive(Clone, Debug, PartialEq)]
pub struct NearestVisible {
    pub entities: Vec<u64>,
    pub(crate) cache: Vec<(u64, bool)>,
}

impl NearestVisible {
    pub fn new(entities: Vec<u64>) -> NearestVisible {
        NearestVisible { entities, cache: Vec::new() }
    }
}

/// A remembered value.
#[derive(Clone, Debug, PartialEq)]
pub enum MemoryValue {
    Bool(bool),
    Int(i32),
    Long(i64),
    Entity(u64),
    /// A `List<LivingEntity>`; an empty one is never kept (`Brain.isEmptyCollection`).
    Entities(Vec<u64>),
    Visible(NearestVisible),
    Walk(WalkTarget),
    Look(PositionTracker),
    /// A `Path`; the brains only ask whether there is one (the mob's navigation has it).
    Path,
    HurtBy(HurtBy),
    /// A `BlockPos` or a `GlobalPos`.
    Pos(Pos),
    /// A `List<GlobalPos>` or a `Set<GlobalPos>`; an empty one is never kept.
    Positions(Vec<Pos>),
    /// `Unit.INSTANCE`.
    Unit,
    /// A `Vec3`.
    Vec3([f64; 3]),
}

/// `MemorySlot`: a value, if any, and its time to live (`i64::MAX` for none).
#[derive(Clone, Debug)]
pub struct Slot {
    pub value: Option<MemoryValue>,
    pub ttl: i64,
}

/// `MemorySlot.NEVER_EXPIRE`.
pub const NEVER_EXPIRE: i64 = i64::MAX;

impl Slot {
    /// `MemorySlot.create`.
    pub fn new() -> Slot {
        Slot { value: None, ttl: NEVER_EXPIRE }
    }

    /// `MemorySlot.tick`: an expired value goes, else its time runs down.
    pub fn tick(&mut self) {
        if self.value.is_some() && self.ttl != NEVER_EXPIRE {
            if self.ttl <= 0 {
                self.clear();
            } else {
                self.ttl -= 1;
            }
        }
    }

    /// `MemorySlot.clear`.
    pub fn clear(&mut self) {
        self.value = None;
        self.ttl = NEVER_EXPIRE;
    }
}

impl Default for Slot {
    fn default() -> Slot {
        Slot::new()
    }
}

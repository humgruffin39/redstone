//! `MemoryModuleType`, `MemorySlot` and the remembered values. Entities are remembered by id.

use crate::Sim;
use rdk_core::Pos;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Memory {
    HurtBy,
    HurtByEntity,
    IsPanicking,
    WalkTarget,
    LookTarget,
    Path,
    CantReachWalkTargetSince,
    /// Nearest first.
    NearestLivingEntities,
    NearestVisibleLivingEntities,
    NearestVisibleAdult,
    TemptingPlayer,
    TemptationCooldownTicks,
    GazeCooldownTicks,
    BreedTarget,
    DangerDetectedRecently,
    AttackTarget,
    /// The head of a bed.
    Home,
    JobSite,
    PotentialJobSite,
    MeetingPoint,
    SecondaryJobSite,
    VisibleVillagerBabies,
    /// Nearest first.
    NearestPlayers,
    NearestVisiblePlayer,
    NearestVisibleAttackablePlayer,
    NearestVisibleAttackablePlayers,
    AttackCoolingDown,
    InteractionTarget,
    RideTarget,
    /// A `Set<GlobalPos>`, kept in insertion order.
    DoorsToClose,
    NearestBed,
    AvoidTarget,
    NearestHostile,
    NearestAttackable,
    HidingPlace,
    HeardBellTime,
    GolemDetectedRecently,
    LastSlept,
    LastWoken,
    LastWorkedAtPoi,
    NearestVisibleWantedItem,
    NearestVisibleNemesis,
    IsInWater,
    IsPregnant,
    AngryAt,
    UniversalAnger,
    Pacified,
    ItemPickupCooldownTicks,
    ChargeCooldownTicks,
    AttackTargetCooldown,
    LongJumpCooldownTicks,
    LongJumpMidJump,
    RamCooldownTicks,
    RamTarget,
    PlayDeadTicks,
    HasHuntingCooldown,
    UnreachableTongueTargets,
    LikedPlayer,
    LikedNoteblockPosition,
    LikedNoteblockCooldownTicks,
    /// Newest first.
    SnifferExploredPositions,
    SnifferSniffingTarget,
    SnifferDigging,
    SnifferHappy,
    SniffCooldown,
    AdmiringItem,
    AdmiringDisabled,
    DisableWalkToAdmireItem,
    TimeTryingToReachAdmireItem,
    HuntedRecently,
    CelebrateLocation,
    Dancing,
    NearestVisibleHuntableHoglin,
    NearestVisibleBabyHoglin,
    NearestTargetablePlayerNotWearingGold,
    NearbyAdultPiglins,
    NearestVisibleAdultPiglins,
    NearestVisibleAdultHoglins,
    NearestVisibleAdultPiglin,
    /// A zombified piglin or a zoglin.
    NearestVisibleZombified,
    VisibleAdultPiglinCount,
    VisibleAdultHoglinCount,
    NearestPlayerHoldingWantedItem,
    AteRecently,
    NearestRepellent,
    SpearFleeingTime,
    SpearFleeingPosition,
    SpearChargePosition,
    SpearEngageTime,
    /// The ordinal of a [`SpearStatus`].
    SpearStatus,
    RecentProjectile,
    TouchCooldown,
    VibrationCooldown,
    DigCooldown,
    IsEmerging,
    RoarTarget,
    RoarSoundDelay,
    RoarSoundCooldown,
    IsSniffing,
    DisturbanceLocation,
    SonicBoomCooldown,
    SonicBoomSoundCooldown,
    SonicBoomSoundDelay,
    BreezeJumpCooldown,
    BreezeShoot,
    BreezeShootCharging,
    BreezeShootRecovering,
    BreezeShootCooldown,
    BreezeJumpInhaling,
    BreezeJumpTarget,
    BreezeLeavingWater,
    TransportItemsCooldownTicks,
    VisitedBlockPositions,
    UnreachableTransportBlockPositions,
}

/// The memory holds the ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpearStatus {
    Approach = 0,
    Charging = 1,
    Retreat = 2,
}

impl Memory {
    pub const COUNT: usize = Memory::UnreachableTransportBlockPositions as usize + 1;

    /// In declaration order.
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

    /// True if the memory has a codec, so `Brain.pack` keeps it and it survives a brain being
    /// rebuilt.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryStatus {
    ValuePresent,
    ValueAbsent,
    Registered,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PositionTracker {
    /// `track_eye` raises the position to the eyes, and `target_eye` the block position.
    Entity { uid: u64, track_eye: bool, target_eye: bool },
    /// `center` is the point it was made from, or the centre of the block.
    Block { pos: Pos, center: [f64; 3] },
}

impl PositionTracker {
    pub fn entity(uid: u64, track_eye: bool) -> PositionTracker {
        PositionTracker::Entity { uid, track_eye, target_eye: false }
    }

    pub fn point(at: [f64; 3]) -> PositionTracker {
        PositionTracker::Block { pos: crate::path::containing(at[0], at[1], at[2]), center: at }
    }

    pub fn block(pos: Pos) -> PositionTracker {
        let center = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        PositionTracker::Block { pos, center }
    }

    /// An entity that is gone is at the origin.
    pub fn current_position(&self, sim: &Sim) -> [f64; 3] {
        match *self {
            PositionTracker::Block { center, .. } => center,
            PositionTracker::Entity { uid, track_eye, .. } => {
                let Some(e) = sim.entities.iter().find(|e| e.uid == uid) else { return [0.0; 3] };
                if track_eye { [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]] } else { e.pos }
            }
        }
    }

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

    pub fn is_visible_by(&self, sim: &mut Sim, me: usize) -> bool {
        match *self {
            PositionTracker::Block { .. } => true,
            PositionTracker::Entity { uid, .. } => match sim.index_of(uid) {
                Some(j) if sim.is_living(j) => sim.is_alive(j) && sim.visible_contains(me, uid),
                Some(_) => true,
                // The entity is gone, so `isAlive` is false.
                None => false,
            },
        }
    }

    pub fn entity_uid(&self) -> Option<u64> {
        match *self {
            PositionTracker::Entity { uid, .. } => Some(uid),
            PositionTracker::Block { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WalkTarget {
    pub target: PositionTracker,
    pub speed: f32,
    pub close_enough: i32,
}

impl WalkTarget {
    pub fn to_point(at: [f64; 3], speed: f32, close_enough: i32) -> WalkTarget {
        WalkTarget { target: PositionTracker::block(crate::path::containing(at[0], at[1], at[2])), speed, close_enough }
    }
}

/// The `DamageSource` of `HURT_BY`: its type and its `getEntity`.
#[derive(Clone, Debug, PartialEq)]
pub struct HurtBy {
    pub kind: String,
    pub causing: Option<u64>,
}

/// The entities are nearest first. The cache holds the first `Sensor.isEntityTargetable` result for
/// each.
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

#[derive(Clone, Debug, PartialEq)]
pub enum MemoryValue {
    Bool(bool),
    Int(i32),
    Long(i64),
    Entity(u64),
    /// Never empty (`Brain.isEmptyCollection`).
    Entities(Vec<u64>),
    Visible(NearestVisible),
    Walk(WalkTarget),
    Look(PositionTracker),
    /// The mob's navigation has the path; the brains only ask whether there is one.
    Path,
    HurtBy(HurtBy),
    Pos(Pos),
    /// Never empty.
    Positions(Vec<Pos>),
    Unit,
    Vec3([f64; 3]),
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub value: Option<MemoryValue>,
    pub ttl: i64,
}

pub const NEVER_EXPIRE: i64 = i64::MAX;

impl Slot {
    pub fn new() -> Slot {
        Slot { value: None, ttl: NEVER_EXPIRE }
    }

    pub fn tick(&mut self) {
        if self.value.is_some() && self.ttl != NEVER_EXPIRE {
            if self.ttl <= 0 {
                self.clear();
            } else {
                self.ttl -= 1;
            }
        }
    }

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

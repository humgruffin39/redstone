//! `Brain.Packed.CODEC`: the memories a brain saves, by `MemoryMap.CODEC`.

use super::memory::NEVER_EXPIRE;
use super::{Brain, Memory, MemoryValue, PackedBrain};
use crate::Sim;
use crate::load::{Input, Map};
use crate::saved::{block_pos, flag};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

/// The codec a `MemoryModuleType` is registered with.
#[derive(Clone, Copy)]
enum Codec {
    Bool,
    Int,
    Long,
    Unit,
    /// `UUIDUtil.CODEC`.
    Uuid,
    /// `BlockPos.CODEC`.
    BlockPos,
    /// `GlobalPos.CODEC`.
    GlobalPos,
    /// A list of `GlobalPos.CODEC`.
    GlobalPosList,
}

/// The memories with a codec, as `MemoryModuleType` registers them.
const SAVED: &[(Memory, &str, Codec)] = &[
    (Memory::Home, "home", Codec::GlobalPos),
    (Memory::VisitedBlockPositions, "visited_block_positions", Codec::GlobalPosList),
    (Memory::UnreachableTransportBlockPositions, "unreachable_transport_block_positions", Codec::GlobalPosList),
    (Memory::JobSite, "job_site", Codec::GlobalPos),
    (Memory::PotentialJobSite, "potential_job_site", Codec::GlobalPos),
    (Memory::MeetingPoint, "meeting_point", Codec::GlobalPos),
    (Memory::GolemDetectedRecently, "golem_detected_recently", Codec::Bool),
    (Memory::DangerDetectedRecently, "danger_detected_recently", Codec::Bool),
    (Memory::LastSlept, "last_slept", Codec::Long),
    (Memory::LastWoken, "last_woken", Codec::Long),
    (Memory::LastWorkedAtPoi, "last_worked_at_poi", Codec::Long),
    (Memory::PlayDeadTicks, "play_dead_ticks", Codec::Int),
    (Memory::TemptationCooldownTicks, "temptation_cooldown_ticks", Codec::Int),
    (Memory::GazeCooldownTicks, "gaze_cooldown_ticks", Codec::Int),
    (Memory::LongJumpCooldownTicks, "long_jump_cooling_down", Codec::Int),
    (Memory::HasHuntingCooldown, "has_hunting_cooldown", Codec::Bool),
    (Memory::RamCooldownTicks, "ram_cooldown_ticks", Codec::Int),
    (Memory::IsInWater, "is_in_water", Codec::Unit),
    (Memory::IsPregnant, "is_pregnant", Codec::Unit),
    (Memory::IsPanicking, "is_panicking", Codec::Bool),
    (Memory::ChargeCooldownTicks, "charge_cooldown_ticks", Codec::Int),
    (Memory::AttackTargetCooldown, "attack_target_cooldown", Codec::Int),
    (Memory::AngryAt, "angry_at", Codec::Uuid),
    (Memory::UniversalAnger, "universal_anger", Codec::Bool),
    (Memory::AdmiringItem, "admiring_item", Codec::Bool),
    (Memory::AdmiringDisabled, "admiring_disabled", Codec::Bool),
    (Memory::HuntedRecently, "hunted_recently", Codec::Bool),
    (Memory::RecentProjectile, "recent_projectile", Codec::Unit),
    (Memory::IsSniffing, "is_sniffing", Codec::Unit),
    (Memory::IsEmerging, "is_emerging", Codec::Unit),
    (Memory::RoarSoundDelay, "roar_sound_delay", Codec::Unit),
    (Memory::DigCooldown, "dig_cooldown", Codec::Unit),
    (Memory::RoarSoundCooldown, "roar_sound_cooldown", Codec::Unit),
    (Memory::SniffCooldown, "sniff_cooldown", Codec::Unit),
    (Memory::TouchCooldown, "touch_cooldown", Codec::Unit),
    (Memory::VibrationCooldown, "vibration_cooldown", Codec::Unit),
    (Memory::SonicBoomCooldown, "sonic_boom_cooldown", Codec::Unit),
    (Memory::SonicBoomSoundCooldown, "sonic_boom_sound_cooldown", Codec::Unit),
    (Memory::SonicBoomSoundDelay, "sonic_boom_sound_delay", Codec::Unit),
    (Memory::LikedPlayer, "liked_player", Codec::Uuid),
    (Memory::LikedNoteblockPosition, "liked_noteblock", Codec::GlobalPos),
    (Memory::LikedNoteblockCooldownTicks, "liked_noteblock_cooldown_ticks", Codec::Int),
    (Memory::ItemPickupCooldownTicks, "item_pickup_cooldown_ticks", Codec::Int),
    (Memory::SnifferExploredPositions, "sniffer_explored_positions", Codec::GlobalPosList),
    (Memory::BreezeJumpCooldown, "breeze_jump_cooldown", Codec::Unit),
    (Memory::BreezeShoot, "breeze_shoot", Codec::Unit),
    (Memory::BreezeShootCharging, "breeze_shoot_charging", Codec::Unit),
    (Memory::BreezeShootRecovering, "breeze_shoot_recover", Codec::Unit),
    (Memory::BreezeShootCooldown, "breeze_shoot_cooldown", Codec::Unit),
    (Memory::BreezeJumpInhaling, "breeze_jump_inhaling", Codec::Unit),
    (Memory::BreezeJumpTarget, "breeze_jump_target", Codec::BlockPos),
    (Memory::BreezeLeavingWater, "breeze_leaving_water", Codec::Unit),
];

impl Sim {
    /// `Brain.pack()` of an entity with `brain`, written out; an entity without one has an empty
    /// brain in the game.
    pub(crate) fn saved_brain(&self, brain: Option<&Brain>) -> Nbt {
        let mut memories = Map::new();
        for (m, v, ttl) in brain.map(Brain::pack).unwrap_or_default() {
            let Some((_, name, codec)) = SAVED.iter().find(|s| s.0 == m) else { continue };
            let Some(value) = self.saved_memory(*codec, &v) else { continue };
            let mut slot = Map::from([("value".to_string(), value)]);
            if ttl != NEVER_EXPIRE {
                slot.insert("ttl".into(), Nbt::Long(ttl));
            }
            memories.insert(format!("minecraft:{name}"), Nbt::Compound(slot));
        }
        Nbt::Compound(Map::from([("memories".to_string(), Nbt::Compound(memories))]))
    }

    fn saved_memory(&self, codec: Codec, v: &MemoryValue) -> Option<Nbt> {
        Some(match (codec, v) {
            (Codec::Bool, MemoryValue::Bool(b)) => flag(*b),
            (Codec::Int, MemoryValue::Int(n)) => Nbt::Int(*n),
            (Codec::Long, MemoryValue::Long(n)) => Nbt::Long(*n),
            (Codec::Unit, MemoryValue::Unit) => Nbt::Compound(Map::new()),
            (Codec::Uuid, MemoryValue::Entity(uid)) => self.saved_uuid(*uid),
            (Codec::BlockPos, MemoryValue::Pos(p)) => block_pos(*p),
            (Codec::GlobalPos, MemoryValue::Pos(p)) => self.global_pos(*p),
            (Codec::GlobalPosList, MemoryValue::Positions(l)) => Nbt::List(l.iter().map(|p| self.global_pos(*p)).collect()),
            _ => return None,
        })
    }

    /// `GlobalPos.CODEC` in the dimension of this level.
    fn global_pos(&self, p: Pos) -> Nbt {
        Nbt::Compound(Map::from([
            ("dimension".to_string(), Nbt::String(self.rules.dimension.id().into())),
            ("pos".to_string(), block_pos(p)),
        ]))
    }

    /// The memories of a saved `Brain`, for a brain to unpack. A place in another dimension is
    /// not kept, though the game keeps it and finds it out of reach.
    pub(crate) fn packed_brain(&mut self, v: &Nbt, at: Pos) -> PackedBrain {
        let Nbt::Compound(m) = v else { return Vec::new() };
        let Some(Nbt::Compound(memories)) = m.get("memories") else { return Vec::new() };
        let mut packed = Vec::new();
        let mut elsewhere = false;
        // In the order of the registry: a map has none.
        for (memory, name, codec) in SAVED {
            let slot = memories.get(&format!("minecraft:{name}")).or_else(|| memories.get(*name));
            let Some(Nbt::Compound(slot)) = slot else { continue };
            let Some(value) = slot.get("value") else { continue };
            let input = Input(slot);
            let mut place = |v: &Nbt| {
                let Nbt::Compound(m) = v else { return None };
                let input = Input(m);
                let pos = input.block_pos("pos")?;
                let id = input.text("dimension")?;
                let here = id.trim_start_matches("minecraft:") == self.rules.dimension.id().trim_start_matches("minecraft:");
                elsewhere |= !here;
                here.then_some(pos)
            };
            let value = match codec {
                // `NbtOps.getBooleanValue` takes any number but 0, not the byte `getBoolean` takes.
                Codec::Bool => crate::load::number(value).map(|n| MemoryValue::Bool(n != 0.0)),
                Codec::Int => crate::load::int(value).map(MemoryValue::Int),
                Codec::Long => input.long("value").map(MemoryValue::Long),
                Codec::Unit => Some(MemoryValue::Unit),
                Codec::Uuid => self.entity_by_uuid(value).map(MemoryValue::Entity),
                Codec::BlockPos => crate::load::block_pos(value).map(MemoryValue::Pos),
                Codec::GlobalPos => place(value).map(MemoryValue::Pos),
                Codec::GlobalPosList => match value {
                    Nbt::List(l) => Some(MemoryValue::Positions(l.iter().filter_map(place).collect())),
                    _ => None,
                },
            };
            packed.extend(value.map(|v| (*memory, v, input.long("ttl").unwrap_or(NEVER_EXPIRE))));
        }
        if elsewhere {
            self.note(at, "a mob is loaded remembering a place in another dimension, which it forgets here");
        }
        packed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every memory `Memory::can_serialize` names has its codec here, and no other.
    #[test]
    fn the_saved_memories_are_those_with_a_codec() {
        for m in Memory::ALL {
            assert_eq!(SAVED.iter().filter(|s| s.0 == m).count(), m.can_serialize() as usize, "{m:?}");
        }
    }

    /// `Codec.BOOL` by `NbtOps.getBooleanValue`: `doubleValue() != 0.0`, whatever the low byte.
    #[test]
    fn a_saved_boolean_is_any_number_but_zero() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = std::sync::Arc::new(rdk_core::data::GameData::from_json(&text).expect("game data"));
        let rules = crate::Rules::detect(&data);
        let mut sim = Sim::new(data, rules);
        for (value, want) in
            [("1b", Some(true)), ("0b", Some(false)), ("256", Some(true)), ("0.5d", Some(true)), ("-0.0f", Some(false)), ("\"a\"", None)]
        {
            let brain = format!("{{memories:{{\"minecraft:admiring_disabled\":{{value:{value}}}}}}}");
            let packed = sim.packed_brain(&rdk_core::nbt::from_snbt(&brain).unwrap(), Pos::ZERO);
            let read = packed.first().map(|m| matches!(m.1, MemoryValue::Bool(true)));
            assert_eq!(read, want, "{value}");
        }
    }
}

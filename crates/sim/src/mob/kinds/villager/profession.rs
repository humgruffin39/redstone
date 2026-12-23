//! `VillagerProfession`, `VillagerType` and `VillagerData`, hard-coded from their registries.

use crate::poi::PoiType;

/// `VillagerProfession`, in registry order (`BuiltInRegistries.VILLAGER_PROFESSION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profession {
    None,
    Armorer,
    Butcher,
    Cartographer,
    Cleric,
    Farmer,
    Fisherman,
    Fletcher,
    Leatherworker,
    Librarian,
    Mason,
    Nitwit,
    Shepherd,
    Toolsmith,
    Weaponsmith,
}

impl Profession {
    /// Every profession, in registry order.
    pub const ALL: [Profession; 15] = [
        Profession::None,
        Profession::Armorer,
        Profession::Butcher,
        Profession::Cartographer,
        Profession::Cleric,
        Profession::Farmer,
        Profession::Fisherman,
        Profession::Fletcher,
        Profession::Leatherworker,
        Profession::Librarian,
        Profession::Mason,
        Profession::Nitwit,
        Profession::Shepherd,
        Profession::Toolsmith,
        Profession::Weaponsmith,
    ];

    /// The registry key's path.
    pub fn name(self) -> &'static str {
        match self {
            Profession::None => "none",
            Profession::Armorer => "armorer",
            Profession::Butcher => "butcher",
            Profession::Cartographer => "cartographer",
            Profession::Cleric => "cleric",
            Profession::Farmer => "farmer",
            Profession::Fisherman => "fisherman",
            Profession::Fletcher => "fletcher",
            Profession::Leatherworker => "leatherworker",
            Profession::Librarian => "librarian",
            Profession::Mason => "mason",
            Profession::Nitwit => "nitwit",
            Profession::Shepherd => "shepherd",
            Profession::Toolsmith => "toolsmith",
            Profession::Weaponsmith => "weaponsmith",
        }
    }

    /// The profession named `name` (`minecraft:` optional).
    pub fn parse(name: &str) -> Option<Profession> {
        let n = name.trim_start_matches("minecraft:");
        Profession::ALL.into_iter().find(|p| p.name() == n)
    }

    /// The point of interest type of a profession with a job site.
    pub fn job_site(self) -> Option<PoiType> {
        Some(match self {
            Profession::None | Profession::Nitwit => return None,
            Profession::Armorer => PoiType::Armorer,
            Profession::Butcher => PoiType::Butcher,
            Profession::Cartographer => PoiType::Cartographer,
            Profession::Cleric => PoiType::Cleric,
            Profession::Farmer => PoiType::Farmer,
            Profession::Fisherman => PoiType::Fisherman,
            Profession::Fletcher => PoiType::Fletcher,
            Profession::Leatherworker => PoiType::Leatherworker,
            Profession::Librarian => PoiType::Librarian,
            Profession::Mason => PoiType::Mason,
            Profession::Shepherd => PoiType::Shepherd,
            Profession::Toolsmith => PoiType::Toolsmith,
            Profession::Weaponsmith => PoiType::Weaponsmith,
        })
    }

    /// `heldJobSite().test(poiType)`: `PoiType.NONE` (nothing) for none and nitwit.
    pub fn held_job_site(self, t: PoiType) -> bool {
        self.job_site() == Some(t)
    }

    /// `acquirableJobSite().test(poiType)`: any acquirable job site for none, nothing for a
    /// nitwit.
    pub fn acquirable_job_site(self, t: PoiType) -> bool {
        match self {
            Profession::None => t.is_acquirable_job_site(),
            _ => self.job_site() == Some(t),
        }
    }

    /// `requestedItems`.
    pub fn requested_items(self) -> &'static [&'static str] {
        match self {
            Profession::Farmer => &["minecraft:wheat", "minecraft:wheat_seeds", "minecraft:beetroot_seeds", "minecraft:bone_meal"],
            _ => &[],
        }
    }

    /// `secondaryPoi`.
    pub fn secondary_poi(self) -> &'static [&'static str] {
        match self {
            Profession::Farmer => &["minecraft:farmland"],
            _ => &[],
        }
    }

    /// `workSound`: whether it has one (`playWorkSound` draws the pitch only then).
    pub fn has_work_sound(self) -> bool {
        self.job_site().is_some()
    }

    /// `getTrades(level)`: the trade set's key, as `minecraft:farmer/level_1`.
    pub fn trades(self, level: i32) -> Option<String> {
        self.job_site()?;
        (1..=5).contains(&level).then(|| format!("minecraft:{}/level_{level}", self.name()))
    }
}

/// `VillagerType`, in registry order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VillagerType {
    Desert,
    Jungle,
    Plains,
    Savanna,
    Snow,
    Swamp,
    Taiga,
}

impl VillagerType {
    /// The registry key's path.
    pub fn name(self) -> &'static str {
        match self {
            VillagerType::Desert => "desert",
            VillagerType::Jungle => "jungle",
            VillagerType::Plains => "plains",
            VillagerType::Savanna => "savanna",
            VillagerType::Snow => "snow",
            VillagerType::Swamp => "swamp",
            VillagerType::Taiga => "taiga",
        }
    }

    /// The type named `name` (`minecraft:` optional).
    pub fn parse(name: &str) -> Option<VillagerType> {
        let n = name.trim_start_matches("minecraft:");
        [
            VillagerType::Desert,
            VillagerType::Jungle,
            VillagerType::Plains,
            VillagerType::Savanna,
            VillagerType::Snow,
            VillagerType::Swamp,
            VillagerType::Taiga,
        ]
        .into_iter()
        .find(|t| t.name() == n)
    }

    /// `VillagerType.byBiome`: the type for biome `id`, plains for any other.
    pub fn by_biome(id: &str) -> VillagerType {
        match id.trim_start_matches("minecraft:") {
            "badlands" | "desert" | "eroded_badlands" | "wooded_badlands" => VillagerType::Desert,
            "bamboo_jungle" | "jungle" | "sparse_jungle" => VillagerType::Jungle,
            "savanna_plateau" | "savanna" | "windswept_savanna" => VillagerType::Savanna,
            "deep_frozen_ocean" | "frozen_ocean" | "frozen_river" | "ice_spikes" | "snowy_beach" | "snowy_taiga"
            | "snowy_plains" | "grove" | "snowy_slopes" | "frozen_peaks" | "jagged_peaks" | "ice_caves" => VillagerType::Snow,
            "swamp" | "mangrove_swamp" => VillagerType::Swamp,
            "old_growth_spruce_taiga" | "old_growth_pine_taiga" | "windswept_gravelly_hills" | "windswept_hills"
            | "taiga" | "windswept_forest" => VillagerType::Taiga,
            _ => VillagerType::Plains,
        }
    }
}

#[cfg(test)]
mod type_tests {
    use super::*;

    #[test]
    fn a_villager_of_the_ice_caves_is_of_the_snow() {
        assert_eq!(VillagerType::by_biome("minecraft:ice_caves"), VillagerType::Snow);
    }
}

/// `VillagerData`: type, profession and level (1 to 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VillagerData {
    pub kind: VillagerType,
    pub profession: Profession,
    pub level: i32,
}

/// `VillagerData.NEXT_LEVEL_XP_THRESHOLDS`.
const NEXT_LEVEL_XP_THRESHOLDS: [i32; 5] = [0, 10, 70, 150, 250];

impl Default for VillagerData {
    /// `Villager.createDefaultVillagerData`: plains, none, level 1.
    fn default() -> VillagerData {
        VillagerData { kind: VillagerType::Plains, profession: Profession::None, level: 1 }
    }
}

impl VillagerData {
    /// `canLevelUp(level)`.
    pub fn can_level_up(level: i32) -> bool {
        (1..5).contains(&level)
    }

    /// `getMinXpPerLevel(level)`.
    pub fn min_xp_per_level(level: i32) -> i32 {
        if Self::can_level_up(level) { NEXT_LEVEL_XP_THRESHOLDS[level as usize - 1] } else { 0 }
    }

    /// `getMaxXpPerLevel(level)`.
    pub fn max_xp_per_level(level: i32) -> i32 {
        if Self::can_level_up(level) { NEXT_LEVEL_XP_THRESHOLDS[level as usize] } else { 0 }
    }
}

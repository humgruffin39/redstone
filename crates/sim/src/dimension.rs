use crate::biome::{Climate, TemperatureModifier};
use rdk_core::data::GameData;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    #[default]
    Overworld,
    TheNether,
    TheEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    WhenDark,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BedRule {
    pub can_sleep: When,
    pub can_set_spawn: When,
    pub destroy_on_use: bool,
    pub destroy_on_leave: bool,
}

impl BedRule {
    pub const CAN_SLEEP_WHEN_DARK: BedRule = BedRule {
        can_sleep: When::WhenDark,
        can_set_spawn: When::Always,
        destroy_on_use: false,
        destroy_on_leave: false,
    };
    pub const DESTROY_ON_USE: BedRule =
        BedRule { can_sleep: When::Never, can_set_spawn: When::Never, destroy_on_use: true, destroy_on_leave: false };
    pub const DESTROY_ON_LEAVE: BedRule = BedRule {
        can_sleep: When::WhenDark,
        can_set_spawn: When::Never,
        destroy_on_use: false,
        destroy_on_leave: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightTest {
    /// Inclusive; sampling it draws, while `Constant` does not.
    Uniform(i32, i32),
    Constant(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DimensionType {
    pub has_fixed_time: bool,
    pub has_skylight: bool,
    pub has_ceiling: bool,
    pub has_ender_dragon_fight: bool,
    pub coordinate_scale: f64,
    pub min_y: i32,
    pub height: i32,
    pub logical_height: i32,
    pub infiniburn: &'static str,
    pub ambient_light: f32,
    pub monster_spawn_light_test: LightTest,
    pub monster_spawn_block_light_limit: i32,
    pub sea_level: i32,
    /// Before the timelines.
    pub sky_light_level: f32,
    pub bed_rule: BedRule,
    pub straw_bed_rule: BedRule,
    pub respawn_anchor_works: bool,
    pub nether_portal_spawns_piglins: bool,
    pub water_evaporates: bool,
    pub fast_lava: bool,
    pub can_start_raid: bool,
    /// Before the biome, as is `snow_golem_melts`.
    pub piglins_zombify: bool,
    pub snow_golem_melts: bool,
}

const OVERWORLD: DimensionType = DimensionType {
    has_fixed_time: false,
    has_skylight: true,
    has_ceiling: false,
    has_ender_dragon_fight: false,
    coordinate_scale: 1.0,
    min_y: -64,
    height: 384,
    logical_height: 384,
    infiniburn: "minecraft:infiniburn_overworld",
    ambient_light: 0.0,
    monster_spawn_light_test: LightTest::Uniform(0, 7),
    monster_spawn_block_light_limit: 0,
    sea_level: 63,
    sky_light_level: 15.0,
    bed_rule: BedRule::CAN_SLEEP_WHEN_DARK,
    straw_bed_rule: BedRule::DESTROY_ON_LEAVE,
    respawn_anchor_works: false,
    nether_portal_spawns_piglins: true,
    water_evaporates: false,
    fast_lava: false,
    can_start_raid: true,
    piglins_zombify: true,
    snow_golem_melts: false,
};

const THE_NETHER: DimensionType = DimensionType {
    has_fixed_time: true,
    has_skylight: false,
    has_ceiling: true,
    has_ender_dragon_fight: false,
    coordinate_scale: 8.0,
    min_y: 0,
    height: 256,
    logical_height: 128,
    infiniburn: "minecraft:infiniburn_nether",
    ambient_light: 0.1,
    monster_spawn_light_test: LightTest::Constant(7),
    monster_spawn_block_light_limit: 15,
    sea_level: 32,
    sky_light_level: 4.0,
    bed_rule: BedRule::DESTROY_ON_USE,
    straw_bed_rule: BedRule::DESTROY_ON_USE,
    respawn_anchor_works: true,
    nether_portal_spawns_piglins: false,
    water_evaporates: true,
    fast_lava: true,
    can_start_raid: false,
    piglins_zombify: false,
    snow_golem_melts: true,
};

const THE_END: DimensionType = DimensionType {
    has_fixed_time: true,
    has_skylight: true,
    has_ceiling: false,
    has_ender_dragon_fight: true,
    coordinate_scale: 1.0,
    min_y: 0,
    height: 256,
    logical_height: 256,
    infiniburn: "minecraft:infiniburn_end",
    ambient_light: 0.25,
    monster_spawn_light_test: LightTest::Constant(15),
    monster_spawn_block_light_limit: 0,
    sea_level: 0,
    sky_light_level: 15.0,
    bed_rule: BedRule::DESTROY_ON_USE,
    straw_bed_rule: BedRule::DESTROY_ON_USE,
    respawn_anchor_works: false,
    nether_portal_spawns_piglins: false,
    water_evaporates: false,
    fast_lava: false,
    can_start_raid: true,
    piglins_zombify: true,
    snow_golem_melts: false,
};

impl DimensionType {
    pub fn max_y(&self) -> i32 {
        self.min_y + self.height - 1
    }
}

impl Dimension {
    pub const ALL: [Dimension; 3] = [Dimension::Overworld, Dimension::TheNether, Dimension::TheEnd];

    pub fn id(self) -> &'static str {
        match self {
            Dimension::Overworld => "minecraft:overworld",
            Dimension::TheNether => "minecraft:the_nether",
            Dimension::TheEnd => "minecraft:the_end",
        }
    }

    pub fn kind(self) -> &'static DimensionType {
        match self {
            Dimension::Overworld => &OVERWORLD,
            Dimension::TheNether => &THE_NETHER,
            Dimension::TheEnd => &THE_END,
        }
    }

    pub fn can_have_weather(self) -> bool {
        self.kind().has_skylight && !self.kind().has_ceiling && self != Dimension::TheEnd
    }

    fn usual_biome(self) -> (&'static str, Climate) {
        let dry = |temperature| Climate {
            has_precipitation: false,
            temperature,
            temperature_modifier: TemperatureModifier::None,
        };
        match self {
            Dimension::Overworld => ("minecraft:plains", Climate::default()),
            Dimension::TheNether => ("minecraft:nether_wastes", dry(2.0)),
            Dimension::TheEnd => ("minecraft:the_end", dry(0.5)),
        }
    }
}

impl std::str::FromStr for Dimension {
    type Err = String;

    fn from_str(s: &str) -> Result<Dimension, String> {
        let id = s.trim_start_matches("minecraft:");
        let known = Dimension::ALL.into_iter().find(|d| d.id().trim_start_matches("minecraft:") == id);
        known.ok_or_else(|| format!("unknown dimension {s}: expected overworld, the_nether or the_end"))
    }
}

impl crate::Rules {
    /// Overwrites the settings the dimension and its usual biome decide, so call it before
    /// [`set_biome`](Self::set_biome) and before assigning single settings. Assigning `dimension`
    /// alone changes no other setting.
    pub fn set_dimension(&mut self, data: &GameData, dimension: Dimension) {
        let kind = dimension.kind();
        let (biome, climate) = dimension.usual_biome();
        self.dimension = dimension;
        self.biome = climate;
        self.increased_fire_burnout = false;
        self.snow_golem_melts = kind.snow_golem_melts;
        self.piglins_zombify = kind.piglins_zombify;
        self.set_biome(data, biome);
    }
}

impl crate::Sim {
    pub fn dimension(&self) -> Dimension {
        self.rules.dimension
    }

    pub fn dimension_type(&self) -> &'static DimensionType {
        self.rules.dimension.kind()
    }

    pub fn min_y(&self) -> i32 {
        self.world.min_y()
    }

    pub fn max_y(&self) -> i32 {
        self.world.max_y()
    }

    pub fn sea_level(&self) -> i32 {
        self.dimension_type().sea_level
    }

    pub(crate) fn inside(&self, pos: rdk_core::Pos) -> bool {
        (self.min_y()..=self.max_y()).contains(&pos.y)
    }

    /// Whether the dimension has a block at `pos`.
    pub(crate) fn in_bounds(&self, pos: rdk_core::Pos) -> bool {
        self.world.in_bounds(pos)
    }
}

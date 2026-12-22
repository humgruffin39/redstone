//! The game rules and the difficulty as they stand (`GameRules`, `WorldData.getDifficulty`): what
//! the game data says until a command changes them.

use crate::Sim;
use std::collections::BTreeMap;

/// The kinds of `GameRule`, with the value a new world has.
#[derive(Clone, Copy)]
pub(crate) enum Rule {
    On(bool),
    Number { usual: i32, min: i32, max: i32 },
}

/// `GameRules`. Those [`available`] turns down are there only with their experiment on.
pub(crate) const GAME_RULES: &[(&str, Rule)] = &[
    ("advance_time", Rule::On(true)),
    ("advance_weather", Rule::On(true)),
    ("allow_entering_nether_using_portals", Rule::On(true)),
    ("block_drops", Rule::On(true)),
    ("block_explosion_drop_decay", Rule::On(true)),
    ("command_blocks_work", Rule::On(true)),
    ("command_block_output", Rule::On(true)),
    ("drowning_damage", Rule::On(true)),
    ("elytra_movement_check", Rule::On(true)),
    ("ender_pearls_vanish_on_death", Rule::On(true)),
    ("entity_drops", Rule::On(true)),
    ("fall_damage", Rule::On(true)),
    ("fire_damage", Rule::On(true)),
    ("fire_spread_radius_around_player", Rule::Number { usual: 128, min: -1, max: i32::MAX }),
    ("forgive_dead_players", Rule::On(true)),
    ("freeze_damage", Rule::On(true)),
    ("global_sound_events", Rule::On(true)),
    ("immediate_respawn", Rule::On(false)),
    ("keep_inventory", Rule::On(false)),
    ("lava_source_conversion", Rule::On(false)),
    ("limited_crafting", Rule::On(false)),
    ("locator_bar", Rule::On(true)),
    ("log_admin_commands", Rule::On(true)),
    ("max_block_modifications", Rule::Number { usual: 32768, min: 1, max: i32::MAX }),
    ("max_command_forks", Rule::Number { usual: 65536, min: 0, max: i32::MAX }),
    ("max_command_sequence_length", Rule::Number { usual: 65536, min: 0, max: i32::MAX }),
    ("max_entity_cramming", Rule::Number { usual: 24, min: 0, max: i32::MAX }),
    ("max_minecart_speed", Rule::Number { usual: 8, min: 1, max: 1000 }),
    ("max_snow_accumulation_height", Rule::Number { usual: 1, min: 0, max: 8 }),
    ("mob_drops", Rule::On(true)),
    ("mob_explosion_drop_decay", Rule::On(true)),
    ("mob_griefing", Rule::On(true)),
    ("natural_health_regeneration", Rule::On(true)),
    ("player_movement_check", Rule::On(true)),
    ("players_nether_portal_creative_delay", Rule::Number { usual: 0, min: 0, max: i32::MAX }),
    ("players_nether_portal_default_delay", Rule::Number { usual: 80, min: 0, max: i32::MAX }),
    ("players_sleeping_percentage", Rule::Number { usual: 100, min: 0, max: i32::MAX }),
    ("projectiles_can_break_blocks", Rule::On(true)),
    ("pvp", Rule::On(true)),
    ("raids", Rule::On(true)),
    ("random_tick_speed", Rule::Number { usual: 3, min: 0, max: i32::MAX }),
    ("reduced_debug_info", Rule::On(false)),
    ("respawn_radius", Rule::Number { usual: 10, min: 0, max: i32::MAX }),
    ("send_command_feedback", Rule::On(true)),
    ("show_advancement_messages", Rule::On(true)),
    ("show_death_messages", Rule::On(true)),
    ("spawner_blocks_work", Rule::On(true)),
    ("spawn_mobs", Rule::On(true)),
    ("spawn_monsters", Rule::On(true)),
    ("spawn_patrols", Rule::On(true)),
    ("spawn_phantoms", Rule::On(true)),
    ("spawn_wandering_traders", Rule::On(true)),
    ("spawn_wardens", Rule::On(true)),
    ("spectators_generate_chunks", Rule::On(true)),
    ("spread_vines", Rule::On(true)),
    ("tnt_explodes", Rule::On(true)),
    ("tnt_explosion_drop_decay", Rule::On(false)),
    ("universal_anger", Rule::On(false)),
    ("water_source_conversion", Rule::On(true)),
];

/// Whether the world has the rule `id`: `GameRules` leaves out those whose `requiredFeatures` are
/// not enabled.
pub(crate) fn available(sim: &Sim, id: &str) -> bool {
    id != "max_minecart_speed" || sim.rules.minecart_improvements
}

/// The rules that change the world and that the simulator does not follow. The rest it does, or
/// they only change what a client shows or a server logs.
const NOT_FOLLOWED: &[&str] = &["respawn_radius"];

/// What commands changed since the world was made.
#[derive(Clone, Default, Debug)]
pub(crate) struct Changed {
    rules: BTreeMap<&'static str, String>,
    difficulty: Option<&'static str>,
}

impl Sim {
    /// `GameRules.get`, as text; nothing for a rule the game data does not give.
    pub(crate) fn game_rule(&self, id: &str) -> Option<&str> {
        self.changed.rules.get(id).map(String::as_str).or_else(|| self.p.data.settings.game_rule(id))
    }

    /// The difficulty's name.
    pub(crate) fn difficulty(&self) -> &str {
        self.changed.difficulty.unwrap_or(&self.p.data.settings.difficulty)
    }

    pub(crate) fn set_difficulty(&mut self, difficulty: &'static str) {
        self.changed.difficulty = Some(difficulty);
    }

    /// A rule's value as a command gives it: a rule that is on is 1. [`crate::Rules`] keeps some.
    pub(crate) fn rule_value(&self, id: &str, rule: Rule) -> i32 {
        let r = &self.rules;
        match id {
            "advance_time" => r.advance_time as i32,
            "advance_weather" => r.advance_weather as i32,
            "lava_source_conversion" => r.lava_source_conversion as i32,
            "max_minecart_speed" => r.max_minecart_speed,
            "max_snow_accumulation_height" => r.max_snow_accumulation_height,
            "natural_health_regeneration" => r.natural_health_regeneration as i32,
            "random_tick_speed" => r.random_tick_speed,
            "spread_vines" => r.spread_vines as i32,
            "water_source_conversion" => r.water_source_conversion as i32,
            _ => match rule {
                Rule::On(usual) => self.game_rule(id).map_or(usual, |v| v == "true") as i32,
                Rule::Number { usual, .. } => self.game_rule(id).and_then(|v| v.parse().ok()).unwrap_or(usual),
            },
        }
    }

    /// `GameRules.set`; whether the simulator follows the rule.
    pub(crate) fn set_game_rule(&mut self, id: &'static str, rule: Rule, value: i32) -> bool {
        let on = value != 0;
        let r = &mut self.rules;
        match id {
            "advance_time" => r.advance_time = on,
            "advance_weather" => r.advance_weather = on,
            "lava_source_conversion" => r.lava_source_conversion = on,
            "max_minecart_speed" => r.max_minecart_speed = value,
            "max_snow_accumulation_height" => r.max_snow_accumulation_height = value,
            "natural_health_regeneration" => r.natural_health_regeneration = on,
            "random_tick_speed" => r.random_tick_speed = value,
            "spread_vines" => r.spread_vines = on,
            "water_source_conversion" => r.water_source_conversion = on,
            _ => {}
        }
        let text = if matches!(rule, Rule::On(_)) { on.to_string() } else { value.to_string() };
        self.changed.rules.insert(id, text);
        self.share_game_rules();
        !NOT_FOLLOWED.contains(&id)
    }
}

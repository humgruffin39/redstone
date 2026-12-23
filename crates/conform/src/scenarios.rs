//! What the live tests run on the game and on the simulator, worked through a [`World`].
//!
//! A scenario measures only what chance does not decide, or enough draws to compare as a
//! distribution. Mobs that must not walk have no movement speed: their AI runs and every push moves
//! them, but no step of their own does.

mod cold_mobs;
mod command_lines;
mod containers;
mod devices;
mod falls;
mod ice;
mod minecarts;
mod physics;
mod portals;
mod spawning;
mod village;
mod world_ends;

use crate::Event;
use crate::bench::{Seen, World};
use crate::report::Report;
use anyhow::Result;
use rdk_core::data::GameData;
use rdk_core::{Area, Pos};
use std::sync::Arc;

/// One thing to compare between the game and the simulator.
pub struct Scenario {
    pub name: &'static str,
    pub run: fn(&mut World, &mut Report) -> Result<()>,
}

impl Scenario {
    /// The game's experiments its world has, as [`Case::experiments`](crate::Case) lists them.
    pub fn experiments(&self) -> &'static [&'static str] {
        match self.name {
            "improved_minecarts" => &["minecart_improvements"],
            _ => &[],
        }
    }

    /// Turns its experiments on in the plain server's game data, which nothing else may hold yet,
    /// for the simulator to run it with.
    pub fn data(&self, mut data: Arc<GameData>) -> Arc<GameData> {
        if self.experiments().contains(&"minecart_improvements") {
            Arc::get_mut(&mut data).expect("game data of its own").minecart_improvements = true;
        }
        data
    }

    /// Runs it. Where it cannot go on, what it measured before stands, with a row that says why.
    pub fn measure(&self, w: &mut World) -> Report {
        let mut r = Report::default();
        let end = (self.run)(w, &mut r);
        r.exact("how the run ends", end.map_or_else(|e| format!("{e:#}"), |()| "whole".to_string()));
        r
    }
}

/// Every scenario, those that decide most about machines and farms first.
pub const ALL: &[Scenario] = &[
    Scenario { name: "golem_trap", run: physics::golem_trap },
    Scenario { name: "hoppers_into_blocks", run: containers::hoppers_into_blocks },
    Scenario { name: "stuck_entities", run: physics::stuck_entities },
    Scenario { name: "spawners", run: spawning::spawners },
    Scenario { name: "trial_spawners", run: spawning::trial_spawners },
    Scenario { name: "natural_spawning_plains", run: spawning::plains },
    Scenario { name: "natural_spawning_nether", run: spawning::nether },
    Scenario { name: "natural_spawning_fortress", run: spawning::fortress },
    Scenario { name: "villager_restock", run: village::restock },
    Scenario { name: "villager_job_site", run: village::job_site },
    Scenario { name: "raid", run: village::raid },
    Scenario { name: "bell", run: village::bell },
    Scenario { name: "nether_lava", run: world_ends::lava },
    Scenario { name: "build_limits", run: world_ends::build_limits },
    Scenario { name: "end_portal_sand", run: world_ends::end_portal_sand },
    Scenario { name: "nether_portals", run: portals::nether_portals },
    Scenario { name: "end_portals", run: portals::end_portals },
    Scenario { name: "command_blocks", run: containers::command_blocks },
    Scenario { name: "shulker_box_lid", run: containers::shulker_box_lid },
    Scenario { name: "leads", run: physics::leads },
    Scenario { name: "vehicle_bounces", run: physics::vehicle_bounces },
    Scenario { name: "copper_golem_chests", run: containers::copper_golem_chests },
    Scenario { name: "improved_minecarts", run: minecarts::improved_minecarts },
    Scenario { name: "jukeboxes", run: devices::jukeboxes },
    Scenario { name: "dispensing", run: devices::dispensing },
    Scenario { name: "dispensed_shots", run: devices::dispensed_shots },
    Scenario { name: "shots", run: devices::shots },
    Scenario { name: "by_hand", run: devices::by_hand },
    Scenario { name: "fluids_and_ice", run: ice::fluids_and_ice },
    Scenario { name: "icicles", run: ice::icicles },
    Scenario { name: "plants_and_walls", run: ice::plants_and_walls },
    Scenario { name: "falls", run: falls::falls },
    Scenario { name: "landings", run: falls::landings },
    Scenario { name: "currents", run: falls::currents },
    Scenario { name: "blasts_and_frames", run: falls::blasts_and_frames },
    Scenario { name: "cold_and_hot", run: falls::cold_and_hot },
    Scenario { name: "freezing_mobs", run: cold_mobs::freezing_mobs },
    Scenario { name: "frostbite_throws", run: cold_mobs::frostbite_throws },
    Scenario { name: "ways", run: cold_mobs::ways },
    Scenario { name: "fed_and_ridden", run: cold_mobs::fed_and_ridden },
    Scenario { name: "command_lines", run: command_lines::command_lines },
    Scenario { name: "plates", run: devices::plates },
    Scenario { name: "warden_hears", run: cold_mobs::warden_hears },
    Scenario { name: "thaw_and_flee", run: cold_mobs::thaw_and_flee },
];

/// The scenario of that name.
pub fn find(name: &str) -> &'static Scenario {
    ALL.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no scenario {name}"))
}

/// The tag of a mob that is pushed but takes no step of its own.
const NO_SPEED: &str = r#"attributes:[{id:"minecraft:movement_speed",base:0.0d}]"#;

/// Where each named entity was in each sample.
fn tracks(samples: &[Vec<Seen>], names: &[String]) -> Vec<Vec<Option<[f64; 3]>>> {
    names.iter().map(|n| samples.iter().map(|s| s.iter().find(|e| e.name == *n).map(|e| e.pos)).collect()).collect()
}

/// The changes inside an area alone.
fn within(events: &[Event], area: Area) -> Vec<Event> {
    events.iter().filter(|e| area.contains(Pos::new(e.2, e.3, e.4))).cloned().collect()
}

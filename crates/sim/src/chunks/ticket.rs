//! The tickets that keep chunks loaded and running (`TicketType`, `Ticket` and `TicketStorage`).

use super::table::{Chunk, Table};
use serde::Serialize;

/// `ChunkLevel.byStatus(FullChunkStatus.FULL)`.
pub(crate) const FULL: i32 = 33;
/// `ChunkLevel.byStatus(FullChunkStatus.ENTITY_TICKING)`, a forced chunk's level too.
pub(crate) const ENTITY_TICKING: i32 = 31;
/// `ChunkLevel.MAX_LEVEL`: 33 and the 11 chunks around a full one that generating it needs.
pub(crate) const MAX_LEVEL: i32 = 44;

/// `TicketType`: what loads a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketType {
    PlayerSpawn,
    SpawnSearch,
    Dragon,
    PlayerLoading,
    PlayerSimulation,
    Forced,
    Portal,
    EnderPearl,
    /// Whatever reads a block of a chunk that is not loaded.
    Unknown,
}

impl TicketType {
    /// How many ticks the ticket lasts, or 0 for one that stays until it is removed.
    pub fn timeout(self) -> i64 {
        match self {
            TicketType::PlayerSpawn => 20,
            TicketType::SpawnSearch | TicketType::Unknown => 1,
            TicketType::Portal => 300,
            TicketType::EnderPearl => 40,
            TicketType::Dragon | TicketType::PlayerLoading | TicketType::PlayerSimulation | TicketType::Forced => 0,
        }
    }

    /// `doesLoad`.
    pub fn loads(self) -> bool {
        self != TicketType::PlayerSimulation
    }

    /// `doesSimulate`: whether what is in the chunks around runs.
    pub fn simulates(self) -> bool {
        use TicketType::*;
        matches!(self, Dragon | PlayerSimulation | Forced | Portal | EnderPearl)
    }

    /// `shouldKeepDimensionActive`.
    pub fn keeps_dimension_active(self) -> bool {
        use TicketType::*;
        matches!(self, PlayerSimulation | Forced | Portal | EnderPearl)
    }
}

/// `Ticket`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ticket {
    pub kind: TicketType,
    pub level: i32,
    pub left: i64,
}

/// A change of a chunk's own level, for the trackers `TicketStorage` tells.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moved {
    pub chunk: Chunk,
    pub level: i32,
    pub only_decreased: bool,
    pub simulation: bool,
}

/// `TicketStorage`.
#[derive(Clone, Debug)]
pub(crate) struct TicketStorage {
    tickets: Table<Vec<Ticket>>,
}

impl Default for TicketStorage {
    fn default() -> TicketStorage {
        TicketStorage { tickets: Table::new(4) }
    }
}

/// `getTicketLevelAt`: the lowest level, or one past the last.
fn level_of(tickets: &[Ticket], simulation: bool) -> i32 {
    let counts = |t: &&Ticket| if simulation { t.kind.simulates() } else { t.kind.loads() };
    tickets.iter().filter(counts).map(|t| t.level).min().unwrap_or(MAX_LEVEL + 1)
}

impl TicketStorage {
    /// `addTicket`: false when the same ticket was there, whose time starts again.
    pub(crate) fn add(&mut self, chunk: Chunk, kind: TicketType, level: i32, moved: &mut Vec<Moved>) -> bool {
        if self.tickets.get(chunk).is_none() {
            self.tickets.insert(chunk, Vec::new());
        }
        let list = self.tickets.get_mut(chunk).expect("just made");
        if let Some(t) = list.iter_mut().find(|t| t.kind == kind && t.level == level) {
            t.left = kind.timeout();
            return false;
        }
        for (simulation, counts) in [(true, kind.simulates()), (false, kind.loads())] {
            if counts && level < level_of(list, simulation) {
                moved.push(Moved { chunk, level, only_decreased: true, simulation });
            }
        }
        list.push(Ticket { kind, level, left: kind.timeout() });
        true
    }

    /// `removeTicket`.
    pub(crate) fn remove(&mut self, chunk: Chunk, kind: TicketType, level: i32, moved: &mut Vec<Moved>) -> bool {
        let Some(list) = self.tickets.get_mut(chunk) else { return false };
        let Some(i) = list.iter().position(|t| t.kind == kind && t.level == level) else { return false };
        list.remove(i);
        for (simulation, counts) in [(true, kind.simulates()), (false, kind.loads())] {
            if counts {
                moved.push(Moved { chunk, level: level_of(list, simulation), only_decreased: false, simulation });
            }
        }
        if list.is_empty() {
            self.tickets.remove(chunk);
        }
        true
    }

    /// `ServerLevel.getForceLoadedChunks`, in order of their coordinates.
    pub(crate) fn forced(&self) -> Vec<Chunk> {
        let forced = |l: &Vec<Ticket>| l.iter().any(|t| t.kind == TicketType::Forced);
        let mut out: Vec<Chunk> = self.tickets.iter().filter(|(_, l)| forced(l)).map(|(c, _)| c).collect();
        out.sort_unstable();
        out
    }
}

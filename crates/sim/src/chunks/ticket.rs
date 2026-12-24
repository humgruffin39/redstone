use super::moonrise::expiring;
use super::table::{Chunk, Table};
use serde::Serialize;

pub(crate) const FULL: i32 = 33;
/// Also the level of a forced chunk.
pub(crate) const ENTITY_TICKING: i32 = 31;
/// 33 and the 11 chunks around a full one that generating it needs.
pub(crate) const MAX_LEVEL: i32 = 44;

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
    /// Moonrise's ticket for a chunk that a pearl is in.
    EnderPearlTicker,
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
            TicketType::Dragon
            | TicketType::PlayerLoading
            | TicketType::PlayerSimulation
            | TicketType::Forced
            | TicketType::EnderPearlTicker => 0,
        }
    }

    pub fn loads(self) -> bool {
        self != TicketType::PlayerSimulation
    }

    pub fn persists(self) -> bool {
        matches!(self, TicketType::Forced | TicketType::Portal)
    }

    pub fn simulates(self) -> bool {
        use TicketType::*;
        matches!(self, Dragon | PlayerSimulation | Forced | Portal | EnderPearl | EnderPearlTicker)
    }

    pub fn keeps_dimension_active(self) -> bool {
        use TicketType::*;
        matches!(self, PlayerSimulation | Forced | Portal | EnderPearl | EnderPearlTicker)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Ticket {
    pub kind: TicketType,
    pub level: i32,
    pub left: i64,
}

/// A change of a chunk's own level.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moved {
    pub chunk: Chunk,
    pub level: i32,
    pub only_decreased: bool,
    pub simulation: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct TicketStorage {
    tickets: Table<Vec<Ticket>>,
    moonrise: bool,
}

/// With Moonrise all tickets count, as its players' tickets both load and run chunks.
fn level_of(tickets: &[Ticket], simulation: bool, moonrise: bool) -> i32 {
    let counts = |t: &&Ticket| moonrise || if simulation { t.kind.simulates() } else { t.kind.loads() };
    tickets.iter().filter(counts).map(|t| t.level).min().unwrap_or(MAX_LEVEL + 1)
}

impl TicketStorage {
    pub(crate) fn new(moonrise: bool) -> TicketStorage {
        TicketStorage { tickets: Table::new(4), moonrise }
    }

    /// Returns false when the same ticket was there, whose time starts again.
    pub(crate) fn add(&mut self, chunk: Chunk, kind: TicketType, level: i32, moved: &mut Vec<Moved>) -> bool {
        if self.tickets.get(chunk).is_none() {
            self.tickets.insert(chunk, Vec::new());
        }
        let list = self.tickets.get_mut(chunk).expect("just made");
        if let Some(t) = list.iter_mut().find(|t| t.kind == kind && t.level == level) {
            t.left = kind.timeout();
            return false;
        }
        for (simulation, counts) in [(true, kind.simulates()), (false, kind.loads() || self.moonrise)] {
            if counts && level < level_of(list, simulation, self.moonrise) {
                moved.push(Moved { chunk, level, only_decreased: true, simulation });
            }
        }
        list.push(Ticket { kind, level, left: kind.timeout() });
        true
    }

    pub(crate) fn remove(&mut self, chunk: Chunk, kind: TicketType, level: i32, moved: &mut Vec<Moved>) -> bool {
        let Some(list) = self.tickets.get_mut(chunk) else { return false };
        let Some(i) = list.iter().position(|t| t.kind == kind && t.level == level) else { return false };
        list.remove(i);
        // With Moonrise another ticket keeps the level until tickets run out next.
        if self.moonrise && level_of(list, false, true) > level {
            list.push(Ticket { kind: TicketType::Unknown, level, left: TicketType::Unknown.timeout() });
        }
        for (simulation, counts) in [(true, kind.simulates()), (false, kind.loads() || self.moonrise)] {
            if counts {
                moved.push(Moved {
                    chunk,
                    level: level_of(list, simulation, self.moonrise),
                    only_decreased: false,
                    simulation,
                });
            }
        }
        if list.is_empty() {
            self.tickets.remove(chunk);
        }
        true
    }

    /// In a chunk that is not `ready`, only a ticket whose type can expire if unloaded runs out.
    /// With Moonrise a ticket goes as soon as it has no tick left, ready or not.
    pub(crate) fn purge(&mut self, ready: impl Fn(Chunk) -> bool, moved: &mut Vec<Moved>) {
        let mut chunks: Vec<Chunk> = self.tickets.iter().map(|(c, _)| c).collect();
        if self.moonrise {
            chunks = expiring(chunks.into_iter());
        }
        let least = i64::from(self.moonrise);
        for chunk in chunks {
            let Some(list) = self.tickets.get_mut(chunk) else { continue };
            let (mut loading, mut running) = (false, false);
            list.retain_mut(|t| {
                if t.kind.timeout() == 0 || !self.moonrise && t.kind != TicketType::Unknown && !ready(chunk) {
                    return true;
                }
                t.left -= 1;
                if t.left < least {
                    loading |= t.kind.loads() || self.moonrise;
                    running |= t.kind.simulates();
                }
                t.left >= least
            });
            for (simulation, gone) in [(false, loading), (true, running)] {
                if gone {
                    moved.push(Moved {
                        chunk,
                        level: level_of(list, simulation, self.moonrise),
                        only_decreased: false,
                        simulation,
                    });
                }
            }
            if list.is_empty() {
                match self.moonrise {
                    true => _ = self.tickets.remove(chunk),
                    false => self.tickets.remove_iterated(chunk),
                }
            }
        }
    }

    pub(crate) fn level_at(&self, chunk: Chunk, simulation: bool) -> i32 {
        level_of(self.tickets.get(chunk).map_or(&[], Vec::as_slice), simulation, self.moonrise)
    }

    /// In the order the game adds them again: each step goes through a new map.
    pub(crate) fn saved(&self) -> Vec<(Chunk, Ticket)> {
        let list = |from: &Table<Vec<Ticket>>| -> Vec<(Chunk, Ticket)> {
            from.iter().flat_map(|(c, l)| l.iter().map(move |t| (c, *t))).collect()
        };
        let again = |all: Vec<(Chunk, Ticket)>| {
            let mut map: Table<Vec<Ticket>> = Table::new(16);
            for (c, t) in all {
                if map.get(c).is_none() {
                    map.insert(c, Vec::new());
                }
                map.get_mut(c).expect("just made").push(t);
            }
            list(&map)
        };
        let closing = again(list(&self.tickets).into_iter().filter(|(_, t)| t.kind != TicketType::Unknown).collect());
        again(closing.into_iter().filter(|(_, t)| t.kind.persists()).collect())
    }

    pub(crate) fn set_left(&mut self, chunk: Chunk, saved: Ticket) {
        let list = self.tickets.get_mut(chunk).into_iter().flatten();
        for t in list.filter(|t| t.kind == saved.kind && t.level == saved.level) {
            t.left = saved.left;
        }
    }

    pub(crate) fn keeps_dimension_active(&self) -> bool {
        self.tickets.iter().any(|(_, l)| l.iter().any(|t| t.kind.keeps_dimension_active()))
    }

    pub(crate) fn forced(&self) -> Vec<Chunk> {
        let forced = |l: &Vec<Ticket>| l.iter().any(|t| t.kind == TicketType::Forced);
        let mut out: Vec<Chunk> = self.tickets.iter().filter(|(_, l)| forced(l)).map(|(c, _)| c).collect();
        out.sort_unstable();
        out
    }
}

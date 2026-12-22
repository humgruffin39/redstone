//! Which chunks are loaded and which run: the tickets that ask for them.
//!
//! Every chunk runs whatever its tickets say; the tickets are only kept.

pub(crate) mod table;
mod ticket;

pub use ticket::TicketType;
pub(crate) use table::Chunk;

use crate::Sim;
use rdk_core::Pos;
use ticket::{ENTITY_TICKING, FULL, TicketStorage};

/// The chunks of one level.
#[derive(Clone, Default)]
pub(crate) struct Chunks {
    tickets: TicketStorage,
}

fn chunk_of(pos: Pos) -> Chunk {
    (pos.x >> 4, pos.z >> 4)
}

impl Sim {
    /// `ServerChunkCache.addTicketWithRadius`: loads the chunk `(cx, cz)` and those up to
    /// `radius` away.
    pub fn add_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.tickets.add((cx, cz), kind, FULL - radius, &mut Vec::new());
    }

    /// `ServerChunkCache.removeTicketWithRadius`.
    pub fn remove_ticket_with_radius(&mut self, kind: TicketType, (cx, cz): (i32, i32), radius: i32) {
        self.chunks.tickets.remove((cx, cz), kind, FULL - radius, &mut Vec::new());
    }

    /// `Entity.placePortalTicket`, in this level.
    pub fn place_portal_ticket(&mut self, pos: Pos) {
        self.add_ticket_with_radius(TicketType::Portal, chunk_of(pos), 3);
    }

    /// `ServerLevel.setChunkForced`: whether that changed anything.
    pub fn set_chunk_forced(&mut self, chunk: (i32, i32), forced: bool) -> bool {
        let moved = &mut Vec::new();
        if forced {
            self.chunks.tickets.add(chunk, TicketType::Forced, ENTITY_TICKING, moved)
        } else {
            self.chunks.tickets.remove(chunk, TicketType::Forced, ENTITY_TICKING, moved)
        }
    }

    /// `ServerLevel.getForceLoadedChunks`, in order of their coordinates.
    pub fn forced_chunks(&self) -> Vec<(i32, i32)> {
        self.chunks.tickets.forced()
    }
}

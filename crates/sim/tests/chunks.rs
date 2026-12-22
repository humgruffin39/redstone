//! Chunk tickets and what they load, against `TicketType`, `TicketStorage` and `ChunkMap`.

use rdk_core::Pos;
use rdk_core::data::GameData;
use rdk_sim::{Rules, Sim, TicketType};
use std::sync::{Arc, OnceLock};

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        Arc::new(GameData::from_json(&text).expect("game data"))
    })
    .clone()
}

fn sim() -> Sim {
    Sim::new(data(), Rules::detect(&data()))
}

/// The flags and timeouts `TicketType` registers its types with.
#[test]
fn ticket_types_are_the_games() {
    use TicketType::*;
    let types = [
        (PlayerSpawn, 20, 2),
        (SpawnSearch, 1, 2),
        (Dragon, 0, 6),
        (PlayerLoading, 0, 2),
        (PlayerSimulation, 0, 12),
        (Forced, 0, 15),
        (Portal, 300, 15),
        (EnderPearl, 40, 14),
        (Unknown, 1, 18),
    ];
    for (t, timeout, flags) in types {
        let bit = |on: bool, b: i32| if on { b } else { 0 };
        let got = bit(t.loads(), 2) | bit(t.simulates(), 4) | bit(t.keeps_dimension_active(), 8);
        assert_eq!((t.timeout(), got), (timeout, flags & 14), "{t:?}");
    }
}

/// `TicketStorage.updateChunkForced` tells whether a ticket was added or removed.
#[test]
fn forcing_a_chunk_twice_changes_nothing() {
    let mut s = sim();
    assert!(s.set_chunk_forced((3, -2), true));
    assert!(!s.set_chunk_forced((3, -2), true));
    s.place_portal_ticket(Pos::new(50, 60, -20));
    assert_eq!(s.forced_chunks(), [(3, -2)]);
    assert!(s.set_chunk_forced((3, -2), false));
    assert!(!s.set_chunk_forced((3, -2), false));
    assert!(s.forced_chunks().is_empty());
}

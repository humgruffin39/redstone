//! `CommandSourceStack`: who runs a command, where, and who hears its result.

use super::callback::Callback;
use rdk_core::Pos;

#[derive(Clone, Debug)]
pub(crate) struct Source {
    pub(crate) pos: [f64; 3],
    /// `Vec2`: the pitch, then the yaw.
    pub(crate) rot: [f32; 2],
    pub(crate) entity: Option<u64>,
    /// The permission level, 2 for a command block.
    pub(crate) level: u8,
    pub(crate) callbacks: Vec<Callback>,
    /// The block or minecart the notes are put at.
    pub(crate) noted_at: Pos,
}

impl Source {
    pub(crate) fn new(pos: [f64; 3], level: u8, noted_at: Pos) -> Source {
        Source { pos, rot: [0.0; 2], entity: None, level, callbacks: Vec::new(), noted_at }
    }
}

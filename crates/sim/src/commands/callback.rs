//! `CommandResultCallback`: what hears whether a command succeeded and with what result.

use crate::Sim;
use rdk_core::Pos;

#[derive(Clone, Debug)]
pub(crate) enum Callback {
    /// `BaseCommandBlock.performCommand`: each success adds one to the count of the command block's
    /// block entity, by its id.
    BlockCount(Pos, u64),
    /// The same for a command block minecart.
    CartCount(u64),
}

impl Sim {
    /// `CommandResultCallback.onResult`.
    pub(super) fn command_callback(&mut self, callback: &Callback, success: bool, _result: i32) {
        match *callback {
            Callback::BlockCount(pos, uid) if success => self.add_success(pos, uid),
            Callback::CartCount(uid) if success => self.cart_add_success(uid),
            _ => {}
        }
    }
}

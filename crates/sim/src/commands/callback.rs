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
    /// `ExecuteCommand.storeValue`: the result, or whether it succeeded, becomes these scores.
    Score { names: Vec<String>, objective: String, result: bool },
}

impl Sim {
    /// `CommandResultCallback.onResult`.
    pub(super) fn command_callback(&mut self, callback: &Callback, success: bool, result: i32) {
        match callback {
            Callback::BlockCount(pos, uid) if success => self.add_success(*pos, *uid),
            Callback::CartCount(uid) if success => self.cart_add_success(*uid),
            Callback::Score { names, objective, result: of_result } => {
                let value = if *of_result { result } else { success as i32 };
                names.iter().for_each(|n| self.scoreboard.set(n, objective, value));
            }
            _ => {}
        }
    }
}

use super::data::Accessor;
use super::execution::{Results, Total};
use super::path::Path;
use crate::{Dimension, Sim};
use rdk_core::Pos;
use rdk_core::nbt::Nbt;

#[derive(Clone, Debug)]
pub(crate) enum Callback {
    /// Each success adds one to the count of the command block's block entity, given by its id.
    BlockCount(Dimension, Pos, u64),
    /// The same for a command block minecart.
    CartCount(u64),
    /// The result, or whether it succeeded, times `scale`, as a number of some type at a path.
    Data { accessor: Accessor, path: Path, number: fn(f64) -> Nbt, scale: f64, result: bool },
    /// `field` is `value` or `max`.
    BossBar { id: String, field: &'static str, result: bool },
    /// Adds up what functions return.
    Sum(Total),
    /// Takes each result of the functions of `execute if function` by itself.
    Each(Results),
    /// The result, or whether it succeeded, becomes these scores.
    Score { names: Vec<String>, objective: String, result: bool },
}

impl Sim {
    pub(super) fn command_callback(&mut self, callback: &Callback, success: bool, result: i32) {
        match callback {
            Callback::BlockCount(level, pos, uid) if success => {
                _ = self.in_level(*level, |s| s.add_success(*pos, *uid))
            }
            Callback::CartCount(uid) if success => _ = self.with_entity(*uid, |s, _| s.cart_add_success(*uid)),
            Callback::Score { names, objective, result: of_result } => {
                let value = if *of_result { result } else { success as i32 };
                names.iter().for_each(|n| self.scoreboard.set(n, objective, value));
            }
            Callback::Sum(total) => {
                let mut total = total.lock().unwrap();
                *total = Some(total.unwrap_or(0).wrapping_add(result));
            }
            Callback::Each(results) => results.lock().unwrap().push(result),
            Callback::BossBar { id, field, result: of_result } => {
                self.store_boss_bar(id, field, if *of_result { result } else { success as i32 });
            }
            Callback::Data { accessor, path, number, scale, result: of_result } => {
                let value = if *of_result { result } else { success as i32 };
                let mut data = accessor.read(self);
                // Any error leaves the data as it was.
                if path.set(&mut data, &number(value as f64 * scale)).is_ok() {
                    _ = accessor.write(self, data);
                }
            }
            _ => {}
        }
    }
}

//! `Armadillo`: a brain-driven animal.

use crate::mob::MobKind;

/// `minecraft:armadillo`.
#[derive(Debug)]
pub struct Armadillo;

impl MobKind for Armadillo {
    fn copied(&self) -> bool {
        false
    }
}

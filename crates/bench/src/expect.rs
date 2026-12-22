//! What must come true after some operations, and go on being so.

use crate::{Check, Watch, World};
use anyhow::{Result, anyhow};
use rdk_core::transform::Placement;

/// A check that must come true and stay true.
#[derive(Clone, Debug)]
pub struct Expect {
    pub check: Check,
    /// Ticks until it must hold; 0 for at once.
    pub within: u32,
    /// Ticks it must go on holding from then.
    pub hold: u32,
}

/// How an expectation stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Stand {
    Waiting,
    /// It holds since this tick.
    Since(u32),
    /// It held from this tick on, for as long as asked.
    Met(u32),
    /// Why it was not met.
    Failed(String),
}

/// Expectations watched side by side, all from the same moment.
pub struct Vigil {
    all: Vec<(Watch, u32, u32)>,
    pub stands: Vec<Stand>,
    /// What [`Watch::counted`] told of each when it was met.
    pub counted: Vec<Option<String>>,
}

impl Vigil {
    /// Makes the expectations ready; `changed` compares with how `w` is now.
    pub fn new(w: &mut World, all: &[Expect]) -> Result<Vigil> {
        let ready = |(i, e): (usize, &Expect)| {
            let watch = e.check.watch(w).map_err(|e| anyhow!("expect[{i}]: {e:#}"))?;
            Ok((watch, e.within, e.hold))
        };
        let all: Vec<_> = all.iter().enumerate().map(ready).collect::<Result<_>>()?;
        Ok(Vigil { stands: vec![Stand::Waiting; all.len()], counted: vec![None; all.len()], all })
    }

    /// Looks at `w`, `t` ticks after that moment. Returns whether there is more to wait for.
    pub fn look(&mut self, w: &mut World, t: u32) -> Result<bool> {
        let mut open = false;
        for (((watch, within, hold), stand), counted) in self.all.iter().zip(&mut self.stands).zip(&mut self.counted) {
            let since = match stand {
                Stand::Waiting => None,
                Stand::Since(s) => Some(*s),
                _ => continue,
            };
            *stand = match (watch.holds(w)?, since) {
                (true, s) if t - s.unwrap_or(t) >= *hold => Stand::Met(s.unwrap_or(t)),
                (true, s) => Stand::Since(s.unwrap_or(t)),
                (false, Some(s)) => Stand::Failed(format!("held at t+{s} but not at t+{t}: {}", watch.found(w)?)),
                (false, None) if t >= *within => Stand::Failed(format!("not by t+{t}: {}", watch.found(w)?)),
                (false, None) => Stand::Waiting,
            };
            if matches!(stand, Stand::Met(_)) {
                *counted = watch.counted(w)?;
            }
            open |= matches!(stand, Stand::Waiting | Stand::Since(_));
        }
        Ok(open)
    }

    /// Whether all that is expected holds in `w` now.
    pub fn holds(&self, w: &mut World) -> Result<bool> {
        for (watch, ..) in &self.all {
            if !watch.holds(w)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether every expectation was met.
    pub fn met(&self) -> bool {
        self.stands.iter().all(|s| matches!(s, Stand::Met(_)))
    }
}

impl Expect {
    /// The same expected of a build put elsewhere.
    pub fn placed(&self, to: &Placement) -> Result<Expect> {
        Ok(Expect { check: self.check.placed(to)?, within: self.within, hold: self.hold })
    }
}

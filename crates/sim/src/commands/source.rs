//! `CommandSourceStack`: who runs a command, where, and who hears its result.

use super::callback::Callback;
use crate::{Dimension, Sim};
use crate::minecart::wrap_degrees;
use rdk_core::Pos;

/// `EntityAnchorArgument.Anchor`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Anchor {
    Feet,
    Eyes,
}

#[derive(Clone, Debug)]
pub(crate) struct Source {
    /// `getLevel`.
    pub(crate) dimension: Dimension,
    pub(crate) pos: [f64; 3],
    /// `Vec2`: the pitch, then the yaw.
    pub(crate) rot: [f32; 2],
    pub(crate) entity: Option<u64>,
    pub(crate) anchor: Anchor,
    /// The permission level, 2 for a command block.
    pub(crate) level: u8,
    pub(crate) callbacks: Vec<Callback>,
    /// The block or minecart the notes are put at.
    pub(crate) noted_at: Pos,
}

impl Source {
    pub(crate) fn new(dimension: Dimension, pos: [f64; 3], level: u8, noted_at: Pos) -> Source {
        Source { dimension, pos, rot: [0.0; 2], entity: None, anchor: Anchor::Feet, level, callbacks: Vec::new(), noted_at }
    }

    /// `withLevel`: across, the place changes with the scales of the dimensions.
    pub(crate) fn in_level(self, to: Dimension) -> Source {
        if to == self.dimension {
            return self;
        }
        // `DimensionType.getTeleportationScale`.
        let scale = self.dimension.kind().coordinate_scale / to.kind().coordinate_scale;
        let [x, y, z] = self.pos;
        Source { dimension: to, pos: [x * scale, y, z * scale], ..self }
    }

    /// `Anchor.apply(source)`: eye height is added only for a source with an entity.
    pub(crate) fn anchored(&self, sim: &Sim) -> [f64; 3] {
        let entity = self.entity.and_then(|uid| sim.entity_in_levels(uid));
        match (self.anchor, entity) {
            (Anchor::Eyes, Some(e)) => {
                let eyes = e.eye_height() as f64;
                [self.pos[0], self.pos[1] + eyes, self.pos[2]]
            }
            _ => self.pos,
        }
    }

    /// `facing(pos)`: turned from the anchor towards `to`.
    pub(crate) fn facing(self, sim: &Sim, to: [f64; 3]) -> Source {
        let from = self.anchored(sim);
        let [xd, yd, zd]: [f64; 3] = std::array::from_fn(|k| to[k] - from[k]);
        let sd = (xd * xd + zd * zd).sqrt();
        let degrees = |y: f64, x: f64| crate::minecart::atan2(y, x) * 180.0f32 as f64 / std::f32::consts::PI as f64;
        let pitch = wrap_degrees(-degrees(yd, sd) as f32);
        let yaw = wrap_degrees(degrees(zd, xd) as f32 - 90.0);
        Source { rot: [pitch, yaw], ..self }
    }
}

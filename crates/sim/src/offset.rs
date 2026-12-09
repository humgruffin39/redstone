//! Block offsets, as `BlockBehaviour.OffsetType`: plants, bamboo and pointed dripstone sit moved
//! within their place by a hash of its column. The game data holds each shape as the block has
//! it at the origin, offset and all, so a shape elsewhere moves by the difference.

use crate::Sim;
use crate::entity::Aabb;
use rdk_core::Pos;
use rdk_core::data::{BlockInfo, StateId};

/// `BlockBehaviour.OffsetType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offset {
    None,
    Xz,
    Xyz,
}

/// The blocks `Blocks` gives an offset type, for game data dumped before it kept them.
const XYZ: &[&str] = &["short_grass", "fern", "short_dry_grass", "tall_dry_grass", "small_dripleaf"];
const XZ: &[&str] = &[
    "mangrove_propagule",
    "tall_seagrass",
    "dandelion",
    "golden_dandelion",
    "torchflower",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "wither_rose",
    "lily_of_the_valley",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "tall_grass",
    "large_fern",
    "pitcher_plant",
    "bamboo_sapling",
    "bamboo",
    "warped_roots",
    "nether_sprouts",
    "crimson_roots",
    "pointed_dripstone",
    "sulfur_spike",
    "hanging_roots",
    "open_eyeblossom",
    "closed_eyeblossom",
];

/// The block's offset type, from the data or, in data without it, from the blocks above.
pub(crate) fn offset_type(b: &BlockInfo) -> Offset {
    match b.offset.as_deref() {
        Some("xz") => Offset::Xz,
        Some("xyz") => Offset::Xyz,
        Some(_) => Offset::None,
        None => {
            let id = b.id.trim_start_matches("minecraft:");
            if XYZ.contains(&id) {
                Offset::Xyz
            } else if XZ.contains(&id) {
                Offset::Xz
            } else {
                Offset::None
            }
        }
    }
}

/// `BlockBehaviour.getMaxHorizontalOffset`.
fn max_horizontal_offset(b: &BlockInfo) -> f32 {
    match b.declarer("getMaxHorizontalOffset") {
        // `SpeleothemBlock.MAX_HORIZONTAL_OFFSET`: `SHAPE_BASE.min(X)`, its base's 2 of 16.
        Some("SpeleothemBlock") => 0.125,
        _ => 0.25,
    }
}

/// `BlockBehaviour.getMaxVerticalOffset`.
fn max_vertical_offset(b: &BlockInfo) -> f32 {
    match b.declarer("getMaxVerticalOffset") {
        Some("SmallDripleafBlock") => 0.1,
        _ => 0.2,
    }
}

/// `Mth.getSeed`, with the game's `int` product for `x`.
pub(crate) fn seed(x: i32, y: i32, z: i32) -> i64 {
    let seed = (x.wrapping_mul(3129871) as i64) ^ (z as i64).wrapping_mul(116129781) ^ y as i64;
    seed.wrapping_mul(seed).wrapping_mul(42317861).wrapping_add(seed.wrapping_mul(11)) >> 16
}

/// The offset function of `Properties.offsetType`, for a block of the given largest offsets.
pub(crate) fn offset(kind: Offset, max_h: f32, max_v: f32, pos: Pos) -> [f64; 3] {
    if kind == Offset::None {
        return [0.0; 3];
    }
    let seed = seed(pos.x, 0, pos.z);
    let max = max_h as f64;
    let side = |bits: i64| ((((bits & 15) as f32 / 15.0f32) as f64 - 0.5) * 0.5).clamp(-max, max);
    let y = if kind == Offset::Xyz { (((seed >> 4 & 15) as f32 / 15.0f32) as f64 - 1.0) * max_v as f64 } else { 0.0 };
    [side(seed), y, side(seed >> 8)]
}

impl Sim {
    /// `BlockState.getOffset`.
    pub(crate) fn block_offset(&self, s: StateId, pos: Pos) -> [f64; 3] {
        let b = self.p.info(s);
        offset(self.p.offset(s), max_horizontal_offset(b), max_vertical_offset(b), pos)
    }

    /// Boxes of a shape the data holds, moved to where the block sits at `pos`.
    pub(crate) fn offset_boxes(&self, s: StateId, pos: Pos, mut boxes: Vec<Aabb>) -> Vec<Aabb> {
        if self.p.offset(s) == Offset::None {
            return boxes;
        }
        let (here, origin) = (self.block_offset(s, pos), self.block_offset(s, Pos::new(0, 0, 0)));
        for b in &mut boxes {
            for (i, v) in b.iter_mut().enumerate() {
                *v = *v - origin[i % 3] + here[i % 3];
            }
        }
        boxes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column, its seed, and the offsets of a plain block, a speleothem and small dripleaf.
    type Row = (i32, i32, i64, [f64; 2], [f64; 2], [f64; 3]);

    /// From the game's `Mth.getSeed` and offset functions, copied as they are and run in Java.
    #[test]
    fn the_offsets_are_the_game_ones() {
        #[rustfmt::skip]
        let rows: &[Row] = &[
            (0, 0, 0, [-0.25, -0.25], [-0.125, -0.125], [-0.25, -0.10000000149011612, -0.25]),
            (1, 0, 133076631897947, [0.11666667461395264, -0.01666666567325592], [0.11666667461395264, -0.01666666567325592], [0.11666667461395264, -0.06666666666666665, -0.01666666567325592]),
            (0, 1, -20769809646864, [-0.25, 0.0833333432674408], [-0.125, 0.0833333432674408], [-0.25, 0.0, 0.0833333432674408]),
            (5, -3, 55446458856190, [0.21666666865348816, -0.18333332985639572], [0.125, -0.125], [0.21666666865348816, 0.0, -0.18333332985639572]),
            (-7, 12, 137537511388545, [-0.21666666492819786, -0.0833333283662796], [-0.125, -0.0833333283662796], [-0.21666666492819786, -0.04666666458050406, -0.0833333283662796]),
            (100000, -200000, -95929751735631, [-0.21666666492819786, -0.18333332985639572], [-0.125, -0.125], [-0.21666666492819786, -0.026666665474573747, -0.18333332985639572]),
            (-30000000, 29999999, 140254595706080, [-0.25, 0.15000000596046448], [-0.125, 0.125], [-0.25, -0.006666666368643437, 0.15000000596046448]),
            (3, 3, -19702494107616, [-0.25, 0.016666680574417114], [-0.125, 0.016666680574417114], [-0.25, -0.0866666672627131, 0.016666680574417114]),
        ];
        for &(x, z, s, plain, speleothem, dripleaf) in rows {
            let pos = Pos::new(x, 64, z);
            assert_eq!(seed(x, 0, z), s);
            assert_eq!(offset(Offset::Xz, 0.25, 0.2, pos), [plain[0], 0.0, plain[1]]);
            assert_eq!(offset(Offset::Xz, 0.125, 0.2, pos), [speleothem[0], 0.0, speleothem[1]]);
            assert_eq!(offset(Offset::Xyz, 0.25, 0.1, pos), dripleaf);
            assert_eq!(offset(Offset::None, 0.25, 0.2, pos), [0.0; 3]);
        }
    }
}

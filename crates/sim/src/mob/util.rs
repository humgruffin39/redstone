//! These helpers keep the exact float arithmetic of the game.

pub(crate) use crate::minecart::{atan2, wrap_degrees};
pub(crate) use crate::placing::{cos, sin};

pub(crate) fn clamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min { min } else { v.min(max) }
}

pub(crate) fn clamp_d(v: f64, min: f64, max: f64) -> f64 {
    if v < min { min } else { v.min(max) }
}

pub(crate) fn degrees_difference(from: f32, to: f32) -> f32 {
    wrap_degrees(to - from)
}

pub(crate) fn rotate_if_necessary(base: f32, target: f32, max: f32) -> f32 {
    let delta = degrees_difference(base, target);
    target - clamp(delta, -max, max)
}

pub(crate) fn rotate_towards(from: f32, to: f32, max: f32) -> f32 {
    from + clamp(degrees_difference(from, to), -max, max)
}

pub(crate) fn positive_ceil_div(input: i32, divisor: i32) -> i32 {
    debug_assert!(divisor > 0);
    // For a positive divisor, `div_euclid` floors.
    -(-input).div_euclid(divisor)
}

/// Goals run every other tick.
pub fn reduced_tick_delay(ticks: i32) -> i32 {
    positive_ceil_div(ticks, 2)
}

pub fn adjusted_tick_delay(every_tick: bool, ticks: i32) -> i32 {
    if every_tick { ticks } else { reduced_tick_delay(ticks) }
}

/// Mixes floats and doubles as the controls of the game do.
pub(crate) fn yaw_toward(xd: f64, zd: f64) -> f32 {
    (atan2(zd, xd) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 - 90.0
}

pub fn dist_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    x * x + y * y + z * z
}

pub fn manhattan_ordered(origin: rdk_core::Pos, rx: i32, ry: i32, rz: i32, max_depth: i32) -> Vec<rdk_core::Pos> {
    let mut out = Vec::new();
    for depth in 0..=max_depth {
        let max_x = rx.min(depth);
        for x in -max_x..=max_x {
            let max_y = ry.min(depth - x.abs());
            for y in -max_y..=max_y {
                let z = depth - x.abs() - y.abs();
                if z <= rz {
                    out.push(rdk_core::Pos::new(origin.x + x, origin.y + y, origin.z + z));
                    if z != 0 {
                        out.push(rdk_core::Pos::new(origin.x + x, origin.y + y, origin.z - z));
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    h
}

/// The order in which a Java `HashMap` of default capacity iterates keys with these `hashCode`
/// values, given in insertion order.
pub(crate) fn java_hash_order(hashes: &[i32]) -> Vec<usize> {
    let mut cap = 16usize;
    while hashes.len() > cap * 3 / 4 {
        cap *= 2;
    }
    let spread = |h: i32| ((h ^ ((h as u32) >> 16) as i32) as u32 as usize) & (cap - 1);
    let mut idx: Vec<usize> = (0..hashes.len()).collect();
    idx.sort_by_key(|&i| (spread(hashes[i]), i));
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceil_div() {
        assert_eq!(reduced_tick_delay(10), 5);
        assert_eq!(reduced_tick_delay(11), 6);
        assert_eq!(reduced_tick_delay(1), 1);
        assert_eq!(reduced_tick_delay(0), 0);
        assert_eq!(positive_ceil_div(-3, 2), -1);
    }

    #[test]
    fn string_hash() {
        assert_eq!(java_string_hash("core"), 3059615);
        assert_eq!(java_string_hash(""), 0);
    }
}

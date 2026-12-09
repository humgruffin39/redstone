//! The simulator's randomness, drawn the way the game draws its own.
//!
//! The game's level keeps a `LegacyRandomSource` (`Level.random`) for chance events, and a
//! separate number (`Level.randValue`) it steps to pick random tick positions. The simulator keeps
//! both, with the same arithmetic, so every chance has exactly the game's odds and shape: a
//! `nextInt(4)` here is the same function of the generator's state as in the game.
//!
//! The draws still cannot line up one for one with a real server's: its seed is unknown, and it
//! draws for things the simulator has no part of (mob spawning, weather, the chunks around the
//! player). So every result that came from a draw is marked in the notes as random, and the same
//! seed always gives the same run. Running many seeds gives the spread to compare with the game's.
//! Draws that only pick a sound's pitch or a particle are not taken, since nothing could see them.

/// `LegacyRandomSource`: Java's 48-bit linear congruential generator.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct LegacyRandom {
    seed: i64,
    next_gaussian: Option<f64>,
}

const MULTIPLIER: i64 = 25214903917;
const INCREMENT: i64 = 11;
const MASK: i64 = (1 << 48) - 1;

#[allow(dead_code)]
impl LegacyRandom {
    pub(crate) fn new(seed: i64) -> LegacyRandom {
        LegacyRandom { seed: (seed ^ MULTIPLIER) & MASK, next_gaussian: None }
    }

    /// `next(bits)`.
    fn next(&mut self, bits: u32) -> i32 {
        self.seed = (self.seed.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT)) & MASK;
        (self.seed >> (48 - bits)) as i32
    }

    /// `nextInt()`.
    pub(crate) fn next_int_any(&mut self) -> i32 {
        self.next(32)
    }

    /// `nextInt(bound)`: `0..bound`.
    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "Bound must be positive");
        if bound & (bound - 1) == 0 {
            return ((bound as i64 * self.next(31) as i64) >> 31) as i32;
        }
        loop {
            let sample = self.next(31);
            let modulo = sample % bound;
            if sample.wrapping_sub(modulo).wrapping_add(bound - 1) >= 0 {
                return modulo;
            }
        }
    }

    /// `nextInt(origin, bound)`.
    pub(crate) fn next_int_range(&mut self, origin: i32, bound: i32) -> i32 {
        origin + self.next_int(bound - origin)
    }

    /// `nextIntBetweenInclusive(min, max)`.
    pub(crate) fn next_int_between(&mut self, min: i32, max: i32) -> i32 {
        self.next_int(max - min + 1) + min
    }

    /// `nextLong()`.
    pub(crate) fn next_long(&mut self) -> i64 {
        let upper = self.next(32) as i64;
        let lower = self.next(32) as i64;
        (upper << 32).wrapping_add(lower)
    }

    /// `nextBoolean()`.
    pub(crate) fn next_bool(&mut self) -> bool {
        self.next(1) != 0
    }

    /// `nextFloat()`.
    pub(crate) fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * 5.9604645E-8f32
    }

    /// `nextDouble()`. The game multiplies by a float constant, `1.110223E-16F`.
    pub(crate) fn next_double(&mut self) -> f64 {
        let upper = self.next(26) as i64;
        let lower = self.next(27) as i64;
        ((upper << 27) + lower) as f64 * 1.110223E-16f32 as f64
    }

    /// `nextGaussian()`, by `MarsagliaPolarGaussian`.
    pub(crate) fn next_gaussian(&mut self) -> f64 {
        if let Some(g) = self.next_gaussian.take() {
            return g;
        }
        loop {
            let x = 2.0 * self.next_double() - 1.0;
            let y = 2.0 * self.next_double() - 1.0;
            let r = x * x + y * y;
            if r < 1.0 && r != 0.0 {
                let m = (-2.0 * r.ln() / r).sqrt();
                self.next_gaussian = Some(y * m);
                return x * m;
            }
        }
    }

    /// `triangle(mean, spread)` on doubles.
    pub(crate) fn triangle(&mut self, mean: f64, spread: f64) -> f64 {
        mean + spread * (self.next_double() - self.next_double())
    }

    /// `triangle(mean, spread)` on floats.
    pub(crate) fn triangle_f(&mut self, mean: f32, spread: f32) -> f32 {
        mean + spread * (self.next_float() - self.next_float())
    }
}

/// `Level.randValue` and `Level.getBlockRandomPos`: the cheap generator for random tick positions.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct TickPositions(i32);

#[allow(dead_code)]
impl TickPositions {
    pub(crate) fn new(seed: i32) -> TickPositions {
        TickPositions(seed)
    }

    /// `getBlockRandomPos(xo, yo, zo, yMask)`.
    pub(crate) fn next(&mut self, xo: i32, yo: i32, zo: i32, y_mask: i32) -> (i32, i32, i32) {
        self.0 = self.0.wrapping_mul(3).wrapping_add(1013904223);
        let v = self.0 >> 2;
        (xo + (v & 15), yo + ((v >> 16) & y_mask), zo + ((v >> 8) & 15))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Java's `new Random(42)`; the game's `LegacyRandomSource` draws the same numbers.
    #[test]
    fn draws_what_java_draws() {
        let mut r = LegacyRandom::new(42);
        assert_eq!(r.next_int(10), 0);
        assert_eq!(r.next_int(10), 3);
        assert_eq!(r.next_int(10), 8);
        let mut r = LegacyRandom::new(42);
        assert_eq!(r.next_int_any(), -1170105035);
        let mut r = LegacyRandom::new(42);
        assert_eq!(r.next_long(), -5025562857975149833);
        let mut r = LegacyRandom::new(0);
        assert_eq!(r.next_double(), 0.730967787376657);
        let mut r = LegacyRandom::new(0);
        assert_eq!(r.next_float(), 0.73096776);
        // Java's own `Random` takes `StrictMath.log`, the game `Math.log`; either may differ from
        // Rust's `ln` in the last bit.
        let mut r = LegacyRandom::new(42);
        assert!((r.next_gaussian() - 1.1419053154730547).abs() < 1e-15);
    }
}

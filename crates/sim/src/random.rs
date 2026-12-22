//! The simulator's randomness, drawn the way the game draws its own.
//!
//! The game's level keeps a `LegacyRandomSource` (`Level.random`) for chance events, and a
//! separate number (`Level.randValue`) it steps to pick random tick positions. The simulator keeps
//! both, with the same arithmetic, so every chance has exactly the game's odds and shape: a
//! `nextInt(4)` here is the same function of the generator's state as in the game.
//!
//! The draws still cannot line up one for one with a real server's: its seed is unknown, and it
//! draws for things the simulator has no part of (mob spawning, the shuffle of the chunks that
//! spawn mobs, the chunks around the player). So every result that came from a draw is marked in the notes as random, and the same
//! seed always gives the same run. Running many seeds gives the spread to compare with the game's.
//! Draws that only pick a sound's pitch or a particle are not taken, since nothing could see them.

/// `LegacyRandomSource`: Java's 48-bit linear congruential generator.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct LegacyRandom {
    seed: i64,
    next_gaussian: Option<f64>,
}

const MULTIPLIER: i64 = 25214903917;
const INCREMENT: i64 = 11;
const MASK: i64 = (1 << 48) - 1;

#[allow(dead_code)]
impl LegacyRandom {
    pub fn new(seed: i64) -> LegacyRandom {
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
    pub fn next_int(&mut self, bound: i32) -> i32 {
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
    pub fn next_long(&mut self) -> i64 {
        let upper = self.next(32) as i64;
        let lower = self.next(32) as i64;
        (upper << 32).wrapping_add(lower)
    }

    /// `nextBoolean()`.
    pub fn next_bool(&mut self) -> bool {
        self.next(1) != 0
    }

    /// `nextFloat()`.
    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * 5.9604645E-8f32
    }

    /// `nextDouble()`. The game multiplies by a float constant, `1.110223E-16F`.
    pub fn next_double(&mut self) -> f64 {
        let upper = self.next(26) as i64;
        let lower = self.next(27) as i64;
        ((upper << 27) + lower) as f64 * 1.110223E-16f32 as f64
    }

    /// `nextGaussian()`, by `MarsagliaPolarGaussian`.
    pub fn next_gaussian(&mut self) -> f64 {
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
    pub fn triangle(&mut self, mean: f64, spread: f64) -> f64 {
        mean + spread * (self.next_double() - self.next_double())
    }

    /// `triangle(mean, spread)` on floats.
    pub(crate) fn triangle_f(&mut self, mean: f32, spread: f32) -> f32 {
        mean + spread * (self.next_float() - self.next_float())
    }
}

/// `Level.randValue` and `Level.getBlockRandomPos`: the cheap generator for random tick positions.
#[derive(Clone, Debug)]
pub(crate) struct TickPositions(i32);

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

/// `XoroshiroRandomSource` over `Xoroshiro128PlusPlus`: the generator of a loot table's
/// `RandomSequence`.
#[derive(Clone, Debug)]
pub(crate) struct Xoroshiro {
    lo: i64,
    hi: i64,
    /// `MarsagliaPolarGaussian`'s second value, kept for the next call.
    gaussian: Option<f64>,
}

/// `RandomSupport.GOLDEN_RATIO_64` and `SILVER_RATIO_64`.
const GOLDEN: i64 = -7046029254386353131;
const SILVER: i64 = 7640891576956012809;

/// Mixes a seed so that seeds close together start unrelated runs.
pub(crate) fn mix(seed: i64) -> i64 {
    stafford13(seed.wrapping_add(GOLDEN))
}

/// `Mth.getSeed(x, y, z)`: `x * 3129871` multiplies as ints.
pub(crate) fn position_seed(x: i32, y: i32, z: i32) -> i64 {
    let seed = (x.wrapping_mul(3129871) as i64) ^ (z as i64).wrapping_mul(116129781) ^ y as i64;
    let seed = seed.wrapping_mul(seed).wrapping_mul(42317861).wrapping_add(seed.wrapping_mul(11));
    seed >> 16
}

/// `RandomSupport.mixStafford13`.
fn stafford13(z: i64) -> i64 {
    let z = (z ^ ((z as u64) >> 30) as i64).wrapping_mul(-4658895280553007687);
    let z = (z ^ ((z as u64) >> 27) as i64).wrapping_mul(-7723592293110705685);
    z ^ ((z as u64) >> 31) as i64
}

impl Xoroshiro {
    pub(crate) fn new(lo: i64, hi: i64) -> Xoroshiro {
        if lo | hi == 0 {
            Xoroshiro { lo: GOLDEN, hi: SILVER, gaussian: None }
        } else {
            Xoroshiro { lo, hi, gaussian: None }
        }
    }

    /// `new XoroshiroRandomSource(seed)`: `RandomSupport.upgradeSeedTo128bit`.
    pub(crate) fn from_seed(seed: i64) -> Xoroshiro {
        let lo = seed ^ SILVER;
        let hi = lo.wrapping_add(GOLDEN);
        Xoroshiro::new(stafford13(lo), stafford13(hi))
    }

    /// `forkPositional().at(pos)`: two longs drawn for the factory, the first mixed with the
    /// position's `Mth.getSeed`.
    pub(crate) fn fork_at(&mut self, x: i32, y: i32, z: i32) -> Xoroshiro {
        let lo = self.next_long();
        let hi = self.next_long();
        Xoroshiro::new(position_seed(x, y, z) ^ lo, hi)
    }

    /// `new RandomSequence(seed, key).random()`: the seed upgraded to 128 bits, xored with the
    /// MD5 of the key, then mixed.
    pub(crate) fn sequence(seed: i64, key: Option<&str>) -> Xoroshiro {
        let lo = seed ^ SILVER;
        let hi = lo.wrapping_add(GOLDEN);
        let (hash_lo, hash_hi) = key.map_or((0, 0), |key| {
            let h = md5(key.as_bytes());
            let half = |b: &[u8]| i64::from_be_bytes(b.try_into().unwrap());
            (half(&h[..8]), half(&h[8..]))
        });
        Xoroshiro::new(stafford13(lo ^ hash_lo), stafford13(hi ^ hash_hi))
    }

    pub(crate) fn next_long(&mut self) -> i64 {
        let (s0, mut s1) = (self.lo, self.hi);
        let result = s0.wrapping_add(s1).rotate_left(17).wrapping_add(s0);
        s1 ^= s0;
        self.lo = s0.rotate_left(49) ^ s1 ^ (s1 << 21);
        self.hi = s1.rotate_left(28);
        result
    }

    pub(crate) fn next_int_any(&mut self) -> i32 {
        self.next_long() as i32
    }

    /// `nextInt(bound)`, by Lemire's multiply-and-reject.
    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "bound must be positive");
        let b = bound as u64;
        let mut m = (self.next_int_any() as u32 as u64) * b;
        if (m & 0xffff_ffff) < b {
            let start = ((!(bound as u32)).wrapping_add(1) % bound as u32) as u64;
            while (m & 0xffff_ffff) < start {
                m = (self.next_int_any() as u32 as u64) * b;
            }
        }
        (m >> 32) as i32
    }

    /// `Mth.nextInt(random, min, max)`, both inclusive.
    pub(crate) fn next_int_between(&mut self, min: i32, max: i32) -> i32 {
        if min >= max { min } else { self.next_int(max - min + 1) + min }
    }

    #[allow(dead_code)]
    pub(crate) fn next_bool(&mut self) -> bool {
        self.next_long() & 1 != 0
    }

    #[allow(dead_code)]
    fn next_bits(&mut self, bits: u32) -> i64 {
        ((self.next_long() as u64) >> (64 - bits)) as i64
    }

    #[allow(dead_code)]
    pub(crate) fn next_float(&mut self) -> f32 {
        self.next_bits(24) as f32 * 5.9604645E-8f32
    }

    #[allow(dead_code)]
    pub(crate) fn next_double(&mut self) -> f64 {
        self.next_bits(53) as f64 * 1.110223E-16f32 as f64
    }

    /// `nextGaussian()`, by `MarsagliaPolarGaussian`.
    pub(crate) fn next_gaussian(&mut self) -> f64 {
        if let Some(g) = self.gaussian.take() {
            return g;
        }
        loop {
            let x = 2.0 * self.next_double() - 1.0;
            let y = 2.0 * self.next_double() - 1.0;
            let r = x * x + y * y;
            if r < 1.0 && r != 0.0 {
                let m = (-2.0 * r.ln() / r).sqrt();
                self.gaussian = Some(y * m);
                return x * m;
            }
        }
    }
}

/// MD5, as Guava's `Hashing.md5()` gives it for `RandomSupport.seedFromHashOf`.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
        14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15,
        21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((input.len() as u64).wrapping_mul(8)).to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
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

    #[test]
    fn md5_matches_the_standard() {
        let hex = |b: [u8; 16]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5(b"The quick brown fox jumps over the lazy dog")), "9e107d9d372bb6826bd81d3542a419d6");
    }

    #[test]
    fn loot_sequences_match_the_game() {
        // From `new RandomSequence(seed, id).random()` in the game's own classes.
        type Row = (i64, i64, i32, i32, f32, f64, bool, i32);
        let rows: [Row; 3] = [
            (0, -1496682786566548214, 1, 254, 0.87327886, 0.38625604882056885, true, 196508195),
            (7, 6020642717610029593, 0, 563, 0.66520584, 0.31491672565180506, true, -1463724171),
            (-1234567890123, -5485442621953608013, 0, 695, 0.80828017, 0.7607002089313843, false, -1625661256),
        ];
        for (seed, long, two, thousand, float, double, boolean, int) in rows {
            let mut r = Xoroshiro::sequence(seed, Some("minecraft:harvest_sweet_berry_bush"));
            assert_eq!(r.next_long(), long);
            assert_eq!(r.next_int(2), two);
            assert_eq!(r.next_int(1000), thousand);
            assert_eq!(r.next_float(), float);
            assert_eq!(r.next_double(), double);
            assert_eq!(r.next_bool(), boolean);
            assert_eq!(r.next_int_any(), int);
        }
        let mut r = Xoroshiro::sequence(42, Some("minecraft:blocks/stone"));
        let sevens: Vec<i32> = (0..8).map(|_| r.next_int(7)).collect();
        assert_eq!(sevens, [6, 0, 3, 2, 0, 3, 5, 2]);
    }
}

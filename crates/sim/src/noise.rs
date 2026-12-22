//! `NormalNoise` and the `PerlinNoise` it adds up (`world/level/levelgen/synth`), which the block
//! state providers that place flowers read. The simplex noise of biomes is in
//! [`biome`](crate::biome).

use crate::random::LegacyRandom;
use serde_json::Value;

/// `GradientNoise.GRADIENT`.
const GRADIENT: [[f32; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

/// `GradientNoise.wrap`: keeps coordinates near the origin, where they are exact.
fn wrap(x: f64) -> f64 {
    let half = 1.6777216E7f64.next_down();
    if x >= -half && x < half { x } else { x - (x / 3.3554432E7 + 0.5).floor() * 3.3554432E7 }
}

fn lerp(a: f32, p0: f32, p1: f32) -> f32 {
    p0 + a * (p1 - p0)
}

/// `Mth.smoothstep`.
fn smoothstep(x: f32) -> f32 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// `PerlinNoise`.
#[derive(Clone, Debug)]
struct Perlin {
    perms: Vec<u8>,
    offset: [f64; 3],
}

impl Perlin {
    /// `GradientNoise`'s constructor: three offsets, then the permutation.
    fn new(random: &mut LegacyRandom) -> Perlin {
        let offset = [random.next_double() * 256.0, random.next_double() * 256.0, random.next_double() * 256.0];
        let mut perms: Vec<u8> = (0..=255).collect();
        for i in 0..256 {
            let o = random.next_int(256 - i as i32) as usize;
            perms.swap(i, o + i);
        }
        Perlin { perms, offset }
    }

    fn permute(&self, x: i32) -> i32 {
        self.perms[(x & 0xFF) as usize] as i32
    }

    /// `PerlinNoise.get` through `sampleAndLerp`.
    fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        let at = [wrap(x) + self.offset[0], wrap(y) + self.offset[1], wrap(z) + self.offset[2]];
        let [fx, fy, fz] = at.map(|v| v.floor() as i32);
        let (rx, ry, rz) = ((at[0] - fx as f64) as f32, (at[1] - fy as f64) as f32, (at[2] - fz as f64) as f32);
        let (x0, x1) = (self.permute(fx), self.permute(fx + 1));
        let corner = |dx: i32, dy: i32, dz: i32| {
            let xy = self.permute(if dx == 0 { x0 } else { x1 } + fy + dy);
            let g = GRADIENT[(self.permute(xy + fz + dz) & 15) as usize];
            g[0] * (rx - dx as f32) + g[1] * (ry - dy as f32) + g[2] * (rz - dz as f32)
        };
        let (ax, ay, az) = (smoothstep(rx), smoothstep(ry), smoothstep(rz));
        let plane = |dz: i32| {
            let low = lerp(ax, corner(0, 0, dz), corner(1, 0, dz));
            lerp(ay, low, lerp(ax, corner(0, 1, dz), corner(1, 1, dz)))
        };
        lerp(az, plane(0), plane(1))
    }
}

/// `String.hashCode`.
fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

/// The noise `NormalNoise.create` makes, a `NoiseStack`: each layer's noise, frequency and
/// amplitude.
#[derive(Clone, Debug)]
pub(crate) struct NormalNoise(Vec<(Perlin, f64, f32)>);

impl NormalNoise {
    /// The `NormalNoise` a provider writes out, made from `new WorldgenRandom(new
    /// LegacyRandomSource(seed))`.
    pub(crate) fn parse(v: &Value, seed: i64) -> Option<NormalNoise> {
        const DEVIATION: f64 = 0.3333333333333333;
        let base_octave = v.get("base_octave")?.as_i64()? as i32;
        let base_amplitude = v.get("base_amplitude").and_then(Value::as_f64).unwrap_or(1.0);
        let count = v.get("octave_count").and_then(Value::as_i64).unwrap_or(1) as usize;
        let modifiers: Vec<f64> =
            v.get("amplitude_modifiers").and_then(Value::as_array).map_or(Vec::new(), |a| a.iter().filter_map(Value::as_f64).collect());
        let modifier = |i: usize| if modifiers.is_empty() { 1.0 } else { modifiers.get(i).copied().unwrap_or(1.0) };
        let normalize = v.get("normalize");
        let disabled = normalize == Some(&Value::Bool(false));
        let legacy = normalize.and_then(Value::as_str) == Some("legacy");
        // `buildOctaves`: each octave's index, frequency and amplitude.
        let mut frequency = 2.0f64.powi(base_octave);
        let mut amplitude = base_amplitude;
        if !disabled {
            amplitude = base_amplitude * (0.5f64.powi(-(count as i32 - 1)) / (0.5f64.powi(-(count as i32)) - 1.0));
        }
        let mut octaves = Vec::new();
        for i in 0..count {
            if modifier(i) != 0.0 {
                octaves.push((base_octave + i as i32, frequency, amplitude * modifier(i)));
            }
            frequency *= 2.0;
            amplitude *= 0.5;
        }
        // `computeNormalizationFactor`.
        let target: f64 = octaves.iter().map(|o| o.2.abs()).sum();
        let mut variance = 0.0f64;
        for o in &octaves {
            let d = 0.2702247831245211 * o.2.abs();
            variance += d * d;
        }
        let deviation = variance.sqrt();
        let mut factor = if deviation == 0.0 { 0.0 } else { target * DEVIATION / (deviation * 2.0f64.sqrt()) };
        if legacy && factor != 0.0 {
            // `computeParityNormalizationFactor`.
            let used: Vec<usize> = (0..count).filter(|&i| modifier(i) != 0.0).collect();
            let span = (used[used.len() - 1] - used[0]) as f64;
            factor = base_amplitude * 0.5 * DEVIATION / (0.1 * (1.0 + 1.0 / (span + 1.0)));
        }
        // Two `forkPositional()`s, each a `nextLong()`; `fromHashOf` seeds by the octave's name.
        let mut random = LegacyRandom::new(seed);
        let (first, second) = (random.next_long(), random.next_long());
        let mut layers = Vec::new();
        for (index, frequency, amplitude) in octaves {
            let name = java_hash(&format!("octave_{index}")) as i64;
            let value = (factor * amplitude) as f32;
            layers.push((Perlin::new(&mut LegacyRandom::new(name ^ first)), frequency, value));
            layers.push((Perlin::new(&mut LegacyRandom::new(name ^ second)), frequency * 1.0181268882175227, value));
        }
        Some(NormalNoise(layers))
    }

    /// `NoiseStack.get`.
    pub(crate) fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        let mut value = 0.0f32;
        for (noise, frequency, amplitude) in &self.0 {
            value += amplitude * noise.get(x * frequency, y * frequency, z * frequency);
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// From the methods of the game's own `NormalNoise`, `PerlinNoise`, `GradientNoise` and `Mth`:
    /// the bits of the noise seeded 2345, for `flower_plain`'s parameters and for three octaves of
    /// which the middle one is off.
    #[test]
    fn normal_noise_matches_the_game() {
        let at = [[0.0, 0.0, 0.0], [1.5, -2.25, 3.75], [-100.3, 64.1, 7.7], [40000000.5, 70.2, -3.3]];
        let bits = |v: Value| {
            let n = NormalNoise::parse(&v, 2345).unwrap();
            at.map(|[x, y, z]| n.get(x, y, z).to_bits())
        };
        let plain = json!({ "base_amplitude": 0.955388882960065, "base_octave": 0 });
        assert_eq!(bits(plain), [0xbe56ed18, 0x3ebeb251, 0x3c02b3e0, 0xbde08b52]);
        let three = json!({ "base_octave": -3, "octave_count": 3, "amplitude_modifiers": [1.0, 0.0, 2.0] });
        assert_eq!(bits(three), [0x3ea23e66, 0xbe1efe6e, 0x3ded114c, 0x3df44c52]);
    }
}

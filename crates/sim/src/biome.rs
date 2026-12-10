//! The biome, as far as the weather reads it: `Biome`'s climate (`ClimateSettings`), its
//! temperature at a position (`getTemperature`, with the height adjustment and the frozen
//! temperature modifier and their noises), and what that makes of rain and snow
//! (`getPrecipitationAt`, `shouldFreeze`, `shouldSnow`).
//!
//! The simulator has no biomes: one climate holds everywhere, the [`Rules::biome`] setting, as
//! [`Rules::increased_fire_burnout`] stands for the rest of the biome. It is plains' by default
//! (`OverworldBiomes.plains`: precipitation, temperature 0.8, no modifier), where it rains but
//! never snows or freezes within the build height. Set it to a snowy biome's climate (snowy
//! plains: temperature 0.0) for snow and ice, or to a desert's (no precipitation) for none.
//!
//! [`Rules::biome`]: crate::Rules::biome
//! [`Rules::increased_fire_burnout`]: crate::Rules::increased_fire_burnout

use crate::Sim;
use crate::random::LegacyRandom;
use crate::world::{MAX_Y, MIN_Y};
use rdk_core::{Dir, Pos};
use serde::Serialize;
use std::sync::OnceLock;

/// The overworld's sea level (`NoiseGeneratorSettings.overworld`'s `seaLevel`), which
/// `Level.getSeaLevel` gives.
pub(crate) const SEA_LEVEL: i32 = 63;

/// `Biome.TemperatureModifier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TemperatureModifier {
    /// `NONE`: the base temperature.
    None,
    /// `FROZEN` (frozen oceans): 0.2 in patches the noises draw, else the base temperature.
    Frozen,
}

/// `Biome.ClimateSettings`, without `downfall`, which only colours grass and leaves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Climate {
    /// `has_precipitation`: whether it rains or snows at all.
    pub has_precipitation: bool,
    /// `temperature`: the base temperature; under 0.15 it snows instead of raining.
    pub temperature: f32,
    /// `temperature_modifier`.
    pub temperature_modifier: TemperatureModifier,
}

impl Default for Climate {
    /// Plains' (`OverworldBiomes.plains(false, false, false)`).
    fn default() -> Climate {
        Climate { has_precipitation: true, temperature: 0.8, temperature_modifier: TemperatureModifier::None }
    }
}

/// `Biome.Precipitation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Precipitation {
    None,
    Rain,
    Snow,
}

// Noise.

/// `GradientNoise.GRADIENT`: the first twelve are the ones `SimplexNoise` reads.
const GRADIENT: [[i32; 3]; 12] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
];

/// `Mth.floor(double)`.
fn floor(v: f64) -> i32 {
    let i = v as i32;
    if v < i as f64 { i - 1 } else { i }
}

/// `SimplexNoise`, in two dimensions.
pub(crate) struct Simplex {
    perms: [u8; 256],
    offset_x: f64,
    offset_y: f64,
}

impl Simplex {
    /// `new SimplexNoise(random, discardNoiseOffset)` (`GradientNoise`'s constructor): the three
    /// offsets, each a `nextDouble()` (scaled by nothing when discarded), then the permutation.
    pub(crate) fn new(random: &mut LegacyRandom, discard_noise_offset: bool) -> Simplex {
        let scale = if discard_noise_offset { 0.0 } else { 256.0 };
        let offset_x = random.next_double() * scale;
        let offset_y = random.next_double() * scale;
        let _offset_z = random.next_double() * scale;
        let mut perms = [0u8; 256];
        for (i, p) in perms.iter_mut().enumerate() {
            *p = i as u8;
        }
        for i in 0..256 {
            let offset = random.next_int(256 - i as i32) as usize;
            perms.swap(i, offset + i);
        }
        Simplex { perms, offset_x, offset_y }
    }

    /// `GradientNoise.permute`.
    fn permute(&self, x: i32) -> i32 {
        self.perms[(x & 0xFF) as usize] as i32
    }

    /// `getCornerNoise3D` with `z` 0.
    fn corner(index: i32, x: f64, y: f64, base: f64) -> f64 {
        let mut t0 = base - x * x - y * y;
        if t0 < 0.0 {
            0.0
        } else {
            t0 *= t0;
            let g = GRADIENT[index as usize];
            t0 * t0 * (g[0] as f64 * x + g[1] as f64 * y)
        }
    }

    /// `SimplexNoise.get(x, y)`.
    pub(crate) fn get(&self, x_in: f64, y_in: f64) -> f32 {
        let sqrt3 = 3.0f64.sqrt();
        let f2 = 0.5 * (sqrt3 - 1.0);
        let g2 = (3.0 - sqrt3) / 6.0;
        let xin = x_in + self.offset_x;
        let yin = y_in + self.offset_y;
        let s = (xin + yin) * f2;
        let i = floor(xin + s);
        let j = floor(yin + s);
        let t = (i + j) as f64 * g2;
        let x0 = xin - (i as f64 - t);
        let y0 = yin - (j as f64 - t);
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let x1 = x0 - i1 as f64 + g2;
        let y1 = y0 - j1 as f64 + g2;
        let x2 = x0 - 1.0 + 2.0 * g2;
        let y2 = y0 - 1.0 + 2.0 * g2;
        let ii = i & 0xFF;
        let jj = j & 0xFF;
        let gi0 = self.permute(ii + self.permute(jj)) % 12;
        let gi1 = self.permute(ii + i1 + self.permute(jj + j1)) % 12;
        let gi2 = self.permute(ii + 1 + self.permute(jj + 1)) % 12;
        let n0 = Self::corner(gi0, x0, y0, 0.5);
        let n1 = Self::corner(gi1, x1, y1, 0.5);
        let n2 = Self::corner(gi2, x2, y2, 0.5);
        (70.0 * (n0 + n1 + n2)) as f32
    }
}

/// `Biome`'s noises, made once as its static fields are.
struct Noises {
    /// `TEMPERATURE_NOISE`: `new SimplexNoise(new WorldgenRandom(new LegacyRandomSource(1234L)), true)`.
    temperature: Simplex,
    /// `FROZEN_TEMPERATURE_NOISE`: a `NoiseStack` of three, from one generator seeded 3456, by
    /// frequency and amplitude.
    frozen: [(Simplex, f64, f32); 3],
    /// `BIOME_INFO_NOISE`: seeded 2345.
    info: Simplex,
}

fn noises() -> &'static Noises {
    static NOISES: OnceLock<Noises> = OnceLock::new();
    NOISES.get_or_init(|| {
        // `WorldgenRandom` draws its bits from the `LegacyRandomSource` it wraps.
        let temperature = Simplex::new(&mut LegacyRandom::new(1234), true);
        let mut r = LegacyRandom::new(3456);
        let a = Simplex::new(&mut r, true);
        let b = Simplex::new(&mut r, true);
        let c = Simplex::new(&mut r, true);
        let frozen = [(a, 1.0, 0.14285715f32), (b, 0.5, 0.2857143f32), (c, 0.25, 0.5714286f32)];
        let info = Simplex::new(&mut LegacyRandom::new(2345), true);
        Noises { temperature, frozen, info }
    })
}

/// `Biome.TEMPERATURE_NOISE.get(x, y)`.
pub(crate) fn temperature_noise(x: f64, y: f64) -> f32 {
    noises().temperature.get(x, y)
}

/// `Biome.FROZEN_TEMPERATURE_NOISE.get(x, y)`: `NoiseStack.get`.
pub(crate) fn frozen_temperature_noise(x: f64, y: f64) -> f32 {
    let mut value = 0.0f32;
    for (noise, frequency, amplitude) in &noises().frozen {
        value += amplitude * noise.get(x * frequency, y * frequency);
    }
    value
}

/// `Biome.BIOME_INFO_NOISE.get(x, y)`.
pub(crate) fn biome_info_noise(x: f64, y: f64) -> f32 {
    noises().info.get(x, y)
}

impl TemperatureModifier {
    /// `TemperatureModifier.modifyTemperature`.
    fn modify_temperature(self, pos: Pos, base: f32) -> f32 {
        match self {
            TemperatureModifier::None => base,
            TemperatureModifier::Frozen => {
                let large = (frozen_temperature_noise(pos.x as f64 * 0.05, pos.z as f64 * 0.05) * 7.0) as f64;
                let edge = biome_info_noise(pos.x as f64 * 0.2, pos.z as f64 * 0.2) as f64;
                let ice_patches = large + edge;
                if ice_patches < 0.3 {
                    let small = biome_info_noise(pos.x as f64 * 0.09, pos.z as f64 * 0.09) as f64;
                    if small < 0.8 {
                        return 0.2;
                    }
                }
                base
            }
        }
    }
}

impl Climate {
    /// `Biome.getHeightAdjustedTemperature`, which `getTemperature` only caches: above 17 over
    /// the sea it is colder the higher, by a noise.
    pub fn temperature_at(&self, pos: Pos) -> f32 {
        let adjusted = self.temperature_modifier.modify_temperature(pos, self.temperature);
        let snow_level = SEA_LEVEL + 17;
        if pos.y > snow_level {
            let v = temperature_noise((pos.x as f32 / 8.0) as f64, (pos.z as f32 / 8.0) as f64) * 8.0;
            adjusted - (v + pos.y as f32 - snow_level as f32) * 0.05 / 40.0
        } else {
            adjusted
        }
    }

    /// `Biome.warmEnoughToRain`.
    pub fn warm_enough_to_rain(&self, pos: Pos) -> bool {
        self.temperature_at(pos) >= 0.15
    }

    /// `Biome.coldEnoughToSnow`.
    pub fn cold_enough_to_snow(&self, pos: Pos) -> bool {
        !self.warm_enough_to_rain(pos)
    }

    /// `Biome.getPrecipitationAt`.
    pub fn precipitation_at(&self, pos: Pos) -> Precipitation {
        if !self.has_precipitation {
            Precipitation::None
        } else if self.cold_enough_to_snow(pos) {
            Precipitation::Snow
        } else {
            Precipitation::Rain
        }
    }
}

/// `LevelHeightAccessor.isInsideBuildHeight`.
fn inside_build_height(y: i32) -> bool {
    (MIN_Y..=MAX_Y).contains(&y)
}

impl Sim {
    /// The world's one climate, [`Rules::biome`](crate::Rules::biome).
    pub(crate) fn climate(&self) -> Climate {
        self.rules.biome
    }

    /// `Biome.shouldFreeze(level, pos)`: still water that is not surrounded by water on all four
    /// sides, in the dark (block light under 10) where it is cold enough to snow, turns to ice.
    pub(crate) fn biome_should_freeze(&self, pos: Pos, check_neighbors: bool) -> bool {
        if self.climate().warm_enough_to_rain(pos) {
            return false;
        }
        if inside_build_height(pos.y) && self.block_light(pos) < 10 {
            let s = self.get(pos);
            // `fluidState.is(Fluids.WATER)`: a source, and `instanceof LiquidBlock`: not waterlogged.
            let source_water = self.fluid(s).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water && f.source);
            if source_water && self.p.info(s).is_a("LiquidBlock") {
                if !check_neighbors {
                    return true;
                }
                // `isWaterAt`: any water fluid, flowing or held.
                let water = |p: Pos| self.fluid_at(p).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
                let surrounded = [Dir::West, Dir::East, Dir::North, Dir::South].iter().all(|&d| water(pos.offset(d)));
                if !surrounded {
                    return true;
                }
            }
        }
        false
    }

    /// `Biome.shouldSnow(level, pos)`: air or snow in the dark where it snows, that snow could
    /// stand on.
    pub(crate) fn biome_should_snow(&self, pos: Pos) -> bool {
        if self.climate().precipitation_at(pos) != Precipitation::Snow {
            return false;
        }
        if inside_build_height(pos.y) && self.block_light(pos) < 10 {
            let s = self.get(pos);
            let Some(snow) = self.p.data.block_index("minecraft:snow") else { return false };
            let snow = self.p.default_of(snow);
            if (self.is_air(s) || self.block(s) == self.block(snow))
                && self.class_can_survive(snow, pos).unwrap_or(true)
            {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the game's own classes: `new SimplexNoise(new WorldgenRandom(new
    /// LegacyRandomSource(seed)), true)` and the `NoiseStack` as `Biome`'s static fields build them,
    /// at (x, z): the bits of `TEMPERATURE_NOISE.get(x / 8.0F, z / 8.0F)`,
    /// `FROZEN_TEMPERATURE_NOISE.get(x * 0.05, z * 0.05)`, `BIOME_INFO_NOISE.get(x * 0.2, z * 0.2)`
    /// and `BIOME_INFO_NOISE.get(x * 0.09, z * 0.09)`.
    #[rustfmt::skip]
    const ROWS: &[(i32, i32, u32, u32, u32, u32)] = &[
        (0, 7, 0xbe7e9b7f, 0x3d9a77ba, 0xbe815c0e, 0xbec15c11),
        (1, 2, 0xbf5b620b, 0x3df40f58, 0xbd633f10, 0x3e8e0b40),
        (17, -3, 0x3d4c75bf, 0x3f155a13, 0x3eb6a737, 0x3e2c401f),
        (-33, 40, 0x3f580c3b, 0xbea2b2fb, 0xbe2c216d, 0xbf01873c),
        (1000, -77, 0xbe8309f5, 0xbe1d4230, 0xbdcd6af7, 0x3dd9fc24),
        (-12345, 6789, 0xbedbc560, 0xbe349962, 0xbf20e7c5, 0x3e7a26bd),
        (5, 5, 0x3e4dd223, 0x3ea4b1d4, 0x3eedfddd, 0xbed8d30e),
        (-1, -1, 0x3f57317f, 0xbdbd2890, 0xbec20892, 0xbeb0b55b),
    ];

    #[test]
    fn the_noises_match_the_game() {
        for &(x, z, t, f, i, i9) in ROWS {
            let got = (
                temperature_noise((x as f32 / 8.0) as f64, (z as f32 / 8.0) as f64).to_bits(),
                frozen_temperature_noise(x as f64 * 0.05, z as f64 * 0.05).to_bits(),
                biome_info_noise(x as f64 * 0.2, z as f64 * 0.2).to_bits(),
                biome_info_noise(x as f64 * 0.09, z as f64 * 0.09).to_bits(),
            );
            assert_eq!(got, (t, f, i, i9), "at {x}, {z}");
        }
    }
}

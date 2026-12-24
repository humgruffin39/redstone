//! Every chunk the simulator holds blocks in gets thunder and precipitation, in the order of their
//! coordinates. The game shuffles the chunks near players, which needs
//! [`Rules::chunks`](crate::Rules::chunks) to say which chunks tick.

use crate::Sim;
use crate::biome::Precipitation;
use crate::entity::cell;
use crate::level::flag;
use crate::mob::MobOptions;
use crate::vibration::{Context, GameEvent};
use rdk_core::Pos;
use rdk_core::data::{StateId, flags};

const RAIN_DELAY: (i32, i32) = (12000, 180000);
const RAIN_DURATION: (i32, i32) = (12000, 24000);
const THUNDER_DELAY: (i32, i32) = (12000, 180000);
const THUNDER_DURATION: (i32, i32) = (3600, 15600);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weather {
    /// Ticks left of what `/weather clear` asked for.
    pub clear_weather_time: i32,
    /// Ticks until it starts or stops raining.
    pub rain_time: i32,
    /// Ticks until thunder starts or stops.
    pub thunder_time: i32,
    /// What the rain level moves toward.
    pub raining: bool,
    /// What the thunder level moves toward.
    pub thundering: bool,
    /// The levels go from 0 to 1, by a hundredth a tick.
    pub o_rain_level: f32,
    pub rain_level: f32,
    pub o_thunder_level: f32,
    pub thunder_level: f32,
}

impl Weather {
    /// Exchanges what the server's levels share.
    pub(crate) fn swap_data(&mut self, o: &mut Weather) {
        std::mem::swap(&mut self.clear_weather_time, &mut o.clear_weather_time);
        std::mem::swap(&mut self.rain_time, &mut o.rain_time);
        std::mem::swap(&mut self.thunder_time, &mut o.thunder_time);
        std::mem::swap(&mut self.raining, &mut o.raining);
        std::mem::swap(&mut self.thundering, &mut o.thundering);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forecast {
    Clear,
    Rain,
    Thunder,
}

fn lerp(alpha: f32, p0: f32, p1: f32) -> f32 {
    p0 + alpha * (p1 - p0)
}

impl Sim {
    pub fn weather(&self) -> &Weather {
        &self.weather
    }

    /// Acts as if the world had been saved with this `WeatherData` and loaded.
    pub fn load_weather(
        &mut self,
        clear_weather_time: i32,
        rain_time: i32,
        thunder_time: i32,
        raining: bool,
        thundering: bool,
    ) {
        self.weather =
            Weather { clear_weather_time, rain_time, thunder_time, raining, thundering, ..Weather::default() };
        if raining {
            self.weather.rain_level = 1.0;
            self.weather.o_rain_level = 1.0;
            if thundering {
                self.weather.thunder_level = 1.0;
                self.weather.o_thunder_level = 1.0;
            }
        }
        self.refresh_sky();
    }

    /// `/weather`. Without a duration, one is drawn from the level's generator. Returns the
    /// duration given, or -1, as the command does.
    pub fn set_weather(&mut self, forecast: Forecast, duration: Option<i32>) -> i32 {
        let provider = match forecast {
            Forecast::Clear => RAIN_DELAY,
            Forecast::Rain => RAIN_DURATION,
            Forecast::Thunder => THUNDER_DURATION,
        };
        let d = duration.unwrap_or_else(|| self.random.next_int_between(provider.0, provider.1));
        let (clear, time, raining, thundering) = match forecast {
            Forecast::Clear => (d, 0, false, false),
            Forecast::Rain => (0, d, true, false),
            Forecast::Thunder => (0, d, true, true),
        };
        let w = &mut self.weather;
        w.clear_weather_time = clear;
        w.rain_time = time;
        w.thunder_time = time;
        w.raining = raining;
        w.thundering = thundering;
        duration.unwrap_or(-1)
    }

    pub fn reset_weather_cycle(&mut self) {
        let w = &mut self.weather;
        w.rain_time = 0;
        w.raining = false;
        w.thunder_time = 0;
        w.thundering = false;
    }

    pub fn set_rain_level(&mut self, level: f32) {
        let v = level.clamp(0.0, 1.0);
        self.weather.o_rain_level = v;
        self.weather.rain_level = v;
        self.refresh_sky();
    }

    pub fn set_thunder_level(&mut self, level: f32) {
        let v = level.clamp(0.0, 1.0);
        self.weather.o_thunder_level = v;
        self.weather.thunder_level = v;
        self.refresh_sky();
    }

    pub fn rain_level(&self, a: f32) -> f32 {
        lerp(a, self.weather.o_rain_level, self.weather.rain_level)
    }

    pub fn thunder_level(&self, a: f32) -> f32 {
        lerp(a, self.weather.o_thunder_level, self.weather.thunder_level) * self.rain_level(a)
    }

    pub fn is_raining(&self) -> bool {
        self.dimension().can_have_weather() && self.rain_level(1.0) as f64 > 0.2
    }

    pub fn is_thundering(&self) -> bool {
        self.dimension().can_have_weather() && self.thunder_level(1.0) as f64 > 0.9
    }

    pub fn precipitation_at(&self, pos: Pos) -> Precipitation {
        if !self.is_raining() || !self.can_see_sky(pos) || self.heightmap_motion_blocking(pos.x, pos.z) > pos.y {
            Precipitation::None
        } else {
            self.climate().precipitation_at(pos, self.sea_level())
        }
    }

    pub fn is_raining_at(&self, pos: Pos) -> bool {
        self.precipitation_at(pos) == Precipitation::Rain
    }

    pub(crate) fn weather_access(&self) -> crate::time::Weather {
        crate::time::Weather { rain_level: self.rain_level(1.0), thunder_level: self.thunder_level(1.0) }
    }

    /// One above the highest block that meets the predicate, or the bottom of the world. Sections
    /// the simulator does not hold are air.
    fn heightmap(&self, x: i32, z: i32, meets: impl Fn(&Sim, StateId) -> bool) -> i32 {
        let (cx, cz) = (x >> 4, z >> 4);
        if !self.chunks.has((cx, cz)) {
            return self.min_y();
        }
        for sy in (self.min_y() >> 4..=self.max_y() >> 4).rev() {
            if !self.world.section_stored((cx, sy, cz)) {
                continue;
            }
            for y in (sy * 16..sy * 16 + 16).rev() {
                if meets(self, self.get(Pos::new(x, y, z))) {
                    return y + 1;
                }
            }
        }
        self.min_y()
    }

    pub(crate) fn heightmap_motion_blocking(&self, x: i32, z: i32) -> i32 {
        self.heightmap(x, z, |sim, s| {
            let id = &sim.p.info(s).id;
            let blocks =
                sim.p.has_flag(s, flags::SOLID) && id != "minecraft:cobweb" && id != "minecraft:bamboo_sapling";
            blocks || sim.fluid(s).is_some()
        })
    }

    pub(crate) fn heightmap_ocean_floor(&self, x: i32, z: i32) -> i32 {
        self.heightmap(x, z, |sim, s| {
            let id = &sim.p.info(s).id;
            sim.p.has_flag(s, flags::SOLID) && id != "minecraft:cobweb" && id != "minecraft:bamboo_sapling"
        })
    }

    pub(crate) fn heightmap_world_surface(&self, x: i32, z: i32) -> i32 {
        self.heightmap(x, z, |sim, s| !sim.is_air(s))
    }

    pub(crate) fn advance_weather_cycle(&mut self) {
        if !self.dimension().can_have_weather() {
            return;
        }
        if self.rules.advance_weather {
            let w = &self.weather;
            let mut clear_weather_time = w.clear_weather_time;
            let mut thunder_time = w.thunder_time;
            let mut rain_time = w.rain_time;
            let mut thundering = w.thundering;
            let mut raining = w.raining;
            if clear_weather_time > 0 {
                clear_weather_time -= 1;
                thunder_time = if thundering { 0 } else { 1 };
                rain_time = if raining { 0 } else { 1 };
                thundering = false;
                raining = false;
            } else {
                if thunder_time > 0 {
                    thunder_time -= 1;
                    if thunder_time == 0 {
                        thundering = !thundering;
                    }
                } else if thundering {
                    thunder_time = self.random.next_int_between(THUNDER_DURATION.0, THUNDER_DURATION.1);
                } else {
                    thunder_time = self.random.next_int_between(THUNDER_DELAY.0, THUNDER_DELAY.1);
                }
                if rain_time > 0 {
                    rain_time -= 1;
                    if rain_time == 0 {
                        raining = !raining;
                    }
                } else if raining {
                    rain_time = self.random.next_int_between(RAIN_DURATION.0, RAIN_DURATION.1);
                } else {
                    rain_time = self.random.next_int_between(RAIN_DELAY.0, RAIN_DELAY.1);
                }
            }
            let w = &mut self.weather;
            w.thunder_time = thunder_time;
            w.rain_time = rain_time;
            w.clear_weather_time = clear_weather_time;
            w.thundering = thundering;
            w.raining = raining;
        }
        let w = &mut self.weather;
        w.o_thunder_level = w.thunder_level;
        w.thunder_level += if w.thundering { 0.01 } else { -0.01 };
        w.thunder_level = w.thunder_level.clamp(0.0, 1.0);
        w.o_rain_level = w.rain_level;
        w.rain_level += if w.raining { 0.01 } else { -0.01 };
        w.rain_level = w.rain_level.clamp(0.0, 1.0);
    }

    pub(crate) fn tick_thunder(&mut self, cx: i32, cz: i32) {
        let raining = self.is_raining();
        let (min_x, min_z) = (cx * 16, cz * 16);
        if !(raining && self.is_thundering() && self.random.next_int(100000) == 0) {
            return;
        }
        let (x, y, z) = self.tick_positions.next(min_x, 0, min_z, 15);
        self.thunder_strike(Pos::new(x, y, z));
    }

    /// The rest of `ServerLevel.tickThunder`, once it has drawn lightning at `pos`. Returns the
    /// bolt.
    pub fn thunder_strike(&mut self, pos: Pos) -> Option<u64> {
        let pos = self.find_lightning_target_around(pos);
        if !self.is_raining_at(pos) {
            return None;
        }
        self.chance(pos, "lightning struck in a thunderstorm, by chance");
        let is_trap = self.rule_on("spawn_mobs", true)
            && {
                let difficulty = self.effective_difficulty(pos);
                // Drawn even above a lightning rod.
                self.random.next_double() < difficulty as f64 * 0.01
            }
            && !self.p.info(self.get(pos.below())).has_tag("minecraft:lightning_rods");
        if is_trap {
            self.spawn_trap_horse(pos);
        }
        let at = [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5];
        Some(self.summon_lightning(at, is_trap))
    }

    /// The horse stands at the corner of the block and gets no `finalizeSpawn`.
    fn spawn_trap_horse(&mut self, pos: Pos) {
        let opts = MobOptions { reason: None, age: Some(0), ..MobOptions::default() };
        let at = [pos.x as f64, pos.y as f64, pos.z as f64];
        let Some(uid) = self.summon_mob("minecraft:skeleton_horse", at, &opts) else {
            self.note(pos, "a skeleton horse trap spawns here, which the simulator cannot make");
            return;
        };
        let Some(i) = self.index_of(uid) else { return };
        let kind = self.mob_kind(i);
        if !kind.set_trap(self, i) {
            self.note(pos, "the skeleton horse here is a trap, which the simulator does not copy");
        }
    }

    pub fn find_lightning_target_around(&mut self, pos: Pos) -> Pos {
        let mut center = Pos::new(pos.x, self.heightmap_motion_blocking(pos.x, pos.z), pos.z);
        if let Some(rod) = self.find_lightning_rod(center) {
            return rod;
        }
        // The full blocks of the column up to one above the world, inflated by 3.
        let top = (self.max_y() + 1).max(center.y);
        let bottom = (self.max_y() + 1).min(center.y);
        let area = [
            center.x as f64 - 3.0,
            bottom as f64 - 3.0,
            center.z as f64 - 3.0,
            center.x as f64 + 4.0,
            top as f64 + 4.0,
            center.z as f64 + 4.0,
        ];
        let found: Vec<usize> = self
            .entities_in(&area, |_| true)
            .into_iter()
            .filter(|&j| self.is_living(j) && self.is_alive(j) && self.can_see_sky(self.entities[j].block_pos()))
            .collect();
        if !found.is_empty() {
            let k = self.random.next_int(found.len() as i32) as usize;
            self.chance(center, "lightning picks one of the living entities under the sky by chance");
            return self.entities[found[k]].block_pos();
        }
        if center.y == self.min_y() - 1 {
            center = Pos::new(center.x, center.y + 2, center.z);
        }
        center
    }

    /// Rods equally near are in the order of the game's point of interest manager, but only down to
    /// the section.
    fn find_lightning_rod(&mut self, center: Pos) -> Option<Pos> {
        const RADIUS: i32 = 128;
        let mut rods: Vec<Pos> = self
            .world
            .iter()
            .filter(|&(_, s)| self.p.info(s).is_a("LightningRodBlock"))
            .map(|(p, _)| p)
            .filter(|p| {
                let (dx, dy, dz) = ((p.x - center.x) as i64, (p.y - center.y) as i64, (p.z - center.z) as i64);
                (p.x - center.x).abs() <= RADIUS
                    && (p.z - center.z).abs() <= RADIUS
                    && dx * dx + dy * dy + dz * dz <= (RADIUS * RADIUS) as i64
                    && p.y == self.heightmap_world_surface(p.x, p.z) - 1
            })
            .collect();
        // `ChunkPos.rangeClosed`: rows of z, each along x; then sections upward.
        rods.sort_by_key(|p| (p.z >> 4, p.x >> 4, p.y >> 4, p.y, p.z, p.x));
        let dist = |p: &Pos| {
            let (dx, dy, dz) = ((p.x - center.x) as i64, (p.y - center.y) as i64, (p.z - center.z) as i64);
            dx * dx + dy * dy + dz * dz
        };
        let best = rods.iter().map(dist).min()?;
        let nearest: Vec<Pos> = rods.iter().copied().filter(|p| dist(p) == best).collect();
        let first = nearest[0];
        if nearest
            .iter()
            .any(|p| (p.x >> 4, p.y >> 4, p.z >> 4) == (first.x >> 4, first.y >> 4, first.z >> 4) && *p != first)
        {
            self.note(first, "lightning picks among lightning rods equally near in an order the simulator cannot know");
        }
        Some(first.above())
    }

    pub fn tick_precipitation(&mut self, pos: Pos) {
        let top = Pos::new(pos.x, self.heightmap_motion_blocking(pos.x, pos.z), pos.z);
        let below = top.below();
        let climate = self.climate();
        if self.biome_should_freeze(below, true)
            && let Some(ice) = self.p.data.block_index("minecraft:ice")
        {
            self.chance(below, "water froze to ice in the cold");
            self.set_block(below, self.p.default_of(ice), flag::ALL);
        }
        if !self.is_raining() {
            return;
        }
        let max_height = self.rules.max_snow_accumulation_height;
        if max_height > 0 && self.biome_should_snow(top) {
            let s = self.get(top);
            let Some(snow) = self.p.data.block_index("minecraft:snow") else { return };
            if self.block(s) == snow {
                let layers = self.p.data.get(s, "layers").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
                if layers < max_height.min(8) {
                    let new = self.p.data.with(s, "layers", &(layers + 1).to_string());
                    self.chance(top, "snow built up in the snowfall");
                    self.push_entities_up(s, new, top);
                    self.set_block(top, new, flag::ALL);
                }
            } else {
                self.chance(top, "snow fell");
                self.set_block(top, self.p.default_of(snow), flag::ALL);
            }
        }
        let precipitation = climate.precipitation_at(below, self.sea_level());
        if precipitation != Precipitation::None {
            let s = self.get(below);
            self.handle_precipitation(s, below, precipitation);
        }
    }

    fn handle_precipitation(&mut self, s: StateId, pos: Pos, precipitation: Precipitation) {
        let p = self.p.clone();
        let info = p.info(s);
        match info.declarer("handlePrecipitation") {
            Some("CauldronBlock") => {
                if !self.should_handle_precipitation(precipitation) {
                    return;
                }
                let id = if precipitation == Precipitation::Rain {
                    "minecraft:water_cauldron"
                } else {
                    "minecraft:powder_snow_cauldron"
                };
                let Some(b) = self.p.data.block_index(id) else { return };
                self.chance(pos, "a cauldron caught the rain or snow, by chance");
                self.set_block(pos, self.p.default_of(b), flag::ALL);
                self.game_event_at(GameEvent::BlockChange, pos, Context::default());
            }
            Some("LayeredCauldronBlock") => {
                let handled = self.should_handle_precipitation(precipitation);
                let level = self.p.data.get(s, "level").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
                let own = match info.fields.get("precipitationType").and_then(|v| v.as_str()) {
                    Some("rain") => Precipitation::Rain,
                    Some("snow") => Precipitation::Snow,
                    _ => Precipitation::None,
                };
                if handled && level != 3 && precipitation == own {
                    let new = self.p.data.with(s, "level", &(level + 1).to_string());
                    self.chance(pos, "a cauldron caught the rain or snow, by chance");
                    self.set_block(pos, new, flag::ALL);
                    self.game_event_at(GameEvent::BlockChange, pos, Context::state(new));
                }
            }
            _ => {}
        }
    }

    fn should_handle_precipitation(&mut self, precipitation: Precipitation) -> bool {
        match precipitation {
            Precipitation::Rain => self.random.next_float() < 0.05,
            Precipitation::Snow => self.random.next_float() < 0.1,
            Precipitation::None => false,
        }
    }

    pub(crate) fn is_in_rain(&self, i: usize) -> bool {
        if !self.is_raining() {
            return false;
        }
        let e = &self.entities[i];
        let pos = e.block_pos();
        let top = Pos::new(pos.x, cell(e.aabb()[4]), pos.z);
        self.is_raining_at(pos) || self.is_raining_at(top)
    }

    pub(crate) fn is_in_water_or_rain(&self, i: usize) -> bool {
        self.is_in_water(i) || self.is_in_rain(i)
    }

    pub(crate) fn is_near_rain(&self, pos: Pos) -> bool {
        use rdk_core::Dir;
        self.is_raining_at(pos)
            || [Dir::West, Dir::East, Dir::North, Dir::South].iter().any(|&d| self.is_raining_at(pos.offset(d)))
    }
}

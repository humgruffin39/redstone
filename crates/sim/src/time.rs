//! The time of day: the overworld clock
//! (`ServerClockManager`), the environment attributes that follow it (`EnvironmentAttributeSystem`
//! with `Timelines.OVERWORLD_DAY`), the sky darkness (`Level.updateSkyBrightness`), and the blocks
//! that read them: the daylight detector and the creaking heart.
//!
//! # Where it runs in a tick
//!
//! `MinecraftServer.tickChildren` ticks the clocks (`ServerClockManager.tick`) before it ticks the
//! levels. `ServerLevel.tick` then empties the attribute cache (`invalidateTickCache`), runs
//! `updateSkyBrightness` and only then advances the game time (`tickTime`) and runs block ticks,
//! fluid ticks, random ticks, block events, entities and block entities. [`Sim::tick`] runs
//! [`Sim::tick_clocks`] and [`Sim::begin_level_tick`] at that place.
//!
//! # Where the values come from
//!
//! Timelines and dimension types are data registries. The josanism server runs no data packs, so
//! the vanilla definitions apply; they are copied here from `Timelines.bootstrap` and
//! `DimensionTypes.bootstrap` rather than dumped. Of the overworld's timelines (the tag
//! `in_overworld`: `villager_schedule`, `day`, `moon` and `early_game`) only `day` has tracks for
//! the attributes copied here, and the overworld dimension type sets none of them. No vanilla
//! biome sets them either, so none is affected by position and each is read as
//! `getDimensionValue`. The Nether and the End have only `villager_schedule` of them and no weather
//! layer. The weather layer (`WeatherAttributes`) reads the level's rain and thunder
//! levels, which [`weather`](crate::weather) keeps; it darkens the sky and keeps bees in.

use crate::Sim;
use crate::mob::brain::{Activity, Schedule};
use crate::blocks::P;
use crate::dimension::Dimension;
use crate::level::flag;
use rdk_core::Pos;
use rdk_core::data::StateId;
use std::cell::Cell;
use std::f64::consts::PI;

/// `ServerClockManager.ServerClockInstance` of the overworld clock (`WorldClocks.OVERWORLD`).
/// A new world's clock starts at 0 (`PackedClockStates.EMPTY`), with rate 1 and not paused.
#[derive(Clone, Debug)]
pub(crate) struct Clock {
    pub(crate) total_ticks: i64,
    partial_tick: f32,
    pub(crate) rate: f32,
    pub(crate) paused: bool,
}

/// `WorldClocks`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WorldClock {
    Overworld,
    TheEnd,
}

impl WorldClock {
    pub(crate) fn id(self) -> &'static str {
        match self {
            WorldClock::Overworld => "minecraft:overworld",
            WorldClock::TheEnd => "minecraft:the_end",
        }
    }

    pub(crate) fn by_id(id: &str) -> Option<WorldClock> {
        [WorldClock::Overworld, WorldClock::TheEnd].into_iter().find(|c| c.id() == id)
    }
}

impl Default for Clock {
    fn default() -> Clock {
        Clock { total_ticks: 0, partial_tick: 0.0, rate: 1.0, paused: false }
    }
}

impl Clock {
    /// `ServerClockInstance.tick`.
    fn tick(&mut self) {
        if !self.paused {
            self.partial_tick += self.rate;
            let full_ticks = mth_floor(self.partial_tick);
            self.partial_tick -= full_ticks as f32;
            self.total_ticks += full_ticks as i64;
        }
    }
}

/// `Mth.floor(float)`.
fn mth_floor(v: f32) -> i32 {
    let i = v as i32;
    if v < i as f32 { i - 1 } else { i }
}

/// `Mth.cos`: the game's 65536-entry sine table.
fn mth_cos(x: f64) -> f32 {
    const SCALE: f64 = 10430.378350470453;
    let i = ((x * SCALE + 16384.0) as i64 & 65535) as f64;
    (i / SCALE).sin() as f32
}

/// `Math.round(float)`: the nearest int, halves up.
fn java_round(x: f32) -> i32 {
    if x.is_nan() { 0 } else { (x as f64 + 0.5).floor() as i32 }
}

/// `Math.min(float, float)`, which keeps NaN.
fn java_min(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        a
    } else if a == 0.0 && b == 0.0 && b.is_sign_negative() {
        b
    } else if a <= b {
        a
    } else {
        b
    }
}

/// `Math.max(float, float)`, which keeps NaN.
fn java_max(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        a
    } else if a == 0.0 && b == 0.0 && a.is_sign_negative() {
        b
    } else if a >= b {
        a
    } else {
        b
    }
}

/// `Mth.lerp(float, float, float)`.
fn lerp(alpha: f32, p0: f32, p1: f32) -> f32 {
    p0 + alpha * (p1 - p0)
}

// Easing.

/// `EasingType.CubicBezier.CubicCurve`.
#[derive(Clone, Copy, Debug)]
struct CubicCurve {
    a: f32,
    b: f32,
    c: f32,
}

impl CubicCurve {
    /// `CubicBezier.curveFromControls`.
    fn from_controls(v1: f32, v2: f32) -> CubicCurve {
        CubicCurve { a: 3.0 * v1 - 3.0 * v2 + 1.0, b: -6.0 * v1 + 3.0 * v2, c: 3.0 * v1 }
    }

    /// `CubicCurve.sample`.
    fn sample(self, t: f32) -> f32 {
        ((self.a * t + self.b) * t + self.c) * t
    }

    /// `CubicCurve.sampleGradient`.
    fn sample_gradient(self, t: f32) -> f32 {
        (3.0 * self.a * t + 2.0 * self.b) * t + self.c
    }
}

/// `EasingType`: the ones the copied tracks use.
#[derive(Clone, Copy, Debug)]
enum Easing {
    /// `EasingType.CONSTANT`.
    Constant,
    /// `EasingType.LINEAR`.
    Linear,
    /// `EasingType.CubicBezier`.
    CubicBezier { x: CubicCurve, y: CubicCurve },
}

impl Easing {
    /// `EasingType.cubicBezier`.
    fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> Easing {
        Easing::CubicBezier { x: CubicCurve::from_controls(x1, x2), y: CubicCurve::from_controls(y1, y2) }
    }

    /// `EasingType.symmetricCubicBezier`.
    fn symmetric_cubic_bezier(x1: f32, y1: f32) -> Easing {
        Easing::cubic_bezier(x1, y1, 1.0 - x1, 1.0 - y1)
    }

    /// `EasingType.apply`.
    fn apply(self, x: f32) -> f32 {
        match self {
            Easing::Constant => 0.0,
            Easing::Linear => x,
            Easing::CubicBezier { x: xc, y: yc } => yc.sample(solve_t(xc, x)),
        }
    }
}

/// `CubicBezier.solveT`.
fn solve_t(x_curve: CubicCurve, x: f32) -> f32 {
    let mut t = x;
    for _ in 0..4 {
        let error = x_curve.sample(t) - x;
        if error.abs() < 1.0e-5 {
            return t;
        }
        let gradient = x_curve.sample_gradient(t);
        if gradient < 1.0e-5 {
            break;
        }
        t -= mth_clamp_f(error / gradient, -0.25, 0.25);
    }
    solve_t_bisect(x_curve, x, t)
}

/// `CubicBezier.solveTBisect`.
fn solve_t_bisect(x_curve: CubicCurve, x: f32, initial_t: f32) -> f32 {
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let mut t = initial_t;
    while t0 < t1 {
        let error = x_curve.sample(t) - x;
        if error.abs() < 1.0e-5 {
            return t;
        }
        if error < 0.0 {
            t0 = t;
        } else {
            t1 = t;
        }
        t = (t1 + t0) / 2.0;
    }
    t
}

/// `Mth.clamp(float, float, float)`.
fn mth_clamp_f(value: f32, min: f32, max: f32) -> f32 {
    if value < min { min } else { java_min(value, max) }
}

// Keyframe tracks.

/// `KeyframeTrackSampler.Segment`.
#[derive(Clone, Copy, Debug)]
struct Segment<T> {
    easing: Easing,
    from_value: T,
    from_ticks: i32,
    to_value: T,
    to_ticks: i32,
}

/// `KeyframeTrackSampler`, baked from a `KeyframeTrack` (its keyframes, as `Keyframe` pairs of
/// ticks and value, and its easing).
#[derive(Clone, Debug)]
struct TrackSampler<T> {
    period_ticks: Option<i32>,
    lerp: fn(f32, T, T) -> T,
    segments: Vec<Segment<T>>,
}

impl<T: Copy> TrackSampler<T> {
    /// `KeyframeTrack.Builder.build` with `validateKeyframes`, then `KeyframeTrack.bakeSampler`.
    fn new(keyframes: &[(i32, T)], easing: Easing, period_ticks: Option<i32>, lerp: fn(f32, T, T) -> T) -> Self {
        assert!(!keyframes.is_empty(), "Keyframes must not be empty");
        assert!(keyframes.windows(2).all(|w| w[0].0 <= w[1].0), "Keyframes must be ordered by ticks field");
        TrackSampler { period_ticks, lerp, segments: bake_segments(keyframes, easing, period_ticks) }
    }

    /// `KeyframeTrackSampler.sample`.
    fn sample(&self, ticks: i64) -> T {
        let sample_ticks = self.loop_ticks(ticks);
        let segment = self.segment_at(sample_ticks);
        if sample_ticks <= segment.from_ticks as i64 {
            segment.from_value
        } else if sample_ticks >= segment.to_ticks as i64 {
            segment.to_value
        } else {
            let alpha =
                (sample_ticks - segment.from_ticks as i64) as f32 / (segment.to_ticks - segment.from_ticks) as f32;
            let eased_alpha = segment.easing.apply(alpha);
            (self.lerp)(eased_alpha, segment.from_value, segment.to_value)
        }
    }

    /// `KeyframeTrackSampler.getSegmentAt`.
    fn segment_at(&self, current_ticks: i64) -> &Segment<T> {
        self.segments
            .iter()
            .find(|s| current_ticks < s.to_ticks as i64)
            .unwrap_or_else(|| self.segments.last().unwrap())
    }

    /// `KeyframeTrackSampler.loopTicks`.
    fn loop_ticks(&self, ticks: i64) -> i64 {
        match self.period_ticks {
            Some(p) => ticks.rem_euclid(p as i64),
            None => ticks,
        }
    }
}

/// `KeyframeTrackSampler.bakeSegments`, with `addSegmentsFromKeyframes`.
fn bake_segments<T: Copy>(keyframes: &[(i32, T)], easing: Easing, period_ticks: Option<i32>) -> Vec<Segment<T>> {
    let seg = |from: (i32, T), from_ticks: i32, to: (i32, T), to_ticks: i32| Segment {
        easing,
        from_value: from.1,
        from_ticks,
        to_value: to.1,
        to_ticks,
    };
    if keyframes.len() == 1 {
        let value = keyframes[0].1;
        return vec![Segment {
            easing: Easing::Constant,
            from_value: value,
            from_ticks: 0,
            to_value: value,
            to_ticks: 0,
        }];
    }
    let mut segments = Vec::new();
    let inner = |segments: &mut Vec<Segment<T>>| {
        for w in keyframes.windows(2) {
            segments.push(seg(w[0], w[0].0, w[1], w[1].0));
        }
    };
    match period_ticks {
        Some(period) => {
            let first = keyframes[0];
            let last = keyframes[keyframes.len() - 1];
            segments.push(seg(last, last.0 - period, first, first.0));
            inner(&mut segments);
            segments.push(seg(last, last.0, first, first.0 + period));
        }
        None => inner(&mut segments),
    }
    segments
}

// Environment attributes.

/// `TriState`, the value of `EnvironmentAttributes.EYEBLOSSOM_OPEN`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TriState {
    True,
    False,
    Default,
}

impl TriState {
    /// `TriState.toBoolean`.
    #[allow(dead_code)]
    pub(crate) fn to_boolean(self, default_value: bool) -> bool {
        match self {
            TriState::True => true,
            TriState::False => false,
            TriState::Default => default_value,
        }
    }
}

/// `AttributeTrackSampler`: a timeline's track for one attribute, with the argument it caches
/// for a tick.
#[derive(Clone, Debug)]
struct TrackLayer<T: Copy> {
    modifier: fn(T, T) -> T,
    argument_sampler: TrackSampler<T>,
    cached_tick_id: Cell<i32>,
    cached_argument: Cell<Option<T>>,
}

impl<T: Copy> TrackLayer<T> {
    /// `AttributeTrack.bakeSampler` of `Timeline.createTrackSampler`: the keyframe lerp is the
    /// modifier's `argumentKeyframeLerp`.
    fn new(modifier: fn(T, T) -> T, argument_sampler: TrackSampler<T>) -> Self {
        TrackLayer { modifier, argument_sampler, cached_tick_id: Cell::new(0), cached_argument: Cell::new(None) }
    }

    /// `AttributeTrackSampler.applyTimeBased`; `total_ticks` is the clock's.
    fn apply_time_based(&self, base_value: T, cache_tick_id: i32, total_ticks: i64) -> T {
        let argument = match self.cached_argument.get() {
            Some(a) if cache_tick_id == self.cached_tick_id.get() => a,
            _ => {
                self.cached_tick_id.set(cache_tick_id);
                let a = self.argument_sampler.sample(total_ticks);
                self.cached_argument.set(Some(a));
                a
            }
        };
        (self.modifier)(base_value, argument)
    }
}

/// The layer `WeatherAttributes.addLayer` adds for an attribute rain or thunder changes.
#[derive(Clone, Debug)]
struct WeatherLayer<T> {
    rain: Option<fn(T) -> T>,
    thunder: Option<fn(T) -> T>,
    /// The attribute type's `stateChangeLerp`.
    state_change_lerp: fn(f32, T, T) -> T,
}

impl<T: Copy> WeatherLayer<T> {
    /// The layer's `applyTimeBased`.
    fn apply(&self, mut result: T, weather: Weather) -> T {
        let thunder_level = weather.thunder_level;
        let rain_level = weather.rain_level - thunder_level;
        if let Some(rain) = self.rain
            && rain_level > 0.0
        {
            let rain_value = rain(result);
            result = (self.state_change_lerp)(rain_level, result, rain_value);
        }
        if let Some(thunder) = self.thunder
            && thunder_level > 0.0
        {
            let thunder_value = thunder(result);
            result = (self.state_change_lerp)(thunder_level, result, thunder_value);
        }
        result
    }
}

/// `WeatherAttributes.WeatherAccess`: `getRainLevel(1.0F)` and `getThunderLevel(1.0F)`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Weather {
    pub(crate) rain_level: f32,
    pub(crate) thunder_level: f32,
}

/// `EnvironmentAttributeLayer`: the time-based layers the copied attributes have.
#[derive(Clone, Debug)]
enum Layer<T: Copy> {
    Timeline(TrackLayer<T>),
    Weather(WeatherLayer<T>),
}

/// `EnvironmentAttributeSystem.ValueSampler` of an attribute no layer of which is positional.
#[derive(Clone, Debug)]
struct ValueSampler<T: Copy> {
    base_value: T,
    layers: Vec<Layer<T>>,
    /// `EnvironmentAttribute.sanitizeValue`, by the attribute's value range.
    sanitize: fn(T) -> T,
    cached_tick_value: Cell<Option<T>>,
    cache_tick_id: i32,
}

impl<T: Copy> ValueSampler<T> {
    fn new(default_value: T, layers: Vec<Layer<T>>, sanitize: fn(T) -> T) -> Self {
        ValueSampler {
            base_value: default_value,
            layers,
            sanitize,
            cached_tick_value: Cell::new(None),
            cache_tick_id: 0,
        }
    }

    /// `ValueSampler.invalidateTickCache`.
    fn invalidate_tick_cache(&mut self) {
        self.cached_tick_value.set(None);
        self.cache_tick_id += 1;
    }

    /// `ValueSampler.getDimensionValue`.
    fn dimension_value(&self, total_ticks: i64, weather: Weather) -> T {
        if let Some(v) = self.cached_tick_value.get() {
            return v;
        }
        let result = self.compute_value_not_positional(total_ticks, weather);
        self.cached_tick_value.set(Some(result));
        result
    }

    /// `ValueSampler.computeValueNotPositional`.
    fn compute_value_not_positional(&self, total_ticks: i64, weather: Weather) -> T {
        let mut result = self.base_value;
        for layer in &self.layers {
            result = match layer {
                Layer::Timeline(t) => t.apply_time_based(result, self.cache_tick_id, total_ticks),
                Layer::Weather(w) => w.apply(result, weather),
            };
        }
        (self.sanitize)(result)
    }
}

/// `AttributeRange.any().sanitize`.
fn any<T>(v: T) -> T {
    v
}

/// `AttributeRange.ofFloat(0, 15).sanitize`, the range of `SKY_LIGHT_LEVEL`.
fn sky_light_range(v: f32) -> f32 {
    float_range(v, 0.0, 15.0)
}

/// `AttributeRange.UNIT_FLOAT.sanitize`.
fn unit_float(v: f32) -> f32 {
    float_range(v, 0.0, 1.0)
}

/// `AttributeRange.ofFloat(min, max).sanitize`.
fn float_range(v: f32, min: f32, max: f32) -> f32 {
    if v >= min && v <= max { v } else { mth_clamp_f(v, min, max) }
}

/// `AttributeModifier.override()`.
fn override_modifier<T>(_subject: T, argument: T) -> T {
    argument
}

/// `FloatModifier.MULTIPLY`.
fn multiply(a: f32, b: f32) -> f32 {
    a * b
}

/// `FloatModifier.MAXIMUM`.
fn maximum(a: f32, b: f32) -> f32 {
    java_max(a, b)
}

/// `BooleanModifier.OR`.
fn or(subject: bool, argument: bool) -> bool {
    argument || subject
}

/// `LerpFunction.ofStep(0.0F)`: the state change lerp of attributes that are not interpolated
/// (`AttributeType.ofNotInterpolated`), which takes the new value at any level of rain.
fn step_zero<T>(alpha: f32, from: T, to: T) -> T {
    if alpha >= 0.0 { to } else { from }
}

/// `WeatherAttributes.RAIN` and `THUNDER` set `BEES_STAY_IN_HIVE`.
fn bees_stay_in(_v: bool) -> bool {
    true
}

/// `LerpFunction.ofStep(threshold)` with the threshold 1: the keyframe lerp of attributes that
/// are not interpolated (`AttributeType.ofNotInterpolated`) and `LerpFunction.ofConstant`.
fn step_one<T>(alpha: f32, from: T, to: T) -> T {
    if alpha >= 1.0 { to } else { from }
}

/// `WeatherAttributes.RAIN`'s modifier of `SKY_LIGHT_LEVEL`: `ALPHA_BLEND` to 4 by 0.3125.
fn rain_sky_light(v: f32) -> f32 {
    lerp(0.3125, v, 4.0)
}

/// `WeatherAttributes.THUNDER`'s modifier of `SKY_LIGHT_LEVEL`: `ALPHA_BLEND` to 4 by 0.52734375.
fn thunder_sky_light(v: f32) -> f32 {
    lerp(0.52734375, v, 4.0)
}

/// The world's `EnvironmentAttributeSystem` (`addDefaultLayers`), for the attributes copied.
#[derive(Clone, Debug)]
pub(crate) struct Env {
    /// `EnvironmentAttributes.SKY_LIGHT_LEVEL`.
    sky_light_level: ValueSampler<f32>,
    /// `EnvironmentAttributes.SUN_ANGLE`.
    sun_angle: ValueSampler<f32>,
    /// `EnvironmentAttributes.EYEBLOSSOM_OPEN`.
    eyeblossom_open: ValueSampler<TriState>,
    /// `EnvironmentAttributes.CREAKING_ACTIVE`.
    creaking_active: ValueSampler<bool>,
    bees_stay_in_hive: ValueSampler<bool>,
    /// `EnvironmentAttributes.MONSTERS_BURN`, which the weather leaves alone.
    monsters_burn: ValueSampler<bool>,
    /// `EnvironmentAttributes.TURTLE_EGG_HATCH_CHANCE`.
    turtle_egg_hatch_chance: ValueSampler<f32>,
    /// `EnvironmentAttributes.CAT_WAKING_UP_GIFT_CHANCE`.
    cat_waking_up_gift_chance: ValueSampler<f32>,
    /// `EnvironmentAttributes.VILLAGER_ACTIVITY` and `BABY_VILLAGER_ACTIVITY`.
    villager_activity: ValueSampler<Activity>,
    baby_villager_activity: ValueSampler<Activity>,
}

/// `Timelines.OVERWORLD_DAY`'s period.
const DAY_PERIOD: Option<i32> = Some(24000);

impl Env {
    /// The overworld's layers: `EnvironmentAttributes`' defaults; `DimensionTypes`' overworld
    /// sets none of these; `Timelines.OVERWORLD_DAY`'s tracks; the weather layer for the sky light.
    pub(crate) fn overworld() -> Env {
        let sky_angle_ease = Easing::symmetric_cubic_bezier(0.362, 0.241);
        let night_start = 12600;
        let night_end = 23401;
        let track = |m: fn(f32, f32) -> f32, keys: &[(i32, f32)], ease: Easing, lerp: fn(f32, f32, f32) -> f32| {
            Layer::Timeline(TrackLayer::new(m, TrackSampler::new(keys, ease, DAY_PERIOD, lerp)))
        };
        Env {
            sky_light_level: ValueSampler::new(
                15.0,
                vec![
                    track(
                        multiply,
                        &[(133, 1.0), (11867, 1.0), (13670, 0.26666668), (22330, 0.26666668)],
                        Easing::Linear,
                        lerp,
                    ),
                    Layer::Weather(WeatherLayer {
                        rain: Some(rain_sky_light),
                        thunder: Some(thunder_sky_light),
                        state_change_lerp: lerp,
                    }),
                ],
                sky_light_range,
            ),
            // `AttributeTypes.ANGLE_DEGREES`' keyframe lerp is `LerpFunction.ofFloat`.
            sun_angle: ValueSampler::new(
                0.0,
                vec![track(override_modifier, &[(6000, 360.0), (6000, 0.0)], sky_angle_ease, lerp)],
                any,
            ),
            eyeblossom_open: ValueSampler::new(
                TriState::Default,
                vec![Layer::Timeline(TrackLayer::new(
                    override_modifier,
                    TrackSampler::new(
                        &[(night_start, TriState::True), (night_end, TriState::False)],
                        Easing::Linear,
                        DAY_PERIOD,
                        step_one,
                    ),
                ))],
                any,
            ),
            creaking_active: ValueSampler::new(
                false,
                vec![Layer::Timeline(TrackLayer::new(
                    or,
                    TrackSampler::new(&[(night_start, true), (night_end, false)], Easing::Linear, DAY_PERIOD, step_one),
                ))],
                any,
            ),
            // Rain and thunder keep bees in too.
            bees_stay_in_hive: ValueSampler::new(
                false,
                vec![
                    Layer::Timeline(TrackLayer::new(
                        or,
                        TrackSampler::new(&[(12542, true), (23460, false)], Easing::Linear, DAY_PERIOD, step_one),
                    )),
                    Layer::Weather(WeatherLayer {
                        rain: Some(bees_stay_in),
                        thunder: Some(bees_stay_in),
                        state_change_lerp: step_zero,
                    }),
                ],
                any,
            ),
            monsters_burn: ValueSampler::new(
                false,
                vec![Layer::Timeline(TrackLayer::new(
                    or,
                    TrackSampler::new(&[(12542, false), (23460, true)], Easing::Linear, DAY_PERIOD, step_one),
                ))],
                any,
            ),
            turtle_egg_hatch_chance: ValueSampler::new(
                0.002,
                vec![track(maximum, &[(21062, 1.0), (21905, 0.002)], Easing::Constant, lerp)],
                unit_float,
            ),
            cat_waking_up_gift_chance: ValueSampler::new(
                0.0,
                vec![track(maximum, &[(362, 0.0), (23667, 0.7)], Easing::Constant, lerp)],
                unit_float,
            ),
            // `Timelines.VILLAGER_SCHEDULE`, on the overworld clock with a period of 24000.
            villager_activity: ValueSampler::new(
                Activity::Idle,
                vec![Layer::Timeline(TrackLayer::new(
                    override_modifier,
                    TrackSampler::new(
                        &[
                            (10, Activity::Idle),
                            (2000, Activity::Work),
                            (9000, Activity::Meet),
                            (11000, Activity::Idle),
                            (12000, Activity::Rest),
                        ],
                        Easing::Linear,
                        DAY_PERIOD,
                        step_one,
                    ),
                ))],
                any,
            ),
            baby_villager_activity: ValueSampler::new(
                Activity::Idle,
                vec![Layer::Timeline(TrackLayer::new(
                    override_modifier,
                    TrackSampler::new(
                        &[
                            (10, Activity::Idle),
                            (3000, Activity::Play),
                            (6000, Activity::Idle),
                            (10000, Activity::Play),
                            (12000, Activity::Rest),
                        ],
                        Easing::Linear,
                        DAY_PERIOD,
                        step_one,
                    ),
                ))],
                any,
            ),
        }
    }

    /// The layers of `dimension`. The Nether's and the End's timelines are only `#universal`, the
    /// villagers' schedule, and neither has weather (`Level.canHaveWeather`), so every other
    /// attribute keeps its default or the dimension type's value.
    fn of(dimension: Dimension) -> Env {
        let mut env = Env::overworld();
        if dimension != Dimension::Overworld {
            env.sky_light_level = ValueSampler::new(dimension.kind().sky_light_level, Vec::new(), sky_light_range);
            env.sun_angle.layers.clear();
            env.eyeblossom_open.layers.clear();
            env.creaking_active.layers.clear();
            env.bees_stay_in_hive.layers.clear();
            env.monsters_burn.layers.clear();
            env.turtle_egg_hatch_chance.layers.clear();
            env.cat_waking_up_gift_chance.layers.clear();
        }
        env
    }

    /// `EnvironmentAttributeSystem.invalidateTickCache`.
    pub(crate) fn invalidate_tick_cache(&mut self) {
        self.sky_light_level.invalidate_tick_cache();
        self.sun_angle.invalidate_tick_cache();
        self.eyeblossom_open.invalidate_tick_cache();
        self.creaking_active.invalidate_tick_cache();
        self.bees_stay_in_hive.invalidate_tick_cache();
        self.monsters_burn.invalidate_tick_cache();
        self.turtle_egg_hatch_chance.invalidate_tick_cache();
        self.cat_waking_up_gift_chance.invalidate_tick_cache();
        self.villager_activity.invalidate_tick_cache();
        self.baby_villager_activity.invalidate_tick_cache();
    }
}

/// The overworld's clock, and the dimension's attributes and sky darkness.
#[derive(Clone, Debug)]
pub(crate) struct Day {
    clock: Clock,
    /// The clock of the end, which nothing here reads but commands.
    end_clock: Clock,
    env: Env,
    /// `Level.skyDarken`.
    sky_darken: i32,
}

/// No rain and no thunder: a new level's weather.
pub(crate) const CLEAR: Weather = Weather { rain_level: 0.0, thunder_level: 0.0 };

impl Day {
    /// A new world's, in `dimension`.
    pub(crate) fn new(dimension: Dimension) -> Day {
        let mut day = Day { clock: Clock::default(), end_clock: Clock::default(), env: Env::of(dimension), sky_darken: 0 };
        // `ServerLevel`'s constructor ends with `updateSkyBrightness`.
        day.update_sky_brightness(CLEAR);
        day
    }

    /// Exchanges the clocks, which the server's levels share.
    pub(crate) fn swap_clocks(&mut self, o: &mut Day) {
        std::mem::swap(&mut self.clock, &mut o.clock);
        std::mem::swap(&mut self.end_clock, &mut o.end_clock);
    }

    /// `Level.updateSkyBrightness`.
    fn update_sky_brightness(&mut self, weather: Weather) {
        let level = self.env.sky_light_level.dimension_value(self.clock.total_ticks, weather);
        self.sky_darken = (15.0 - level) as i32;
    }
}

impl Sim {
    /// The overworld clock's total ticks (`ClockInstance.totalTicks`, as `/time query` shows
    /// it), which is also `Level.getOverworldClockTime`, in every dimension.
    /// The time of day is this modulo 24000: 0 is sunrise, 6000 noon,
    /// 13000 night and 18000 midnight. A new world starts at 0.
    pub fn clock(&self) -> i64 {
        self.day.clock.total_ticks
    }

    /// Sets the overworld clock as if the world had been saved at `total_ticks` and loaded:
    /// `ServerClockManager.setTotalTicks` (which also empties the attribute cache), then the sky
    /// darkness as `ServerLevel`'s constructor works it out. `/time set` in a running game leaves
    /// the sky darkness until the next tick instead.
    pub fn set_clock(&mut self, total_ticks: i64) {
        self.day.clock.total_ticks = total_ticks;
        self.day.clock.partial_tick = 0.0;
        self.each_level(Sim::refresh_sky);
    }

    /// `ServerClockManager.getInstance`.
    pub(crate) fn world_clock(&self, clock: WorldClock) -> &Clock {
        match clock {
            WorldClock::Overworld => &self.day.clock,
            WorldClock::TheEnd => &self.day.end_clock,
        }
    }

    /// `ServerClockManager.modifyClock`: the sky darkness follows in the next tick.
    pub(crate) fn modify_clock(&mut self, clock: WorldClock, change: impl FnOnce(&mut Clock)) {
        change(match clock {
            WorldClock::Overworld => &mut self.day.clock,
            WorldClock::TheEnd => &mut self.day.end_clock,
        });
        self.day.env.invalidate_tick_cache();
        for level in &mut self.others {
            level.day.env.invalidate_tick_cache();
        }
    }

    /// `ServerClockManager.setTotalTicks`.
    pub(crate) fn move_clock(&mut self, clock: WorldClock, total_ticks: i64) {
        self.modify_clock(clock, |c| (c.total_ticks, c.partial_tick) = (total_ticks, 0.0));
    }

    /// Starts a world that has not run yet at a game time and clock of its own, as a world saved
    /// then and loaded.
    pub fn start_at(&mut self, game_time: u64, clock: i64) {
        debug_assert_eq!(self.ran, 0, "the world has already run");
        self.time = game_time;
        self.set_clock(clock);
    }

    /// `EnvironmentAttributeSystem.invalidateTickCache`, then `Level.updateSkyBrightness`: for
    /// a change of the weather's levels outside a tick.
    pub(crate) fn refresh_sky(&mut self) {
        self.day.env.invalidate_tick_cache();
        let weather = self.weather_access();
        self.day.update_sky_brightness(weather);
    }

    /// `Level.getGameTime`: the game time, which scheduled ticks and the daylight detector's
    /// 20-tick cadence follow. It counts the ticks run and does not follow the clock.
    pub fn game_time(&self) -> u64 {
        self.time
    }

    /// `Level.getSkyDarken`: how much darker the sky light is than at noon, from 0 by day to 11
    /// at midnight in clear weather (rain and thunder darken the sky further). Set at the start of
    /// each tick.
    pub fn sky_darken(&self) -> i32 {
        self.day.sky_darken
    }

    /// `ServerClockManager.moveToTimeMarker` to the marker `at` of a timeline of `period` ticks:
    /// on to when it comes next, unless it is now.
    pub(crate) fn move_clock_to(&mut self, at: i64, period: i64) {
        let clock = &mut self.day.clock;
        let now = clock.total_ticks % period;
        if now != at {
            clock.total_ticks += if at > now { at - now } else { period + at - now };
            clock.partial_tick = 0.0;
        }
    }

    /// The day clock's `totalTicks`.
    pub fn day_time(&self) -> i64 {
        self.day.clock.total_ticks
    }

    /// The `clocks` step of `MinecraftServer.tickChildren`: `ServerClockManager.tick`, which
    /// stops while the game rule `advance_time` is false.
    pub(crate) fn tick_clocks(&mut self) {
        if self.rules.advance_time {
            self.day.clock.tick();
            self.day.end_clock.tick();
        }
    }

    /// The start of `ServerLevel.tick` before `tickTime`: `invalidateTickCache`, the world
    /// border, the weather (`advanceWeatherCycle`), then `updateSkyBrightness`. The night is
    /// skipped before the last.
    pub(crate) fn begin_level_tick(&mut self) {
        self.day.env.invalidate_tick_cache();
        self.border.tick();
        self.advance_weather_cycle();
        self.as_work("the end of the night", Sim::skip_night);
        let weather = self.weather_access();
        self.day.update_sky_brightness(weather);
    }

    /// `getValue(attribute, pos)` as a float (`AttributeType.toFloat`), for the float attributes
    /// the simulator copies; `None` for any other.
    pub(crate) fn env_float(&self, id: &str, pos: Pos) -> Option<f32> {
        let w = self.weather_access();
        let t = self.day.clock.total_ticks;
        Some(match id.trim_start_matches("minecraft:") {
            "visual/sun_angle" => self.sun_angle(pos),
            "gameplay/sky_light_level" => self.day.env.sky_light_level.dimension_value(t, w),
            "gameplay/turtle_egg_hatch_chance" => self.turtle_egg_hatch_chance(pos),
            "gameplay/cat_waking_up_gift_chance" => self.cat_waking_up_gift_chance(pos),
            _ => return None,
        })
    }

    /// `EnvironmentAttributeCheck.test`: whether the attribute `id` where `pos` is equals `want`
    /// as its codec writes it; `None` for an attribute the simulator does not copy.
    pub(crate) fn env_equals(&self, id: &str, want: &serde_json::Value, pos: Pos) -> Option<bool> {
        let t = self.day.clock.total_ticks;
        let b = |v: bool| want.as_bool() == Some(v);
        Some(match id.trim_start_matches("minecraft:") {
            "gameplay/can_start_raid" => b(self.dimension_type().can_start_raid),
            "gameplay/water_evaporates" => b(self.dimension_type().water_evaporates),
            "gameplay/respawn_anchor_works" => b(self.dimension_type().respawn_anchor_works),
            "gameplay/nether_portal_spawns_piglin" => b(self.dimension_type().nether_portal_spawns_piglins),
            "gameplay/fast_lava" => b(self.dimension_type().fast_lava),
            "gameplay/increased_fire_burnout" => b(self.rules.increased_fire_burnout),
            "gameplay/piglins_zombify" => b(self.rules.piglins_zombify),
            "gameplay/snow_golem_melts" => b(self.rules.snow_golem_melts),
            "gameplay/creaking_active" => b(self.creaking_active(pos)),
            "gameplay/bees_stay_in_hive" => b(self.bees_stay_in_hive(pos)),
            "gameplay/monsters_burn" => b(self.monsters_burn(pos)),
            // `TriState.CODEC`: a boolean or `"true"`, `"false"`, `"default"`.
            "gameplay/eyeblossom_open" => {
                let have = self.eyeblossom_open(pos);
                match want {
                    serde_json::Value::Bool(true) => have == TriState::True,
                    serde_json::Value::Bool(false) => have == TriState::False,
                    serde_json::Value::String(s) => match s.as_str() {
                        "true" => have == TriState::True,
                        "false" => have == TriState::False,
                        "default" => have == TriState::Default,
                        _ => false,
                    },
                    _ => false,
                }
            }
            "gameplay/villager_activity" | "gameplay/baby_villager_activity" => {
                let a = if id.ends_with("baby_villager_activity") {
                    self.day.env.baby_villager_activity.dimension_value(t, CLEAR)
                } else {
                    self.day.env.villager_activity.dimension_value(t, CLEAR)
                };
                want.as_str().map(|w| w.trim_start_matches("minecraft:")) == Some(a.name())
            }
            other => {
                let f = self.env_float(other, pos)?;
                want.as_f64().is_some_and(|w| w as f32 == f)
            }
        })
    }

    /// `getValue(EnvironmentAttributes.SUN_ANGLE, pos)`.
    fn sun_angle(&self, _pos: Pos) -> f32 {
        self.day.env.sun_angle.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(EnvironmentAttributes.CREAKING_ACTIVE, pos)`: night, from 12600 to 23400.
    pub(crate) fn creaking_active(&self, _pos: Pos) -> bool {
        self.day.env.creaking_active.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(EnvironmentAttributes.BEES_STAY_IN_HIVE, pos)`: night, from 12542 to 23459, and
    /// whenever it rains.
    pub(crate) fn bees_stay_in_hive(&self, _pos: Pos) -> bool {
        self.day.env.bees_stay_in_hive.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(EnvironmentAttributes.MONSTERS_BURN, pos)`: day, from 23460 to 12541.
    pub(crate) fn monsters_burn(&self, _pos: Pos) -> bool {
        self.day.env.monsters_burn.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(EnvironmentAttributes.EYEBLOSSOM_OPEN, pos)`: true from 12600 to 23400, false
    /// otherwise; `EyeblossomBlock` and `FlowerPotBlock` take `toBoolean` of it.
    pub(crate) fn eyeblossom_open(&self, _pos: Pos) -> TriState {
        self.day.env.eyeblossom_open.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(schedule, pos)` for a brain's schedule: `IDLE` from tick 10, `WORK` from 2000,
    /// `MEET` from 9000, `IDLE` from 11000, `REST` from 12000 for adults; `IDLE`, `PLAY` from
    /// 3000, `IDLE` from 6000, `PLAY` from 10000, `REST` from 12000 for babies.
    pub fn scheduled_activity(&self, schedule: Schedule, _pos: Pos) -> Activity {
        let t = self.day.clock.total_ticks;
        match schedule {
            Schedule::Villager => self.day.env.villager_activity.dimension_value(t, CLEAR),
            Schedule::BabyVillager => self.day.env.baby_villager_activity.dimension_value(t, CLEAR),
        }
    }

    /// `Brain.updateActivityFromSchedule(environmentAttributes, gameTime, position)` for mob
    /// `i`'s brain.
    pub fn brain_update_activity_from_schedule(&mut self, i: usize) {
        let pos = self.entities[i].block_pos();
        let Some(b) = self.brain_of(i) else { return };
        let scheduled = b.schedule().map_or(Activity::Idle, |s| self.scheduled_activity(s, pos));
        let time = self.time as i64;
        self.brain_mut(i).update_activity_from_schedule(time, scheduled);
    }

    /// `getValue(EnvironmentAttributes.TURTLE_EGG_HATCH_CHANCE, pos)`: 1 from 21062 to 21904,
    /// 0.002 otherwise.
    pub(crate) fn turtle_egg_hatch_chance(&self, _pos: Pos) -> f32 {
        self.day.env.turtle_egg_hatch_chance.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `getValue(EnvironmentAttributes.CAT_WAKING_UP_GIFT_CHANCE, pos)`: 0.7 from 23667 to 361,
    /// 0 otherwise.
    pub(crate) fn cat_waking_up_gift_chance(&self, _pos: Pos) -> f32 {
        self.day.env.cat_waking_up_gift_chance.dimension_value(self.day.clock.total_ticks, self.weather_access())
    }

    /// `LevelReader.getMaxLocalRawBrightness(pos)`: `getRawBrightness` with the sky darkness,
    /// or 15 beyond the world's horizontal limits.
    pub(crate) fn max_local_raw_brightness(&mut self, pos: Pos) -> i32 {
        if pos.x >= -30000000 && pos.z >= -30000000 && pos.x < 30000000 && pos.z < 30000000 {
            self.raw_brightness(pos, self.sky_darken())
        } else {
            15
        }
    }

    /// `LevelReader.getEffectiveSkyBrightness`.
    fn effective_sky_brightness(&mut self, pos: Pos) -> i32 {
        (self.sky_light(pos) - self.sky_darken()).max(0)
    }

    // Daylight detectors.

    /// `DaylightDetectorBlock.updateSignalStrength`.
    pub(crate) fn daylight_update_signal_strength(&mut self, s: StateId, pos: Pos) {
        let mut target = self.effective_sky_brightness(pos);
        let mut sun_angle = self.sun_angle(pos) * (PI / 180.0) as f32;
        let is_inverted = self.p.flag(s, P::Inverted);
        if is_inverted {
            target = 15 - target;
        } else if target > 0 {
            let offset = if sun_angle < PI as f32 { 0.0 } else { (PI * 2.0) as f32 };
            sun_angle += (offset - sun_angle) * 0.2;
            target = java_round(target as f32 * mth_cos(sun_angle as f64));
        }
        target = target.clamp(0, 15);
        if self.p.int(s, P::Power) != target {
            self.set_block(pos, self.p.with_int(s, P::Power, target), flag::ALL);
        }
    }

    /// `DaylightDetectorBlock.tickEntity`, the ticker `getTicker` gives only in a dimension
    /// with sky light.
    pub(crate) fn daylight_tick_entity(&mut self, pos: Pos, s: StateId) {
        if self.dimension_type().has_skylight && self.game_time().is_multiple_of(20) {
            self.daylight_update_signal_strength(s, pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the game's `Timeline.createTrackSampler` for `Timelines.OVERWORLD_DAY`, sanitized:
    /// clock total ticks, then the bits of `SUN_ANGLE`, `SKY_LIGHT_LEVEL` and
    /// `TURTLE_EGG_HATCH_CHANCE`, then `EYEBLOSSOM_OPEN` as a boolean.
    #[rustfmt::skip]
    const ROWS: &[(i64, u32, u32, u32, bool)] = &[
        (0, 0x438d2fea, 0x41630467, 0x3b03126f, false),
        (500, 0x43910762, 0x41700000, 0x3b03126f, false),
        (1000, 0x4394c5da, 0x41700000, 0x3b03126f, false),
        (1500, 0x43986ae8, 0x41700000, 0x3b03126f, false),
        (2000, 0x439bf4df, 0x41700000, 0x3b03126f, false),
        (2500, 0x439f6297, 0x41700000, 0x3b03126f, false),
        (3000, 0x43a2b364, 0x41700000, 0x3b03126f, false),
        (3500, 0x43a5e581, 0x41700000, 0x3b03126f, false),
        (4000, 0x43a8f888, 0x41700000, 0x3b03126f, false),
        (4500, 0x43abebb4, 0x41700000, 0x3b03126f, false),
        (5000, 0x43aebe5f, 0x41700000, 0x3b03126f, false),
        (5500, 0x43b16ff9, 0x41700000, 0x3b03126f, false),
        (6000, 0x0, 0x41700000, 0x3b03126f, false),
        (6500, 0x40a40246, 0x41700000, 0x3b03126f, false),
        (7000, 0x4128341f, 0x41700000, 0x3b03126f, false),
        (7500, 0x418144c0, 0x41700000, 0x3b03126f, false),
        (8000, 0x41b07789, 0x41700000, 0x3b03126f, false),
        (8500, 0x41e1a7e7, 0x41700000, 0x3b03126f, false),
        (9000, 0x420a64ee, 0x41700000, 0x3b03126f, false),
        (9500, 0x4224eb49, 0x41700000, 0x3b03126f, false),
        (10000, 0x42405908, 0x41700000, 0x3b03126f, false),
        (10500, 0x425ca8bd, 0x41700000, 0x3b03126f, false),
        (11000, 0x4279d139, 0x41700000, 0x3b03126f, false),
        (11500, 0x428be27a, 0x41700000, 0x3b03126f, false),
        (12000, 0x429b4057, 0x41630467, 0x3b03126f, false),
        (12500, 0x42aafa8a, 0x413235ac, 0x3b03126f, false),
        (13000, 0x42bb0aec, 0x410166f1, 0x3b03126f, true),
        (13500, 0x42cb6af6, 0x40a1306a, 0x3b03126f, true),
        (14000, 0x42dc13cb, 0x40800000, 0x3b03126f, true),
        (14500, 0x42ecfe38, 0x40800000, 0x3b03126f, true),
        (15000, 0x42fe22bc, 0x40800000, 0x3b03126f, true),
        (15500, 0x4307bcc9, 0x40800000, 0x3b03126f, true),
        (16000, 0x43107d5b, 0x40800000, 0x3b03126f, true),
        (16500, 0x43194efd, 0x40800000, 0x3b03126f, true),
        (17000, 0x43222d7b, 0x40800000, 0x3b03126f, true),
        (17500, 0x432b1495, 0x40800000, 0x3b03126f, true),
        (18000, 0x43340000, 0x40800000, 0x3b03126f, true),
        (18500, 0x433ceb6a, 0x40800000, 0x3b03126f, true),
        (19000, 0x4345d285, 0x40800000, 0x3b03126f, true),
        (19500, 0x434eb102, 0x40800000, 0x3b03126f, true),
        (20000, 0x435782a2, 0x40800000, 0x3b03126f, true),
        (20500, 0x43604339, 0x40800000, 0x3b03126f, true),
        (21000, 0x4368eea3, 0x40800000, 0x3b03126f, true),
        (21500, 0x437180e4, 0x40800000, 0x3f800000, true),
        (22000, 0x4379f61b, 0x40800000, 0x3b03126f, true),
        (22500, 0x43812542, 0x40a1306b, 0x3b03126f, true),
        (23000, 0x43853d45, 0x410166f2, 0x3b03126f, true),
        (23500, 0x4389415e, 0x413235ac, 0x3b03126f, false),
        (1, 0x438d31e9, 0x41631d64, 0x3b03126f, false),
        (132, 0x438e35db, 0x416fe702, 0x3b03126f, false),
        (133, 0x438e37d5, 0x41700000, 0x3b03126f, false),
        (134, 0x438e39d0, 0x41700000, 0x3b03126f, false),
        (730, 0x4392c39f, 0x41700000, 0x3b03126f, false),
        (11867, 0x429720ac, 0x41700000, 0x3b03126f, false),
        (12542, 0x42ac50c1, 0x412e1c1d, 0x3b03126f, false),
        (12599, 0x42ae2228, 0x41288bb6, 0x3b03126f, false),
        (12600, 0x42ae2a54, 0x412872b9, 0x3b03126f, true),
        (12601, 0x42ae3280, 0x412859bb, 0x3b03126f, true),
        (13670, 0x42d10d30, 0x40800000, 0x3b03126f, true),
        (18000, 0x43340000, 0x40800000, 0x3b03126f, true),
        (21061, 0x4369fbc3, 0x40800000, 0x3b03126f, true),
        (21062, 0x436a002c, 0x40800000, 0x3f800000, true),
        (21904, 0x437858d1, 0x40800000, 0x3f800000, true),
        (21905, 0x43785d21, 0x40800000, 0x3b03126f, true),
        (22330, 0x437f7967, 0x40800000, 0x3b03126f, true),
        (23400, 0x4388756b, 0x412872bb, 0x3b03126f, true),
        (23401, 0x43887777, 0x41288bb7, 0x3b03126f, false),
        (23999, 0x438d2ded, 0x4162eb6b, 0x3b03126f, false),
        (24000, 0x438d2fea, 0x41630467, 0x3b03126f, false),
        (30000, 0x0, 0x41700000, 0x3b03126f, false),
        (1000000, 0x43107d5b, 0x40800000, 0x3b03126f, true),
        (100013000, 0x43aebe5f, 0x41700000, 0x3b03126f, false),
    ];

    #[test]
    fn the_attributes_follow_the_game_through_the_day() {
        let mut day = Day::new(Dimension::Overworld);
        for &(clock, sun, sky, turtle, eyeblossom) in ROWS {
            day.clock.total_ticks = clock;
            day.env.invalidate_tick_cache();
            let e = &day.env;
            assert_eq!(e.sun_angle.dimension_value(clock, CLEAR).to_bits(), sun, "sun angle at {clock}");
            assert_eq!(e.sky_light_level.dimension_value(clock, CLEAR).to_bits(), sky, "sky light level at {clock}");
            assert_eq!(
                e.turtle_egg_hatch_chance.dimension_value(clock, CLEAR).to_bits(),
                turtle,
                "turtle eggs at {clock}"
            );
            assert_eq!(
                e.eyeblossom_open.dimension_value(clock, CLEAR).to_boolean(false),
                eyeblossom,
                "eyeblossoms at {clock}"
            );
        }
    }

    /// `Timelines.OVERWORLD_DAY`'s `CAT_WAKING_UP_GIFT_CHANCE`, which other dimensions lack.
    #[test]
    fn cats_bring_gifts_in_the_early_morning() {
        for (clock, chance) in [(0, 0.7), (361, 0.7), (362, 0.0), (23666, 0.0), (23667, 0.7), (24000, 0.7)] {
            let at = |d| Day::new(d).env.cat_waking_up_gift_chance.dimension_value(clock, CLEAR);
            assert_eq!(at(Dimension::Overworld), chance, "{clock}");
            assert_eq!(at(Dimension::TheEnd), 0.0, "{clock}");
        }
    }

    #[test]
    fn a_value_is_kept_until_the_cache_is_emptied() {
        let mut day = Day::new(Dimension::Overworld);
        let noon = day.env.sky_light_level.dimension_value(6000, CLEAR);
        assert_eq!(day.env.sky_light_level.dimension_value(18000, CLEAR), noon);
        day.env.invalidate_tick_cache();
        assert_eq!(day.env.sky_light_level.dimension_value(18000, CLEAR), 4.0);
    }

    #[test]
    fn the_clock_carries_its_partial_tick() {
        let mut clock = Clock { rate: 0.5, ..Clock::default() };
        clock.tick();
        assert_eq!((clock.total_ticks, clock.partial_tick), (0, 0.5));
        clock.tick();
        assert_eq!((clock.total_ticks, clock.partial_tick), (1, 0.0));
        clock.paused = true;
        clock.tick();
        assert_eq!(clock.total_ticks, 1);
    }
}

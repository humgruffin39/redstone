//! Saplings and mangrove propagules growing into trees: `SaplingBlock.advanceTree`,
//! `TreeGrower.growTree` and `TreeFeature.place`, read from the configured features of the game
//! data. Every draw is the level's generator, in the game's order; the sets the game keeps
//! positions in are [`PosSet`]s, as `java.util.HashSet` orders them, because their order decides
//! which leaf or log takes which draw. The placers and decorators are in
//! [`treeparts`](crate::treeparts).

use crate::Sim;
use crate::jhash::PosSet;
use crate::level::flag;
use crate::noise::NormalNoise;
use crate::random::LegacyRandom;
use rdk_core::data::StateId;
use rdk_core::{Dir, Pos};
use serde_json::{Map, Value};

/// `TreeFeature.BLOCK_UPDATE_FLAGS`: neighbours and clients, no shape updates.
pub(crate) const TREE_FLAGS: u32 = flag::NEIGHBORS | flag::CLIENTS | flag::KNOWN_SHAPE;

/// The position `x`, `y`, `z` from `p`.
pub(crate) fn at(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos::new(p.x + x, p.y + y, p.z + z)
}

/// `Mth.floor` of a float.
pub(crate) fn floor_f(v: f32) -> i32 {
    let i = v as i32;
    if v < i as f32 { i - 1 } else { i }
}

/// `Mth.floor` of a double.
pub(crate) fn floor_d(v: f64) -> i32 {
    let i = v as i32;
    if v < i as f64 { i - 1 } else { i }
}

/// An `IntProvider`.
#[derive(Clone, Debug)]
pub(crate) enum IntP {
    Const(i32),
    /// `UniformInt`: `nextInt(max - min + 1) + min`, a draw even when the two are equal.
    Uniform(i32, i32),
    /// `WeightedListInt`: an entry by weight, then its own sample.
    Weighted(Vec<(IntP, i32)>),
    /// `TrapezoidInt`: `min`, `max` and `plateau`.
    Trapezoid(i32, i32, i32),
}

impl IntP {
    pub(crate) fn parse(v: &Value) -> Option<IntP> {
        match v {
            Value::Number(n) => Some(IntP::Const(n.as_i64()? as i32)),
            Value::Object(m) => match m.get("type").and_then(Value::as_str) {
                Some("minecraft:constant") => Some(IntP::Const(int(m, "value")?)),
                // `UniformInt.CODEC` on its own, as the cherry trunk's offsets, has no type.
                Some("minecraft:uniform") | None => Some(IntP::Uniform(int(m, "min_inclusive")?, int(m, "max_inclusive")?)),
                Some("minecraft:weighted_list") => {
                    let list = m.get("distribution")?.as_array()?;
                    let entries = list
                        .iter()
                        .map(|e| Some((IntP::parse(e.get("data")?)?, e.get("weight")?.as_i64()? as i32)))
                        .collect::<Option<Vec<_>>>()?;
                    (!entries.is_empty()).then_some(IntP::Weighted(entries))
                }
                Some("minecraft:trapezoid") => Some(IntP::Trapezoid(int(m, "min")?, int(m, "max")?, int(m, "plateau").unwrap_or(0))),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn sample(&self, r: &mut LegacyRandom) -> i32 {
        match self {
            IntP::Const(c) => *c,
            IntP::Uniform(min, max) => r.next_int(max - min + 1) + min,
            IntP::Weighted(list) => {
                let i = pick(list.iter().map(|e| e.1), r).expect("a weighted list with entries");
                list[i].0.sample(r)
            }
            IntP::Trapezoid(min, max, plateau) => {
                let between = |r: &mut LegacyRandom, a: i32, b: i32| r.next_int(b - a + 1) + a;
                if *plateau == 0 && *max == -*min {
                    let a = r.next_int(max + 1);
                    a - r.next_int(max + 1)
                } else {
                    let range = max - min;
                    if *plateau == range {
                        between(r, *min, *max)
                    } else {
                        let start = (range - plateau) / 2;
                        let end = range - start;
                        let a = between(r, 0, end);
                        min + a + between(r, 0, start)
                    }
                }
            }
        }
    }
}

/// `WeightedList.getRandom`: no draw for an empty list, else `nextInt` of the total weight, which
/// the weights in order take their shares of.
pub(crate) fn pick(weights: impl Iterator<Item = i32> + Clone, r: &mut LegacyRandom) -> Option<usize> {
    let total: i32 = weights.clone().sum();
    if total == 0 {
        return None;
    }
    let mut n = r.next_int(total);
    for (i, w) in weights.enumerate() {
        if n < w {
            return Some(i);
        }
        n -= w;
    }
    None
}

fn int(m: &Map<String, Value>, key: &str) -> Option<i32> {
    Some(m.get(key)?.as_i64()? as i32)
}

fn float(m: &Map<String, Value>, key: &str) -> Option<f32> {
    Some(m.get(key)?.as_f64()? as f32)
}

/// A block predicate, as the providers of the grown trees use them.
#[derive(Clone, Debug)]
pub(crate) enum Pred {
    Tag(String, Pos),
    Blocks(Vec<String>, Pos),
    Not(Box<Pred>),
    All(Vec<Pred>),
    Any(Vec<Pred>),
    True,
}

/// A `HolderSet<Block>`: a `#tag`, one block or a list of them.
#[derive(Clone, Debug)]
pub(crate) enum Blocks {
    Tag(String),
    Ids(Vec<String>),
}

impl Blocks {
    pub(crate) fn parse(v: &Value) -> Option<Blocks> {
        match v {
            Value::String(s) => Some(match s.strip_prefix('#') {
                Some(tag) => Blocks::Tag(tag.to_string()),
                None => Blocks::Ids(vec![s.clone()]),
            }),
            Value::Array(a) => Some(Blocks::Ids(a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<_>>()?)),
            _ => None,
        }
    }
}

/// A `BlockStateProvider`.
#[derive(Clone, Debug)]
pub(crate) enum Provider {
    Simple(StateId),
    Weighted(Vec<(StateId, i32)>),
    RandomizedInt { source: Box<Provider>, prop: String, values: IntP },
    RuleBased { fallback: Option<Box<Provider>>, rules: Vec<(Pred, Provider)> },
    Rotated { state: Box<Provider>, dir: Option<Dir> },
    /// `CopyPropertiesProvider`: the source's state with the properties of the block there.
    CopyProperties(Box<Provider>),
    /// `NoiseProvider`: the state its noise points at.
    Noise { noise: NormalNoise, scale: f32, states: Vec<StateId> },
    /// `DualNoiseProvider`: some of the states by a slow noise, then one of those as above.
    DualNoise { variety: (i32, i32), slow: NormalNoise, slow_scale: f32, noise: NormalNoise, scale: f32, states: Vec<StateId> },
    /// `NoiseThresholdProvider`: a low state under the threshold, else a high one by chance.
    NoiseThreshold { noise: NormalNoise, scale: f32, threshold: f32, high_chance: f32, default: StateId, low: Vec<StateId>, high: Vec<StateId> },
}

/// `NoiseProvider.getRandomState`.
fn state_by_noise(states: &[StateId], noise: f32) -> StateId {
    let at = ((1.0 + noise) / 2.0).clamp(0.0, 0.9999);
    states[(at * states.len() as f32) as usize]
}

/// `DualNoiseProvider.getSlowNoiseValue`, which multiplies as floats.
fn slow_noise_at(noise: &NormalNoise, pos: Pos, scale: f32) -> f32 {
    noise.get((pos.x as f32 * scale) as f64, (pos.y as f32 * scale) as f64, (pos.z as f32 * scale) as f64)
}

/// `NoiseBasedStateProvider.getNoiseValue`.
fn noise_at(noise: &NormalNoise, pos: Pos, scale: f32) -> f32 {
    let scale = scale as f64;
    noise.get(pos.x as f64 * scale, pos.y as f64 * scale, pos.z as f64 * scale)
}

/// A tree's `FoliagePlacer`: its radius and offset, and its kind.
#[derive(Clone, Debug)]
pub(crate) struct Foliage {
    pub radius: IntP,
    pub offset: IntP,
    pub kind: FoliageKind,
}

#[derive(Clone, Debug)]
pub(crate) enum FoliageKind {
    Blob { height: i32 },
    Fancy { height: i32 },
    Spruce { trunk_height: IntP },
    MegaPine { crown_height: IntP },
    Acacia,
    MegaJungle { height: i32 },
    DarkOak,
    RandomSpread { height: IntP, attempts: i32 },
    Cherry { height: IntP, wide_hole: f32, corner_hole: f32, hanging: f32, hanging_extension: f32 },
    Poplar { height: IntP, side_hole: f32 },
}

/// A tree's `TrunkPlacer`: its heights and kind.
#[derive(Clone, Debug)]
pub(crate) struct Trunk {
    pub base: i32,
    pub rand_a: i32,
    pub rand_b: i32,
    pub kind: TrunkKind,
}

#[derive(Clone, Debug)]
pub(crate) enum TrunkKind {
    /// `trunk_width` blocks wide, 1 or 2.
    Straight { width: i32 },
    Forking,
    Giant,
    MegaJungle,
    DarkOak,
    Fancy,
    Bending { min_height_for_leaves: i32, bend_length: IntP },
    UpwardsBranching { branch_chance: f32, extra_length: IntP, extra_steps: IntP, grows_through: Blocks },
    Cherry { count: IntP, start: (i32, i32), end: IntP, horizontal: IntP },
    Poplar { above_branches: IntP, branches: IntP },
}

/// `MangroveRootPlacer`, the only root placer of the grown trees.
#[derive(Clone, Debug)]
pub(crate) struct Roots {
    pub trunk_offset_y: IntP,
    pub provider: Provider,
    pub above: Option<(f32, Provider)>,
    pub grows_through: Blocks,
    pub muddy_in: Blocks,
    pub muddy: Provider,
    pub max_length: i32,
    pub max_width: i32,
    pub skew_chance: f32,
}

/// A `FeatureSize`.
#[derive(Clone, Debug)]
pub(crate) enum Size {
    Two { limit: i32, lower: i32, upper: i32 },
    Three { limit: i32, upper_limit: i32, lower: i32, middle: i32, upper: i32 },
}

#[derive(Clone, Debug)]
pub(crate) enum Decorator {
    TrunkVine,
    LeaveVine { chance: f32 },
    AlterGround { provider: Provider },
    AttachedToLeaves { chance: f32, xz: i32, y: i32, provider: Provider, empty: i32, dirs: Vec<Dir> },
    Beehive { chance: f32 },
    ShelfMushroom { chance: f32 },
}

/// A `TreeFeature`.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub trunk_provider: Provider,
    pub trunk: Trunk,
    pub foliage_provider: Provider,
    pub foliage: Foliage,
    pub roots: Option<Roots>,
    pub size: Size,
    pub min_clipped_height: Option<i32>,
    pub decorators: Vec<Decorator>,
    pub ignore_vines: bool,
    pub below_trunk: Provider,
}

/// `FoliagePlacer.FoliageAttachment`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attachment {
    pub pos: Pos,
    pub radius_offset: i32,
    pub height_offset: i32,
    pub double: bool,
}

impl Attachment {
    pub(crate) fn new(pos: Pos, radius_offset: i32, double: bool) -> Attachment {
        Attachment { pos, radius_offset, height_offset: 0, double }
    }
}

/// The positions `TreeFeature.place` keeps as it sets them.
#[derive(Default)]
pub(crate) struct Grown {
    pub roots: PosSet,
    pub trunks: PosSet,
    pub foliage: PosSet,
    pub decorations: PosSet,
}

impl Sim {
    // Reading the configured features.

    /// A block state written as `{"id", "properties"}`, or a bare block id for its default.
    pub(crate) fn json_state(&self, v: &Value) -> Option<StateId> {
        let (id, props) = match v {
            Value::String(s) => (s.as_str(), None),
            Value::Object(m) => (m.get("id").or_else(|| m.get("Name"))?.as_str()?, m.get("properties").or_else(|| m.get("Properties"))),
            _ => return None,
        };
        let mut s = self.p.default_of(self.p.data.block_index(id)?);
        if let Some(Value::Object(props)) = props {
            for (k, v) in props {
                s = self.p.data.with(s, k, v.as_str()?);
            }
        }
        Some(s)
    }

    /// A provider: a name in the registry of providers, a plain state, or one with a type.
    pub(crate) fn json_provider(&self, v: &Value) -> Option<Provider> {
        if let Value::String(name) = v
            && let Some(named) = self.p.data.block_state_providers.get(name)
        {
            return self.json_provider(&named.clone());
        }
        let Some(kind) = v.get("type").and_then(Value::as_str) else {
            return Some(Provider::Simple(self.json_state(v)?));
        };
        let m = v.as_object()?;
        Some(match kind {
            "minecraft:simple_state_provider" => Provider::Simple(self.json_state(m.get("state")?)?),
            "minecraft:weighted" => Provider::Weighted(
                m.get("entries")?
                    .as_array()?
                    .iter()
                    .map(|e| Some((self.json_state(e.get("data")?)?, e.get("weight")?.as_i64()? as i32)))
                    .collect::<Option<_>>()?,
            ),
            "minecraft:randomized_int" => Provider::RandomizedInt {
                source: Box::new(self.json_provider(m.get("source")?)?),
                prop: m.get("property")?.as_str()?.to_string(),
                values: IntP::parse(m.get("values")?)?,
            },
            "minecraft:rule_based" => Provider::RuleBased {
                fallback: match m.get("fallback") {
                    Some(f) => Some(Box::new(self.json_provider(f)?)),
                    None => None,
                },
                rules: m
                    .get("rules")?
                    .as_array()?
                    .iter()
                    .map(|r| Some((json_pred(r.get("if_true")?)?, self.json_provider(r.get("then")?)?)))
                    .collect::<Option<_>>()?,
            },
            "minecraft:copy_properties" => Provider::CopyProperties(Box::new(self.json_provider(m.get("source")?)?)),
            "minecraft:rotated_block_provider" => Provider::Rotated {
                state: Box::new(self.json_provider(m.get("state")?)?),
                dir: match m.get("direction") {
                    Some(d) => Some(Dir::parse(d.as_str()?)?),
                    None => None,
                },
            },
            "minecraft:noise" | "minecraft:dual_noise" | "minecraft:noise_threshold" => {
                let seed = m.get("seed")?.as_i64()?;
                let noise = NormalNoise::parse(m.get("noise")?, seed)?;
                let num = |k: &str| Some(m.get(k)?.as_f64()? as f32);
                let scale = num("scale")?;
                let states = |k: &str| m.get(k)?.as_array()?.iter().map(|s| self.json_state(s)).collect::<Option<Vec<_>>>();
                match kind {
                    "minecraft:noise" => Provider::Noise { noise, scale, states: states("states")? },
                    "minecraft:dual_noise" => Provider::DualNoise {
                        // `InclusiveRange.codec`: a number, a pair or an object.
                        variety: match m.get("variety")? {
                            Value::Array(a) => (a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32),
                            Value::Object(o) => (o.get("min_inclusive")?.as_i64()? as i32, o.get("max_inclusive")?.as_i64()? as i32),
                            v => (v.as_i64()? as i32, v.as_i64()? as i32),
                        },
                        slow: NormalNoise::parse(m.get("slow_noise")?, seed)?,
                        slow_scale: num("slow_scale")?,
                        noise,
                        scale,
                        states: states("states")?,
                    },
                    _ => Provider::NoiseThreshold {
                        noise,
                        scale,
                        threshold: num("threshold")?,
                        high_chance: num("high_chance")?,
                        default: self.json_state(m.get("default_state")?)?,
                        low: states("low_states")?,
                        high: states("high_states")?,
                    },
                }
            }
            _ => return None,
        })
    }

    /// A tree feature from the game data, or `None` for a kind the simulator does not copy.
    pub(crate) fn tree_feature(&self, key: &str) -> Option<Tree> {
        let v = self.p.data.features.get(key)?.clone();
        let m = v.as_object()?;
        if m.get("type")?.as_str()? != "minecraft:tree" {
            return None;
        }
        let size = m.get("minimum_size")?.as_object()?;
        let n = |k: &str, d: i32| size.get(k).and_then(Value::as_i64).map_or(d, |v| v as i32);
        Some(Tree {
            trunk_provider: self.json_provider(m.get("trunk_provider")?)?,
            trunk: self.json_trunk(m.get("trunk_placer")?.as_object()?)?,
            foliage_provider: self.json_provider(m.get("foliage_provider")?)?,
            foliage: json_foliage(m.get("foliage_placer")?.as_object()?)?,
            roots: match m.get("root_placer") {
                Some(r) => Some(self.json_roots(r.as_object()?)?),
                None => None,
            },
            size: match size.get("type")?.as_str()? {
                "minecraft:two_layers_feature_size" => Size::Two { limit: n("limit", 1), lower: n("lower_size", 0), upper: n("upper_size", 1) },
                "minecraft:three_layers_feature_size" => Size::Three {
                    limit: n("limit", 1),
                    upper_limit: n("upper_limit", 1),
                    lower: n("lower_size", 0),
                    middle: n("middle_size", 1),
                    upper: n("upper_size", 1),
                },
                _ => return None,
            },
            min_clipped_height: size.get("min_clipped_height").and_then(Value::as_i64).map(|v| v as i32),
            decorators: m
                .get("decorators")?
                .as_array()?
                .iter()
                .map(|d| self.json_decorator(d.as_object()?))
                .collect::<Option<_>>()?,
            ignore_vines: m.get("ignore_vines").and_then(Value::as_bool).unwrap_or(false),
            below_trunk: self.json_provider(m.get("below_trunk_provider")?)?,
        })
    }

    fn json_trunk(&self, m: &Map<String, Value>) -> Option<Trunk> {
        let p = |k: &str| m.get(k).and_then(IntP::parse);
        let kind = match m.get("type")?.as_str()? {
            "minecraft:straight_trunk_placer" => TrunkKind::Straight {
                width: match m.get("trunk_width").map(IntP::parse) {
                    None => 1,
                    Some(Some(IntP::Const(n @ 1..=2))) => n,
                    Some(_) => return None,
                },
            },
            "minecraft:forking_trunk_placer" => TrunkKind::Forking,
            "minecraft:giant_trunk_placer" => TrunkKind::Giant,
            "minecraft:mega_jungle_trunk_placer" => TrunkKind::MegaJungle,
            "minecraft:dark_oak_trunk_placer" => TrunkKind::DarkOak,
            "minecraft:fancy_trunk_placer" => TrunkKind::Fancy,
            "minecraft:bending_trunk_placer" => TrunkKind::Bending {
                min_height_for_leaves: m.get("min_height_for_leaves").and_then(Value::as_i64).map_or(1, |v| v as i32),
                bend_length: p("bend_length")?,
            },
            "minecraft:upwards_branching_trunk_placer" => TrunkKind::UpwardsBranching {
                branch_chance: float(m, "place_branch_per_log_probability")?,
                extra_length: p("extra_branch_length")?,
                extra_steps: p("extra_branch_steps")?,
                grows_through: Blocks::parse(m.get("can_grow_through")?)?,
            },
            "minecraft:cherry_trunk_placer" => {
                let start = m.get("branch_start_offset_from_top")?.as_object()?;
                TrunkKind::Cherry {
                    count: p("branch_count")?,
                    start: (int(start, "min_inclusive")?, int(start, "max_inclusive")?),
                    end: p("branch_end_offset_from_top")?,
                    horizontal: p("branch_horizontal_length")?,
                }
            }
            "minecraft:poplar_trunk_placer" => TrunkKind::Poplar { above_branches: p("trunk_height_above_branches")?, branches: p("branch_amount")? },
            _ => return None,
        };
        Some(Trunk { base: int(m, "base_height")?, rand_a: int(m, "height_rand_a")?, rand_b: int(m, "height_rand_b")?, kind })
    }

    fn json_roots(&self, m: &Map<String, Value>) -> Option<Roots> {
        if m.get("type")?.as_str()? != "minecraft:mangrove_root_placer" {
            return None;
        }
        let place = m.get("mangrove_root_placement")?.as_object()?;
        Some(Roots {
            trunk_offset_y: IntP::parse(m.get("trunk_offset_y")?)?,
            provider: self.json_provider(m.get("root_provider")?)?,
            above: match m.get("above_root_placement") {
                Some(a) => Some((float(a.as_object()?, "above_root_placement_chance")?, self.json_provider(a.get("above_root_provider")?)?)),
                None => None,
            },
            grows_through: Blocks::parse(place.get("can_grow_through")?)?,
            muddy_in: Blocks::parse(place.get("muddy_roots_in")?)?,
            muddy: self.json_provider(place.get("muddy_roots_provider")?)?,
            max_length: int(place, "max_root_length")?,
            max_width: int(place, "max_root_width")?,
            skew_chance: float(place, "random_skew_chance")?,
        })
    }

    fn json_decorator(&self, m: &Map<String, Value>) -> Option<Decorator> {
        Some(match m.get("type")?.as_str()? {
            "minecraft:trunk_vine" => Decorator::TrunkVine,
            "minecraft:leave_vine" => Decorator::LeaveVine { chance: float(m, "probability")? },
            "minecraft:alter_ground" => Decorator::AlterGround { provider: self.json_provider(m.get("provider")?)? },
            "minecraft:attached_to_leaves" => Decorator::AttachedToLeaves {
                chance: float(m, "probability")?,
                xz: int(m, "exclusion_radius_xz")?,
                y: int(m, "exclusion_radius_y")?,
                provider: self.json_provider(m.get("block_provider")?)?,
                empty: int(m, "required_empty_blocks")?,
                dirs: m.get("directions")?.as_array()?.iter().map(|d| Dir::parse(d.as_str()?)).collect::<Option<_>>()?,
            },
            "minecraft:beehive" => Decorator::Beehive { chance: float(m, "probability")? },
            "minecraft:shelf_mushroom" => Decorator::ShelfMushroom { chance: float(m, "probability")? },
            _ => return None,
        })
    }

    // Providers and predicates.

    /// `BlockStateProvider.getState`.
    pub(crate) fn provide(&mut self, p: &Provider, pos: Pos) -> StateId {
        match p {
            Provider::RuleBased { .. } => self.provide_optional(p, pos).unwrap_or_else(|| self.get(pos)),
            Provider::Simple(s) => *s,
            Provider::Weighted(list) => {
                let i = pick(list.iter().map(|e| e.1), &mut self.random).expect("a weighted provider with entries");
                list[i].0
            }
            Provider::RandomizedInt { source, prop, values } => {
                let s = self.provide(source, pos);
                // Only an integer property of that name takes the value; without one, no draw.
                let ints = self.p.info(s).props.iter().any(|(n, vs)| n == prop && vs.iter().all(|v| v.parse::<i32>().is_ok()));
                if !ints {
                    return s;
                }
                let v = values.sample(&mut self.random);
                self.p.data.with(s, prop, &v.to_string())
            }
            Provider::Rotated { state, dir } => {
                let d = match dir {
                    Some(d) => *d,
                    // `Direction.getRandom`.
                    None => Dir::ALL[self.random.next_int(6) as usize],
                };
                let s = self.provide(state, pos);
                let s = self.p.data.with(s, "axis", axis_name(d));
                // `FACING`, or `HORIZONTAL_FACING` for a horizontal direction; both are `facing`.
                self.p.data.with(s, "facing", d.name())
            }
            Provider::CopyProperties(source) => {
                let mut s = self.provide(source, pos);
                let there = self.get(pos);
                // `BlockState.withPropertiesOf`.
                for (name, _) in &self.p.clone().info(s).props {
                    if let Some(v) = self.p.data.get(there, name) {
                        s = self.p.data.with(s, name, v);
                    }
                }
                s
            }
            Provider::Noise { noise, scale, states } => state_by_noise(states, noise_at(noise, pos, *scale)),
            Provider::DualNoise { variety, slow, slow_scale, noise, scale, states } => {
                // `Mth.clampedMap(varietyNoise, -1.0, 1.0, min, max + 1)`.
                let (lo, hi) = (variety.0 as f64, (variety.1 + 1) as f64);
                let t = (slow_noise_at(slow, pos, *slow_scale) as f64 - -1.0) / (1.0 - -1.0);
                let n = if t < 0.0 {
                    lo
                } else if t > 1.0 {
                    hi
                } else {
                    lo + t * (hi - lo)
                } as i32;
                let some: Vec<StateId> = (0..n)
                    .map(|i| state_by_noise(states, slow_noise_at(slow, at(pos, i.wrapping_mul(54545), 0, i.wrapping_mul(34234)), *slow_scale)))
                    .collect();
                state_by_noise(&some, noise_at(noise, pos, *scale))
            }
            Provider::NoiseThreshold { noise, scale, threshold, high_chance, default, low, high } => {
                if (noise_at(noise, pos, *scale) as f64) < *threshold as f64 {
                    // RANDOM: `Util.getRandom(lowStates, random)`.
                    low[self.random.next_int(low.len() as i32) as usize]
                } else if self.random.next_float() < *high_chance {
                    // RANDOM: `random.nextFloat() < highChance`, then `Util.getRandom(highStates, random)`.
                    high[self.random.next_int(high.len() as i32) as usize]
                } else {
                    *default
                }
            }
        }
    }

    /// `BlockStateProvider.getOptionalState`: only a rule-based provider has none to give.
    pub(crate) fn provide_optional(&mut self, p: &Provider, pos: Pos) -> Option<StateId> {
        let Provider::RuleBased { fallback, rules } = p else { return Some(self.provide(p, pos)) };
        for (pred, then) in rules {
            if self.pred(pred, pos)
                && let Some(s) = self.provide_optional(then, pos)
            {
                return Some(s);
            }
        }
        fallback.as_ref().and_then(|f| self.provide_optional(f, pos))
    }

    pub(crate) fn pred(&self, p: &Pred, pos: Pos) -> bool {
        match p {
            Pred::Tag(tag, o) => self.p.info(self.get(at(pos, o.x, o.y, o.z))).has_tag(tag),
            Pred::Blocks(ids, o) => ids.iter().any(|id| *id == self.p.info(self.get(at(pos, o.x, o.y, o.z))).id),
            Pred::Not(q) => !self.pred(q, pos),
            Pred::All(qs) => qs.iter().all(|q| self.pred(q, pos)),
            Pred::Any(qs) => qs.iter().any(|q| self.pred(q, pos)),
            Pred::True => true,
        }
    }

    pub(crate) fn in_blocks(&self, b: &Blocks, s: StateId) -> bool {
        let info = self.p.info(s);
        match b {
            Blocks::Tag(tag) => info.has_tag(tag),
            Blocks::Ids(ids) => ids.contains(&info.id),
        }
    }

    // `TreeFeature`.

    /// `TreeFeature.validTreePos`: air or a block trees replace.
    pub(crate) fn valid_tree_pos(&self, pos: Pos) -> bool {
        let s = self.get(pos);
        self.is_air(s) || self.p.info(s).has_tag("minecraft:replaceable_by_trees")
    }

    /// `TreeFeature.place`: the tree, its decorators, the distances of its leaves and the shape
    /// updates at its edges. False when it does not fit.
    pub(crate) fn place_tree(&mut self, t: &Tree, origin: Pos) -> bool {
        let mut g = Grown::default();
        let placed = self.do_place_tree(t, &mut g, origin);
        if !placed || g.trunks.is_empty() && g.foliage.is_empty() {
            return false;
        }
        if !t.decorators.is_empty() {
            // `TreeDecorator.Context`: lists in the sets' order, sorted by height, stably.
            let sorted = |set: &PosSet| {
                let mut v = set.list();
                v.sort_by_key(|p| p.y);
                v
            };
            let (logs, leaves, roots) = (sorted(&g.trunks), sorted(&g.foliage), sorted(&g.roots));
            for d in &t.decorators {
                self.decorate(d, &logs, &leaves, &roots, &mut g);
            }
        }
        let all: Vec<Pos> = g.roots.iter().chain(g.trunks.iter()).chain(g.foliage.iter()).chain(g.decorations.iter()).collect();
        let lo = all.iter().fold(all[0], |a, p| Pos::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)));
        let hi = all.iter().fold(all[0], |a, p| Pos::new(a.x.max(p.x), a.y.max(p.y), a.z.max(p.z)));
        let mut shape = self.update_leaves(lo, hi, &g);
        g.foliage.iter().for_each(|p| shape.fill(p));
        self.update_shape_at_edge(&shape, lo);
        true
    }

    /// `TreeFeature.doPlace`.
    fn do_place_tree(&mut self, t: &Tree, g: &mut Grown, origin: Pos) -> bool {
        let tree_height = t.trunk.base + self.random.next_int(t.trunk.rand_a + 1) + self.random.next_int(t.trunk.rand_b + 1);
        let foliage_height = self.foliage_height(&t.foliage, tree_height);
        // `foliageRadius`, given the trunk's height, which only the pine's uses.
        let leaf_radius = t.foliage.radius.sample(&mut self.random);
        let trunk_origin = match &t.roots {
            Some(r) => origin.offset_n(Dir::Up, r.trunk_offset_y.sample(&mut self.random)),
            None => origin,
        };
        let min_y = origin.y.min(trunk_origin.y);
        let max_y = origin.y.max(trunk_origin.y) + tree_height + 1;
        if min_y < self.min_y() + 1 || max_y > self.max_y() + 1 {
            return false;
        }
        let clipped = self.max_free_tree_height(t, tree_height, trunk_origin);
        if clipped < tree_height && t.min_clipped_height.is_none_or(|m| clipped < m) {
            return false;
        }
        if let Some(r) = &t.roots
            && !self.place_roots(r, g, origin, trunk_origin)
        {
            return false;
        }
        let attachments = self.place_trunk(t, g, clipped, trunk_origin);
        for a in attachments {
            self.create_foliage(t, g, a, foliage_height, leaf_radius);
        }
        true
    }

    /// `TreeFeature.getMaxFreeTreeHeight`: two below the first height the trunk is not free at.
    fn max_free_tree_height(&self, t: &Tree, height: i32, at_pos: Pos) -> i32 {
        for y in 0..=height + 1 {
            let r = match t.size {
                Size::Two { limit, lower, upper } => {
                    if y < limit {
                        lower
                    } else {
                        upper
                    }
                }
                Size::Three { limit, upper_limit, lower, middle, upper } => {
                    if y < limit {
                        lower
                    } else if y >= height - upper_limit {
                        upper
                    } else {
                        middle
                    }
                }
            };
            for x in -r..=r {
                for z in -r..=r {
                    let p = at(at_pos, x, y, z);
                    if !self.tree_free(t, p) || !t.ignore_vines && self.p.info(self.get(p)).id == "minecraft:vine" {
                        return y - 2;
                    }
                }
            }
        }
        height
    }

    /// Sets a block the tree grows, as the setters of `TreeFeature.place` do, keeping its position.
    pub(crate) fn tree_set(&mut self, set: &mut PosSet, pos: Pos, s: StateId) {
        set.add(pos);
        self.set_block(pos, s, TREE_FLAGS);
    }

    /// `LeavesBlock.getOptionalDistanceAt`.
    fn leaf_distance(&self, s: StateId) -> Option<usize> {
        let info = self.p.info(s);
        if info.has_tag("minecraft:prevents_nearby_leaf_decay") {
            return Some(0);
        }
        // `DISTANCE` is the leaves' 1 to 7; a scaffold's `distance` is another property.
        let leafy = info.props.iter().any(|(n, vs)| n == "distance" && vs.first().map(String::as_str) == Some("1"));
        if !leafy {
            return None;
        }
        self.p.data.get(s, "distance")?.parse().ok()
    }

    /// `TreeFeature.updateLeaves`: the leaves' distances from the logs, a step at a time and in
    /// each step the last found first, and the shape of what was filled. Leaves that are nearer to
    /// a log already keep their distance and pass nothing on.
    fn update_leaves(&mut self, lo: Pos, hi: Pos, g: &Grown) -> Shape {
        let mut shape = Shape::new(lo, hi);
        for p in g.trunks.iter().chain(g.decorations.iter()).chain(g.roots.iter()) {
            shape.fill(p);
        }
        let mut distance = 0;
        let mut to_check: Vec<Pos> = g.trunks.iter().collect();
        let mut next: Vec<Pos> = Vec::new();
        loop {
            let Some(pos) = to_check.pop() else {
                if next.is_empty() {
                    return shape;
                }
                std::mem::swap(&mut to_check, &mut next);
                distance += 1;
                continue;
            };
            let near = distance + 1;
            for d in Dir::ALL {
                let n = pos.offset(d);
                if !shape.inside(n) || shape.full(n) {
                    continue;
                }
                let s = self.get(n);
                if self.leaf_distance(s).is_some_and(|dist| dist >= near) {
                    self.set_block(n, self.p.data.with(s, "distance", &near.to_string()), TREE_FLAGS);
                    shape.fill(n);
                    if near + 1 < 7 {
                        next.push(n);
                    }
                }
            }
        }
    }

    /// `StructureTemplate.updateShapeAtEdge` with flags 3: each face of the filled shape updates
    /// the block on it and the one beyond, as `DiscreteVoxelShape.forAllFaces` walks them.
    fn update_shape_at_edge(&mut self, shape: &Shape, lo: Pos) {
        let [xs, ys, zs] = shape.size;
        // North and south faces along z, then down and up along y, then west and east along x.
        let passes: [(Dir, Dir, [i32; 3], Cycle); 3] = [
            (Dir::North, Dir::South, [xs, ys, zs], |a, b, c| (a, b, c)),
            (Dir::Down, Dir::Up, [zs, xs, ys], |a, b, c| (b, c, a)),
            (Dir::West, Dir::East, [ys, zs, xs], |a, b, c| (c, a, b)),
        ];
        for (neg, posd, [asz, bsz, csz], xyz) in passes {
            for a in 0..asz {
                for b in 0..bsz {
                    let mut last = false;
                    for c in 0..=csz {
                        let full = c != csz && {
                            let (x, y, z) = xyz(a, b, c);
                            shape.full(at(lo, x, y, z))
                        };
                        if !last && full {
                            let (x, y, z) = xyz(a, b, c);
                            self.edge_update(neg, at(lo, x, y, z));
                        }
                        if last && !full {
                            let (x, y, z) = xyz(a, b, c - 1);
                            self.edge_update(posd, at(lo, x, y, z));
                        }
                        last = full;
                    }
                }
            }
        }
    }

    fn edge_update(&mut self, d: Dir, pos: Pos) {
        let n = pos.offset(d);
        let (s, ns) = (self.get(pos), self.get(n));
        let new = self.update_shape(s, pos, d, n, ns);
        if new != s {
            self.set_block(pos, new, flag::CLIENTS);
        }
        let new_n = self.update_shape(ns, n, d.opposite(), pos, new);
        if new_n != ns {
            self.set_block(n, new_n, flag::CLIENTS);
        }
    }

    // Saplings.

    /// `SaplingBlock.advanceTree`: a sapling at stage 0 moves to stage 1, one at stage 1 grows.
    pub(crate) fn advance_tree(&mut self, s: StateId, pos: Pos) {
        if self.p.data.get(s, "stage") == Some("0") {
            self.set_block(pos, self.p.data.with(s, "stage", "1"), flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
            return;
        }
        let Some(grower) = self.p.info(s).fields.get("treeGrower").and_then(Value::as_str).map(str::to_string) else {
            self.note(pos, "grows a tree the simulator does not know");
            return;
        };
        self.grow_tree(&grower, s, pos);
    }

    /// `TreeGrower.growTree`: a mega tree drawn first, grown from a 2x2 of saplings if one is
    /// found; else a tree drawn among those with flowers near or the plain ones.
    pub(crate) fn grow_tree(&mut self, grower: &str, s: StateId, pos: Pos) -> bool {
        let Some(g) = self.p.data.tree_growers.get(grower).cloned() else {
            self.note(pos, "grows a tree the simulator does not know");
            return false;
        };
        self.chance(pos, "the tree a sapling grows into, and its shape, are drawn by chance");
        let mega = pick(g.mega_trees.iter().map(|e| e.1), &mut self.random).map(|i| g.mega_trees[i].0.clone());
        if let Some(key) = mega
            && self.p.data.features.contains_key(&key)
            && let Some((dx, dz, saplings)) = self.two_by_two(s, pos)
        {
            for &(_, p) in &saplings {
                self.remove_sapling(p);
            }
            if self.grow_feature(&key, at(pos, dx, 0, dz)) {
                return true;
            }
            for &(st, p) in &saplings {
                self.set_block(p, st, flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
            }
            return false;
        }
        let flowers = self.has_flowers(pos);
        let list = if flowers && !g.flower_trees.is_empty() { &g.flower_trees } else { &g.trees };
        let Some(i) = pick(list.iter().map(|e| e.1), &mut self.random) else { return false };
        let key = list[i].0.clone();
        if !self.p.data.features.contains_key(&key) {
            return false;
        }
        self.remove_sapling(pos);
        if self.grow_feature(&key, pos) {
            return true;
        }
        self.set_block(pos, s, flag::INVISIBLE | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS);
        false
    }

    /// Places the configured tree `key` at `pos`, noting one the simulator cannot read.
    pub(crate) fn grow_feature(&mut self, key: &str, pos: Pos) -> bool {
        match self.tree_feature(key) {
            Some(t) => self.place_tree(&t, pos),
            None => {
                self.note(pos, format!("grows {key}, a feature the simulator does not copy"));
                false
            }
        }
    }

    /// `TreeGrower.removeSapling`: the fluid it held, or air, without updates.
    fn remove_sapling(&mut self, pos: Pos) {
        let empty = self.legacy_block(self.fluid_at(pos));
        let fl = flag::CLIENTS | flag::KNOWN_SHAPE | flag::SUPPRESS_DROPS | flag::SKIP_BLOCK_ENTITY_SIDEEFFECTS | flag::SKIP_ON_PLACE;
        self.set_block(pos, empty, fl);
    }

    /// `TreeGrower.findTwoByTwoSaplingPos`: the first 2x2 of the same block that holds `pos`.
    #[allow(clippy::type_complexity)]
    pub(crate) fn two_by_two(&self, s: StateId, pos: Pos) -> Option<(i32, i32, Vec<(StateId, Pos)>)> {
        let block = self.block(s);
        for dx in [0, -1] {
            for dz in [0, -1] {
                let four: Vec<(StateId, Pos)> =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().map(|(x, z)| at(pos, dx + x, 0, dz + z)).map(|p| (self.get(p), p)).collect();
                if four.iter().all(|&(st, _)| self.block(st) == block) {
                    return Some((dx, dz, four));
                }
            }
        }
        None
    }

    /// `TreeGrower.hasFlowers`: a flower within two blocks across and one up or down.
    pub(crate) fn has_flowers(&self, pos: Pos) -> bool {
        !self.find_blocks_in(at(pos, -2, -1, -2), at(pos, 2, 1, 2), |s| self.p.info(s).has_tag("minecraft:flowers")).is_empty()
    }
}

/// `Direction.Axis` names.
pub(crate) fn axis_name(d: Dir) -> &'static str {
    match d {
        Dir::East | Dir::West => "x",
        Dir::Up | Dir::Down => "y",
        Dir::North | Dir::South => "z",
    }
}

pub(crate) fn json_pred(v: &Value) -> Option<Pred> {
    let m = v.as_object()?;
    let offset = match m.get("offset") {
        Some(Value::Array(a)) if a.len() == 3 => Pos::new(a[0].as_i64()? as i32, a[1].as_i64()? as i32, a[2].as_i64()? as i32),
        _ => Pos::new(0, 0, 0),
    };
    let list = |k: &str| m.get(k)?.as_array()?.iter().map(json_pred).collect::<Option<Vec<_>>>();
    Some(match m.get("type")?.as_str()? {
        "minecraft:matching_block_tag" => Pred::Tag(m.get("tag")?.as_str()?.trim_start_matches('#').to_string(), offset),
        "minecraft:matching_blocks" => match Blocks::parse(m.get("blocks")?)? {
            Blocks::Ids(ids) => Pred::Blocks(ids, offset),
            Blocks::Tag(tag) => Pred::Tag(tag, offset),
        },
        "minecraft:not" => Pred::Not(Box::new(json_pred(m.get("predicate")?)?)),
        "minecraft:all_of" => Pred::All(list("predicates")?),
        "minecraft:any_of" => Pred::Any(list("predicates")?),
        "minecraft:true" => Pred::True,
        _ => return None,
    })
}

fn json_foliage(m: &Map<String, Value>) -> Option<Foliage> {
    let p = |k: &str| m.get(k).and_then(IntP::parse);
    let kind = match m.get("type")?.as_str()? {
        "minecraft:blob_foliage_placer" => FoliageKind::Blob { height: int(m, "height")? },
        "minecraft:fancy_foliage_placer" => FoliageKind::Fancy { height: int(m, "height")? },
        "minecraft:spruce_foliage_placer" => FoliageKind::Spruce { trunk_height: p("trunk_height")? },
        "minecraft:mega_pine_foliage_placer" => FoliageKind::MegaPine { crown_height: p("crown_height")? },
        "minecraft:acacia_foliage_placer" => FoliageKind::Acacia,
        "minecraft:jungle_foliage_placer" => FoliageKind::MegaJungle { height: int(m, "height")? },
        "minecraft:dark_oak_foliage_placer" => FoliageKind::DarkOak,
        "minecraft:random_spread_foliage_placer" => {
            FoliageKind::RandomSpread { height: p("foliage_height")?, attempts: int(m, "leaf_placement_attempts")? }
        }
        "minecraft:cherry_foliage_placer" => FoliageKind::Cherry {
            height: p("height")?,
            wide_hole: float(m, "wide_bottom_layer_hole_chance")?,
            corner_hole: float(m, "corner_hole_chance")?,
            hanging: float(m, "hanging_leaves_chance")?,
            hanging_extension: float(m, "hanging_leaves_extension_chance")?,
        },
        "minecraft:poplar_foliage_placer" => FoliageKind::Poplar { height: p("height")?, side_hole: float(m, "side_hole_chance")? },
        _ => return None,
    };
    Some(Foliage { radius: p("radius")?, offset: p("offset")?, kind })
}

/// An `AxisCycle`: the x, y and z of a face walk's a, b and c.
type Cycle = fn(i32, i32, i32) -> (i32, i32, i32);

/// `BitSetDiscreteVoxelShape` over the tree's bounds.
pub(crate) struct Shape {
    lo: Pos,
    size: [i32; 3],
    bits: Vec<bool>,
}

impl Shape {
    fn new(lo: Pos, hi: Pos) -> Shape {
        let size = [hi.x - lo.x + 1, hi.y - lo.y + 1, hi.z - lo.z + 1];
        Shape { lo, size, bits: vec![false; (size[0] * size[1] * size[2]) as usize] }
    }

    fn inside(&self, p: Pos) -> bool {
        let (x, y, z) = (p.x - self.lo.x, p.y - self.lo.y, p.z - self.lo.z);
        (0..self.size[0]).contains(&x) && (0..self.size[1]).contains(&y) && (0..self.size[2]).contains(&z)
    }

    fn index(&self, p: Pos) -> usize {
        let (x, y, z) = (p.x - self.lo.x, p.y - self.lo.y, p.z - self.lo.z);
        ((x * self.size[1] + y) * self.size[2] + z) as usize
    }

    fn fill(&mut self, p: Pos) {
        if self.inside(p) {
            let i = self.index(p);
            self.bits[i] = true;
        }
    }

    fn full(&self, p: Pos) -> bool {
        self.inside(p) && self.bits[self.index(p)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rules;
    use rdk_core::BlockState;
    use rdk_core::data::GameData;
    use std::sync::Arc;

    fn sim() -> Sim {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.rdk/instances/josanism/game.json");
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| panic!("no game data at {path}"));
        let data = Arc::new(GameData::from_json(&text).expect("game data"));
        Sim::new(data.clone(), Rules { random_tick_speed: 0, ..Rules::detect(&data) })
    }

    fn state(sim: &Sim, text: &str) -> StateId {
        sim.p.data.id_of(&BlockState::parse(text).unwrap()).unwrap()
    }

    fn row(x: i32) -> Pos {
        Pos::new(x, 0, 0)
    }

    fn distance(sim: &Sim, x: i32) -> &str {
        sim.p.data.get(sim.get(row(x)), "distance").unwrap_or("-")
    }

    /// `TreeFeature.updateLeaves`: leaves with a greater or the same distance get theirs from the
    /// trunk and pass it on up to 6. Leaves nearer to another log stay and pass nothing on.
    #[test]
    fn leaves_nearer_to_another_log_keep_their_distance() {
        for (third, want) in [(7, ["1", "2", "3", "4", "5", "6", "7"]), (1, ["1", "2", "1", "7", "7", "7", "7"])] {
            let mut sim = sim();
            let log = state(&sim, "oak_log");
            sim.put(row(0), log);
            for x in 1..=7 {
                let d = if x == 3 { third } else { 7 };
                let s = state(&sim, &format!("oak_leaves[distance={d}]"));
                sim.put(row(x), s);
            }
            let mut g = Grown {
                roots: PosSet::new(),
                trunks: PosSet::new(),
                foliage: PosSet::new(),
                decorations: PosSet::new(),
            };
            g.trunks.add(row(0));
            let shape = sim.update_leaves(row(0), row(7), &g);
            assert_eq!([1, 2, 3, 4, 5, 6, 7].map(|x| distance(&sim, x)), want, "the third at {third}");
            assert_eq!(shape.full(row(3)), third == 7);
        }
    }

    /// `StraightTrunkPlacer.placeTrunk` with a `trunk_width` of 2: four columns from the origin to
    /// the south-east, and one wide crown.
    #[test]
    fn a_straight_trunk_may_be_two_wide() {
        let trunk = |width: Option<i32>| {
            let mut v = serde_json::json!({
                "type": "minecraft:straight_trunk_placer", "base_height": 3, "height_rand_a": 0, "height_rand_b": 0
            });
            if let Some(w) = width {
                v["trunk_width"] = w.into();
            }
            v
        };
        for (width, logs) in [(None, Some(1)), (Some(1), Some(1)), (Some(2), Some(4)), (Some(3), None)] {
            let mut sim = sim();
            sim.seed(1);
            let kind = sim.json_trunk(trunk(width).as_object().unwrap());
            assert_eq!(kind.is_some(), logs.is_some(), "{width:?}");
            let Some(kind) = kind else { continue };
            let mut tree = sim.tree_feature("minecraft:oak").expect("the oak");
            tree.trunk = kind;
            for x in -8..=8 {
                for z in -8..=8 {
                    let dirt = state(&sim, "dirt");
                    sim.put(Pos::new(x, 0, z), dirt);
                }
            }
            assert!(sim.place_tree(&tree, Pos::new(0, 1, 0)));
            for y in 1..=3 {
                let oak = |x: i32, z: i32| sim.p.info(sim.get(Pos::new(x, y, z))).id == "minecraft:oak_log";
                let at: Vec<(i32, i32)> =
                    (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))).filter(|&(x, z)| oak(x, z)).collect();
                assert_eq!(at.len(), logs.unwrap(), "{width:?} at y {y}: {at:?}");
                assert!(at.iter().all(|&(x, z)| (0..2).contains(&x) && (0..2).contains(&z)), "{at:?}");
            }
        }
    }
}

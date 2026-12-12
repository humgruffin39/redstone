//! Long jumps (goats and frogs): `LongJumpMidJump`, `LongJumpToRandomPos` and
//! `LongJumpToPreferredBlock`, with `LongJumpUtil.calculateJumpVectorForAngle`.

use super::idle::sample;
use crate::Sim;
use crate::entity::Aabb;
use crate::mob::brain::behavior::{Behavior, BehaviorControl, Task};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, PositionTracker};
use crate::path::{Path, PathType, path_type_static};
use crate::random::LegacyRandom;
use rdk_core::Pos;
use rdk_core::data::flags;

/// What a mob does as it starts or ends a long jump beside the behaviors' own: `setPose`
/// (`LONG_JUMPING` when true, `STANDING` when false), which changes a goat's size.
pub type PoseHook = fn(&mut Sim, usize, bool);

/// `LongJumpMidJump`: while in the air after a long jump, friction is off; on landing it slows
/// and the next jump is a drawn time away.
#[derive(Clone, Debug)]
pub struct LongJumpMidJump {
    /// `timeBetweenLongJumps`.
    pub time_between: (i32, i32),
    pub set_pose: Option<PoseHook>,
}

/// `new LongJumpMidJump(timeBetweenLongJumps, landingSound)`; sounds draw nothing.
pub fn long_jump_mid_jump(time_between: (i32, i32), set_pose: Option<PoseHook>) -> Box<dyn BehaviorControl> {
    let entry = vec![(Memory::LookTarget, MemoryStatus::Registered), (Memory::LongJumpMidJump, MemoryStatus::ValuePresent)];
    Behavior::new(LongJumpMidJump { time_between, set_pose }, entry, 100, 100).boxed()
}

impl Task for LongJumpMidJump {
    fn name(&self) -> &'static str {
        "LongJumpMidJump"
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        !sim.entities[me].on_ground
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        sim.living_mut(me).discard_friction = true;
        if let Some(f) = self.set_pose {
            f(sim, me, true);
        }
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if sim.entities[me].on_ground {
            let v = &mut sim.entities[me].vel;
            v[0] *= 0.1f32 as f64;
            v[2] *= 0.1f32 as f64;
        }
        sim.living_mut(me).discard_friction = false;
        if let Some(f) = self.set_pose {
            f(sim, me, false);
        }
        // RANDOM: `this.timeBetweenLongJumps.sample(level.getRandom())`.
        let t = sample(&mut sim.random, self.time_between.0, self.time_between.1);
        let b = sim.brain_mut(me);
        b.erase(Memory::LongJumpMidJump);
        b.set(Memory::LongJumpCooldownTicks, MemoryValue::Int(t));
    }
}

/// `LongJumpToRandomPos.PossibleJump`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PossibleJump {
    pub target: Pos,
    pub weight: i32,
}

/// `LongJumpToRandomPos` (and `LongJumpToPreferredBlock` when `preferred` is set): looks for a
/// spot within reach it cannot walk to, turns to it for two seconds and jumps.
#[derive(Clone, Debug)]
pub struct LongJumpToRandomPos {
    pub time_between: (i32, i32),
    pub max_height: i32,
    pub max_width: i32,
    pub max_jump_velocity_multiplier: f32,
    /// `acceptableLandingSpot`.
    pub acceptable: fn(&Sim, usize, Pos) -> bool,
    /// `getDimensions(Pose.LONG_JUMPING)`: width and height.
    pub jumping_dims: fn(&Sim, usize) -> (f32, f32),
    /// `LongJumpToPreferredBlock`'s `preferredBlockTag` and `preferredBlocksChance`.
    pub preferred: Option<(&'static str, f32)>,
    candidates: Vec<PossibleJump>,
    not_preferred: Vec<PossibleJump>,
    wanting_preferred: bool,
    initial_position: Option<[f64; 3]>,
    chosen_jump: Option<[f64; 3]>,
    find_jump_tries: i32,
    prepare_jump_start: i64,
    /// The generator `Collections.shuffle(allowedAngles)` takes: a static `java.util.Random`
    /// the game seeds from the clock.
    shuffle_random: LegacyRandom,
}

/// `LongJumpToRandomPos.ALLOWED_ANGLES`.
const ALLOWED_ANGLES: [i32; 4] = [65, 70, 75, 80];

/// `LongJumpToRandomPos.defaultAcceptableLandingSpot`: a full block below, and no malus here.
pub fn default_acceptable_landing_spot(sim: &Sim, me: usize, pos: Pos) -> bool {
    sim.p.has_flag(sim.get(pos.below()), flags::SOLID_RENDER) && mob_malus(sim, me, path_type_static(sim, pos)) == 0.0
}

/// `Mob.getPathfindingMalus`.
pub fn mob_malus(sim: &Sim, me: usize, t: PathType) -> f32 {
    sim.mob(me).malus[t as usize].unwrap_or_else(|| t.malus())
}

/// `new LongJumpToRandomPos(...)` or, with `preferred`, `new LongJumpToPreferredBlock(...)`.
/// The shuffling generator takes its seed where entities take theirs.
#[allow(clippy::too_many_arguments)]
pub fn long_jump_to_random_pos(
    sim: &mut Sim,
    time_between: (i32, i32),
    max_height: i32,
    max_width: i32,
    max_jump_velocity_multiplier: f32,
    acceptable: fn(&Sim, usize, Pos) -> bool,
    jumping_dims: fn(&Sim, usize) -> (f32, f32),
    preferred: Option<(&'static str, f32)>,
) -> Box<dyn BehaviorControl> {
    let entry = vec![
        (Memory::LookTarget, MemoryStatus::Registered),
        (Memory::LongJumpCooldownTicks, MemoryStatus::ValueAbsent),
        (Memory::LongJumpMidJump, MemoryStatus::ValueAbsent),
    ];
    let t = LongJumpToRandomPos {
        time_between,
        max_height,
        max_width,
        max_jump_velocity_multiplier,
        acceptable,
        jumping_dims,
        preferred,
        candidates: Vec::new(),
        not_preferred: Vec::new(),
        wanting_preferred: false,
        initial_position: None,
        chosen_jump: None,
        find_jump_tries: 0,
        prepare_jump_start: 0,
        shuffle_random: LegacyRandom::new(sim.entity_seeds.next_long()),
    };
    Behavior::new(t, entry, 200, 200).boxed()
}

impl LongJumpToRandomPos {
    /// `LongJumpToRandomPos.getJumpCandidate`: `WeightedRandom.getRandomItem` on the level's
    /// generator, and the pick leaves the list.
    fn random_candidate(&mut self, sim: &mut Sim) -> Option<PossibleJump> {
        let total: i64 = self.candidates.iter().map(|c| c.weight as i64).sum();
        if total == 0 {
            return None;
        }
        // RANDOM: `random.nextInt(totalWeight)` on `level.getRandom()`.
        let mut index = sim.random.next_int(total as i32);
        let k = self.candidates.iter().position(|c| {
            index -= c.weight;
            index < 0
        })?;
        Some(self.candidates.remove(k))
    }

    /// `getJumpCandidate`, `LongJumpToPreferredBlock`'s when it wants its preferred blocks.
    fn jump_candidate(&mut self, sim: &mut Sim) -> Option<PossibleJump> {
        let Some((tag, _)) = self.preferred.filter(|_| self.wanting_preferred) else {
            return self.random_candidate(sim);
        };
        while !self.candidates.is_empty() {
            if let Some(c) = self.random_candidate(sim) {
                if sim.p.info(sim.get(c.target.below())).has_tag(tag) {
                    return Some(c);
                }
                self.not_preferred.push(c);
            }
        }
        if self.not_preferred.is_empty() { None } else { Some(self.not_preferred.remove(0)) }
    }

    /// `pickCandidate`: candidates until one it may land on, can jump to, and cannot walk to.
    fn pick_candidate(&mut self, sim: &mut Sim, me: usize, time: i64) {
        while !self.candidates.is_empty() {
            let Some(c) = self.jump_candidate(sim) else { continue };
            let target = c.target;
            // `isAcceptableLandingPosition`.
            let here = sim.entities[me].block_pos();
            if here.x == target.x && here.z == target.z || !(self.acceptable)(sim, me, target) {
                continue;
            }
            let at = [target.x as f64 + 0.5, target.y as f64 + 0.5, target.z as f64 + 0.5];
            let Some(v) = self.optimal_jump_vector(sim, me, at) else { continue };
            sim.brain_mut(me).set(Memory::LookTarget, MemoryValue::Look(PositionTracker::block(target)));
            let path: Option<Path> = sim.with_nav(me, |s, nav, pm, r| nav.create_path_limited(s, pm, r, target, 0, 8));
            if path.is_none_or(|p| !p.can_reach()) {
                self.chosen_jump = Some(v);
                self.prepare_jump_start = time;
                return;
            }
        }
    }

    /// `calculateOptimalJumpVector`: the allowed angles in a shuffled order, the first that
    /// reaches.
    fn optimal_jump_vector(&mut self, sim: &Sim, me: usize, target: [f64; 3]) -> Option<[f64; 3]> {
        let mut angles = ALLOWED_ANGLES.to_vec();
        // RANDOM: `Collections.shuffle(allowedAngles)` on the static generator: swaps from the
        // end with `nextInt(i)`, which the simulator draws from a generator of its own seed.
        for k in (1..angles.len()).rev() {
            let j = self.shuffle_random.next_int(k as i32 + 1) as usize;
            angles.swap(k, j);
        }
        let jump = sim.living(me).attributes.value("minecraft:jump_strength");
        let max_velocity = (jump * self.max_jump_velocity_multiplier as f64) as f32;
        let dims = (self.jumping_dims)(sim, me);
        angles.into_iter().find_map(|a| jump_vector_for_angle(sim, me, target, max_velocity, a, Some(dims)))
    }
}

/// `LongJumpUtil.calculateJumpVectorForAngle`; with `dims`, the jumping size, the path is checked
/// for collisions (`checkCollision`).
pub fn jump_vector_for_angle(
    sim: &Sim,
    me: usize,
    target: [f64; 3],
    max_velocity: f32,
    angle: i32,
    dims: Option<(f32, f32)>,
) -> Option<[f64; 3]> {
    let p = sim.entities[me].pos;
    let plane = normalize([target[0] - p[0], 0.0, target[2] - p[2]]);
    let plane = [plane[0] * 0.5, plane[1] * 0.5, plane[2] * 0.5];
    let to = [target[0] - plane[0], target[1] - plane[1], target[2] - plane[2]];
    let d = [to[0] - p[0], to[1] - p[1], to[2] - p[2]];
    let angrad = angle as f32 * std::f32::consts::PI / 180.0;
    let xz_ang = d[2].atan2(d[0]);
    let r2 = d[0] * d[0] + d[2] * d[2];
    let r = r2.sqrt();
    let y = d[1];
    let g = sim.entities[me].gravity();
    let sin2ang = ((2.0f32 * angrad) as f64).sin();
    let cosangsqr = (angrad as f64).cos().powf(2.0);
    let sinangrad = (angrad as f64).sin();
    let cosangrad = (angrad as f64).cos();
    let (sinxz, cosxz) = (xz_ang.sin(), xz_ang.cos());
    let v0sqr = r2 * g / (r * sin2ang - 2.0 * y * cosangsqr);
    if v0sqr < 0.0 {
        return None;
    }
    let v0 = v0sqr.sqrt();
    if v0 > max_velocity as f64 {
        return None;
    }
    let v0r = v0 * cosangrad;
    let v0y = v0 * sinangrad;
    let s = 0.95f32 as f64;
    let Some(dims) = dims else { return Some([v0r * cosxz * s, v0y * s, v0r * sinxz * s]) };
    let samples = (r / v0r).ceil() as i32 * 2;
    let mut ri = 0.0;
    let mut previous: Option<[f64; 3]> = None;
    for _ in 0..samples - 1 {
        ri += r / samples as f64;
        let yi = sinangrad / cosangrad * ri - ri.powf(2.0) * g / (2.0 * v0sqr * cosangrad.powf(2.0));
        let sample_pos = [p[0] + ri * cosxz, p[1] + yi, p[2] + ri * sinxz];
        if let Some(prev) = previous
            && !is_clear_transition(sim, me, dims, prev, sample_pos)
        {
            return None;
        }
        previous = Some(sample_pos);
    }
    Some([v0r * cosxz * s, v0y * s, v0r * sinxz * s])
}

/// `Vec3.normalize`.
fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1.0e-5f32 as f64 { [0.0; 3] } else { [v[0] / l, v[1] / l, v[2] / l] }
}

/// `EntityDimensions.makeBoundingBox(pos)`.
fn dims_box(dims: (f32, f32), at: [f64; 3]) -> Aabb {
    let w = dims.0 as f64 / 2.0;
    [at[0] - w, at[1], at[2] - w, at[0] + w, at[1] + dims.1 as f64, at[2] + w]
}

/// `LongJumpUtil.isClearTransition`.
fn is_clear_transition(sim: &Sim, me: usize, dims: (f32, f32), a: [f64; 3], b: [f64; 3]) -> bool {
    let dir = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let min = dims.0.min(dims.1) as f64;
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    let checks = (len / min).ceil() as i32;
    let n = normalize(dir);
    let step = min * 0.9f32 as f64;
    let ctx = sim.coll_ctx(me);
    let mut next = a;
    for k in 0..checks {
        next = if k == checks - 1 { b } else { [next[0] + n[0] * step, next[1] + n[1] * step, next[2] + n[2] * step] };
        if !sim.no_collision(&dims_box(dims, next), &ctx) {
            return false;
        }
    }
    true
}

impl Task for LongJumpToRandomPos {
    fn name(&self) -> &'static str {
        if self.preferred.is_some() { "LongJumpToPreferredBlock" } else { "LongJumpToRandomPos" }
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = &sim.entities[me];
        let here = sim.get(e.block_pos());
        let can_start =
            e.on_ground && !sim.is_in_water(me) && !sim.is_in_lava(me) && sim.p.info(here).id != "minecraft:honey_block";
        if !can_start {
            // RANDOM: `this.timeBetweenLongJumps.sample(level.getRandom()) / 2`.
            let t = sample(&mut sim.random, self.time_between.0, self.time_between.1) / 2;
            sim.brain_mut(me).set(Memory::LongJumpCooldownTicks, MemoryValue::Int(t));
        }
        can_start
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        let valid = self.initial_position == Some(sim.entities[me].pos)
            && self.find_jump_tries > 0
            && !sim.is_in_water(me)
            && (self.chosen_jump.is_some() || !self.candidates.is_empty());
        if !valid && !sim.brain(me).has_memory(Memory::LongJumpMidJump) {
            // RANDOM: `this.timeBetweenLongJumps.sample(level.getRandom()) / 2`.
            let t = sample(&mut sim.random, self.time_between.0, self.time_between.1) / 2;
            let b = sim.brain_mut(me);
            b.set(Memory::LongJumpCooldownTicks, MemoryValue::Int(t));
            b.erase(Memory::LookTarget);
        }
        valid
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        self.chosen_jump = None;
        self.find_jump_tries = 20;
        self.initial_position = Some(sim.entities[me].pos);
        let m = sim.entities[me].block_pos();
        let (w, h) = (self.max_width, self.max_height);
        self.candidates.clear();
        // `BlockPos.betweenClosedStream`: x fastest, then y, then z.
        for z in m.z - w..=m.z + w {
            for y in m.y - h..=m.y + h {
                for x in m.x - w..=m.x + w {
                    let p = Pos::new(x, y, z);
                    if p == m {
                        continue;
                    }
                    let (dx, dy, dz) = ((x - m.x) as f64, (y - m.y) as f64, (z - m.z) as f64);
                    let weight = (dx * dx + dy * dy + dz * dz).ceil() as i32;
                    self.candidates.push(PossibleJump { target: p, weight });
                }
            }
        }
        if let Some((_, chance)) = self.preferred {
            self.not_preferred.clear();
            // RANDOM: `body.getRandom().nextFloat() < this.preferredBlocksChance`.
            self.wanting_preferred = sim.entities[me].random.next_float() < chance;
        }
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, time: i64) {
        if let Some(jump) = self.chosen_jump {
            if time - self.prepare_jump_start >= 40 {
                let l = sim.living_mut(me);
                l.y_rot = l.y_body_rot;
                l.discard_friction = true;
                let org = (jump[0] * jump[0] + jump[1] * jump[1] + jump[2] * jump[2]).sqrt();
                let boost = org + sim.jump_boost_power(me) as f64;
                let s = boost / org;
                sim.entities[me].vel = [jump[0] * s, jump[1] * s, jump[2] * s];
                sim.brain_mut(me).set(Memory::LongJumpMidJump, MemoryValue::Bool(true));
            }
        } else {
            self.find_jump_tries -= 1;
            self.pick_candidate(sim, me, time);
        }
    }
}

impl Sim {
    /// `LivingEntity.getJumpBoostPower`.
    pub fn jump_boost_power(&self, i: usize) -> f32 {
        self.living(i).effect("minecraft:jump_boost").map_or(0.0, |e| 0.1 * (e.amplifier as f32 + 1.0))
    }

    /// `Entity.isInLava`.
    pub fn is_in_lava(&self, i: usize) -> bool {
        let e = &self.entities[i];
        !e.first_tick && e.in_lava > 0.0
    }
}

//! `RandomStroll.fly` and `RandomStroll.swim`: the strolls of fliers and swimmers, which pick
//! their walk targets as `RandomStroll.stroll` does but elsewhere.

use crate::Sim;
use crate::mob::brain::behavior::{BehaviorControl, OneShot, Trigger};
use crate::mob::brain::memory::{Memory, MemoryStatus, MemoryValue, WalkTarget};
use crate::mob::goals::{random_swimmable_pos, view_vector_old};
use crate::path::containing;

/// How a [`RandomFlyOrSwim`] picks where to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrollIn {
    /// `getTargetFlyPos(body, 10, 7)`: `AirAndWaterRandomPos` the way it looks, any time.
    Air,
    /// `getTargetSwimPos`: farther and farther swimmable places, only while in water.
    Water,
}

/// `RandomStroll.strollFlyOrSwim` for `fly` and `swim`.
#[derive(Clone, Debug)]
pub struct RandomFlyOrSwim {
    pub speed: f32,
    pub stroll_in: StrollIn,
}

/// `RandomStroll.fly(speedModifier)`.
pub fn random_stroll_fly(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(RandomFlyOrSwim { speed, stroll_in: StrollIn::Air })
}

/// `RandomStroll.swim(speedModifier)`.
pub fn random_stroll_swim(speed: f32) -> Box<dyn BehaviorControl> {
    OneShot::boxed(RandomFlyOrSwim { speed, stroll_in: StrollIn::Water })
}

/// `RandomStroll.SWIM_XY_DISTANCE_TIERS`.
const SWIM_XY_DISTANCE_TIERS: [(i32, i32); 6] = [(1, 1), (3, 3), (5, 5), (6, 5), (7, 7), (10, 7)];

/// `RandomStroll.getTargetFlyPos(body, 10, 7)`.
pub fn target_fly_pos(sim: &mut Sim, me: usize, h: i32, v: i32) -> Option<[f64; 3]> {
    let d = view_vector_old(sim, me);
    let dir = [d[0], d[2]];
    // RANDOM: `AirAndWaterRandomPos.getPos(body, h, v, -2, x, z, PI / 2)`, from the mob's generator.
    sim.with_nav(me, |s, nav, pm, r| {
        crate::path::air_and_water_pos(s, pm, nav, r, h, v, -2, dir, std::f32::consts::FRAC_PI_2 as f64, &mut |p| {
            s.walk_target_value(me, p) as f64
        })
    })
}

/// `GoalUtils.mobRestricted(mob, horizontalDist)`.
fn mob_restricted(sim: &Sim, me: usize, h: f64) -> bool {
    let m = sim.mob(me);
    if !m.has_home() {
        return false;
    }
    let p = sim.entities[me].pos;
    let c = [m.home.x as f64 + 0.5, m.home.y as f64 + 0.5, m.home.z as f64 + 0.5];
    let d = [c[0] - p[0], c[1] - p[1], c[2] - p[2]];
    let r = m.home_radius as f64 + h + 1.0;
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < r * r
}

/// `Mob.isWithinHome(Vec3)`: from the home block's center.
fn within_home(sim: &Sim, me: usize, at: [f64; 3]) -> bool {
    let m = sim.mob(me);
    if m.home_radius == -1 {
        return true;
    }
    let c = [m.home.x as f64 + 0.5, m.home.y as f64 + 0.5, m.home.z as f64 + 0.5];
    let d = [c[0] - at[0], c[1] - at[1], c[2] - at[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < (m.home_radius * m.home_radius) as f64
}

/// `RandomStroll.getTargetSwimPos`: a swimmable place a tier away, then each farther tier along
/// the way to the last found, as long as it is in a fluid and within the home.
pub fn target_swim_pos(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    let mut fallback: Option<[f64; 3]> = None;
    let mut target: Option<[f64; 3]> = None;
    for (h, v) in SWIM_XY_DISTANCE_TIERS {
        target = match fallback {
            // RANDOM: `BehaviorUtils.getRandomSwimmablePos(body, h, v)`, from the mob's generator.
            None => random_swimmable_pos(sim, me, h, v),
            Some(f) => {
                let p = sim.entities[me].pos;
                let d = [f[0] - p[0], f[1] - p[1], f[2] - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                // `Vec3.normalize`: zero when shorter than 1.0E-5.
                let n = if len < 1.0e-5 { [0.0; 3] } else { [d[0] / len, d[1] / len, d[2] / len] };
                Some([p[0] + n[0] * h as f64, p[1] + n[1] * v as f64, p[2] + n[2] * h as f64])
            }
        };
        let restrict = mob_restricted(sim, me, h as f64);
        let Some(t) = target else { return fallback };
        if sim.fluid_at(containing(t[0], t[1], t[2])).is_none() || restrict && !within_home(sim, me, t) {
            return fallback;
        }
        fallback = target;
    }
    target
}

impl Trigger for RandomFlyOrSwim {
    fn name(&self) -> &'static str {
        "RandomStroll"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::WalkTarget]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::WalkTarget, MemoryStatus::ValueAbsent) {
            return false;
        }
        let p = match self.stroll_in {
            StrollIn::Air => target_fly_pos(sim, me, 10, 7),
            StrollIn::Water => {
                if !sim.is_in_water(me) {
                    return false;
                }
                target_swim_pos(sim, me)
            }
        };
        let v = p.map(|p| MemoryValue::Walk(WalkTarget::to_point(p, self.speed, 0)));
        sim.brain_mut(me).set_opt(Memory::WalkTarget, v);
        true
    }
}

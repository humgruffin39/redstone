//! Random walk targets: `RandomPos`, `DefaultRandomPos`, `LandRandomPos`, `AirRandomPos`,
//! `AirAndWaterRandomPos`, `HoverRandomPos` and the `GoalUtils` checks they make. Each draws from
//! the mob's own generator (`mob.getRandom()`) in the game's order, and weighs candidates by the
//! mob's `getWalkTargetValue`, which the caller passes as `weight`.

use super::nav::Navigation;
use super::{PathMob, closer_to_center_than, containing, path_type_static};
use crate::Sim;
use crate::fluids::FluidKind;
use crate::random::LegacyRandom;
use rdk_core::Pos;
use rdk_core::data::flags;

/// What the target pickers read: the level, the mob, its navigation and its generator.
struct Env<'a, 'b> {
    sim: &'a Sim,
    mob: &'a PathMob,
    nav: &'a Navigation,
    random: &'b mut LegacyRandom,
}

/// `RandomPos.RANDOM_POS_ATTEMPTS`.
const ATTEMPTS: usize = 10;

impl Env<'_, '_> {
    /// `GoalUtils.mobRestricted`: whether the mob's home is near enough to keep it in.
    fn mob_restricted(&self, horizontal: f64) -> bool {
        let m = self.mob;
        m.has_home() && closer_to_center_than(m.home_pos, m.pos, m.home_radius as f64 + horizontal + 1.0)
    }

    /// `GoalUtils.isOutsideLimits`.
    fn outside_limits(&self, p: Pos) -> bool {
        p.y < self.sim.min_y() || p.y > self.sim.max_y()
    }

    /// `GoalUtils.isRestricted`.
    fn restricted(&self, restrict: bool, p: Pos) -> bool {
        restrict && !self.mob.is_within_home(p)
    }

    /// `GoalUtils.isNotStable`.
    fn not_stable(&self, p: Pos) -> bool {
        !self.nav.is_stable_destination(self.sim, self.mob, p)
    }

    /// `GoalUtils.isWater`.
    fn water(&self, p: Pos) -> bool {
        self.sim.fluid_at(p).is_some_and(|f| f.kind == FluidKind::Water)
    }

    /// `GoalUtils.hasMalus`: any malus other than none for the block's type.
    fn has_malus(&self, p: Pos) -> bool {
        self.mob.get_malus(path_type_static(self.sim, p)) != 0.0
    }

    /// `GoalUtils.isSolid`.
    fn solid(&self, p: Pos) -> bool {
        self.sim.p.has_flag(self.sim.get(p), flags::SOLID)
    }

    /// `RandomPos.generateRandomDirection`.
    fn direction(&mut self, horizontal: i32, vertical: i32) -> Pos {
        // `nextInt` for x, then y, then z.
        let x = self.random.next_int(2 * horizontal + 1) - horizontal;
        let y = self.random.next_int(2 * vertical + 1) - vertical;
        let z = self.random.next_int(2 * horizontal + 1) - horizontal;
        Pos::new(x, y, z)
    }

    /// `RandomPos.generateRandomDirectionWithinRadians`: a step within `max_radians` of the
    /// direction (x, z), none if it lands outside the square.
    #[allow(clippy::too_many_arguments)]
    fn direction_within_radians(
        &mut self,
        min_horizontal: f64,
        max_horizontal: f64,
        vertical: i32,
        flying_height: i32,
        x_dir: f64,
        z_dir: f64,
        max_radians: f64,
    ) -> Option<Pos> {
        let center = crate::minecart::atan2(z_dir, x_dir) - std::f64::consts::FRAC_PI_2 as f32 as f64;
        // `nextFloat` for the angle, then `nextDouble` for the distance.
        let angle = center + (2.0f32 * self.random.next_float() - 1.0f32) as f64 * max_radians;
        let t = self.random.next_double().sqrt();
        let dist = (min_horizontal + t * (max_horizontal - min_horizontal)) * 2.0f32.sqrt() as f64;
        let xt = -dist * angle.sin();
        let zt = dist * angle.cos();
        if xt.abs() > max_horizontal || zt.abs() > max_horizontal {
            return None;
        }
        // `nextInt` for the height.
        let yt = self.random.next_int(2 * vertical + 1) - vertical + flying_height;
        Some(containing(xt, yt as f64, zt))
    }

    /// `RandomPos.generateRandomPosTowardDirection`: the step from the mob, pulled half the
    /// distance towards home if it has one.
    fn toward_direction(&mut self, xz_dist: f64, dir: Pos) -> Pos {
        let m = self.mob;
        let (mut xt, mut zt) = (dir.x as f64, dir.z as f64);
        if m.has_home() && xz_dist > 1.0 {
            let c = m.home_pos;
            // `nextDouble` for x, then z.
            let dx = self.random.next_double() * xz_dist / 2.0;
            if m.pos[0] > c.x as f64 {
                xt -= dx
            } else {
                xt += dx
            }
            let dz = self.random.next_double() * xz_dist / 2.0;
            if m.pos[2] > c.z as f64 { zt -= dz } else { zt += dz }
        }
        containing(xt + m.pos[0], dir.y as f64 + m.pos[1], zt + m.pos[2])
    }

    /// `DefaultRandomPos.generateRandomPosTowardDirection`.
    fn default_toward(&mut self, horizontal: i32, restrict: bool, dir: Pos) -> Option<Pos> {
        let p = self.toward_direction(horizontal as f64, dir);
        let ok = !self.outside_limits(p) && !self.restricted(restrict, p) && !self.not_stable(p) && !self.has_malus(p);
        ok.then_some(p)
    }

    /// `LandRandomPos.generateRandomPosTowardDirection`.
    fn land_toward(&mut self, horizontal: f64, restrict: bool, dir: Pos) -> Option<Pos> {
        let p = self.toward_direction(horizontal, dir);
        let ok = !self.outside_limits(p) && !self.restricted(restrict, p) && !self.not_stable(p);
        ok.then_some(p)
    }

    /// `RandomPos.moveUpOutOfSolid`.
    fn up_out_of_solid(&self, p: Pos) -> Pos {
        if !self.solid(p) {
            return p;
        }
        let mut q = p.above();
        while q.y <= self.sim.max_y() && self.solid(q) {
            q = q.above();
        }
        q
    }

    /// `RandomPos.moveUpToAboveSolid`: out of the ground and up to `above` more blocks of air.
    fn up_to_above_solid(&self, p: Pos, above: i32) -> Pos {
        assert!(above >= 0, "aboveSolidAmount was {above}, expected >= 0");
        if !self.solid(p) {
            return p;
        }
        let mut q = p.above();
        while q.y <= self.sim.max_y() && self.solid(q) {
            q = q.above();
        }
        let first = q.y;
        while q.y <= self.sim.max_y() && q.y - first < above {
            q = q.above();
            if self.solid(q) {
                q = q.below();
                break;
            }
        }
        q
    }

    /// `LandRandomPos.movePosUpOutOfSolid`.
    fn land_up_out_of_solid(&self, p: Pos) -> Option<Pos> {
        let p = self.up_out_of_solid(p);
        (!self.water(p) && !self.has_malus(p)).then_some(p)
    }

    /// `AirAndWaterRandomPos.generateRandomPos`.
    #[allow(clippy::too_many_arguments)]
    fn air_and_water(
        &mut self,
        horizontal: i32,
        vertical: i32,
        flying_height: i32,
        x_dir: f64,
        z_dir: f64,
        max_radians: f64,
        restrict: bool,
    ) -> Option<Pos> {
        let dir =
            self.direction_within_radians(0.0, horizontal as f64, vertical, flying_height, x_dir, z_dir, max_radians)?;
        let p = self.toward_direction(horizontal as f64, dir);
        if self.outside_limits(p) || self.restricted(restrict, p) {
            return None;
        }
        let p = self.up_out_of_solid(p);
        (!self.has_malus(p)).then_some(p)
    }
}

/// `RandomPos.generateRandomPos`: the best weighted of ten candidates, at the bottom centre of
/// its block.
fn best_of(
    env: &mut Env,
    weight: &mut dyn FnMut(Pos) -> f64,
    mut next: impl FnMut(&mut Env) -> Option<Pos>,
) -> Option<[f64; 3]> {
    let mut best_weight = f64::NEG_INFINITY;
    let mut best = None;
    for _ in 0..ATTEMPTS {
        if let Some(p) = next(env) {
            let w = weight(p);
            if w > best_weight {
                best_weight = w;
                best = Some(p);
            }
        }
    }
    best.map(|p| [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5])
}

/// `DefaultRandomPos.getPos`.
#[allow(clippy::too_many_arguments)]
pub fn default_pos(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        let dir = e.direction(horizontal, vertical);
        e.default_toward(horizontal, restrict, dir)
    })
}

/// `DefaultRandomPos.getPosTowards`.
#[allow(clippy::too_many_arguments)]
pub fn default_pos_towards(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    towards: [f64; 3],
    max_radians: f64,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let dir = [towards[0] - mob.pos[0], towards[2] - mob.pos[2]];
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        let d = e.direction_within_radians(0.0, horizontal as f64, vertical, 0, dir[0], dir[1], max_radians)?;
        e.default_toward(horizontal, restrict, d)
    })
}

/// `DefaultRandomPos.getPosAway`.
#[allow(clippy::too_many_arguments)]
pub fn default_pos_away(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    avoid: [f64; 3],
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let dir = [mob.pos[0] - avoid[0], mob.pos[2] - avoid[2]];
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    let quarter = std::f64::consts::FRAC_PI_2 as f32 as f64;
    best_of(&mut env, weight, |e| {
        let d = e.direction_within_radians(0.0, horizontal as f64, vertical, 0, dir[0], dir[1], quarter)?;
        e.default_toward(horizontal, restrict, d)
    })
}

/// `LandRandomPos.getPos`: a stable block on land, out of the ground.
#[allow(clippy::too_many_arguments)]
pub fn land_pos(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        let dir = e.direction(horizontal, vertical);
        let p = e.land_toward(horizontal as f64, restrict, dir)?;
        e.land_up_out_of_solid(p)
    })
}

/// `LandRandomPos.getPosInDirection`.
#[allow(clippy::too_many_arguments)]
fn land_in_direction(
    env: &mut Env,
    min_horizontal: f64,
    max_horizontal: f64,
    vertical: i32,
    dir: [f64; 2],
    restrict: bool,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let quarter = std::f64::consts::FRAC_PI_2 as f32 as f64;
    best_of(env, weight, |e| {
        let d = e.direction_within_radians(min_horizontal, max_horizontal, vertical, 0, dir[0], dir[1], quarter)?;
        let p = e.land_toward(max_horizontal, restrict, d)?;
        e.land_up_out_of_solid(p)
    })
}

/// `LandRandomPos.getPosTowards`.
#[allow(clippy::too_many_arguments)]
pub fn land_pos_towards(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    towards: [f64; 3],
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let dir = [towards[0] - mob.pos[0], towards[2] - mob.pos[2]];
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    land_in_direction(&mut env, 0.0, horizontal as f64, vertical, dir, restrict, weight)
}

/// `LandRandomPos.getPosAway(mob, horizontalDist, verticalDist, avoidPos)`.
#[allow(clippy::too_many_arguments)]
pub fn land_pos_away(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    avoid: [f64; 3],
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    land_pos_away_between(sim, mob, nav, random, 0.0, horizontal as f64, vertical, avoid, weight)
}

/// `LandRandomPos.getPosAway(mob, minHorizontalDist, maxHorizontalDist, verticalDist,
/// avoidPos)`: standing on the spot, it picks a direction at random first.
#[allow(clippy::too_many_arguments)]
pub fn land_pos_away_between(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    min_horizontal: f64,
    max_horizontal: f64,
    vertical: i32,
    avoid: [f64; 3],
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let away = [mob.pos[0] - avoid[0], mob.pos[1] - avoid[1], mob.pos[2] - avoid[2]];
    let mut dir = [away[0], away[2]];
    if (away[0] * away[0] + away[1] * away[1] + away[2] * away[2]).sqrt() == 0.0 {
        // `nextDouble` for x, then z.
        let x = random.next_double() - 0.5;
        let z = random.next_double() - 0.5;
        dir = [x, z];
    }
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(max_horizontal);
    land_in_direction(&mut env, min_horizontal, max_horizontal, vertical, dir, restrict, weight)
}

/// `AirRandomPos.getPosTowards`: a block in the air or water towards a place, not in water.
#[allow(clippy::too_many_arguments)]
pub fn air_pos_towards(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    flying_height: i32,
    towards: [f64; 3],
    max_radians: f64,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let dir = [towards[0] - mob.pos[0], towards[2] - mob.pos[2]];
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        let p = e.air_and_water(horizontal, vertical, flying_height, dir[0], dir[1], max_radians, restrict)?;
        (!e.water(p)).then_some(p)
    })
}

/// `AirAndWaterRandomPos.getPos`.
#[allow(clippy::too_many_arguments)]
pub fn air_and_water_pos(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    flying_height: i32,
    dir: [f64; 2],
    max_radians: f64,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        e.air_and_water(horizontal, vertical, flying_height, dir[0], dir[1], max_radians, restrict)
    })
}

/// `HoverRandomPos.getPos`: a block some way above the ground, between `hover_min` and
/// `hover_max` blocks of air over it.
#[allow(clippy::too_many_arguments)]
pub fn hover_pos(
    sim: &Sim,
    mob: &PathMob,
    nav: &Navigation,
    random: &mut LegacyRandom,
    horizontal: i32,
    vertical: i32,
    dir: [f64; 2],
    max_radians: f32,
    hover_max: i32,
    hover_min: i32,
    weight: &mut dyn FnMut(Pos) -> f64,
) -> Option<[f64; 3]> {
    let mut env = Env { sim, mob, nav, random };
    let restrict = env.mob_restricted(horizontal as f64);
    best_of(&mut env, weight, |e| {
        let d = e.direction_within_radians(0.0, horizontal as f64, vertical, 0, dir[0], dir[1], max_radians as f64)?;
        let p = e.land_toward(horizontal as f64, restrict, d)?;
        // `nextInt` for how high to hover.
        let above = e.random.next_int(hover_max - hover_min + 1) + hover_min;
        let p = e.up_to_above_solid(p, above);
        (!e.water(p) && !e.has_malus(p)).then_some(p)
    })
}

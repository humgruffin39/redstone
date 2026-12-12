//! Goals of water and air: where `RandomSwimmingGoal` and `WaterAvoidingRandomFlyingGoal` go
//! (both are [`RandomStrollGoal`](super::RandomStrollGoal)s), `TryFindLiquidGoal`,
//! `BreathAirGoal`, `DolphinJumpGoal`.

use crate::Sim;
use crate::fluids::FluidKind;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::util::{cos, reduced_tick_delay, sin, wrap_degrees};
use crate::path::{PathComputationType, containing, is_pathfindable};
use rdk_core::Pos;

/// `BehaviorUtils.getRandomSwimmablePos(mob, h, v)`: a `DefaultRandomPos` in a block a swimmer
/// may path through, trying up to 10 more times.
pub fn random_swimmable_pos(sim: &mut Sim, me: usize, h: i32, v: i32) -> Option<[f64; 3]> {
    let mut target = sim.mob_default_random_pos(me, h, v);
    let mut count = 0;
    while let Some(t) = target {
        let s = sim.get(containing(t[0], t[1], t[2]));
        if is_pathfindable(sim, s, PathComputationType::Water) {
            break;
        }
        let tried = count;
        count += 1;
        if tried >= 10 {
            break;
        }
        target = sim.mob_default_random_pos(me, h, v);
    }
    target
}

/// `Entity.getViewVector(0.0F)`: from `xRotO` and, for a living entity, `yHeadRotO`.
pub fn view_vector_old(sim: &Sim, me: usize) -> [f64; 3] {
    let l = sim.living(me);
    let x_rad = l.x_rot_o * (std::f32::consts::PI / 180.0);
    let y_rad = -l.y_head_rot_o * (std::f32::consts::PI / 180.0);
    let (y_cos, y_sin) = (cos(y_rad as f64), sin(y_rad as f64));
    let (x_cos, x_sin) = (cos(x_rad as f64), sin(x_rad as f64));
    [(y_sin * x_cos) as f64, -x_sin as f64, (y_cos * x_cos) as f64]
}

/// `WaterAvoidingRandomFlyingGoal.getPosition`: `HoverRandomPos.getPos(mob, 8, 7, x, z, PI / 2,
/// 3, 1)` the way the mob looks, else `AirAndWaterRandomPos.getPos(mob, 8, 4, -2, x, z, PI / 2)`.
pub fn flying_position(sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
    let d = view_vector_old(sim, me);
    let dir = [d[0], d[2]];
    let radians = std::f32::consts::FRAC_PI_2;
    let hover = sim.with_nav(me, |s, nav, pm, r| {
        crate::path::hover_pos(s, pm, nav, r, 8, 7, dir, radians, 3, 1, &mut |p| s.walk_target_value(me, p) as f64)
    });
    if hover.is_some() {
        return hover;
    }
    sim.with_nav(me, |s, nav, pm, r| {
        crate::path::air_and_water_pos(s, pm, nav, r, 8, 4, -2, dir, radians as f64, &mut |p| {
            s.walk_target_value(me, p) as f64
        })
    })
}

/// Whether the fluid at `pos` is in a fluid tag: `minecraft:water`, `minecraft:lava`, or one
/// of the tags of only still water (`FluidTagsProvider`).
pub fn fluid_in_tag(sim: &Sim, pos: Pos, tag: &str) -> bool {
    let Some(f) = sim.fluid_at(pos) else { return false };
    match tag {
        "minecraft:water" => f.kind == FluidKind::Water,
        "minecraft:dolphin_tries_to_find"
        | "minecraft:axolotl_tries_to_find"
        | "minecraft:frog_tries_to_find_land_near"
        | "minecraft:supports_frogspawn"
        | "minecraft:supports_lily_pad" => f.kind == FluidKind::Water && f.source,
        "minecraft:lava" => f.kind == FluidKind::Lava,
        _ => false,
    }
}

/// `TryFindLiquidGoal`: a mob on the ground out of a fluid heads straight for the first block of
/// it within 2 blocks across and 2 down.
#[derive(Clone, Debug)]
pub struct TryFindLiquidGoal {
    /// `fluidTag`: `minecraft:water` or `minecraft:lava`.
    pub fluid_tag: &'static str,
}

impl TryFindLiquidGoal {
    pub fn new(fluid_tag: &'static str) -> TryFindLiquidGoal {
        TryFindLiquidGoal { fluid_tag }
    }
}

impl Goal for TryFindLiquidGoal {
    goal_basics!("TryFindLiquidGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].on_ground && !fluid_in_tag(sim, sim.entities[me].block_pos(), self.fluid_tag)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let p = sim.entities[me].pos;
        let f = |v: f64| v.floor() as i32;
        let (x0, y0, z0) = (f(p[0] - 2.0), f(p[1] - 2.0), f(p[2] - 2.0));
        let (x1, y1, z1) = (f(p[0] + 2.0), sim.entities[me].block_pos().y, f(p[2] + 2.0));
        // `BlockPos.betweenClosed`: x fastest, then y, then z.
        let mut found = None;
        'search: for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if fluid_in_tag(sim, Pos::new(x, y, z), self.fluid_tag) {
                        found = Some(Pos::new(x, y, z));
                        break 'search;
                    }
                }
            }
        }
        if let Some(t) = found {
            sim.mob_mut(me).move_control.set_wanted_position(t.x as f64, t.y as f64, t.z as f64, 1.0);
        }
    }
}

/// `BreathAirGoal`: a mob short of air (under 140) swims up to the nearest air in the column
/// above it or beside it, within 8 blocks, and will not be interrupted.
#[derive(Clone, Debug, Default)]
pub struct BreathAirGoal;

impl BreathAirGoal {
    pub fn new() -> BreathAirGoal {
        BreathAirGoal
    }

    /// `givesAir`: no fluid (or a bubble column) and a block one may walk through.
    fn gives_air(sim: &Sim, pos: Pos) -> bool {
        let s = sim.get(pos);
        (sim.fluid_at(pos).is_none() || sim.id_is(s, "minecraft:bubble_column"))
            && is_pathfindable(sim, s, PathComputationType::Land)
    }

    /// `findAirPosition`: `BlockPos.neighborColumn` up 8 blocks, the column itself first, then
    /// north, east, south, west.
    fn find_air_position(sim: &mut Sim, me: usize) {
        let b = sim.entities[me].block_pos();
        let steps = [(0, 0), (0, -1), (1, 0), (0, 1), (-1, 0)];
        let mut dest = None;
        'search: for (dx, dz) in steps {
            for y in 0..=8 {
                let p = Pos::new(b.x + dx, b.y + y, b.z + dz);
                if BreathAirGoal::gives_air(sim, p) {
                    dest = Some(p);
                    break 'search;
                }
            }
        }
        let p = sim.entities[me].pos;
        let d = dest.unwrap_or_else(|| containing(p[0], p[1] + 8.0, p[2]));
        sim.mob_move_to(me, [d.x as f64, (d.y + 1) as f64, d.z as f64], 1.0);
    }
}

impl Goal for BreathAirGoal {
    goal_basics!("BreathAirGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.living(me).air < 140
    }

    fn is_interruptable(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
        BreathAirGoal::find_air_position(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        BreathAirGoal::find_air_position(sim, me);
        let l = sim.living(me);
        let input = [l.xxa as f64, l.yya as f64, l.zza as f64];
        sim.move_relative(me, 0.02, input);
        let v = sim.entities[me].vel;
        sim.entity_move(me, v);
    }
}

/// `Direction.fromYRot(yRot)`'s steps along x and z: south, west, north, east.
pub fn motion_step(y_rot: f32) -> (i32, i32) {
    match ((y_rot as f64 / 90.0 + 0.5).floor() as i32) & 3 {
        0 => (0, 1),
        1 => (-1, 0),
        2 => (0, -1),
        _ => (1, 0),
    }
}

/// `DolphinJumpGoal`: now and then, with clear water ahead and air above it, leaps out of the
/// water the way it swims, and noses down as it falls.
#[derive(Clone, Debug)]
pub struct DolphinJumpGoal {
    pub interval: i32,
    breached: bool,
}

impl DolphinJumpGoal {
    /// `new DolphinJumpGoal(dolphin, interval)`.
    pub fn new(interval: i32) -> DolphinJumpGoal {
        DolphinJumpGoal { interval: reduced_tick_delay(interval), breached: false }
    }

    /// `STEPS_TO_CHECK`.
    const STEPS: [i32; 6] = [0, 1, 4, 5, 6, 7];

    fn water_is_clear(sim: &Sim, at: Pos, sx: i32, sz: i32, step: i32) -> bool {
        let p = Pos::new(at.x + sx * step, at.y, at.z + sz * step);
        fluid_in_tag(sim, p, "minecraft:water") && !sim.p.info(sim.get(p)).has_tag("minecraft:blocks_dolphin_jump")
    }

    fn surface_is_clear(sim: &Sim, at: Pos, sx: i32, sz: i32, step: i32) -> bool {
        let (x, z) = (at.x + sx * step, at.z + sz * step);
        sim.p.is_air(sim.get(Pos::new(x, at.y + 1, z))) && sim.p.is_air(sim.get(Pos::new(x, at.y + 2, z)))
    }
}

impl Goal for DolphinJumpGoal {
    goal_basics!("DolphinJumpGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `this.dolphin.getRandom().nextInt(this.interval) != 0`.
        if sim.entities[me].random.next_int(self.interval) != 0 {
            return false;
        }
        let (sx, sz) = motion_step(sim.living(me).y_rot);
        let at = sim.entities[me].block_pos();
        DolphinJumpGoal::STEPS.iter().all(|&i| {
            DolphinJumpGoal::water_is_clear(sim, at, sx, sz, i) && DolphinJumpGoal::surface_is_clear(sim, at, sx, sz, i)
        })
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let yd = sim.entities[me].vel[1];
        let x = sim.living(me).x_rot;
        (!(yd * yd < 0.03f32 as f64) || x == 0.0 || !(x.abs() < 10.0) || !sim.is_in_water(me))
            && !sim.entities[me].on_ground
    }

    fn is_interruptable(&self) -> bool {
        false
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let (sx, sz) = motion_step(sim.living(me).y_rot);
        let v = &mut sim.entities[me].vel;
        v[0] += sx as f64 * 0.6;
        v[1] += 0.7;
        v[2] += sz as f64 * 0.6;
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.living_mut(me).x_rot = 0.0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        if !self.breached {
            // The jump sound once it breaches draws nothing.
            self.breached = fluid_in_tag(sim, sim.entities[me].block_pos(), "minecraft:water");
        }
        let m = sim.entities[me].vel;
        let x = sim.living(me).x_rot;
        if m[1] * m[1] < 0.03f32 as f64 && x != 0.0 {
            // `Mth.rotLerp(0.2F, xRot, 0.0F)`.
            sim.living_mut(me).x_rot = x + 0.2 * wrap_degrees(0.0 - x);
        } else if (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt() > 1.0e-5f32 as f64 {
            let h = (m[0] * m[0] + m[2] * m[2]).sqrt();
            // `Math.atan2`, not `Mth.atan2`.
            let rotation = (-m[1]).atan2(h) * 180.0f32 as f64 / std::f32::consts::PI as f64;
            sim.living_mut(me).x_rot = rotation as f32;
        }
    }
}

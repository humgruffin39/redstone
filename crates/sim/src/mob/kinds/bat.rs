//! `Bat`: an ambient flier with no goals. It hangs upside down under a solid block until a
//! player comes within four blocks (or the block goes), then flits about toward random places
//! near it, and now and then hangs again under a block it finds above it.

use crate::Sim;
use crate::living::DamageSource;
use crate::mob::sensing::Targeting;
use crate::mob::util::{atan2, wrap_degrees};
use crate::mob::{MobExt, MobKind, MobState};
use rdk_core::Pos;
use rdk_core::data::flags;

/// `minecraft:bat`.
#[derive(Debug)]
pub struct Bat;

/// What a bat keeps: `isResting` (`BatFlags`) and `targetPosition`.
#[derive(Clone, Debug)]
pub struct BatExt {
    pub resting: bool,
    pub target: Option<Pos>,
}

impl MobExt for BatExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Sim {
    /// `Bat.isResting` of the bat `uid`; false for anything that is not a bat.
    pub fn bat_is_resting(&self, uid: u64) -> bool {
        self.index_of(uid).is_some_and(|i| self.bat_resting(i))
    }

    /// `Bat.setResting` of the bat `uid`.
    pub fn bat_set_resting_by_id(&mut self, uid: u64, resting: bool) {
        if let Some(i) = self.index_of(uid) {
            self.bat_set_resting(i, resting);
        }
    }

    fn bat_resting(&self, i: usize) -> bool {
        self.is_mob(i) && self.mob_ext::<BatExt>(i).is_some_and(|b| b.resting)
    }

    fn bat_set_resting(&mut self, i: usize, resting: bool) {
        if let Some(b) = self.mob_ext_mut::<BatExt>(i) {
            b.resting = resting;
        }
    }

    /// `BlockState.isRedstoneConductor` of the block at `p`.
    fn conductor_at(&self, p: Pos) -> bool {
        self.p.has_flag(self.get(p), flags::CONDUCTOR)
    }
}

impl MobKind for Bat {
    /// The constructor's `setResting(true)` on the server.
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(BatExt { resting: true, target: None }))
    }

    /// `playAmbientSound` with `Bat.getAmbientSound`: a resting bat is silent three times in
    /// four; a sound draws the pitch.
    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        // RANDOM: `this.isResting() && this.random.nextInt(4) != 0 ? null : SoundEvents.BAT_AMBIENT`.
        if !(sim.bat_resting(i) && sim.entities[i].random.next_int(4) != 0) {
            sim.voice_pitch(i);
        }
    }

    /// `Bat.tick` after `super.tick()`: a resting bat hangs still with its top at the top of its
    /// block; a flying one loses 0.4 of its vertical speed.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if sim.bat_resting(i) {
            sim.entities[i].vel = [0.0; 3];
            let h = sim.entities[i].size().1 as f64;
            let p = sim.entities[i].pos;
            // `setPosRaw(getX(), Mth.floor(getY()) + 1.0 - getBbHeight(), getZ())`.
            sim.set_entity_pos(i, [p[0], p[1].floor() + 1.0 - h, p[2]]);
        } else {
            let v = &mut sim.entities[i].vel;
            v[1] *= 0.6;
        }
    }

    /// `Bat.customServerAiStep`.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let pos = sim.entities[i].block_pos();
        let above = pos.above();
        if sim.bat_resting(i) {
            let silent = sim.living(i).silent;
            if sim.conductor_at(above) {
                // RANDOM: `this.random.nextInt(200) == 0`, then `this.yHeadRot = this.random.nextInt(360)`.
                if sim.entities[i].random.next_int(200) == 0 {
                    let r = sim.entities[i].random.next_int(360);
                    sim.living_mut(i).y_head_rot = r as f32;
                }
                // `BAT_RESTING_TARGETING`: not for combat, within 4 blocks, from where it is.
                let t = Targeting::non_combat().range(4.0);
                let at = sim.entities[i].pos;
                if sim.nearest_player_targeted(&t, Some(i), at).is_some() {
                    sim.bat_set_resting(i, false);
                    // Level event 1025 (the take-off sound) draws nothing on the server.
                    let _ = silent;
                }
            } else {
                sim.bat_set_resting(i, false);
            }
            return;
        }
        let mut target = sim.mob_ext::<BatExt>(i).and_then(|b| b.target);
        if let Some(t) = target
            && (!sim.is_air(sim.get(t)) || t.y <= crate::world::MIN_Y)
        {
            target = None;
        }
        let p = sim.entities[i].pos;
        let close = |t: Pos| {
            let (dx, dy, dz) = (t.x as f64 + 0.5 - p[0], t.y as f64 + 0.5 - p[1], t.z as f64 + 0.5 - p[2]);
            dx * dx + dy * dy + dz * dz < 4.0
        };
        // RANDOM: `this.random.nextInt(30) == 0`, only with a target to keep.
        let renew = match target {
            None => true,
            Some(t) => sim.entities[i].random.next_int(30) == 0 || close(t),
        };
        if renew {
            let r = &mut sim.entities[i].random;
            // RANDOM: `getX() + random.nextInt(7) - random.nextInt(7)`, `getY() + random.nextInt(6)
            // - 2.0`, `getZ() + random.nextInt(7) - random.nextInt(7)`, in that order.
            let (a, b) = (r.next_int(7), r.next_int(7));
            let x = p[0] + a as f64 - b as f64;
            let y = p[1] + r.next_int(6) as f64 - 2.0;
            let (a, b) = (r.next_int(7), r.next_int(7));
            let z = p[2] + a as f64 - b as f64;
            target = Some(crate::path::containing(x, y, z));
            sim.chance(pos, "a flying bat picks where to flit by chance");
        }
        let t = target.expect("a target");
        if let Some(b) = sim.mob_ext_mut::<BatExt>(i) {
            b.target = target;
        }
        let dx = t.x as f64 + 0.5 - p[0];
        let dy = t.y as f64 + 0.1 - p[1];
        let dz = t.z as f64 + 0.5 - p[2];
        let m = sim.entities[i].vel;
        let tenth = 0.1f32 as f64;
        let n = [
            m[0] + (dx.signum0() * 0.5 - m[0]) * tenth,
            m[1] + (dy.signum0() * 0.7f32 as f64 - m[1]) * tenth,
            m[2] + (dz.signum0() * 0.5 - m[2]) * tenth,
        ];
        sim.entities[i].vel = n;
        let y_rot_d = (atan2(n[2], n[0]) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 - 90.0;
        let l = sim.living_mut(i);
        let diff = wrap_degrees(y_rot_d - l.y_rot);
        l.zza = 0.5;
        l.y_rot += diff;
        // RANDOM: `this.random.nextInt(100) == 0`, then the block above must conduct.
        if sim.entities[i].random.next_int(100) == 0 && sim.conductor_at(above) {
            sim.bat_set_resting(i, true);
        }
    }

    /// `Bat.hurtServer`: a hurt wakes it.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        if sim.bat_resting(i) {
            sim.bat_set_resting(i, false);
        }
        sim.living_hurt_server(i, src, amount)
    }

    fn pushable(&self, _m: &MobState) -> bool {
        false
    }

    fn pushes_entities(&self) -> bool {
        false
    }

    fn checks_fall_damage(&self) -> bool {
        false
    }

    fn ignores_block_triggers(&self) -> bool {
        true
    }

    /// `MovementEmission.EVENTS`.
    fn movement_emission(&self) -> (bool, bool) {
        (false, true)
    }

    /// `Bat.isFlapping`: every tenth tick in flight.
    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        !sim.bat_resting(i) && sim.entities[i].ticks as f32 % 10.0 == 0.0
    }
}

/// `Math.signum` for a double: 0 for 0 (and NaN stays NaN).
trait Signum0 {
    fn signum0(self) -> f64;
}

impl Signum0 for f64 {
    fn signum0(self) -> f64 {
        if self == 0.0 || self.is_nan() { self } else { self.signum() }
    }
}

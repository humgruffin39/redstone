use crate::Sim;
use crate::living::DamageSource;
use crate::mob::sensing::Targeting;
use crate::mob::util::{atan2, wrap_degrees};
use crate::mob::{MobExt, MobKind, MobState};
use rdk_core::Pos;

#[derive(Debug)]
pub struct Bat;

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
    /// False for anything that is not a bat.
    pub fn bat_is_resting(&self, uid: u64) -> bool {
        self.index_of(uid).is_some_and(|i| self.bat_resting(i))
    }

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
}

impl MobKind for Bat {
    /// The constructor calls `setResting(true)` on the server.
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(BatExt { resting: true, target: None }))
    }

    fn play_ambient_sound(&self, sim: &mut Sim, i: usize) {
        if !(sim.bat_resting(i) && sim.entities[i].random.next_int(4) != 0) {
            sim.voice_pitch(i);
        }
    }

    /// A resting bat hangs with its top at the top of its block.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if sim.bat_resting(i) {
            sim.entities[i].vel = [0.0; 3];
            let h = sim.entities[i].size().1 as f64;
            let p = sim.entities[i].pos;
            sim.set_entity_pos(i, [p[0], p[1].floor() + 1.0 - h, p[2]]);
        } else {
            let v = &mut sim.entities[i].vel;
            v[1] *= 0.6;
        }
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        let pos = sim.entities[i].block_pos();
        let above = pos.above();
        if sim.bat_resting(i) {
            let silent = sim.living(i).silent;
            if sim.conductor_at(above) {
                if sim.entities[i].random.next_int(200) == 0 {
                    let r = sim.entities[i].random.next_int(360);
                    sim.living_mut(i).y_head_rot = r as f32;
                }
                // `BAT_RESTING_TARGETING`.
                let t = Targeting::non_combat().range(4.0);
                let at = sim.entities[i].pos;
                if sim.nearest_player_targeted(&t, Some(i), at).is_some() {
                    sim.bat_set_resting(i, false);
                    // Level event 1025, the take-off sound, draws nothing on the server.
                    let _ = silent;
                }
            } else {
                sim.bat_set_resting(i, false);
            }
            return;
        }
        let mut target = sim.mob_ext::<BatExt>(i).and_then(|b| b.target);
        if let Some(t) = target
            && (!sim.is_air(sim.get(t)) || t.y <= sim.min_y())
        {
            target = None;
        }
        let p = sim.entities[i].pos;
        let close = |t: Pos| {
            let (dx, dy, dz) = (t.x as f64 + 0.5 - p[0], t.y as f64 + 0.5 - p[1], t.z as f64 + 0.5 - p[2]);
            dx * dx + dy * dy + dz * dz < 4.0
        };
        // RANDOM: this draws only when there is a target to keep.
        let renew = match target {
            None => true,
            Some(t) => sim.entities[i].random.next_int(30) == 0 || close(t),
        };
        if renew {
            let r = &mut sim.entities[i].random;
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
        // RANDOM: this draws before the block above is tested.
        if sim.entities[i].random.next_int(100) == 0 && sim.conductor_at(above) {
            sim.bat_set_resting(i, true);
        }
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        if sim.living_invulnerable_to(i, src) {
            return false;
        }
        if sim.bat_resting(i) {
            sim.bat_set_resting(i, false);
        }
        sim.living_hurt_server(i, src, amount)
    }

    fn pushable(&self, _m: &MobState, _ridden: bool, _base: bool) -> bool {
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

    fn is_flapping(&self, sim: &Sim, i: usize) -> bool {
        !sim.bat_resting(i) && sim.entities[i].ticks as f32 % 10.0 == 0.0
    }
}

/// `Math.signum`: 0 for 0, unlike `f64::signum`.
trait Signum0 {
    fn signum0(self) -> f64;
}

impl Signum0 for f64 {
    fn signum0(self) -> f64 {
        if self == 0.0 || self.is_nan() { self } else { self.signum() }
    }
}

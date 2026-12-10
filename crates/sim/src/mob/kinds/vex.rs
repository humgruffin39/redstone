//! `Vex`: a small flying monster that passes through blocks, drifts about the place it is bound
//! to, takes its owner's target, and charges at its target to stab it. Summoned by an evoker it
//! lives only so long, starving a point a second after that.

use crate::Sim;
use crate::goal_basics;
use crate::living::{DamageSource, Slot};
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{FloatGoal, HurtByTargetGoal, LookAtPlayerGoal, NearestAttackableTargetGoal, TargetGoal};
use crate::mob::sensing::Targeting;
use crate::mob::util::{atan2, reduced_tick_delay};
use crate::mob::{EntityFilter, MobExt, MobKind, MoveKind, Operation, SpawnReason};
use rdk_core::Pos;

/// `minecraft:vex`.
#[derive(Debug)]
pub struct Vex;

/// What a vex keeps: its owner (`owner`, by entity id), `boundOrigin`, `hasLimitedLife`,
/// `limitedLifeTicks`, and whether it is charging (`DATA_FLAGS_ID`'s `FLAG_IS_CHARGING`).
#[derive(Clone, Debug, Default)]
pub struct VexExt {
    pub owner: Option<u64>,
    pub bound_origin: Option<Pos>,
    pub has_limited_life: bool,
    pub limited_life_ticks: i32,
    pub charging: bool,
}

impl MobExt for VexExt {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Sim {
    fn vex(&self, i: usize) -> &VexExt {
        self.mob_ext::<VexExt>(i).expect("a vex")
    }

    fn vex_mut(&mut self, i: usize) -> &mut VexExt {
        self.mob_ext_mut::<VexExt>(i).expect("a vex")
    }

    /// `Vex.setOwner`: the vex `vex` takes the mob `owner`'s target as its own.
    pub fn vex_set_owner(&mut self, vex: u64, owner: Option<u64>) {
        if let Some(i) = self.index_of(vex) {
            self.vex_mut(i).owner = owner;
        }
    }

    /// `Vex.setBoundOrigin`: the place it drifts about.
    pub fn vex_set_bound_origin(&mut self, vex: u64, at: Option<Pos>) {
        if let Some(i) = self.index_of(vex) {
            self.vex_mut(i).bound_origin = at;
        }
    }

    /// `Vex.setLimitedLife`: it starves once `ticks` have passed.
    pub fn vex_set_limited_life(&mut self, vex: u64, ticks: i32) {
        if let Some(i) = self.index_of(vex) {
            let v = self.vex_mut(i);
            v.has_limited_life = true;
            v.limited_life_ticks = ticks;
        }
    }

    /// `Vex.isCharging`.
    pub fn vex_charging(&self, vex: u64) -> bool {
        self.index_of(vex).is_some_and(|i| self.vex(i).charging)
    }

    /// `OwnableEntity.getOwner` of a vex, as an index.
    fn vex_owner(&self, i: usize) -> Option<usize> {
        self.vex(i).owner.and_then(|u| self.index_of(u)).filter(|&j| self.is_living(j))
    }

    /// `DifficultyInstance.getSpecialMultiplier` at a place: inhabited time and the moon are not
    /// kept by the simulator and count as nothing.
    pub(crate) fn special_multiplier(&mut self, at: Pos) -> f32 {
        let d = self.difficulty_id();
        if d == 0 {
            return 0.0;
        }
        let total = self.clock() as f32;
        let mut scale = 0.75f32;
        let global = (((total + -72000.0) / 1440000.0).clamp(0.0, 1.0)) * 0.25;
        scale += global;
        let mut local = 0.0f32;
        if global > 0.0 {
            self.note(at, "the moon's part in the local difficulty is not copied");
        }
        if d == 1 {
            local *= 0.5;
        }
        scale += local;
        let effective = d as f32 * scale;
        if effective < 2.0 {
            0.0
        } else if effective > 4.0 {
            1.0
        } else {
            (effective - 2.0) / 2.0
        }
    }
}

impl MobKind for Vex {
    /// `Vex.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(0, float);
        m.goals.add(4, ChargeAttackGoal);
        m.goals.add(8, RandomMoveGoal);
        m.goals.add(9, LookAtPlayerGoal::with(EntityFilter::Player, 3.0, 1.0, false));
        m.goals.add(10, LookAtPlayerGoal::new(EntityFilter::Class("Mob"), 8.0));
        m.targets.add(1, HurtByTargetGoal::new(vec!["Raider"]).set_alert_others(Vec::new()));
        m.targets.add(2, CopyOwnerTargetGoal { base: TargetGoal::new(false, false) });
        m.targets.add(3, NearestAttackableTargetGoal::new(EntityFilter::Player, true));
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(VexExt::default()))
    }

    /// `Vex.finalizeSpawn`: an iron sword that never drops, a chance to enchant it, then
    /// `Mob`'s.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let sword = sim.stack_of("minecraft:iron_sword");
        let m = sim.mob_mut(i);
        m.drop_chances[Slot::MainHand as usize] = 0.0;
        sim.living_mut(i).equipment[Slot::MainHand as usize] = Some(sword);
        let at = sim.entities[i].block_pos();
        let special = sim.special_multiplier(at);
        // RANDOM: `enchantSpawnedWeapon`: `random.nextFloat() < 0.25F * getSpecialMultiplier()` on
        // `level.getRandom()`; the armor slots are empty and draw nothing.
        if sim.random.next_float() < 0.25 * special {
            sim.note(at, "a vex's sword would be enchanted here, which the simulator does not copy");
        }
        sim.mob_finalize_spawn(i, reason);
    }

    /// `Vex.tick` before `super.tick()`: it passes through blocks while it ticks.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        sim.entities[i].no_physics = true;
    }

    /// `Vex.tick` after `super.tick()`: solid again, never falling, and starving when its time
    /// is up.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        sim.entities[i].no_physics = false;
        sim.living_mut(i).no_gravity = true;
        let v = sim.vex_mut(i);
        if v.has_limited_life {
            v.limited_life_ticks -= 1;
            if v.limited_life_ticks <= 0 {
                v.limited_life_ticks = 20;
                sim.living_hurt(i, &DamageSource::of("minecraft:starve"), 1.0);
            }
        }
    }

    /// `Vex.VexMoveControl.tick`: speeds toward the wanted place, slowing to a stop once within
    /// its own size, facing the way it goes or its target.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        let mc = sim.mob(i).move_control.clone();
        if mc.operation != Operation::MoveTo {
            return;
        }
        let p = sim.entities[i].pos;
        let d = [mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let b = sim.entities[i].aabb();
        // `AABB.getSize`: the mean of its sides.
        let size = ((b[3] - b[0]) + (b[4] - b[1]) + (b[5] - b[2])) / 3.0;
        if len < size {
            sim.mob_mut(i).move_control.operation = Operation::Wait;
            let v = &mut sim.entities[i].vel;
            *v = [v[0] * 0.5, v[1] * 0.5, v[2] * 0.5];
            return;
        }
        let k = mc.speed_modifier * 0.05 / len;
        let v = &mut sim.entities[i].vel;
        *v = [v[0] + d[0] * k, v[1] + d[1] * k, v[2] + d[2] * k];
        let to_deg = 180.0f32 / std::f32::consts::PI;
        let yaw = match sim.mob_target(i) {
            None => {
                let m = sim.entities[i].vel;
                -(atan2(m[0], m[2]) as f32) * to_deg
            }
            Some(t) => {
                let tp = sim.entities[t].pos;
                -(atan2(tp[0] - p[0], tp[2] - p[2]) as f32) * to_deg
            }
        };
        let l = sim.living_mut(i);
        l.y_rot = yaw;
        l.y_body_rot = yaw;
    }

    /// `Vex.getLightLevelDependentMagicValue`.
    fn light_value(&self) -> Option<f32> {
        Some(1.0)
    }
}

/// `Vex.VexChargeAttackGoal`.
#[derive(Clone, Debug)]
pub struct ChargeAttackGoal;

impl ChargeAttackGoal {
    /// `moveControl.setWantedPosition` at the target's eyes, at full speed.
    fn aim(sim: &mut Sim, me: usize, t: usize) {
        let e = &sim.entities[t];
        let eye = [e.pos[0], e.pos[1] + e.eye_height() as f64, e.pos[2]];
        sim.mob_mut(me).move_control.set_wanted_position(eye[0], eye[1], eye[2], 1.0);
    }
}

impl Goal for ChargeAttackGoal {
    goal_basics!("VexChargeAttackGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(t) = sim.mob_target(me) else { return false };
        if !sim.is_alive(t) || sim.mob(me).move_control.has_wanted() {
            return false;
        }
        // RANDOM: `Vex.this.random.nextInt(reducedTickDelay(7)) == 0`.
        if sim.entities[me].random.next_int(reduced_tick_delay(7)) != 0 {
            return false;
        }
        sim.dist_sqr_between(me, t) > 4.0
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.mob(me).move_control.has_wanted()
            && sim.vex(me).charging
            && sim.mob_target(me).is_some_and(|t| sim.is_alive(t))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        if let Some(t) = sim.mob_target(me) {
            ChargeAttackGoal::aim(sim, me, t);
        }
        sim.vex_mut(me).charging = true;
        // The charge sound draws nothing.
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.vex_mut(me).charging = false;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(t) = sim.mob_target(me) else { return };
        if crate::entity::intersects(&sim.entities[me].aabb(), &sim.entities[t].aabb()) {
            sim.mob_do_hurt_target(me, t);
            sim.vex_mut(me).charging = false;
        } else if sim.dist_sqr_between(me, t) < 9.0 {
            ChargeAttackGoal::aim(sim, me, t);
        }
    }
}

/// `Vex.VexRandomMoveGoal`: now and then, off toward an empty block near its bound origin.
#[derive(Clone, Debug)]
pub struct RandomMoveGoal;

impl Goal for RandomMoveGoal {
    goal_basics!("VexRandomMoveGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `Vex.this.random.nextInt(reducedTickDelay(7)) == 0`, unless it already has
        // somewhere to go.
        !sim.mob(me).move_control.has_wanted() && sim.entities[me].random.next_int(reduced_tick_delay(7)) == 0
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        false
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let origin = sim.vex(me).bound_origin.unwrap_or_else(|| sim.entities[me].block_pos());
        for _ in 0..3 {
            let r = &mut sim.entities[me].random;
            // RANDOM: `boundOrigin.offset(random.nextInt(15) - 7, random.nextInt(11) - 5,
            // random.nextInt(15) - 7)`.
            let dx = r.next_int(15) - 7;
            let dy = r.next_int(11) - 5;
            let dz = r.next_int(15) - 7;
            let p = Pos::new(origin.x + dx, origin.y + dy, origin.z + dz);
            if sim.is_air(sim.get(p)) {
                let at = [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
                sim.mob_mut(me).move_control.set_wanted_position(at[0], at[1], at[2], 0.25);
                if sim.mob(me).target.is_none() {
                    sim.mob_mut(me).look.set_look_at(at, 180.0, 20.0);
                }
                break;
            }
        }
        let at = sim.entities[me].block_pos();
        sim.chance(at, "a vex drifts toward a place drawn by chance");
    }
}

/// `Vex.VexCopyOwnerTargetGoal`: takes its owner's target.
#[derive(Clone, Debug)]
pub struct CopyOwnerTargetGoal {
    pub base: TargetGoal,
}

impl Goal for CopyOwnerTargetGoal {
    goal_basics!("VexCopyOwnerTargetGoal");

    fn flags(&self) -> Flags {
        Flags::TARGET
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `getOwner() instanceof Targeting owner && owner.getTarget() != null`.
        let Some(owner) = sim.vex_owner(me).filter(|&o| sim.is_mob(o)) else { return false };
        let Some(t) = sim.mob_target(owner) else { return false };
        // `copyOwnerTargeting`: not for combat, ignoring line of sight and invisibility.
        let cond = Targeting::non_combat().ignore_line_of_sight().ignore_invisibility_testing();
        self.base.can_attack(sim, me, Some(t), &cond)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let t = sim.vex_owner(me).filter(|&o| sim.is_mob(o)).and_then(|o| sim.mob_target(o));
        sim.mob_set_target(me, t);
        self.base.start();
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

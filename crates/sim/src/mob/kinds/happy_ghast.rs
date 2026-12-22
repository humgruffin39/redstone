//! `HappyGhast`: a tame ghast. An adult floats about its home on a careful `GhastMoveControl`,
//! follows a player holding a tempting item, and holds still (squared to the axes) while a player
//! stands on top of it; a baby (a ghastling) flies by a brain. It heals slowly, quickly in the
//! clouds, and takes no fall damage.
//!
//! Not copied: the rider's client input.

use super::ghast::RandomFloatAroundGoal;
use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behaviors::{
    animal_panic_flying, baby_follow_adult_with, count_down_cooldown_ticks, follow_temptation_looking,
    look_at_target_sink, move_to_target_sink, random_stroll_fly, set_walk_target_from_look_target, swim,
};
use crate::mob::brain::sensors::{AdultSensorAnyType, PlayerSensor};
use crate::mob::brain::{
    Activity, Brain, HurtBySensor, Memory, MemoryStatus, NearestLivingEntitySensor, TemptingSensor, priorities, run_one,
};
use crate::mob::control::{LookControl, LookKind, MoveControl, MoveKind};
use crate::mob::goal::{Flags, Goal, Selector};
use crate::mob::goals::{FloatGoal, TemptGoal, item_in_tag};
use crate::mob::util::atan2;
use crate::mob::{MobExt, MobKind};
use crate::path::{NavKind, Navigation};
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:happy_ghast`.
#[derive(Debug)]
pub struct HappyGhast;

/// `HappyGhast.BABY_SCALE`.
const BABY_SCALE: f32 = 0.2375;

/// `DimensionDefaults.OVERWORLD_CLOUD_HEIGHT`, the overworld's `CLOUD_HEIGHT` attribute.
const CLOUD_HEIGHT: f32 = 192.33;

/// A happy ghast's `GhastMoveControl.floatDuration`, `serverStillTimeout` and whether its
/// controls are the baby's.
#[derive(Clone, Debug)]
pub struct HappyGhastExt {
    pub float_duration: i32,
    pub still_timeout: i32,
    pub baby_controls: bool,
}

impl MobExt for HappyGhastExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Sim {
    fn happy_ghast(&self, i: usize) -> &HappyGhastExt {
        self.mob_ext::<HappyGhastExt>(i).expect("a happy ghast")
    }

    fn happy_ghast_mut(&mut self, i: usize) -> &mut HappyGhastExt {
        self.mob_ext_mut::<HappyGhastExt>(i).expect("a happy ghast")
    }

    /// `HappyGhast.isOnStillTimeout` of the happy ghast with id `uid`.
    pub fn happy_ghast_still(&self, uid: u64) -> Option<bool> {
        let i = self.index_of(uid)?;
        self.mob_ext::<HappyGhastExt>(i).map(|g| g.still_timeout > 0)
    }

    /// `isOnStillTimeout`: `staysStill()` is the synced copy of `serverStillTimeout > 0`.
    fn happy_ghast_on_still_timeout(&self, i: usize) -> bool {
        self.happy_ghast(i).still_timeout > 0
    }

    /// `scanPlayerAboveGhast`: a player (or what it rides, unless that is a happy ghast) standing
    /// in the half height above the ghast's top, one block out on each side.
    fn happy_ghast_player_above(&self, i: usize) -> bool {
        let b = self.entities[i].aabb();
        let area = [b[0] - 1.0, b[4] - 1.0e-5f32 as f64, b[2] - 1.0, b[3] + 1.0, b[4] + (b[4] - b[1]) / 2.0, b[5] + 1.0];
        self.player_indices().into_iter().any(|j| {
            if self.is_spectator(j) {
                return false;
            }
            let root = self.root_vehicle(&self.entities[j]);
            let Some(r) = self.index_of(root) else { return false };
            let p = self.entities[r].pos;
            let ghast = self.is_living(r) && self.living(r).id == "minecraft:happy_ghast";
            !ghast
                && p[0] >= area[0]
                && p[0] < area[3]
                && p[1] >= area[1]
                && p[1] < area[4]
                && p[2] >= area[2]
                && p[2] < area[5]
        })
    }

    /// `checkRestriction`: a home around it, 64 blocks for an adult with no harness, else 32,
    /// moved when it strays 16 past it.
    fn happy_ghast_check_restriction(&mut self, i: usize) {
        if !self.entities[i].passengers.is_empty() || self.mob(i).leash_holder.is_some() {
            return;
        }
        let harnessed = self.has_valid_equippable_item_for_slot(i, Slot::Body);
        let radius = if !self.living(i).is_baby() && !harnessed { 64 } else { 32 };
        let at = self.entities[i].block_pos();
        let m = self.mob(i);
        let close = {
            let h = m.home;
            let d = [(h.x - at.x) as f64, (h.y - at.y) as f64, (h.z - at.z) as f64];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < ((radius + 16) as f64).powi(2)
        };
        if !m.has_home() || !close || radius != m.home_radius {
            self.mob_mut(i).restrict_to(at, radius);
        }
    }

    /// `continuousHeal`: a point every 600 ticks, or every 20 in the clouds or in rain or snow.
    fn happy_ghast_heal(&mut self, i: usize) {
        let l = self.living(i);
        if !(self.entities[i].alive && l.health > 0.0) || l.death_time != 0 || l.max_health() == l.health {
            return;
        }
        let fast = self.in_clouds(i)
            || self.precipitation_at(self.entities[i].block_pos()) != crate::biome::Precipitation::None;
        if self.entities[i].ticks.is_multiple_of(if fast { 20 } else { 600 }) {
            self.living_heal(i, 1.0);
        }
    }

    /// `Entity.isInClouds`: the overworld's clouds are never clear, and the other dimensions have
    /// none (`CLOUD_COLOR` keeps its clear default).
    fn in_clouds(&self, i: usize) -> bool {
        let e = &self.entities[i];
        let (y, h) = (e.pos[1], e.size().1 as f64);
        self.dimension() == crate::Dimension::Overworld && y + h >= CLOUD_HEIGHT as f64 && y <= (CLOUD_HEIGHT + 4.0) as f64
    }

    /// `babyGhastSetup` / `adultGhastSetup`: the baby flies on a `FlyingMoveControl(180, true)`
    /// and plain look control with no goals; the adult gets the ghast's controls and its goals
    /// back.
    fn happy_ghast_setup(&mut self, i: usize, baby: bool) {
        let g = self.happy_ghast_mut(i);
        g.baby_controls = baby;
        g.float_duration = 0;
        let m = self.mob_mut(i);
        // Both controls are new, so where it was heading is forgotten.
        let moves = if baby { MoveKind::Flying { max_turn: 180, hovers_in_place: true } } else { MoveKind::Custom };
        m.move_control = MoveControl::new(moves);
        m.look = LookControl::new(if baby { LookKind::Default { reset_x_rot: true } } else { LookKind::Custom });
        // `createBabyNavigation` (`BabyFlyingPathNavigation`) or `createNavigation`, a ground one.
        let kind = if baby { NavKind::Flying } else { NavKind::Ground };
        let pm = self.path_mob(i);
        let mut nav = Navigation::new(kind, &pm);
        if baby {
            nav.set_can_open_doors(false);
            nav.set_can_float(true);
            nav.set_required_path_length(&pm, 48.0);
            nav.flies_through_fluids = true;
        }
        self.mob_mut(i).nav = Some(nav);
        self.remove_goals(i, Selector::Goals, |_| true);
        if baby {
            self.happy_ghast_mut(i).still_timeout = 0;
        } else {
            HappyGhast.register_goals(self, i);
            self.brain_stop_all(i);
            if let Some(b) = self.brain_of_mut(i) {
                b.clear_memories();
            }
        }
    }
}

/// What tempts a happy ghast: `#happy_ghast_tempt_items` for an adult with no harness, else
/// `#happy_ghast_food`.
fn happy_ghast_tempts(sim: &Sim, me: usize, stack: &crate::world::Stack) -> bool {
    let l = sim.living(me);
    if !l.is_baby() && !sim.has_valid_equippable_item_for_slot(me, Slot::Body) {
        item_in_tag(sim, stack, "minecraft:happy_ghast_tempt_items")
    } else {
        item_in_tag(sim, stack, "minecraft:happy_ghast_food")
    }
}

impl MobKind for HappyGhast {
    /// `HappyGhast.canFallInLove`: never.
    fn can_fall_in_love(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `HappyGhast.HappyGhastBodyRotationControl.clientTick`: ridden, the head and body first
    /// turn the way it faces.
    fn body_tick(&self, sim: &mut Sim, i: usize) {
        if !sim.entities[i].passengers.is_empty() {
            let l = sim.living_mut(i);
            l.y_head_rot = l.y_rot;
            l.y_body_rot = l.y_rot;
        }
        sim.body_rotation_tick(i);
    }

    /// `HappyGhast.canUseSlot`: the body only alive and grown.
    fn can_use_slot(&self, sim: &Sim, i: usize, slot: Slot) -> bool {
        slot != Slot::Body || sim.is_alive(i) && !sim.living(i).is_baby()
    }

    /// `HappyGhast.canDispenserEquipIntoSlot`: only the body.
    fn can_dispenser_equip_into_slot(&self, _sim: &Sim, _i: usize, slot: Slot) -> bool {
        slot == Slot::Body
    }

    /// `HappyGhast.canBeCollidedWith`: an adult that holds still, or with riders for another
    /// happy ghast.
    fn solid(&self, m: &crate::mob::MobState, ridden: bool, other: Option<&crate::entity::Entity>) -> bool {
        let still = m.ext.as_ref().and_then(|e| e.as_any().downcast_ref::<HappyGhastExt>()).is_some_and(|g| g.still_timeout > 0);
        let ghast = |o: &crate::entity::Entity| {
            matches!(&o.kind, crate::EntityKind::Living(l) if l.id == "minecraft:happy_ghast")
        };
        !m.is_baby() && (still || ridden && other.is_some_and(ghast))
    }

    /// `HappyGhast.onElasticLeashPull`: it stops where it was going.
    fn on_elastic_leash_pull(&self, sim: &mut Sim, i: usize) {
        sim.mob_mut(i).move_control.set_wait();
    }

    /// `HappyGhast.canAddPassenger`: four seats.
    fn can_add_passenger(&self, sim: &Sim, i: usize, _passenger: usize) -> bool {
        sim.entities[i].passengers.len() < 4
    }

    /// `HappyGhast.addPassenger` clears the pause unless someone is still standing on top.
    fn after_add_passenger(&self, sim: &mut Sim, i: usize) {
        let above = sim.happy_ghast_player_above(i);
        let g = sim.happy_ghast_mut(i);
        g.still_timeout = if above { g.still_timeout.min(10) } else { 0 };
    }

    /// `HappyGhast.removePassenger` pauses the ghast and clears its home when the last rider leaves.
    fn after_remove_passenger(&self, sim: &mut Sim, i: usize) {
        sim.happy_ghast_mut(i).still_timeout = 10;
        if sim.entities[i].passengers.is_empty() {
            sim.mob_mut(i).clear_home();
        }
    }

    /// `HappyGhast.getControllingPassenger`: the first rider steers a harnessed ghast unless it is still.
    fn controlling_player(&self, sim: &Sim, i: usize) -> Option<usize> {
        let p = sim.entities[i].passengers.first().and_then(|&u| sim.index_of(u))?;
        (sim.is_player(p)
            && sim.has_valid_equippable_item_for_slot(i, Slot::Body)
            && !sim.happy_ghast_on_still_timeout(i))
        .then_some(p)
    }

    /// `HappyGhast.tickRidden` turns 8 percent of the way to the rider's yaw and takes half
    /// the pitch. In `LivingEntity.travelRidden` only the rider's client moves the ghast.
    fn travel_ridden(&self, sim: &mut Sim, i: usize, player: usize) {
        let (ry, x) = (sim.living(player).y_rot, sim.living(player).x_rot * 0.5);
        let l = sim.living_mut(i);
        let y = l.y_rot + crate::mob::util::wrap_degrees(ry - l.y_rot) * 0.08;
        l.y_rot = y % 360.0;
        l.x_rot = x % 360.0;
        l.y_rot_o = y;
        l.y_body_rot = y;
        l.y_head_rot = y;
        sim.entities[i].vel = [0.0; 3];
        let p = sim.entities[i].block_pos();
        sim.note(p, "a ridden happy ghast moves as the player's client steers it, which the simulator does not copy");
    }

    /// `HappyGhast.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let float = FloatGoal::new(sim, i);
        let m = sim.mob_mut(i);
        m.goals.add(3, HappyGhastFloatGoal(float));
        m.goals.add(4, TemptGoal::for_non_pathfinders(1.0, happy_ghast_tempts, false, 7.0));
        m.goals.add(5, RandomFloatAroundGoal { distance_to_blocks: 16 });
    }

    /// `HappyGhast`'s brain, made by `Mob`'s constructor for adults too: its sensors draw their
    /// start delays from the ghast's generator. Only a baby runs it.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let speed = |_: &Sim, _: usize| 1.1;
        let core = priorities(
            0,
            vec![
                swim(0.8),
                animal_panic_flying(2.0, 0).boxed(),
                look_at_target_sink(45, 90),
                move_to_target_sink(None),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
            ],
        );
        let stroll = run_one(
            sim,
            Vec::new(),
            vec![(random_stroll_fly(1.0), 1), (set_walk_target_from_look_target(1.0, 3), 1)],
        );
        let idle = priorities(
            1,
            vec![
                follow_temptation_looking(|_, _| 1.25, |_, _| 3.0, true),
                baby_follow_adult_with((3, 16), speed, Memory::NearestVisiblePlayer, true),
                baby_follow_adult_with((3, 16), speed, Memory::NearestVisibleAdult, true),
                stroll.boxed(),
            ],
        );
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
        b.add_sensor(r, Box::new(AdultSensorAnyType));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Panic,
            Vec::new(),
            vec![(Memory::IsPanicking, MemoryStatus::ValuePresent)],
            Vec::new(),
        );
        b.finish();
        Some(b)
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(HappyGhastExt { float_duration: 0, still_timeout: 0, baby_controls: false }))
    }

    /// `GhastMoveControl(this, true, this::isOnStillTimeout)`.
    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    /// `HappyGhastLookControl`.
    fn look_kind(&self) -> LookKind {
        LookKind::Custom
    }

    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        let stopped = sim.happy_ghast_on_still_timeout(i);
        let mut fd = sim.happy_ghast(i).float_duration;
        sim.ghast_move_tick(i, true, stopped, &mut fd);
        sim.happy_ghast_mut(i).float_duration = fd;
    }

    /// `HappyGhastLookControl.tick`: square to the axes while still, else face what it looks at
    /// or the way it drifts.
    fn custom_look_tick(&self, sim: &mut Sim, i: usize) {
        if sim.happy_ghast_on_still_timeout(i) {
            let l = sim.living_mut(i);
            // `Mth.wrapDegrees90`.
            let mut close = l.y_rot % 90.0;
            if close >= 45.0 {
                close -= 90.0;
            }
            if close < -45.0 {
                close += 90.0;
            }
            l.y_rot -= close;
            l.y_head_rot = l.y_rot;
        } else if sim.mob(i).look.look_at_cooldown > 0 {
            sim.mob_mut(i).look.look_at_cooldown -= 1;
            let w = sim.mob(i).look.wanted;
            let p = sim.entities[i].pos;
            let y = -(atan2(w[0] - p[0], w[2] - p[2]) as f32) * (180.0f32 / std::f32::consts::PI);
            let l = sim.living_mut(i);
            l.y_rot = y;
            l.y_body_rot = y;
            l.y_head_rot = y;
        } else {
            sim.face_movement_direction(i);
        }
    }

    /// `travel`: `travelFlying` at five thirds of the flying speed everywhere.
    fn travel(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        let speed = sim.living(i).attributes.value("minecraft:flying_speed") as f32 * 5.0 / 3.0;
        sim.travel_flying(i, input, speed, speed, speed);
        true
    }

    fn checks_fall_damage(&self) -> bool {
        false
    }

    fn on_climbable(&self, _m: &crate::mob::MobState) -> Option<bool> {
        Some(false)
    }

    fn fixed_voice_pitch(&self) -> Option<f32> {
        Some(1.0)
    }

    /// `canBreatheUnderwater`: a baby can.
    fn breathes_under_water(&self, sim: &Sim, i: usize) -> Option<bool> {
        sim.living(i).is_baby().then_some(true)
    }

    /// `getAmbientSoundInterval`: six times as long with riders.
    fn ambient_sound_interval(&self, sim: &Sim, i: usize) -> i32 {
        if sim.entities[i].passengers.is_empty() { 120 } else { 720 }
    }

    /// `getWalkTargetValue`: air over air over something is best.
    fn walk_target_value(&self, sim: &Sim, _i: usize, pos: Pos) -> f32 {
        if !sim.is_air(sim.get(pos)) {
            return 0.0;
        }
        if sim.is_air(sim.get(pos.below())) && !sim.is_air(sim.get(pos.below().below())) { 10.0 } else { 5.0 }
    }

    fn is_food(&self, sim: &Sim, stack: &crate::world::Stack) -> bool {
        crate::mob::goals::item_in_tag(sim, stack, "minecraft:happy_ghast_food")
    }

    fn age_scale(&self) -> f32 {
        BABY_SCALE
    }

    /// `BABY_DIMENSIONS`: the 4 by 4 adult scaled by 0.2375, with its own eye height.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((4.0 * BABY_SCALE, 4.0 * BABY_SCALE, 0.46875))
    }

    /// `HappyGhast.sanitizeScale`: at most 1.
    fn sanitize_scale(&self, scale: f32) -> f32 {
        scale.min(1.0)
    }

    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        let baby = sim.living(i).is_baby();
        sim.happy_ghast_setup(i, baby);
    }

    /// `HappyGhast.customServerAiStep`: a baby's brain, then `HappyGhastAi.updateActivity`; and
    /// its home.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        if sim.living(i).is_baby() {
            let p = sim.entities[i].block_pos();
            sim.chance(p, "a baby happy ghast picks how to idle (`RunOne`) with a generator the game seeds uniquely");
            sim.brain_tick(i);
            if !sim.is_living(i) || sim.brain_of(i).is_none() {
                return;
            }
            sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Panic, Activity::Idle]);
        }
        sim.happy_ghast_check_restriction(i);
    }

    /// `HappyGhast.tick` after `super.tick()`: the still timeout runs down (after the first 60
    /// ticks) and is held at 10 while a player stands on top.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if !sim.is_living(i) || !sim.entities[i].alive {
            return;
        }
        let ticks = sim.entities[i].ticks;
        let g = sim.happy_ghast_mut(i);
        if g.still_timeout > 0 && ticks > 60 {
            g.still_timeout -= 1;
        }
        if sim.happy_ghast_player_above(i) {
            sim.happy_ghast_mut(i).still_timeout = 10;
        }
    }

    /// `HappyGhast.aiStep` after `super.aiStep()`.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        sim.happy_ghast_heal(i);
    }
}

/// `HappyGhast.HappyGhastFloatGoal`: a `FloatGoal` that does nothing while still.
#[derive(Clone, Debug)]
pub struct HappyGhastFloatGoal(pub FloatGoal);

impl Goal for HappyGhastFloatGoal {
    fn name(&self) -> &'static str {
        "HappyGhastFloatGoal"
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flags(&self) -> Flags {
        self.0.flags()
    }
    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.happy_ghast_on_still_timeout(me) && self.0.can_use(sim, me)
    }
    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.can_use(sim, me)
    }
    fn requires_update_every_tick(&self) -> bool {
        self.0.requires_update_every_tick()
    }
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.0.tick(sim, me)
    }
}

//! `Camel`, `CamelAi` and `CamelHusk`: equines driven by a brain rather than goals. A camel
//! wanders, follows its food and its parents, breeds, panics, and now and then sits down or
//! stands up again, which takes it two seconds or more; it will not walk while it sits or
//! changes pose, and stands up at once when hurt, when it panics or in water. It is always tamed
//! and carries two riders. A camel husk is a camel that never grows, never breeds and despawns,
//! which a parched skeleton rides as a jockey.

use super::{
    EquineType, age_up, animal_interact, consume_held, do_player_ride, entity_event, equip, equippable, ext, ext_mut,
    held, holding, is_equippable_in_slot, split_held,
};
use crate::Sim;
use crate::living::Slot;
use crate::mob::brain::behaviors::misc::trigger_if;
use crate::mob::brain::behaviors::{
    animal_make_love, animal_panic, baby_follow_adult, count_down_cooldown_ticks, follow_temptation,
    look_at_target_sink, move_to_target_sink, random_look_around, random_stroll, set_entity_look_target_sometimes,
    set_walk_target_from_look_target, swim,
};
use crate::mob::brain::{
    Activity, AdultSensor, Behavior, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, NearestLivingEntitySensor,
    Task, TemptingSensor, priorities, run_one,
};
use crate::mob::control::Operation;
use crate::mob::kinds::fish::refresh_dimensions;
use crate::vibration::GameEvent;
use crate::world::Stack;

/// `SITDOWN_DURATION_TICKS`.
const SITDOWN_TICKS: i64 = 40;
/// `STANDUP_DURATION_TICKS`.
const STANDUP_TICKS: i64 = 52;
/// `SITTING_HEIGHT_DIFFERENCE`.
const SITTING_HEIGHT_DIFFERENCE: f32 = 1.43;
/// `BABY_STANDING_DIMENSIONS`.
pub(super) const BABY_STANDING: (f32, f32, f32) = (0.95, 1.4, 1.38);
/// `BABY_SITTING_DIMENSIONS`.
const BABY_SITTING: (f32, f32, f32) = (0.95, 0.425, 0.41);
/// `ADULT_SITTING_DIMENSIONS`' eye height.
const ADULT_SITTING_EYE: f32 = 0.845;
/// `Camel.BABY_SCALE`.
pub(super) const BABY_SCALE: f32 = 0.6;

fn game_time(sim: &Sim) -> i64 {
    sim.game_time() as i64
}

/// `isCamelSitting`: the pose tick is negative while it sits.
pub(super) fn is_sitting(sim: &Sim, i: usize) -> bool {
    ext(sim, i).camel_pose_tick < 0
}

/// `getPoseTime`.
fn pose_time(sim: &Sim, i: usize) -> i64 {
    game_time(sim) - ext(sim, i).camel_pose_tick.abs()
}

/// `isInPoseTransition`.
fn in_pose_transition(sim: &Sim, i: usize) -> bool {
    pose_time(sim, i) < if is_sitting(sim, i) { SITDOWN_TICKS } else { STANDUP_TICKS }
}

/// `refuseToMove`: sitting, or sitting down or standing up.
pub(super) fn refuse_to_move(sim: &Sim, i: usize) -> bool {
    is_sitting(sim, i) || in_pose_transition(sim, i)
}

/// `getDefaultDimensions(pose)`: width, height, eye height, sitting or not, from the type's
/// own (`base`).
pub(super) fn dims_for(baby: bool, sitting: bool, base: (f32, f32, f32)) -> (f32, f32, f32) {
    match (baby, sitting) {
        (true, true) => BABY_SITTING,
        (true, false) => BABY_STANDING,
        (false, true) => (base.0, base.1 - SITTING_HEIGHT_DIFFERENCE, ADULT_SITTING_EYE),
        (false, false) => base,
    }
}

/// `resetLastPoseChangeTick` with `setPose`: the dimensions follow the pose.
fn set_pose_tick(sim: &mut Sim, i: usize, tick: i64) {
    let old = sim.entities[i].size();
    ext_mut(sim, i).camel_pose_tick = tick;
    refresh_dimensions(sim, i, old);
}

/// `resetLastPoseChangeTickToFullStand`: standing, as if it stood up long ago.
pub(super) fn reset_to_full_stand(sim: &mut Sim, i: usize) {
    let t = (game_time(sim) - STANDUP_TICKS - 1).max(0);
    set_pose_tick(sim, i, t);
}

/// `sitDown`: the sound's pitch is drawn (`makeSound`).
fn sit_down(sim: &mut Sim, i: usize) {
    if is_sitting(sim, i) {
        return;
    }
    // RANDOM: `makeSound(getSitDownSound())`: `getVoicePitch()`.
    sim.voice_pitch(i);
    let t = -game_time(sim);
    set_pose_tick(sim, i, t);
    entity_event(sim, i, GameEvent::EntityAction, i);
}

/// `standUp`: the sound's pitch is drawn (`makeSound`).
fn stand_up(sim: &mut Sim, i: usize) {
    if !is_sitting(sim, i) {
        return;
    }
    // RANDOM: `makeSound(getStandUpSound())`: `getVoicePitch()`.
    sim.voice_pitch(i);
    let t = game_time(sim);
    set_pose_tick(sim, i, t);
    entity_event(sim, i, GameEvent::EntityAction, i);
}

/// `Camel.onElasticLeashPull`: a sitting camel stands up if it can.
pub(super) fn leash_pull(sim: &mut Sim, i: usize) {
    if is_sitting(sim, i) && !in_pose_transition(sim, i) && can_change_pose(sim, i) {
        stand_up(sim, i);
    }
}

/// `standUpInstantly`.
pub(super) fn stand_up_instantly(sim: &mut Sim, i: usize) {
    let old = sim.entities[i].size();
    let t = (game_time(sim) - STANDUP_TICKS - 1).max(0);
    ext_mut(sim, i).camel_pose_tick = t;
    refresh_dimensions(sim, i, old);
    entity_event(sim, i, GameEvent::EntityAction, i);
}

/// `canCamelChangePose`: `wouldNotSuffocateAtTargetPose`, no block where the other pose's box
/// would be.
fn can_change_pose(sim: &Sim, i: usize) -> bool {
    let l = sim.living(i);
    let base = (l.info.width, l.info.height, l.info.eye_height);
    let (w, h, _) = dims_for(sim.mob(i).is_baby(), !is_sitting(sim, i), base);
    let p = sim.entities[i].pos;
    let (hw, w) = (w as f64 / 2.0, w as f64);
    let b = [p[0] - hw, p[1], p[2] - hw, p[0] - hw + w, p[1] + h as f64, p[2] - hw + w];
    let ctx = sim.coll_ctx(i);
    sim.colliders(&b, &ctx).is_empty()
}

/// `CamelHusk.isMobControlled`: a mob rides in front.
pub(super) fn is_mob_controlled(sim: &Sim, i: usize) -> bool {
    sim.living(i).id == "minecraft:camel_husk"
        && sim.entities[i].passengers.first().and_then(|u| sim.index_of(*u)).is_some_and(|j| sim.is_mob(j))
}

/// `hasControllingPassenger`: a player in the saddle (`AbstractHorse`), or a mob (`Mob`).
fn has_controlling_passenger(sim: &Sim, i: usize) -> bool {
    sim.mob_kind(i).controlling_player(sim, i).is_some() || sim.mob_has_controlling_passenger(i)
}

/// `setDashing`: the synched flag, whose change starts the dash cooldown when it has none.
fn set_dashing(sim: &mut Sim, i: usize, dashing: bool) {
    let first = sim.entities[i].first_tick;
    let e = ext_mut(sim, i);
    if e.dashing == dashing {
        return;
    }
    e.dashing = dashing;
    if !first && e.dash_cooldown == 0 {
        e.dash_cooldown = 55;
    }
}

/// `Camel.tick` after `super.tick()`: a dash ends on landing, its cooldown counts down, the head
/// stays near the body while it will not move, and water stands it up.
pub(super) fn tick(sim: &mut Sim, i: usize) {
    let e = ext(sim, i);
    let settled = sim.entities[i].on_ground
        || sim.is_in_water(i)
        || (!sim.entities[i].first_tick && sim.entities[i].in_lava > 0.0)
        || sim.entities[i].vehicle.is_some();
    if e.dashing && e.dash_cooldown < 50 && settled {
        set_dashing(sim, i, false);
    }
    let e = ext_mut(sim, i);
    if e.dash_cooldown > 0 {
        e.dash_cooldown -= 1;
    }
    if refuse_to_move(sim, i) {
        // `clampHeadRotationToBody`.
        let limit = sim.mob_max_head_y_rot(i);
        let l = sim.living(i);
        let head = l.y_head_rot;
        let delta = crate::mob::util::wrap_degrees(l.y_body_rot - head);
        let target = delta.clamp(-limit, limit);
        sim.mob_set_y_head_rot(i, head + delta - target);
    }
    if is_sitting(sim, i) && sim.is_in_water(i) {
        stand_up_instantly(sim, i);
    }
}

/// `Camel.travel`: on the ground it does not move sideways while it will not move.
pub(super) fn travel(sim: &mut Sim, i: usize, mut input: [f64; 3]) {
    if refuse_to_move(sim, i) && sim.entities[i].on_ground {
        let v = &mut sim.entities[i].vel;
        v[0] = 0.0;
        v[2] = 0.0;
        input[0] = 0.0;
        input[2] = 0.0;
    }
    sim.living_travel_base(i, input);
}

/// `CamelMoveControl.tick`: told to move while it sits, it stands up first.
pub(super) fn move_tick(sim: &mut Sim, i: usize) {
    if sim.mob(i).move_control.operation == Operation::MoveTo
        && sim.mob(i).leash_holder.is_none()
        && is_sitting(sim, i)
        && !in_pose_transition(sim, i)
        && can_change_pose(sim, i)
    {
        stand_up(sim, i);
    }
    sim.default_move_tick(i);
}

/// `CamelLookControl.tick`: not while something steers it.
pub(super) fn look_tick(sim: &mut Sim, i: usize) {
    if !has_controlling_passenger(sim, i) {
        sim.default_look_tick(i, true);
    }
}

/// `Camel.handleEating`: heals, falls in love or grows a little; the eating sound's pitch.
fn handle_eating(sim: &mut Sim, i: usize, p: usize, st: &Stack) -> bool {
    if !sim.animal_is_food(i, st) {
        return false;
    }
    let l = sim.living(i);
    let could_heal = l.health < l.max_health();
    if could_heal {
        sim.living_heal(i, 2.0);
    }
    let kind = sim.mob_kind(i);
    let could_love = sim.mob(i).age == 0 && kind.can_fall_in_love(sim, i);
    if could_love {
        sim.animal_set_in_love(i, Some(p));
    }
    let could_age = sim.mob(i).is_baby() && !sim.mob(i).age_locked;
    if could_age {
        // RANDOM: the happy villager particle's `getRandomX(1.0)`, `getRandomY()`,
        // `getRandomZ(1.0)`.
        sim.random_xyz(i, 1.0);
        age_up(sim, i, 10, false);
    }
    if !could_heal && !could_love && !could_age {
        return false;
    }
    if !sim.living(i).silent {
        // RANDOM: `1.0F + (this.random.nextFloat() - this.random.nextFloat()) * 0.2F`.
        let r = &mut sim.entities[i].random;
        r.next_float();
        r.next_float();
    }
    entity_event(sim, i, GameEvent::Eat, i);
    true
}

/// `Camel.mobInteract`.
pub(super) fn mob_interact(sim: &mut Sim, i: usize, p: usize, hand: Slot, t: EquineType) -> bool {
    let baby = sim.mob(i).is_baby();
    let crouching = sim.player_state(p).is_some_and(|s| s.crouching);
    if crouching && !baby {
        let at = sim.entities[i].block_pos();
        sim.note(at, "the player opens the camel's inventory screen; players are not simulated");
        return true;
    }
    if let Some(st) = held(sim, p, hand) {
        // `ItemStack.interactLivingEntity`: an equippable put on when used on it (a saddle).
        if let Some((slot, true, _)) = equippable(sim, &st)
            && is_equippable_in_slot(sim, i, t, &st, slot)
            && sim.living(i).item(slot).is_none_or(|s| s.count == 0)
            && sim.is_alive(i)
        {
            split_held(sim, p, hand);
            equip(sim, i, slot, Stack { count: 1, ..st });
            return true;
        }
        if sim.animal_is_food(i, &st) {
            // `fedFood`.
            let ate = handle_eating(sim, i, p, &st);
            if ate {
                consume_held(sim, p, hand);
            }
            return ate;
        }
    }
    if sim.entities[i].passengers.len() < 2 && !baby {
        do_player_ride(sim, i, p, t);
        return true;
    }
    // A baby given a golden dandelion: `AbstractHorse.mobInteract`, which for a baby is
    // `Animal`'s and `AgeableMob`'s.
    baby && holding(sim, p, "minecraft:golden_dandelion") && animal_interact(sim, i, p, hand, t)
}

/// `CamelAi.RandomSitting`: sits down after twenty seconds standing, or stands up after twenty
/// sitting.
#[derive(Clone, Debug)]
struct RandomSitting {
    minimal_pose_ticks: i64,
}

impl Task for RandomSitting {
    fn name(&self) -> &'static str {
        "RandomSitting"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.is_in_water(me)
            && pose_time(sim, me) >= self.minimal_pose_ticks
            && sim.mob(me).leash_holder.is_none()
            && sim.entities[me].on_ground
            && !has_controlling_passenger(sim, me)
            && can_change_pose(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if is_sitting(sim, me) {
            stand_up(sim, me);
        } else if !sim.is_panicking(me) {
            sit_down(sim, me);
        }
    }
}

fn may_move(sim: &mut Sim, i: usize) -> bool {
    !refuse_to_move(sim, i)
}

/// `CamelAi.getActivities` with the camel's sensors.
pub(super) fn make_brain(sim: &mut Sim, i: usize) -> Option<Brain> {
    let core = priorities(
        0,
        vec![
            swim(0.8),
            {
                let mut p = animal_panic(4.0, "minecraft:panic_causes");
                p.task.name = "CamelPanic";
                p.task.extra_start = Some(|s, i| !is_mob_controlled(s, i));
                p.task.before_start = Some(stand_up_instantly);
                p.boxed()
            },
            look_at_target_sink(45, 90),
            move_to_target_sink(None),
            count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
            count_down_cooldown_ticks(Memory::GazeCooldownTicks),
        ],
    );
    let tempt = run_one(
        sim,
        Vec::new(),
        vec![
            (follow_temptation(|_, _| 2.5, |s, i| if s.living(i).is_baby() { 2.5 } else { 3.5 }), 1),
            (trigger_if(may_move, Some(baby_follow_adult((5, 16), 2.5))), 1),
        ],
    );
    let wander = run_one(
        sim,
        vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
        vec![
            (trigger_if(may_move, Some(random_stroll(2.0))), 1),
            (trigger_if(may_move, Some(set_walk_target_from_look_target(2.0, 3))), 1),
            (Behavior::new(RandomSitting { minimal_pose_ticks: 20 * 20 }, Vec::new(), 60, 60).boxed(), 1),
            (DoNothing::boxed(30, 60), 1),
        ],
    );
    let idle = vec![
        (0, set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60))),
        (1, animal_make_love("minecraft:camel", 1.0, 2)),
        (2, tempt.boxed()),
        (3, random_look_around((150, 250), 30.0, 0.0, 0.0)),
        (4, wander.boxed()),
    ];
    let mut b = Brain::new();
    let r = &mut sim.entities[i].random;
    b.add_sensor(r, Box::new(NearestLivingEntitySensor));
    b.add_sensor(r, Box::new(HurtBySensor));
    b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
    b.add_sensor(r, Box::new(AdultSensor));
    b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
    b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
    b.finish();
    let p = sim.entities[i].block_pos();
    sim.note(
        p,
        "a camel picks what to do when idle (`RunOne`) in an order drawn from generators the game seeds uniquely, \
         which the simulator cannot know",
    );
    Some(b)
}

/// `customServerAiStep`: the brain, then `CamelAi.updateActivity`.
pub(super) fn server_ai_step(sim: &mut Sim, i: usize) {
    sim.brain_tick(i);
    if !sim.is_living(i) || sim.brain_of(i).is_none() {
        return;
    }
    sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Idle]);
}

impl Sim {
    /// A camel's pose: whether it sits, and whether it is sitting down or standing up.
    pub fn camel_pose(&self, camel: u64) -> Option<(bool, bool)> {
        let i = self.index_of(camel)?;
        let t = super::equine_type(self, i)?;
        t.is_camel().then(|| (is_sitting(self, i), in_pose_transition(self, i)))
    }

    /// A camel sits down (or stands up) as `RandomSitting` would make it.
    pub fn camel_set_sitting(&mut self, camel: u64, sitting: bool) {
        let Some(i) = self.index_of(camel) else { return };
        if !super::equine_type(self, i).is_some_and(EquineType::is_camel) {
            return;
        }
        if sitting { sit_down(self, i) } else { stand_up(self, i) }
    }
}

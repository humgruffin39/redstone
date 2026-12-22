//! `Armadillo` and `ArmadilloAi`: a brain-driven animal that wanders, follows its food and its
//! parents, breeds, panics from fire and the like, and rolls up into its shell when something
//! scary comes near or hurts it, peeking out now and then until the danger has passed. It sheds
//! a scute every five to ten minutes.

use crate::Sim;
use crate::entity::intersects;
use crate::living::{DamageSource, Slot};
use crate::loot::LootParams;
use crate::mob::brain::behaviors::{
    animal_make_love, animal_panic, baby_follow_adult, count_down_cooldown_ticks, follow_temptation,
    look_at_target_sink, move_to_target_sink, random_look_around, random_stroll, set_entity_look_target_sometimes,
    set_walk_target_from_look_target, swim,
};
use crate::mob::brain::{
    Activity, AdultSensor, Behavior, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, MemoryValue, MobSensor,
    NearestLivingEntitySensor, OneShot, Task, TemptingSensor, Trigger, priorities, run_one,
};
use crate::mob::goals::item_in_tag;
use crate::mob::sensing::inflate;
use crate::mob::{MobExt, MobKind, MobOptions};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use std::any::Any;

/// `minecraft:armadillo`.
#[derive(Debug)]
pub struct Armadillo;

/// `Armadillo.ArmadilloState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmadilloState {
    Idle,
    Rolling,
    Scared,
    Unrolling,
}

impl ArmadilloState {
    /// `isThreatened`.
    pub fn is_threatened(self) -> bool {
        self != ArmadilloState::Idle
    }

    /// `animationDuration`.
    pub fn animation_duration(self) -> i64 {
        match self {
            ArmadilloState::Idle => 0,
            ArmadilloState::Rolling => 10,
            ArmadilloState::Scared => 50,
            ArmadilloState::Unrolling => 30,
        }
    }

    /// `shouldHideInShell(ticksInState)`.
    pub fn should_hide_in_shell(self, ticks: i64) -> bool {
        match self {
            ArmadilloState::Idle => false,
            ArmadilloState::Rolling => ticks > 5,
            ArmadilloState::Scared => true,
            ArmadilloState::Unrolling => ticks < 26,
        }
    }
}

/// What an `Armadillo` keeps: `ARMADILLO_STATE`, `inStateTicks` and `scuteTime`.
#[derive(Clone, Debug)]
pub struct ArmadilloExt {
    pub state: ArmadilloState,
    pub in_state_ticks: i64,
    pub scute_time: i32,
}

impl MobExt for ArmadilloExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `Armadillo.SCARE_CHECK_INTERVAL`... and the scare sensor's memory time.
const SCARE_CHECK_INTERVAL: i32 = 5;
const SCARE_MEMORY_TICKS: i64 = 80;

fn ext(sim: &Sim, i: usize) -> &ArmadilloExt {
    sim.mob_ext::<ArmadilloExt>(i).expect("an armadillo")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut ArmadilloExt {
    sim.mob_ext_mut::<ArmadilloExt>(i).expect("an armadillo")
}

/// `getState`.
pub fn armadillo_state(sim: &Sim, i: usize) -> ArmadilloState {
    ext(sim, i).state
}

/// `isScared`.
pub fn is_scared(sim: &Sim, i: usize) -> bool {
    ext(sim, i).state != ArmadilloState::Idle
}

/// `switchToState`: the synched data changes only to a new value, and only then does
/// `onSyncedDataUpdated` reset `inStateTicks`.
pub(crate) fn switch_to_state(sim: &mut Sim, i: usize, s: ArmadilloState) {
    let e = ext_mut(sim, i);
    if e.state != s {
        e.state = s;
        e.in_state_ticks = 0;
    }
}

/// `shouldSwitchToScaredState`.
fn should_switch_to_scared_state(sim: &Sim, i: usize) -> bool {
    let e = ext(sim, i);
    e.state == ArmadilloState::Rolling && e.in_state_ticks > ArmadilloState::Rolling.animation_duration()
}

/// `pickNextScuteDropTime`.
fn pick_next_scute_drop_time(sim: &mut Sim, i: usize) -> i32 {
    // RANDOM: `this.random.nextInt(20 * TimeUtil.SECONDS_PER_MINUTE * 5) + 20 *
    // TimeUtil.SECONDS_PER_MINUTE * 5` on the entity's generator.
    sim.entities[i].random.next_int(6000) + 6000
}

/// `isScaredBy`: within 7 blocks across and 2 up or down, an undead mob, the last mob that hurt
/// it, or a player sprinting or riding (players in the simulator never sprint).
fn is_scared_by(sim: &Sim, i: usize, j: usize) -> bool {
    let area = inflate(&sim.entities[i].aabb(), 7.0, 2.0, 7.0);
    if !intersects(&area, &sim.entities[j].aabb()) {
        return false;
    }
    if sim.entity_type_is(j, "minecraft:undead") {
        return true;
    }
    if sim.living(i).last_hurt_by_mob == Some(sim.entities[j].uid) {
        return true;
    }
    if sim.is_player(j) {
        return !sim.is_spectator(j) && sim.entities[j].vehicle.is_some();
    }
    false
}

/// `canStayRolledUp`.
fn can_stay_rolled_up(sim: &Sim, i: usize) -> bool {
    let e = &sim.entities[i];
    !sim.is_panicking(i)
        && !sim.in_liquid(i)
        && sim.mob(i).leash_holder.is_none()
        && e.vehicle.is_none()
        && e.passengers.is_empty()
}

/// `makeSound(sound)`: the pitch is drawn.
fn make_sound(sim: &mut Sim, i: usize) {
    // RANDOM: `getVoicePitch()`: `(random.nextFloat() - random.nextFloat()) * 0.2F + 1.0F`.
    sim.voice_pitch(i);
}

fn entity_game_event(sim: &mut Sim, i: usize, event: GameEvent) {
    let (uid, at) = (sim.entities[i].uid, sim.entities[i].pos);
    sim.game_event(event, at, Context::of(Some(Source::Entity(uid)), None));
}

/// `rollUp`: stops where it is, out of love, and starts rolling.
pub fn roll_up(sim: &mut Sim, i: usize) {
    if is_scared(sim, i) {
        return;
    }
    // `stopInPlace`.
    sim.mob_nav_stop(i);
    {
        let l = sim.living_mut(i);
        l.xxa = 0.0;
        l.yya = 0.0;
    }
    sim.mob_set_speed(i, 0.0);
    sim.entities[i].vel = [0.0; 3];
    // `resetLove`.
    sim.mob_mut(i).in_love = 0;
    entity_game_event(sim, i, GameEvent::EntityAction);
    make_sound(sim, i);
    switch_to_state(sim, i, ArmadilloState::Rolling);
}

/// `rollOut`.
pub fn roll_out(sim: &mut Sim, i: usize) {
    if !is_scared(sim, i) {
        return;
    }
    entity_game_event(sim, i, GameEvent::EntityAction);
    make_sound(sim, i);
    switch_to_state(sim, i, ArmadilloState::Idle);
}

/// `ArmadilloAi.ARMADILLO_ROLLING_OUT`: with no danger detected recently, a scared armadillo
/// rolls out.
#[derive(Clone, Debug)]
struct ArmadilloRollingOut;

impl Trigger for ArmadilloRollingOut {
    fn name(&self) -> &'static str {
        "ArmadilloRollingOut"
    }

    fn memories(&self) -> Vec<Memory> {
        vec![Memory::DangerDetectedRecently]
    }

    fn trigger(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !sim.brain(me).check(Memory::DangerDetectedRecently, MemoryStatus::ValueAbsent) {
            return false;
        }
        if is_scared(sim, me) {
            roll_out(sim, me);
            true
        } else {
            false
        }
    }
}

/// `ArmadilloAi.ArmadilloBallUp`: rolls up, turns scared once rolled, peeks now and then while
/// the danger lasts, and starts unrolling when it is nearly over.
#[derive(Clone, Debug, Default)]
struct ArmadilloBallUp {
    next_peek_timer: i32,
    danger_was_around: bool,
}

impl ArmadilloBallUp {
    /// `pickNextPeekTimer`.
    fn pick_next_peek_timer(sim: &mut Sim, me: usize) -> i32 {
        // RANDOM: `body.getRandom().nextIntBetweenInclusive(100, 400)`.
        let r = sim.entities[me].random.next_int(301) + 100;
        ArmadilloState::Scared.animation_duration() as i32 + r
    }
}

impl Task for ArmadilloBallUp {
    fn name(&self) -> &'static str {
        "ArmadilloBallUp"
    }

    fn tick(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if self.next_peek_timer > 0 {
            self.next_peek_timer -= 1;
        }
        if should_switch_to_scared_state(sim, me) {
            // `playSound(ARMADILLO_LAND)` on the ground draws nothing.
            switch_to_state(sim, me, ArmadilloState::Scared);
            return;
        }
        let state = armadillo_state(sim, me);
        let danger_ticks = sim.brain(me).time_until_expiry(Memory::DangerDetectedRecently);
        let danger = danger_ticks > 75;
        if danger != self.danger_was_around {
            self.next_peek_timer = ArmadilloBallUp::pick_next_peek_timer(sim, me);
        }
        self.danger_was_around = danger;
        let unrolling = ArmadilloState::Unrolling.animation_duration();
        if state == ArmadilloState::Scared {
            if self.next_peek_timer == 0 && sim.entities[me].on_ground && danger {
                // Entity event 64, the peek, which only clients play.
                self.next_peek_timer = ArmadilloBallUp::pick_next_peek_timer(sim, me);
            }
            if danger_ticks < unrolling {
                switch_to_state(sim, me, ArmadilloState::Unrolling);
            }
        } else if state == ArmadilloState::Unrolling && danger_ticks > unrolling {
            switch_to_state(sim, me, ArmadilloState::Scared);
        }
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.entities[me].on_ground && !sim.in_liquid(me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        armadillo_state(sim, me).is_threatened()
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        roll_up(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if !can_stay_rolled_up(sim, me) {
            roll_out(sim, me);
        }
    }
}

/// `i -> i.is(ItemTags.ARMADILLO_FOOD)`.
fn armadillo_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:armadillo_food")
}

impl Sim {
    /// `Armadillo.brushOffScute(interactingEntity, tool)`: a grown armadillo drops what the
    /// `brush/armadillo` table gives where it stands, and makes an `entity_interact` game event.
    /// Returns whether it was brushed.
    pub(crate) fn armadillo_brush_off_scute(&mut self, i: usize) -> bool {
        if self.living(i).is_baby() {
            return false;
        }
        // `dropFromEntityInteractLootTable(level, ARMADILLO_BRUSH, ..., this::spawnAtLocation)`.
        let params = crate::mob::kinds::farm_util::mob_loot_params(self, i);
        for st in self.loot_table("minecraft:brush/armadillo", &params) {
            let at = self.entities[i].pos;
            self.spawn_item(at, st, 10);
        }
        self.entity_event(i, GameEvent::EntityInteract, None);
        true
    }
}

impl MobKind for Armadillo {
    /// `Armadillo.canFallInLove`: not while scared.
    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).in_love <= 0 && !is_scared(sim, i)
    }

    /// `Armadillo.mobInteract`: a brush takes a scute off a grown armadillo; a scared one turns
    /// every other click away; else `Animal`'s.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let brush = sim.living(player).item(hand).is_some_and(|s| s.item == "minecraft:brush" && s.count > 0);
        if brush && sim.armadillo_brush_off_scute(i) {
            // `itemStack.hurtAndBreak(16, player, hand)`.
            if !sim.is_creative(player) {
                sim.mob_hurt_equipment(player, hand, 16);
            }
            return true;
        }
        if is_scared(sim, i) {
            return false;
        }
        sim.animal_mob_interact(i, player, hand)
    }

    /// `playEatingSound`: `makeSound(ARMADILLO_EAT)`.
    fn play_eating_sound(&self, sim: &mut Sim, i: usize) {
        sim.voice_pitch(i);
    }

    /// `Armadillo.BRAIN_PROVIDER.makeBrain`: `ArmadilloAi.getActivities()` makes the behaviors
    /// (each `RunOne` seeding its own generator), then the `Brain` constructor makes the sensors
    /// in order, each drawing its start delay from the armadillo's generator, and adds the core,
    /// idle and panic activities.
    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                swim(0.8),
                {
                    let mut p = animal_panic(2.0, "minecraft:panic_environmental_causes");
                    p.task.name = "ArmadilloPanic";
                    // `ArmadilloPanic.start`: rolls out first.
                    p.task.before_start = Some(roll_out);
                    p.boxed()
                },
                look_at_target_sink(45, 90),
                // Refuses while scared.
                move_to_target_sink(Some(is_scared)),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
                count_down_cooldown_ticks(Memory::GazeCooldownTicks),
                OneShot::boxed(ArmadilloRollingOut),
            ],
        );
        let tempt = run_one(
            sim,
            Vec::new(),
            vec![
                (follow_temptation(|_, _| 1.25, |s, i| if s.living(i).is_baby() { 1.0 } else { 2.0 }), 1),
                (baby_follow_adult((5, 16), 1.25), 1),
            ],
        );
        let stroll = run_one(
            sim,
            vec![(Memory::WalkTarget, MemoryStatus::ValueAbsent)],
            vec![(random_stroll(1.0), 1), (set_walk_target_from_look_target(1.0, 3), 1), (DoNothing::boxed(30, 60), 1)],
        );
        let idle = vec![
            (0, set_entity_look_target_sometimes(Some("minecraft:player"), 6.0, (30, 60))),
            (1, animal_make_love("minecraft:armadillo", 1.0, 1)),
            (2, tempt.boxed()),
            (3, random_look_around((150, 250), 30.0, 0.0, 0.0)),
            (4, stroll.boxed()),
        ];
        // `super(Map.of(), BALL_UP_STAY_IN_STATE)`: five minutes.
        let ball_up = Behavior::new(ArmadilloBallUp::default(), Vec::new(), 6000, 6000).boxed();
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
        b.add_sensor(r, Box::new(AdultSensor));
        b.add_sensor(
            r,
            Box::new(MobSensor {
                name: "ArmadilloScareDetected",
                scan_rate: SCARE_CHECK_INTERVAL,
                mob_test: is_scared_by,
                ready_test: can_stay_rolled_up,
                to_set: Memory::DangerDetectedRecently,
                ttl: SCARE_MEMORY_TICKS,
            }),
        );
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Panic,
            vec![(0, ball_up)],
            vec![
                (Memory::DangerDetectedRecently, MemoryStatus::ValuePresent),
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
            ],
            Vec::new(),
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "an armadillo picks what to do when idle (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(ArmadilloExt { state: ArmadilloState::Idle, in_state_ticks: 0, scute_time: 0 }))
    }

    /// `Armadillo`'s constructor: the navigation floats, and the first scute drop time is drawn.
    fn construct(&self, sim: &mut Sim, i: usize) {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_float(true);
        }
        let t = pick_next_scute_drop_time(sim, i);
        ext_mut(sim, i).scute_time = t;
    }

    /// `Armadillo.customServerAiStep`: the brain, `ArmadilloAi.updateActivity`, and the scute.
    /// (`Animal.customServerAiStep`, which the game runs after these, forgets love for a mob
    /// that is not of age zero; the simulator runs it before, which comes to the same, as such a
    /// mob is never in love.)
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Panic, Activity::Idle]);
        if !sim.is_alive(i) {
            return;
        }
        ext_mut(sim, i).scute_time -= 1;
        let should_drop_loot = !sim.living(i).is_baby() && sim.rule_on("mob_drops", true);
        if ext(sim, i).scute_time <= 0 && should_drop_loot {
            // `dropFromGiftLootTable(ARMADILLO_SHED)`, each stack by `spawnAtLocation`.
            let at = sim.entities[i].pos;
            let params = LootParams { entity: true, this: Some(i), at: Some(sim.entities[i].pos), ..LootParams::block(sim.entities[i].block_pos(), sim.air()) };
            let params = LootParams { state: None, ..params };
            let drops = sim.loot_table("minecraft:gameplay/armadillo_shed", &params);
            let dropped = !drops.is_empty();
            for st in drops {
                if st.count > 0 {
                    sim.spawn_item(at, st, 10);
                }
            }
            if dropped {
                // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 1.0F` for
                // the sound's pitch.
                let r = &mut sim.entities[i].random;
                r.next_float();
                r.next_float();
                entity_game_event(sim, i, GameEvent::EntityPlace);
            }
            let t = pick_next_scute_drop_time(sim, i);
            ext_mut(sim, i).scute_time = t;
        }
    }

    /// `Armadillo.tick` after `super.tick()`: a scared armadillo's head stays with its body.
    fn tick_post(&self, sim: &mut Sim, i: usize) {
        if is_scared(sim, i) {
            sim.mob_clamp_head_to_body(i);
        }
        ext_mut(sim, i).in_state_ticks += 1;
    }

    /// `hurtServer`: a scared armadillo takes one less, halved.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let amount = if is_scared(sim, i) { (amount - 1.0) / 2.0 } else { amount };
        sim.living_hurt_server(i, src, amount)
    }

    /// `Armadillo.actuallyHurt`, after `LivingEntity.actuallyHurt`, unless that left it dead: hurt
    /// by a living entity, it remembers danger for 80 ticks and rolls up if it can; hurt by fire
    /// and the like, it rolls out.
    fn after_actually_hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, _damage: f32) {
        if sim.mob(i).no_ai || sim.living(i).dead_or_dying() {
            return;
        }
        let by_living = src.causing.and_then(|u| sim.index_of(u)).is_some_and(|j| sim.is_living(j));
        if by_living {
            sim.brain_mut(i).set_with_expiry(Memory::DangerDetectedRecently, MemoryValue::Bool(true), 80);
            if can_stay_rolled_up(sim, i) {
                roll_up(sim, i);
            }
        } else if src.is("minecraft:panic_environmental_causes") {
            roll_out(sim, i);
        }
    }

    /// `getMaxHeadYRot`.
    fn max_head_y_rot(&self, sim: &Sim, i: usize) -> f32 {
        if is_scared(sim, i) { 0.0 } else { 32.0 }
    }

    /// `createBodyControl`: the body does not turn while scared.
    fn body_control_enabled(&self, sim: &Sim, i: usize) -> bool {
        !is_scared(sim, i)
    }

    /// `getAmbientSound`: none while scared.
    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !is_scared(sim, i)
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        armadillo_food(sim, stack)
    }

    /// `getAgeScale`.
    fn age_scale(&self) -> f32 {
        0.6
    }

    /// `BABY_DIMENSIONS`: the adult's 0.7 by 0.65 scaled by 0.6, with its own eye height.
    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.7f32 * 0.6f32, 0.65f32 * 0.6f32, 0.21875))
    }

    /// `getBreedOffspring`: a new armadillo, with its constructor's draws.
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let opts = MobOptions { reason: None, ..Default::default() };
        let uid = sim.summon_mob("minecraft:armadillo", at, &opts)?;
        sim.index_of(uid)
    }
}

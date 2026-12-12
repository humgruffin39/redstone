//! `Hoglin`, `HoglinAi` and `Zoglin`, with `HoglinBase`'s attack: brain-driven beasts that
//! charge players (a zoglin anything but zoglins and creepers) and toss what they hit. A hoglin
//! breeds on crimson fungi, shies from warped fungi, portals and respawn anchors, flees piglins
//! that outnumber it, and turns into a zoglin where piglins zombify.

use crate::Sim;
use crate::living::{DamageSource, EffectInstance, y_rot_vec};
use crate::mob::brain::behaviors::combat::{
    melee_attack, never, set_walk_target_from_attack_target_if_target_out_of_reach, start_attacking,
    stop_attacking_if_target_invalid_default,
};
use crate::mob::brain::behaviors::misc::{
    become_passive_if_memory_present, erase_memory_if, set_walk_target_away_from, trigger_if,
};
use crate::mob::brain::behaviors::{
    animal_make_love, baby_follow_adult, look_at_target_sink, move_to_target_sink, random_stroll,
    set_entity_look_target_sometimes, set_walk_target_from_look_target,
};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, AdultSensor, Brain, DoNothing, GateBehavior, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor,
    Sensor, priorities, run_one,
};
use crate::mob::goals::item_in_tag;
use crate::mob::util::manhattan_ordered;
use crate::mob::{MobExt, MobKind, MobOptions, SpawnReason};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:hoglin`.
#[derive(Debug)]
pub struct Hoglin;

/// `minecraft:zoglin`.
#[derive(Debug)]
pub struct Zoglin;

/// What a hoglin or zoglin keeps.
#[derive(Clone, Debug, Default)]
pub struct HoglinExt {
    /// `attackAnimationRemainingTicks`.
    pub attack_animation: i32,
    /// `timeInOverworld` (hoglins).
    pub time_in_overworld: i32,
    /// `DATA_IMMUNE_TO_ZOMBIFICATION` (hoglins).
    pub immune_to_zombification: bool,
    /// `cannotBeHunted` (hoglins).
    pub cannot_be_hunted: bool,
}

impl MobExt for HoglinExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &HoglinExt {
    sim.mob_ext::<HoglinExt>(i).expect("a hoglin or zoglin")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut HoglinExt {
    sim.mob_ext_mut::<HoglinExt>(i).expect("a hoglin or zoglin")
}

impl Sim {
    /// Sets a hoglin's `IsImmuneToZombification`, as its NBT does.
    pub fn hoglin_set_immune_to_zombification(&mut self, uid: u64, immune: bool) {
        if let Some(i) = self.index_of(uid)
            && let Some(e) = self.mob_ext_mut::<HoglinExt>(i)
        {
            e.immune_to_zombification = immune;
        }
    }

    /// A hoglin's or zoglin's `attackAnimationRemainingTicks`, for tests.
    pub fn hoglin_attack_animation(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        self.mob_ext::<HoglinExt>(i).map(|e| e.attack_animation)
    }

    /// A hoglin's `timeInOverworld`, for tests.
    pub fn hoglin_time_in_overworld(&self, uid: u64) -> Option<i32> {
        let i = self.index_of(uid)?;
        self.mob_ext::<HoglinExt>(i).map(|e| e.time_in_overworld)
    }

    /// `Hoglin.canBeHunted`: an adult that is not marked `CannotBeHunted`.
    pub(crate) fn hoglin_can_be_hunted(&self, j: usize) -> bool {
        !self.living(j).is_baby() && self.mob_ext::<HoglinExt>(j).is_some_and(|e| !e.cannot_be_hunted)
    }

    /// `HoglinBase.hurtAndThrowTarget`: an adult hits for half its attack damage plus a draw
    /// below it, a baby for its attack damage; a hit adult target is thrown.
    pub(crate) fn hoglin_hurt_and_throw_target(&mut self, i: usize, j: usize) -> bool {
        let attack = self.living(i).attributes.value("minecraft:attack_damage") as f32;
        let baby = self.living(i).is_baby();
        let damage = if !baby && attack as i32 > 0 {
            // RANDOM: `level.getRandom().nextInt((int)attackDamage)`.
            attack / 2.0 + self.random.next_int(attack as i32) as f32
        } else {
            attack
        };
        let uid = self.entities[i].uid;
        let src = DamageSource { kind: "minecraft:mob_attack", direct: Some(uid), causing: Some(uid), at: None };
        let hurt = self.living_hurt(j, &src, damage);
        if hurt {
            // `EnchantmentHelper.doPostAttackEffects`: the target's own enchantments (thorns),
            // which the simulator does not apply.
            if self.living(j).equipment.iter().flatten().any(|s| s.components.as_deref().is_some_and(|c| c.contains("enchantments"))) {
                let p = self.entities[j].block_pos();
                self.note(p, "the post-attack effects of enchantments are not copied");
            }
            if !baby && self.index_of(self.entities[j].uid).is_some() {
                self.hoglin_throw_target(i, j);
            }
        }
        hurt
    }

    /// `HoglinBase.throwTarget`: the target is pushed away and up by the knockback beyond its
    /// resistance, turned by a drawn angle (in radians, though the game means degrees).
    pub(crate) fn hoglin_throw_target(&mut self, i: usize, j: usize) {
        let power = self.living(i).attributes.value("minecraft:attack_knockback");
        let resistance = self.living(j).attributes.value("minecraft:knockback_resistance");
        let effective = power - resistance;
        if effective <= 0.0 {
            return;
        }
        let xd = self.entities[j].pos[0] - self.entities[i].pos[0];
        let zd = self.entities[j].pos[2] - self.entities[i].pos[2];
        // RANDOM: `random.nextInt(21) - 10`, then `random.nextFloat() * 0.5F + 0.2F`, then
        // `random.nextFloat()`, all on `level.getRandom()`.
        let angle = (self.random.next_int(21) - 10) as f32;
        let horizontal = effective * (self.random.next_float() * 0.5 + 0.2) as f64;
        let len = (xd * xd + zd * zd).sqrt();
        let n = if len < 1.0e-5f32 as f64 { [0.0; 3] } else { [xd / len, 0.0, zd / len] };
        let push = y_rot_vec([n[0] * horizontal, 0.0, n[2] * horizontal], angle);
        let vertical = effective * self.random.next_float() as f64 * 0.5;
        if self.is_mob(j) && !self.mob_kind(j).accepts_impulse(self, j) {
            return;
        }
        let v = &mut self.entities[j].vel;
        v[0] += push[0];
        v[1] += vertical;
        v[2] += push[2];
    }

    /// `blockedByItem` of a hoglin or zoglin: an adult throws the shield's holder.
    pub fn hoglin_blocked_by_item(&mut self, uid: u64, defender: u64) {
        let (Some(i), Some(j)) = (self.index_of(uid), self.index_of(defender)) else { return };
        if !self.living(i).is_baby() {
            self.hoglin_throw_target(i, j);
        }
    }
}

fn is_adult(sim: &mut Sim, i: usize) -> bool {
    !sim.living(i).is_baby()
}

fn is_baby(sim: &mut Sim, i: usize) -> bool {
    sim.living(i).is_baby()
}

/// The idle movement (`createIdleMovementBehaviors` and the zoglin's): stroll, walk to what it
/// looks at, or wait.
fn idle_movement(sim: &mut Sim) -> GateBehavior {
    run_one(
        sim,
        Vec::new(),
        vec![(random_stroll(0.4), 2), (set_walk_target_from_look_target(0.4, 3), 2), (DoNothing::boxed(30, 60), 1)],
    )
}

// ---- Hoglin ----

/// `Hoglin.isConverting`: not immune, with AI, where piglins zombify.
fn is_converting(sim: &Sim, i: usize) -> bool {
    !ext(sim, i).immune_to_zombification && !sim.mob(i).no_ai && sim.rules.piglins_zombify
}

fn is_pacified(sim: &Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::Pacified)
}

fn is_breeding(sim: &mut Sim, i: usize) -> bool {
    sim.brain(i).has_memory(Memory::BreedTarget)
}

/// `HoglinAi.findNearestValidAttackTarget`: the nearest attackable player it sees, unless it is
/// pacified or breeding.
fn find_nearest_valid_attack_target(sim: &mut Sim, i: usize) -> Option<usize> {
    if is_pacified(sim, i) || is_breeding(sim, i) {
        return None;
    }
    sim.brain_entity(i, Memory::NearestVisibleAttackablePlayer)
}

/// `HoglinAi.piglinsOutnumberHoglins`.
fn piglins_outnumber_hoglins(sim: &Sim, i: usize) -> bool {
    if sim.living(i).is_baby() {
        return false;
    }
    let b = sim.brain(i);
    let piglins = b.get_int(Memory::VisibleAdultPiglinCount).unwrap_or(0);
    let hoglins = b.get_int(Memory::VisibleAdultHoglinCount).unwrap_or(0) + 1;
    piglins > hoglins
}

fn wants_to_stop_fleeing(sim: &mut Sim, i: usize) -> bool {
    !sim.living(i).is_baby() && !piglins_outnumber_hoglins(sim, i)
}

fn visible_adult_hoglins(sim: &Sim, i: usize) -> Vec<usize> {
    match sim.brain(i).get(Memory::NearestVisibleAdultHoglins) {
        Some(MemoryValue::Entities(v)) => v.iter().filter_map(|&u| sim.index_of(u)).collect(),
        _ => Vec::new(),
    }
}

/// `HoglinAi.setAvoidTarget`: flees for 5 to 20 seconds.
fn set_avoid_target(sim: &mut Sim, i: usize, avoid: usize) {
    // RANDOM: `RETREAT_DURATION.sample(body.level().getRandom())`: `UniformInt.of(100, 400)`.
    let ttl = crate::mob::brain::behaviors::sample(&mut sim.random, 100, 400);
    let uid = sim.entities[avoid].uid;
    let b = sim.brain_mut(i);
    b.erase(Memory::AttackTarget);
    b.erase(Memory::WalkTarget);
    b.set_with_expiry(Memory::AvoidTarget, MemoryValue::Entity(uid), ttl as i64);
}

/// `HoglinAi.retreatFromNearestTarget`.
fn retreat_from_nearest_target(sim: &mut Sim, i: usize, new_avoid: usize) {
    let avoid = sim.brain_entity(i, Memory::AvoidTarget);
    let nearest = sim.brain_nearest_target(i, avoid, new_avoid);
    let attack = sim.brain_entity(i, Memory::AttackTarget);
    let nearest = sim.brain_nearest_target(i, attack, nearest);
    set_avoid_target(sim, i, nearest);
}

fn broadcast_retreat(sim: &mut Sim, i: usize, target: usize) {
    let uid = sim.entities[target].uid;
    for h in visible_adult_hoglins(sim, i) {
        if let Some(t) = sim.index_of(uid) {
            retreat_from_nearest_target(sim, h, t);
        }
    }
}

/// `HoglinAi.setAttackTarget`: for 200 ticks.
fn set_attack_target(sim: &mut Sim, i: usize, target: usize) {
    let uid = sim.entities[target].uid;
    let b = sim.brain_mut(i);
    b.erase(Memory::CantReachWalkTargetSince);
    b.erase(Memory::BreedTarget);
    b.set_with_expiry(Memory::AttackTarget, MemoryValue::Entity(uid), 200);
}

fn broadcast_attack_target(sim: &mut Sim, i: usize, target: usize) {
    let uid = sim.entities[target].uid;
    for h in visible_adult_hoglins(sim, i) {
        let Some(t) = sim.index_of(uid) else { return };
        // `setAttackTargetIfCloserThanCurrent`.
        if !is_pacified(sim, h) {
            let current = sim.brain_entity(h, Memory::AttackTarget);
            let nearest = sim.brain_nearest_target(h, current, t);
            set_attack_target(sim, h, nearest);
        }
    }
}

/// `HoglinAi.onHitTarget`: an adult that hits a piglin while piglins outnumber the hoglins
/// flees it and has the others flee; otherwise the others join the attack.
fn on_hit_target(sim: &mut Sim, i: usize, target: usize) {
    if sim.living(i).is_baby() {
        return;
    }
    if sim.living(target).id == "minecraft:piglin" && piglins_outnumber_hoglins(sim, i) {
        set_avoid_target(sim, i, target);
        broadcast_retreat(sim, i, target);
    } else {
        broadcast_attack_target(sim, i, target);
    }
}

/// `HoglinAi.wasHurtBy`.
fn was_hurt_by(sim: &mut Sim, i: usize, attacker: usize) {
    let b = sim.brain_mut(i);
    b.erase(Memory::Pacified);
    b.erase(Memory::BreedTarget);
    if sim.living(i).is_baby() {
        retreat_from_nearest_target(sim, i, attacker);
        return;
    }
    // `maybeRetaliate`.
    let id = sim.living(attacker).id.clone();
    if sim.brain(i).is_active(Activity::Avoid) && id == "minecraft:piglin" {
        return;
    }
    if id == "minecraft:hoglin" || sim.brain_other_target_much_further(i, attacker, 4.0) {
        return;
    }
    if sim.sensor_entity_attackable(i, attacker) {
        set_attack_target(sim, i, attacker);
        broadcast_attack_target(sim, i, attacker);
    }
}

/// `HoglinAi.getSoundForCurrentActivity` is present: an activity other than the core runs.
fn has_activity_sound(sim: &Sim, i: usize) -> bool {
    sim.brain_of(i).is_some_and(|b| b.active_non_core_activity().is_some())
}

/// `HoglinAi.isPosNearNearestRepellent`.
fn near_repellent(sim: &Sim, i: usize, pos: Pos) -> bool {
    match sim.brain_of(i).and_then(|b| b.get(Memory::NearestRepellent)) {
        Some(MemoryValue::Pos(r)) => {
            let (x, y, z) = ((r.x - pos.x) as f64, (r.y - pos.y) as f64, (r.z - pos.z) as f64);
            x * x + y * y + z * z < 64.0
        }
        _ => false,
    }
}

/// `HoglinSpecificSensor`: the nearest repellent within 8 across and 4 up or down, by Manhattan
/// distance; the adult piglins and hoglins it sees.
#[derive(Clone, Debug, Default)]
pub struct HoglinSpecificSensor;

impl Sensor for HoglinSpecificSensor {
    fn name(&self) -> &'static str {
        "HoglinSpecificSensor"
    }

    fn requires(&self) -> Vec<Memory> {
        vec![
            Memory::NearestVisibleLivingEntities,
            Memory::NearestRepellent,
            Memory::NearestVisibleAdultPiglin,
            Memory::NearestVisibleAdultHoglins,
            Memory::VisibleAdultPiglinCount,
            Memory::VisibleAdultHoglinCount,
        ]
    }

    fn do_tick(&mut self, sim: &mut Sim, me: usize) {
        let at = sim.entities[me].block_pos();
        let repellent = manhattan_ordered(at, 8, 4, 8, 20)
            .into_iter()
            .find(|&p| sim.p.info(sim.get(p)).has_tag("minecraft:hoglin_repellents"));
        sim.brain_mut(me).set_opt(Memory::NearestRepellent, repellent.map(MemoryValue::Pos));
        let found = sim.visible_find_all(me, |s, j| {
            let id = &s.living(j).id;
            !s.living(j).is_baby() && (id == "minecraft:piglin" || id == "minecraft:hoglin")
        });
        let mut piglin = None;
        let mut piglins = 0;
        let mut hoglins = Vec::new();
        for j in found {
            let uid = sim.entities[j].uid;
            if sim.living(j).id == "minecraft:piglin" {
                piglins += 1;
                piglin.get_or_insert(uid);
            } else {
                hoglins.push(uid);
            }
        }
        let n = hoglins.len() as i32;
        let b = sim.brain_mut(me);
        b.set_opt(Memory::NearestVisibleAdultPiglin, piglin.map(MemoryValue::Entity));
        b.set(Memory::NearestVisibleAdultHoglins, MemoryValue::Entities(hoglins));
        b.set(Memory::VisibleAdultPiglinCount, MemoryValue::Int(piglins));
        b.set(Memory::VisibleAdultHoglinCount, MemoryValue::Int(n));
    }
}

/// `Hoglin.ageBoundaryReached`: the attack damage of a baby or an adult.
fn hoglin_set_attack_for_age(sim: &mut Sim, i: usize) {
    let v = if sim.living(i).is_baby() { 0.5 } else { 6.0 };
    sim.living_mut(i).attributes.set_base("minecraft:attack_damage", v);
}

impl MobKind for Hoglin {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(HoglinExt::default()))
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(0, vec![look_at_target_sink(45, 90), move_to_target_sink(None)]);
        let idle_move = idle_movement(sim);
        let idle = priorities(
            10,
            vec![
                become_passive_if_memory_present(Memory::NearestRepellent, 200),
                animal_make_love("minecraft:hoglin", 0.6, 2),
                set_walk_target_away_from(Memory::NearestRepellent, 1.0, 8, true),
                start_attacking(|_, _| true, find_nearest_valid_attack_target),
                trigger_if(is_adult, Some(set_walk_target_away_from(Memory::NearestVisibleAdultPiglin, 0.4, 8, false))),
                set_entity_look_target_sometimes(None, 8.0, (30, 60)),
                baby_follow_adult((5, 16), 0.6),
                idle_move.boxed(),
            ],
        );
        let fight = priorities(
            10,
            vec![
                become_passive_if_memory_present(Memory::NearestRepellent, 200),
                animal_make_love("minecraft:hoglin", 0.6, 2),
                set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.0, never),
                trigger_if(is_adult, Some(melee_attack(|_, _| true, 40, never))),
                trigger_if(is_baby, Some(melee_attack(|_, _| true, 15, never))),
                stop_attacking_if_target_invalid_default(),
                erase_memory_if(is_breeding, Memory::AttackTarget),
            ],
        );
        let retreat_move = idle_movement(sim);
        let avoid = priorities(
            10,
            vec![
                set_walk_target_away_from(Memory::AvoidTarget, 1.3, 15, false),
                retreat_move.boxed(),
                set_entity_look_target_sometimes(None, 8.0, (30, 60)),
                erase_memory_if(wants_to_stop_fleeing, Memory::AvoidTarget),
            ],
        );
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(AdultSensor));
        b.add_sensor(r, Box::new(HoglinSpecificSensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Fight,
            fight,
            vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
            vec![Memory::AttackTarget],
        );
        b.add_activity(
            Activity::Avoid,
            avoid,
            vec![(Memory::AvoidTarget, MemoryStatus::ValuePresent)],
            vec![Memory::AvoidTarget],
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a hoglin picks how to move when idle (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `customServerAiStep`: the brain, `HoglinAi.updateActivity`, and the time to turn into a
    /// zoglin.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        let old = sim.brain(i).active_non_core_activity();
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Avoid, Activity::Idle]);
        let new = sim.brain(i).active_non_core_activity();
        if old != new && new.is_some() {
            // `getSoundForCurrentActivity(body).ifPresent(body::makeSound)`.
            sim.voice_pitch(i);
        }
        let aggressive = sim.brain(i).has_memory(Memory::AttackTarget);
        sim.mob_mut(i).aggressive = aggressive;
        if is_converting(sim, i) {
            ext_mut(sim, i).time_in_overworld += 1;
            if ext(sim, i).time_in_overworld > 300 {
                finish_conversion(sim, i);
            }
        } else {
            ext_mut(sim, i).time_in_overworld = 0;
        }
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        if e.attack_animation > 0 {
            e.attack_animation -= 1;
        }
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, j: usize) -> bool {
        if !sim.is_living(j) {
            return false;
        }
        ext_mut(sim, i).attack_animation = 10;
        on_hit_target(sim, i, j);
        sim.hoglin_hurt_and_throw_target(i, j)
    }

    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt
            && sim.is_alive(i)
            && let Some(a) = src.causing.and_then(|u| sim.index_of(u))
            && sim.is_living(a)
            && sim.brain_of(i).is_some()
        {
            was_hurt_by(sim, i, a);
        }
        hurt
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.75, 0.85, 0.625))
    }

    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        hoglin_set_attack_for_age(sim, i);
    }

    /// `finalizeSpawn`: a fifth are babies, drawn from the level's generator.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `level.getRandom().nextFloat() < 0.2F`.
        if sim.random.next_float() < 0.2 {
            sim.mob_set_baby(i, true);
        }
        sim.mob_finalize_spawn(i, reason);
    }

    fn removes_when_far_away(&self, _sim: &Sim, _i: usize, _dist_sqr: f64) -> bool {
        true
    }

    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        if near_repellent(sim, i, pos) {
            -1.0
        } else if sim.p.info(sim.get(pos.below())).id == "minecraft:crimson_nylium" {
            10.0
        } else {
            0.0
        }
    }

    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: crate::living::Slot) -> bool {
        let used = sim.animal_mob_interact(i, player, hand);
        if used {
            sim.mob_mut(i).persistent = true;
        }
        used
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        item_in_tag(sim, stack, "minecraft:hoglin_food")
    }

    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:hoglin", at, &MobOptions { reason: None, ..Default::default() })?;
        let j = sim.index_of(uid)?;
        sim.mob_mut(j).persistent = true;
        Some(j)
    }

    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        !is_pacified(sim, i) && sim.mob(i).in_love <= 0
    }

    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        has_activity_sound(sim, i)
    }
}

/// `Hoglin.finishConversion`: a zoglin with its equipment, made sick for 10 seconds.
fn finish_conversion(sim: &mut Sim, i: usize) {
    let Some(j) = sim.mob_convert_to(i, "minecraft:zoglin", true, false) else { return };
    sim.living_add_effect(j, EffectInstance::new("minecraft:nausea", 200, 0));
    let (from, to) = (sim.entities[i].uid, sim.entities[j].uid);
    sim.mob_finish_conversion(from, to);
}

// ---- Zoglin ----

/// `Zoglin.findNearestValidAttackTarget`: the nearest it sees that is no zoglin or creeper
/// and that it may attack.
fn zoglin_find_target(sim: &mut Sim, i: usize) -> Option<usize> {
    sim.visible_find_closest(i, |s, j| {
        let id = &s.living(j).id;
        id != "minecraft:zoglin" && id != "minecraft:creeper" && s.sensor_entity_attackable(i, j)
    })
}

impl MobKind for Zoglin {
    fn copied(&self) -> bool {
        true
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(HoglinExt::default()))
    }

    fn targets_from_brain(&self) -> bool {
        true
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(0, vec![look_at_target_sink(45, 90), move_to_target_sink(None)]);
        let idle_move = idle_movement(sim);
        let idle = priorities(
            10,
            vec![
                start_attacking(|_, _| true, zoglin_find_target),
                set_entity_look_target_sometimes(None, 8.0, (30, 60)),
                idle_move.boxed(),
            ],
        );
        let fight = priorities(
            10,
            vec![
                set_walk_target_from_attack_target_if_target_out_of_reach(|_, _| 1.0, never),
                trigger_if(is_adult, Some(melee_attack(|_, _| true, 40, never))),
                trigger_if(is_baby, Some(melee_attack(|_, _| true, 15, never))),
                stop_attacking_if_target_invalid_default(),
            ],
        );
        let mut b = Brain::new();
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, Vec::new(), Vec::new());
        b.add_activity(
            Activity::Fight,
            fight,
            vec![(Memory::AttackTarget, MemoryStatus::ValuePresent)],
            vec![Memory::AttackTarget],
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a zoglin picks how to move when idle (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    /// `customServerAiStep`: the brain and `updateActivity`, which growls (a drawn pitch) on
    /// starting a fight.
    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        let old = sim.brain(i).active_non_core_activity();
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Fight, Activity::Idle]);
        let new = sim.brain(i).active_non_core_activity();
        if new == Some(Activity::Fight) && old != Some(Activity::Fight) {
            // `playAngrySound`: `makeSound(ZOGLIN_ANGRY)`.
            sim.voice_pitch(i);
        }
        let aggressive = sim.brain(i).has_memory(Memory::AttackTarget);
        sim.mob_mut(i).aggressive = aggressive;
    }

    fn ai_step_pre(&self, sim: &mut Sim, i: usize) {
        let e = ext_mut(sim, i);
        if e.attack_animation > 0 {
            e.attack_animation -= 1;
        }
    }

    fn do_hurt_target(&self, sim: &mut Sim, i: usize, j: usize) -> bool {
        if !sim.is_living(j) {
            return false;
        }
        ext_mut(sim, i).attack_animation = 10;
        sim.hoglin_hurt_and_throw_target(i, j)
    }

    /// `hurtServer`: one that hurts it and is not much further than its target becomes its
    /// target for 200 ticks.
    fn hurt(&self, sim: &mut Sim, i: usize, src: &DamageSource, amount: f32) -> bool {
        let hurt = sim.living_hurt_server(i, src, amount);
        if hurt
            && let Some(a) = src.causing.and_then(|u| sim.index_of(u))
            && sim.is_living(a)
        {
            if sim.brain_of(i).is_some() && sim.can_attack(i, a) && !sim.brain_other_target_much_further(i, a, 4.0) {
                let uid = sim.entities[a].uid;
                let b = sim.brain_mut(i);
                b.erase(Memory::CantReachWalkTargetSince);
                b.set_with_expiry(Memory::AttackTarget, MemoryValue::Entity(uid), 200);
            }
            return true;
        }
        hurt
    }

    fn baby_dims(&self) -> Option<(f32, f32, f32)> {
        Some((0.75, 0.85, 0.625))
    }

    /// `Zoglin.setBaby`: the flag, and a baby's weaker attack (never undone).
    fn set_baby(&self, sim: &mut Sim, i: usize, baby: bool) {
        sim.mob_mut(i).flag_baby = baby;
        if baby {
            sim.living_mut(i).attributes.set_base("minecraft:attack_damage", 0.5);
        }
    }

    /// `finalizeSpawn`: a fifth are babies, drawn from the level's generator.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        // RANDOM: `level.getRandom().nextFloat() < 0.2F`.
        if sim.random.next_float() < 0.2 {
            self.set_baby(sim, i, true);
        }
        sim.mob_finalize_spawn(i, reason);
    }
}

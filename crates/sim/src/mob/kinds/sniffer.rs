//! `Sniffer` and `SnifferAi`: a large brain-driven animal that wanders, follows its food,
//! breeds by laying an egg, and now and then sniffs the air, walks to a diggable block it picked
//! and digs there, dropping a torchflower seed or a pitcher pod. It remembers where it dug and
//! rests for eight minutes after each dig.

use super::fish::refresh_dimensions;
use crate::Sim;
use crate::entity::EntityKind;
use crate::living::{DamageSource, Slot};
use crate::loot::LootParams;
use crate::mob::brain::behaviors::misc::{LookFilter, set_entity_look_target};
use crate::mob::brain::behaviors::{
    animal_make_love_behavior, animal_panic, count_down_cooldown_ticks, follow_temptation_behavior,
    look_at_target_sink, move_to_target_sink_timed, random_stroll, set_walk_target_from_look_target, swim,
};
use crate::mob::brain::sensors::PlayerSensor;
use crate::mob::brain::{
    Activity, Behavior, Brain, DoNothing, HurtBySensor, Memory, MemoryStatus, MemoryValue, NearestLivingEntitySensor,
    PositionTracker, Task, TemptingSensor, WalkTarget, priorities, run_one,
};
use crate::mob::goals::item_in_tag;
use crate::mob::{MobExt, MobKind, MobState};
use crate::path::PathType;
use crate::placing::{cos, sin};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:sniffer`.
#[derive(Debug)]
pub struct Sniffer;

/// `Sniffer.State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnifferState {
    Idling,
    FeelingHappy,
    Scenting,
    Sniffing,
    Searching,
    Digging,
    Rising,
}

/// A sniffer's own state: `DATA_STATE` and `DATA_DROP_SEED_AT_TICK`.
#[derive(Clone, Debug)]
pub struct SnifferExt {
    pub state: SnifferState,
    pub drop_seed_at_tick: i64,
}

impl MobExt for SnifferExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `DIGGING_DIMENSIONS`: the type's width, its height less `DIGGING_BB_HEIGHT_OFFSET`, and an
/// eye height of 0.81.
const DIGGING_DIMS: (f32, f32, f32) = (1.9, 1.75 - 0.4, 0.81);

/// `SNIFFER_BABY_START_AGE`.
const BABY_START_AGE: i32 = -48000;

/// `DIGGING_DROP_SEED_OFFSET_TICKS`.
const DROP_SEED_OFFSET: i64 = 120;

fn ext(sim: &Sim, i: usize) -> &SnifferExt {
    sim.mob_ext::<SnifferExt>(i).expect("a sniffer")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut SnifferExt {
    sim.mob_ext_mut::<SnifferExt>(i).expect("a sniffer")
}

fn state(sim: &Sim, i: usize) -> SnifferState {
    ext(sim, i).state
}

/// `setState`: the synched data, whose change refreshes the dimensions.
fn set_state(sim: &mut Sim, i: usize, s: SnifferState) {
    if state(sim, i) == s {
        return;
    }
    let old = sim.entities[i].size();
    ext_mut(sim, i).state = s;
    refresh_dimensions(sim, i, old);
}

/// `transitionTo`. The sounds draw nothing; `onDiggingStart` sets the tick the seed drops on.
fn transition_to(sim: &mut Sim, i: usize, s: SnifferState) {
    set_state(sim, i, s);
    if s == SnifferState::Digging {
        let at = sim.entities[i].ticks as i64 + DROP_SEED_OFFSET;
        ext_mut(sim, i).drop_seed_at_tick = at;
    }
}

/// `isTempted`.
fn is_tempted(sim: &Sim, i: usize) -> bool {
    sim.brain_of(i).is_some_and(|b| b.has_memory(Memory::TemptingPlayer))
}

/// `canSniff`.
fn can_sniff(sim: &Sim, i: usize) -> bool {
    !is_tempted(sim, i)
        && !sim.is_panicking(i)
        && !sim.is_in_water(i)
        && sim.mob(i).in_love <= 0
        && sim.entities[i].on_ground
        && sim.entities[i].vehicle.is_none()
        && sim.mob(i).leash_holder.is_none()
}

/// `getForward`: `Vec3.directionFromRotation(xRot, yRot)`.
fn forward(sim: &Sim, i: usize) -> [f64; 3] {
    let l = sim.living(i);
    let rad = std::f32::consts::PI / 180.0;
    let y_cos = cos((-l.y_rot * rad - std::f32::consts::PI) as f64);
    let y_sin = sin((-l.y_rot * rad - std::f32::consts::PI) as f64);
    let x_cos = -cos((-l.x_rot * rad) as f64);
    let x_sin = sin((-l.x_rot * rad) as f64);
    [(y_sin * x_cos) as f64, x_sin as f64, (y_cos * x_cos) as f64]
}

/// `getHeadBlock`: 2.25 blocks ahead of it, a little above its feet.
fn head_block(sim: &Sim, i: usize) -> Pos {
    let p = sim.entities[i].pos;
    let f = forward(sim, i);
    let head = [p[0] + f[0] * 2.25, p[1] + f[1] * 2.25, p[2] + f[2] * 2.25];
    Pos::new(head[0].floor() as i32, (p[1] + 0.2f32 as f64).floor() as i32, head[2].floor() as i32)
}

/// `getExploredPositions`.
fn explored(sim: &Sim, i: usize) -> Vec<Pos> {
    sim.brain_of(i).and_then(|b| b.get_positions(Memory::SnifferExploredPositions)).cloned().unwrap_or_default()
}

/// `storeExploredPosition`: the newest first, keeping 21.
fn store_explored(sim: &mut Sim, i: usize, pos: Pos) {
    let mut list: Vec<Pos> = explored(sim, i).into_iter().take(20).collect();
    list.insert(0, pos);
    sim.brain_mut(i).set(Memory::SnifferExploredPositions, MemoryValue::Positions(list));
}

/// `canDig(BlockPos)`: a diggable block it has not dug, with a path that reaches it.
fn can_dig_at(sim: &mut Sim, i: usize, pos: Pos) -> bool {
    let s = sim.get(pos);
    if !sim.has_tag_of(s, "minecraft:sniffer_diggable_block") || explored(sim, i).contains(&pos) {
        return false;
    }
    sim.with_nav(i, |s, nav, pm, r| nav.create_path(s, pm, r, pos, 1)).is_some_and(|p| p.can_reach())
}

/// `canDig()`.
fn can_dig(sim: &mut Sim, i: usize) -> bool {
    if sim.is_panicking(i)
        || is_tempted(sim, i)
        || sim.living(i).is_baby()
        || sim.is_in_water(i)
        || !sim.entities[i].on_ground
        || sim.entities[i].vehicle.is_some()
    {
        return false;
    }
    let below = head_block(sim, i).below();
    can_dig_at(sim, i, below)
}

/// `calculateDigPosition`: the first of five random land spots, ever farther, inside the
/// world border whose block below it could dig.
fn calculate_dig_position(sim: &mut Sim, i: usize) -> Option<Pos> {
    for idx in 0..5 {
        // RANDOM: `LandRandomPos.getPos(this, 10 + 2 * idx, 3)`, from its own generator.
        let Some(p) = sim.mob_land_random_pos(i, 10 + 2 * idx, 3) else { continue };
        let spot = Pos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
        let below = spot.below();
        if sim.world_border().contains_block(spot) && can_dig_at(sim, i, below) {
            return Some(below);
        }
    }
    None
}

/// `SnifferAi.resetSniffing`.
fn reset_sniffing(sim: &mut Sim, i: usize) {
    let b = sim.brain_mut(i);
    b.erase(Memory::SnifferDigging);
    b.erase(Memory::SnifferSniffingTarget);
    transition_to(sim, i, SnifferState::Idling);
}

/// `SnifferAi.Digging`.
#[derive(Clone, Debug)]
struct Digging;

impl Task for Digging {
    fn name(&self) -> &'static str {
        "Digging"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        can_sniff(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain_of(me).is_some_and(|b| b.has_memory(Memory::SnifferDigging))
            && can_dig(sim, me)
            && sim.mob(me).in_love <= 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Digging);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, _time: i64, timed_out: bool) {
        if timed_out {
            sim.brain_mut(me).set_with_expiry(Memory::SniffCooldown, MemoryValue::Unit, 9600);
        } else {
            reset_sniffing(sim, me);
        }
    }
}

/// `SnifferAi.FeelingHappy`.
#[derive(Clone, Debug)]
struct FeelingHappy;

impl Task for FeelingHappy {
    fn name(&self) -> &'static str {
        "FeelingHappy"
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::FeelingHappy);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Idling);
        sim.brain_mut(me).erase(Memory::SnifferHappy);
    }
}

/// `SnifferAi.FinishedDigging`.
#[derive(Clone, Debug)]
struct FinishedDigging;

impl Task for FinishedDigging {
    fn name(&self) -> &'static str {
        "FinishedDigging"
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        sim.brain_of(me).is_some_and(|b| b.has_memory(Memory::SnifferDigging))
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Rising);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, _time: i64, timed_out: bool) {
        transition_to(sim, me, SnifferState::Idling);
        // `onDiggingComplete(finished)`: it remembers where it stands (`getOnPos`).
        if timed_out {
            let on = sim.on_pos(me, 1.0e-5f32 as f64);
            store_explored(sim, me, on);
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::SnifferDigging);
        b.set(Memory::SnifferHappy, MemoryValue::Bool(true));
    }
}

/// `SnifferAi.Scenting`.
#[derive(Clone, Debug)]
struct Scenting;

impl Task for Scenting {
    fn name(&self) -> &'static str {
        "Scenting"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        !is_tempted(sim, me)
    }

    fn can_still_use(&mut self, _sim: &mut Sim, _me: usize, _time: i64) -> bool {
        true
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Scenting);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Idling);
    }
}

/// `SnifferAi.Searching`: walks to the spot it sniffed out.
#[derive(Clone, Debug)]
struct Searching;

impl Task for Searching {
    fn name(&self) -> &'static str {
        "Searching"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        can_sniff(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        if !can_sniff(sim, me) {
            transition_to(sim, me, SnifferState::Idling);
            return false;
        }
        let Some(b) = sim.brain_of(me) else { return false };
        let walk = b.walk_target().map(|w| w.target.clone());
        let target = b.get_pos(Memory::SnifferSniffingTarget);
        match (walk, target) {
            (Some(w), Some(t)) => w.current_block_position(sim) == t,
            _ => false,
        }
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Searching);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        if can_dig(sim, me) && can_sniff(sim, me) {
            sim.brain_mut(me).set(Memory::SnifferDigging, MemoryValue::Bool(true));
        }
        let b = sim.brain_mut(me);
        b.erase(Memory::WalkTarget);
        b.erase(Memory::SnifferSniffingTarget);
    }
}

/// `SnifferAi.Sniffing`: sniffs the air, then picks where to dig.
#[derive(Clone, Debug)]
struct Sniffing;

impl Task for Sniffing {
    fn name(&self) -> &'static str {
        "Sniffing"
    }

    fn check_extra_start_conditions(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.living(me).is_baby() && can_sniff(sim, me)
    }

    fn can_still_use(&mut self, sim: &mut Sim, me: usize, _time: i64) -> bool {
        can_sniff(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize, _time: i64) {
        transition_to(sim, me, SnifferState::Sniffing);
    }

    fn stop_timed(&mut self, sim: &mut Sim, me: usize, _time: i64, timed_out: bool) {
        transition_to(sim, me, SnifferState::Idling);
        if timed_out && let Some(p) = calculate_dig_position(sim, me) {
            let at = sim.entities[me].block_pos();
            sim.chance(at, "a sniffer picks where to dig by chance");
            let b = sim.brain_mut(me);
            b.set(Memory::SnifferSniffingTarget, MemoryValue::Pos(p));
            b.set(
                Memory::WalkTarget,
                MemoryValue::Walk(WalkTarget { target: PositionTracker::block(p), speed: 1.25, close_enough: 0 }),
            );
        }
    }
}

/// `dropSeed`: on the tick set when digging began, the `sniffer_digging` gift at its head.
fn drop_seed(sim: &mut Sim, i: usize) {
    if ext(sim, i).drop_seed_at_tick != sim.entities[i].ticks as i64 {
        return;
    }
    let head = head_block(sim, i);
    let params = LootParams { entity: true, this: Some(i), at: Some(sim.entities[i].pos), ..LootParams::block(sim.entities[i].block_pos(), sim.air()) };
    let params = LootParams { origin: sim.entities[i].block_pos(), state: None, ..params };
    let drops = sim.loot_table("minecraft:gameplay/sniffer_digging", &params);
    for st in drops {
        // `new ItemEntity(level, head.getX(), head.getY(), head.getZ(), itemStack)`, with the
        // default pickup delay.
        sim.spawn_item([head.x as f64, head.y as f64, head.z as f64], st, 10);
    }
}

/// `TemptingSensor.forAnimal`: `#sniffer_food`.
fn sniffer_food(sim: &Sim, stack: &Stack) -> bool {
    item_in_tag(sim, stack, "minecraft:sniffer_food")
}

impl MobKind for Sniffer {
    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(SnifferExt { state: SnifferState::Idling, drop_seed_at_tick: 0 }))
    }

    /// `Sniffer`'s constructor: the navigation floats, and water, powder snow and harmful
    /// blocks are closed to it.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        if let Some(n) = m.nav.as_mut() {
            n.set_can_float(true);
        }
        m.set_malus(PathType::Water, -1.0);
        m.set_malus(PathType::OnTopOfPowderSnow, -1.0);
        m.set_malus(PathType::DamageCautious, -1.0);
    }

    /// `onPathfindingStart`: on fire or in water, water costs nothing while it searches.
    fn water_free_while_pathing(&self, sim: &Sim, i: usize) -> bool {
        sim.on_fire(i) || sim.is_in_water(i)
    }

    fn baby_start_age(&self) -> i32 {
        BABY_START_AGE
    }

    fn make_brain(&self, sim: &mut Sim, i: usize) -> Option<Brain> {
        let core = priorities(
            0,
            vec![
                swim(0.8),
                {
                    let mut p = animal_panic(2.0, "minecraft:panic_causes");
                    p.task.before_start = Some(reset_sniffing);
                    p.boxed()
                },
                move_to_target_sink_timed(500, 700, None),
                count_down_cooldown_ticks(Memory::TemptationCooldownTicks),
            ],
        );
        let wander = run_one(
            sim,
            Vec::new(),
            vec![
                (set_walk_target_from_look_target(1.0, 3), 2),
                (Behavior::new(Scenting, scenting_entry(), 40, 80).boxed(), 1),
                (Behavior::new(Sniffing, sniffing_entry(), 40, 80).boxed(), 1),
                (set_entity_look_target(LookFilter::Type("minecraft:player"), 6.0), 1),
                (random_stroll(1.0), 1),
                (DoNothing::boxed(5, 20), 2),
            ],
        );
        let idle = vec![
            (0, animal_make_love_behavior("minecraft:sniffer", 1.0, 2).start_first(reset_sniffing)),
            (
                1,
                follow_temptation_behavior(|_, _| 1.25, |s, i| if s.living(i).is_baby() { 2.5 } else { 3.5 }, false)
                    .start_first(reset_sniffing),
            ),
            (2, look_at_target_sink(45, 90)),
            (3, Behavior::new(FeelingHappy, vec![(Memory::SnifferHappy, MemoryStatus::ValuePresent)], 40, 100).boxed()),
            (4, wander.boxed()),
        ];
        let searching = Behavior::new(
            Searching,
            vec![
                (Memory::WalkTarget, MemoryStatus::ValuePresent),
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
                (Memory::SnifferSniffingTarget, MemoryStatus::ValuePresent),
            ],
            600,
            600,
        );
        let dig_entry = |cooldown| {
            vec![
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
                (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                (Memory::SnifferDigging, MemoryStatus::ValuePresent),
                (Memory::SniffCooldown, cooldown),
            ]
        };
        let dig = vec![
            (0, Behavior::new(Digging, dig_entry(MemoryStatus::ValueAbsent), 160, 180).boxed()),
            (0, Behavior::new(FinishedDigging, dig_entry(MemoryStatus::ValuePresent), 40, 40).boxed()),
        ];
        let mut b = Brain::new();
        b.register(Memory::SnifferExploredPositions);
        let r = &mut sim.entities[i].random;
        b.add_sensor(r, Box::new(NearestLivingEntitySensor));
        b.add_sensor(r, Box::new(HurtBySensor));
        b.add_sensor(r, Box::new(PlayerSensor));
        b.add_sensor(r, Box::new(TemptingSensor::for_animal()));
        b.add_activity(Activity::Core, core, Vec::new(), Vec::new());
        b.add_activity(Activity::Idle, idle, vec![(Memory::SnifferDigging, MemoryStatus::ValueAbsent)], Vec::new());
        b.add_activity(
            Activity::Sniff,
            vec![(0, searching.boxed())],
            vec![
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
                (Memory::SnifferSniffingTarget, MemoryStatus::ValuePresent),
                (Memory::WalkTarget, MemoryStatus::ValuePresent),
            ],
            Vec::new(),
        );
        b.add_activity(
            Activity::Dig,
            dig,
            vec![
                (Memory::IsPanicking, MemoryStatus::ValueAbsent),
                (Memory::WalkTarget, MemoryStatus::ValueAbsent),
                (Memory::SnifferDigging, MemoryStatus::ValuePresent),
            ],
            Vec::new(),
        );
        b.finish();
        let p = sim.entities[i].block_pos();
        sim.note(
            p,
            "a sniffer picks what to do when idle (`RunOne`) in an order drawn from generators the game seeds \
             uniquely, which the simulator cannot know",
        );
        Some(b)
    }

    fn custom_server_ai_step(&self, sim: &mut Sim, i: usize) {
        sim.brain_tick(i);
        if !sim.is_living(i) || sim.brain_of(i).is_none() {
            return;
        }
        sim.brain_mut(i).set_active_activity_to_first_valid(&[Activity::Dig, Activity::Sniff, Activity::Idle]);
    }

    /// `Sniffer.tick` before `super.tick()`: while digging, a game event at its head every ten
    /// ticks, and the seed on its tick. The particles and sounds are the client's.
    fn tick_pre(&self, sim: &mut Sim, i: usize) {
        if state(sim, i) != SnifferState::Digging {
            return;
        }
        if sim.entities[i].ticks.is_multiple_of(10) {
            let head = head_block(sim, i);
            let uid = sim.entities[i].uid;
            sim.game_event_at(GameEvent::EntityAction, head, Context::of(Some(Source::Entity(uid)), None));
        }
        drop_seed(sim, i);
    }

    /// `jumpFromGround`, then a push forward when it stands still while it means to move.
    fn after_jump_from_ground(&self, sim: &mut Sim, i: usize) {
        if sim.mob(i).move_control.speed_modifier > 0.0 {
            let v = sim.entities[i].vel;
            if v[0] * v[0] + v[2] * v[2] < 0.01 {
                sim.move_relative(i, 0.1, [0.0, 0.0, 1.0]);
            }
        }
    }

    /// `getDefaultDimensions`: lower while digging.
    fn dims(&self, m: &MobState, base: (f32, f32, f32)) -> (f32, f32, f32) {
        let digging = m
            .ext
            .as_ref()
            .and_then(|e| e.as_any().downcast_ref::<SnifferExt>())
            .is_some_and(|s| s.state == SnifferState::Digging);
        if !digging {
            return base;
        }
        let s = if m.is_baby() { self.age_scale() } else { 1.0 };
        (DIGGING_DIMS.0 * s, DIGGING_DIMS.1 * s, DIGGING_DIMS.2 * s)
    }

    fn max_head_y_rot(&self, _sim: &Sim, _i: usize) -> f32 {
        50.0
    }

    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !matches!(state(sim, i), SnifferState::Digging | SnifferState::Searching)
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        sniffer_food(sim, stack)
    }

    /// `playEatingSound`: its pitch from the level's generator.
    fn play_eating_sound(&self, sim: &mut Sim, _i: usize) {
        // RANDOM: `Mth.randomBetween(level.getRandom(), 0.8F, 1.2F)`.
        sim.random.next_float();
    }

    /// `Sniffer.mobInteract`: `Animal`'s, and food eaten plays the eating sound once more.
    fn mob_interact(&self, sim: &mut Sim, i: usize, player: usize, hand: Slot) -> bool {
        let food = sim.living(player).item(hand).is_some_and(|s| sniffer_food(sim, s));
        if sim.animal_mob_interact(i, player, hand) {
            if food {
                self.play_eating_sound(sim, i);
            }
            return true;
        }
        false
    }

    /// `canMate`: both idle, scenting or happy.
    fn can_mate(&self, sim: &Sim, i: usize, partner: usize) -> bool {
        let calm = |j: usize| {
            sim.mob_ext::<SnifferExt>(j).is_some_and(|e| {
                matches!(e.state, SnifferState::Idling | SnifferState::Scenting | SnifferState::FeelingHappy)
            })
        };
        calm(i) && calm(partner) && sim.animal_can_mate_default(i, partner)
    }

    /// `spawnChildFromBreeding`: an egg item where it stands, rather than a child.
    fn spawn_child_from_breeding(&self, sim: &mut Sim, i: usize, partner: usize) -> bool {
        // `new ItemEntity(level, x, y, z, stack)`: its id and generator now, with that
        // generator's draws; it is added after the parents' breeding finishes.
        let at = sim.entities[i].pos;
        let uid = sim.new_entity_id();
        let mut r = sim.new_entity_random();
        r.next_float();
        r.next_float();
        let vx = r.next_double() * 0.2 - 0.1;
        let vz = r.next_double() * 0.2 - 0.1;
        sim.animal_finalize_spawn_child_from_breeding(i, partner);
        // RANDOM: `(this.random.nextFloat() - this.random.nextFloat()) * 0.2F + 0.5F` for the
        // plop's pitch.
        let me = &mut sim.entities[i].random;
        me.next_float();
        me.next_float();
        let egg = sim.stack_of("minecraft:sniffer_egg");
        let kind = EntityKind::Item { stack: egg, age: 0, pickup_delay: 10 };
        sim.add_made_entity(uid, r, kind, at, [vx, 0.2, vz]);
        sim.chance(sim.entities[i].block_pos(), "drops an item, whose sideways speed is drawn by chance");
        true
    }

    /// `die`: back to idling (its size with it) first.
    fn died(&self, sim: &mut Sim, i: usize, _src: &DamageSource) {
        transition_to(sim, i, SnifferState::Idling);
    }
}

fn scenting_entry() -> Vec<(Memory, MemoryStatus)> {
    vec![
        (Memory::IsPanicking, MemoryStatus::ValueAbsent),
        (Memory::SnifferDigging, MemoryStatus::ValueAbsent),
        (Memory::SnifferSniffingTarget, MemoryStatus::ValueAbsent),
        (Memory::SnifferHappy, MemoryStatus::ValueAbsent),
        (Memory::BreedTarget, MemoryStatus::ValueAbsent),
    ]
}

fn sniffing_entry() -> Vec<(Memory, MemoryStatus)> {
    vec![
        (Memory::WalkTarget, MemoryStatus::ValueAbsent),
        (Memory::SnifferSniffingTarget, MemoryStatus::ValueAbsent),
        (Memory::SniffCooldown, MemoryStatus::ValueAbsent),
    ]
}

impl Sim {
    /// A sniffer's state and the positions it has dug, for tests and readouts.
    pub fn sniffer_state(&self, i: usize) -> Option<(SnifferState, Vec<Pos>)> {
        let e = self.mob_ext::<SnifferExt>(i)?;
        Some((e.state, explored(self, i)))
    }

    /// `SnifferEggBlock.tick` once it is ready: a baby sniffer at the block's center, facing a
    /// drawn way.
    pub(crate) fn hatch_sniffer(&mut self, pos: Pos) {
        let at = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5];
        let opts = crate::mob::MobOptions { reason: None, ..Default::default() };
        let Some(uid) = self.summon_mob("minecraft:sniffer", at, &opts) else { return };
        let Some(i) = self.index_of(uid) else { return };
        self.mob_set_baby(i, true);
        // RANDOM: `Mth.wrapDegrees(level.getRandom().nextFloat() * 360.0F)`.
        let y_rot = wrap_degrees(self.random.next_float() * 360.0);
        self.set_entity_pos(i, at);
        self.entities[i].old_pos = at;
        let l = self.living_mut(i);
        l.y_rot = y_rot;
        l.y_rot_o = y_rot;
        l.x_rot = 0.0;
        l.x_rot_o = 0.0;
        self.chance(pos, "a sniffer hatches facing a way drawn by chance");
    }
}

/// `Mth.wrapDegrees(float)`.
fn wrap_degrees(a: f32) -> f32 {
    let mut w = a % 360.0;
    if w >= 180.0 {
        w -= 360.0;
    }
    if w < -180.0 {
        w += 360.0;
    }
    w
}

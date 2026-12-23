//! `Turtle`: an amphibious animal with a home beach (where it spawned). It swims out to travel,
//! panics toward water, follows seagrass, and when bred carries an egg home and lays it in the
//! sand. A baby drops a scute when it grows up.

use super::farm_util::{closer_to_center_than, drop_gift};
use crate::Sim;
use crate::goal_basics;
use crate::level::flag;
use crate::mob::control::rotlerp;
use crate::mob::goal::{Flags, Goal};
use crate::mob::goals::{LookAtPlayerGoal, MoveToBlock, PanicGoal, RandomStrollGoal, TemptGoal, item_in_tag};
use crate::mob::sensing::{Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, atan2, reduced_tick_delay};
use crate::mob::{EntityFilter, MobExt, MobKind, MobOptions, MoveKind, SpawnReason};
use crate::path::{NavKind, PathType};
use crate::vibration::{Context, GameEvent, Source};
use crate::world::Stack;
use rdk_core::Pos;
use std::any::Any;

/// `minecraft:turtle`.
#[derive(Debug)]
pub struct Turtle;

/// What a `Turtle` keeps: `homePos`, `travelPos`, `goingHome`, `HAS_EGG`, `LAYING_EGG` and
/// `layEggCounter`.
#[derive(Clone, Debug)]
pub struct TurtleExt {
    pub home_pos: Pos,
    pub travel_pos: Option<Pos>,
    pub going_home: bool,
    pub has_egg: bool,
    pub laying_egg: bool,
    pub lay_egg_counter: i32,
}

impl MobExt for TurtleExt {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn ext(sim: &Sim, i: usize) -> &TurtleExt {
    sim.mob_ext::<TurtleExt>(i).expect("a turtle")
}

fn ext_mut(sim: &mut Sim, i: usize) -> &mut TurtleExt {
    sim.mob_ext_mut::<TurtleExt>(i).expect("a turtle")
}

/// `i -> i.is(ItemTags.TURTLE_FOOD)`.
fn turtle_food(sim: &Sim, s: &Stack) -> bool {
    item_in_tag(sim, s, "minecraft:turtle_food")
}

/// `TurtleEggBlock.isSand`.
fn is_sand(sim: &Sim, p: Pos) -> bool {
    sim.p.info(sim.get(p)).has_tag("minecraft:sand")
}

/// `TurtleEggBlock.onSand`: sand below.
fn on_sand(sim: &Sim, p: Pos) -> bool {
    is_sand(sim, p.below())
}

/// `setLayingEgg`.
fn set_laying_egg(sim: &mut Sim, i: usize, on: bool) {
    let e = ext_mut(sim, i);
    e.lay_egg_counter = if on { 1 } else { 0 };
    e.laying_egg = on;
}

/// `homePos.closerToCenterThan(turtle.position(), distance)`.
fn home_within(sim: &Sim, i: usize, distance: f64) -> bool {
    closer_to_center_than(ext(sim, i).home_pos, sim.entities[i].pos, distance)
}

/// `Vec3.atBottomCenterOf(pos)`.
fn bottom_center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}

impl MobKind for Turtle {
    /// `Turtle.canFallInLove`: not with an egg to lay.
    fn can_fall_in_love(&self, sim: &Sim, i: usize) -> bool {
        sim.mob(i).in_love <= 0 && !ext(sim, i).has_egg
    }

    /// `Turtle.registerGoals`.
    fn register_goals(&self, sim: &mut Sim, i: usize) {
        let g = &mut sim.mob_mut(i).goals;
        g.add(0, TurtlePanicGoal { base: PanicGoal::new(1.2) });
        g.add(1, TurtleBreedGoal { partner: None, love_time: 0, speed_modifier: 1.0 });
        g.add(1, TurtleLayEggGoal { base: MoveToBlock::new(1.0, 16) });
        g.add(2, TemptGoal::new(1.1, turtle_food, false));
        // The speed is fixed when the goal is made, when the turtle is never yet a baby.
        let mut water = MoveToBlock::new(1.0, 24);
        water.vertical_search_start = -1;
        g.add(3, TurtleGoToWaterGoal { base: water, reached: false });
        g.add(4, TurtleGoHomeGoal { speed_modifier: 1.0, stuck: false, close_to_home_try_ticks: 0 });
        g.add(7, TurtleTravelGoal { speed_modifier: 1.0, stuck: false });
        g.add(8, LookAtPlayerGoal::new(EntityFilter::Player, 8.0));
        g.add(9, TurtleRandomStrollGoal { base: RandomStrollGoal::with(1.0, 100, true) });
    }

    fn nav_kind(&self) -> NavKind {
        NavKind::Amphibious
    }

    fn move_kind(&self) -> MoveKind {
        MoveKind::Custom
    }

    fn new_ext(&self) -> Option<Box<dyn MobExt>> {
        Some(Box::new(TurtleExt {
            home_pos: Pos::ZERO,
            travel_pos: None,
            going_home: false,
            has_egg: false,
            laying_egg: false,
            lay_egg_counter: 0,
        }))
    }

    /// `Turtle`'s constructor: water is free to path through, doors are not paths.
    fn construct(&self, sim: &mut Sim, i: usize) {
        let m = sim.mob_mut(i);
        m.set_malus(PathType::Water, 0.0);
        m.set_malus(PathType::DoorIronClosed, -1.0);
        m.set_malus(PathType::DoorWoodClosed, -1.0);
        m.set_malus(PathType::DoorOpen, -1.0);
    }

    /// `Turtle.finalizeSpawn`: home is where it spawns.
    fn finalize_spawn(&self, sim: &mut Sim, i: usize, reason: SpawnReason) {
        let p = sim.entities[i].block_pos();
        ext_mut(sim, i).home_pos = p;
        sim.mob_finalize_spawn(i, reason);
    }

    fn is_food(&self, sim: &Sim, stack: &Stack) -> bool {
        turtle_food(sim, stack)
    }

    fn age_scale(&self) -> f32 {
        0.3
    }

    fn ambient_sound_interval(&self, _sim: &Sim, _i: usize) -> i32 {
        200
    }

    /// `getAmbientSound`: only an adult on land, on the ground, has one.
    fn has_ambient_sound(&self, sim: &Sim, i: usize) -> bool {
        !sim.is_in_water(i) && sim.entities[i].on_ground && !sim.living(i).is_baby()
    }

    fn pushed_by_fluid(&self, _sim: &Sim, _i: usize) -> bool {
        false
    }

    /// `Turtle.nextStep`: a step sound every 0.15 blocks walked.
    fn next_step(&self, sim: &Sim, i: usize) -> f32 {
        sim.entities[i].move_dist + 0.15
    }

    /// `Turtle.getWalkTargetValue`: water (unless going home) and sand are worth 10.
    fn walk_target_value(&self, sim: &Sim, i: usize, pos: Pos) -> f32 {
        let water = sim.fluid_at(pos).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water);
        if !ext(sim, i).going_home && water || on_sand(sim, pos) {
            10.0
        } else {
            sim.pathfinding_cost_from_light(pos)
        }
    }

    /// `TurtlePathNavigation.isStableDestination`: while travelling, only water. (The
    /// navigation is made before the turtle's state is.)
    fn stable_destination_in_water(&self, sim: &Sim, i: usize) -> bool {
        sim.mob_ext::<TurtleExt>(i).is_some_and(|e| e.travel_pos.is_some())
    }

    /// `Turtle.aiStep` after `super.aiStep()`: digging, every fifth tick of laying an egg on
    /// sand, makes an `entity_action` vibration.
    fn ai_step_post(&self, sim: &mut Sim, i: usize) {
        let e = ext(sim, i);
        if sim.is_alive(i) && e.laying_egg && e.lay_egg_counter >= 1 && e.lay_egg_counter % 5 == 0 {
            let pos = sim.entities[i].block_pos();
            if on_sand(sim, pos) {
                // Level event 2001, the digging particles, is for clients.
                sim.mob_game_event(i, GameEvent::EntityAction);
            }
        }
    }

    /// `Turtle.ageBoundaryReached`: a turtle growing up drops a scute.
    fn age_boundary_reached(&self, sim: &mut Sim, i: usize) {
        if !sim.living(i).is_baby() && sim.rule_on("mob_drops", true) {
            drop_gift(sim, i, "minecraft:gameplay/turtle_grow");
        }
    }

    /// `TurtleMoveControl.tick`.
    fn custom_move_tick(&self, sim: &mut Sim, i: usize) {
        // `updateSpeed`.
        if sim.is_in_water(i) {
            sim.entities[i].vel[1] += 0.005;
            let speed = sim.living(i).speed;
            if !home_within(sim, i, 16.0) {
                sim.mob_set_speed(i, (speed / 2.0).max(0.08));
            }
            if sim.living(i).is_baby() {
                let speed = sim.living(i).speed;
                sim.mob_set_speed(i, (speed / 3.0).max(0.06));
            }
        } else if sim.entities[i].on_ground {
            let speed = sim.living(i).speed;
            sim.mob_set_speed(i, (speed / 2.0).max(0.06));
        }
        let mc = sim.mob(i).move_control.clone();
        if mc.operation == crate::mob::Operation::MoveTo && !sim.mob_nav_done(i) {
            let p = sim.entities[i].pos;
            let (xd, mut yd, zd) = (mc.wanted[0] - p[0], mc.wanted[1] - p[1], mc.wanted[2] - p[2]);
            let dd = (xd * xd + yd * yd + zd * zd).sqrt();
            if dd < 1.0e-5f32 as f64 {
                sim.mob_set_speed(i, 0.0);
            } else {
                yd /= dd;
                let y_rot_d = (atan2(zd, xd) * 180.0f32 as f64 / std::f32::consts::PI as f64) as f32 - 90.0;
                let l = sim.living_mut(i);
                l.y_rot = rotlerp(l.y_rot, y_rot_d, 90.0);
                l.y_body_rot = l.y_rot;
                let target = (mc.speed_modifier * l.attributes.value("minecraft:movement_speed")) as f32;
                let speed = l.speed + 0.125 * (target - l.speed);
                sim.mob_set_speed(i, speed);
                sim.entities[i].vel[1] += speed as f64 * yd * 0.1;
            }
        } else {
            sim.mob_set_speed(i, 0.0);
        }
    }

    /// `Turtle.travelInWater`: it swims on its own terms, sinking slowly unless it has a target
    /// or is going home and is near it.
    fn travel_in_water(&self, sim: &mut Sim, i: usize, input: [f64; 3]) -> bool {
        sim.move_relative(i, 0.1, input);
        let v = sim.entities[i].vel;
        sim.entity_move(i, v);
        if !sim.entities[i].alive {
            return true;
        }
        let v = sim.entities[i].vel;
        sim.entities[i].vel = [v[0] * 0.9, v[1] * 0.9, v[2] * 0.9];
        if sim.mob_target(i).is_none() && (!ext(sim, i).going_home || !home_within(sim, i, 20.0)) {
            sim.entities[i].vel[1] += -0.005;
        }
        true
    }

    /// `Turtle.thunderHit`: lightning kills it outright.
    fn thunder_hit(&self, sim: &mut Sim, i: usize, _bolt: u64) -> bool {
        sim.hurt(i, "minecraft:lightning_bolt", f32::MAX);
        true
    }

    /// `Turtle.getBreedOffspring`: a new turtle (which only `spawnChildFromBreeding` would ask
    /// for; a turtle's breeding lays an egg instead).
    fn breed_offspring(&self, sim: &mut Sim, i: usize, _partner: usize) -> Option<usize> {
        let at = sim.entities[i].pos;
        let uid = sim.summon_mob("minecraft:turtle", at, &MobOptions { reason: None, ..Default::default() })?;
        sim.index_of(uid)
    }
}

/// `Turtle.TurtlePanicGoal`: a `PanicGoal` that looks for water within 7 blocks first, burning
/// or not.
#[derive(Clone, Debug)]
struct TurtlePanicGoal {
    base: PanicGoal,
}

impl Goal for TurtlePanicGoal {
    goal_basics!("TurtlePanicGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !self.base.should_panic(sim, me) {
            return false;
        }
        if let Some(p) = PanicGoal::look_for_water(sim, me, 7) {
            self.base.pos = [p.x as f64, p.y as f64, p.z as f64];
            return true;
        }
        self.base.find_random_position(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }
}

/// `Turtle.TurtleBreedGoal`: `BreedGoal`, but breeding gives the turtle an egg to lay instead of
/// a baby.
#[derive(Clone, Debug)]
struct TurtleBreedGoal {
    partner: Option<u64>,
    love_time: i32,
    speed_modifier: f64,
}

impl TurtleBreedGoal {
    /// `BreedGoal.getFreePartner`.
    fn free_partner(sim: &mut Sim, me: usize) -> Option<usize> {
        let t = Targeting::non_combat().range(8.0).ignore_line_of_sight();
        let area = inflate(&sim.entities[me].aabb(), 8.0, 8.0, 8.0);
        let found = sim.nearby_targeted(EntityFilter::Type("minecraft:turtle"), &t, me, &area);
        let mut dist = f64::MAX;
        let mut partner = None;
        for j in found {
            if sim.animal_can_mate(me, j) && !sim.is_panicking(j) && sim.dist_sqr_between(me, j) < dist {
                partner = Some(j);
                dist = sim.dist_sqr_between(me, j);
            }
        }
        partner
    }

    /// `TurtleBreedGoal.breed`: the turtle has an egg; both wait 6000 ticks and forget their
    /// love; an experience orb worth a drawn amount drops.
    fn breed(sim: &mut Sim, me: usize, partner: usize) {
        sim.award_animals_bred(me, partner);
        ext_mut(sim, me).has_egg = true;
        sim.mob_set_age(me, 6000);
        sim.mob_set_age(partner, 6000);
        sim.mob_mut(me).in_love = 0;
        sim.mob_mut(partner).in_love = 0;
        if sim.rule_on("mob_drops", true) {
            // RANDOM: `random.nextInt(7) + 1` on the turtle's generator, for the orb.
            let xp = sim.entities[me].random.next_int(7) + 1;
            let at = sim.entities[me].pos;
            sim.new_orb(at, [0.0; 3], xp);
            let p = sim.entities[me].block_pos();
            sim.chance(p, "breeding drops experience worth an amount drawn by chance");
        }
    }
}

impl Goal for TurtleBreedGoal {
    goal_basics!("TurtleBreedGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `super.canUse() && !this.turtle.hasEgg()`.
        if !sim.animal_in_love(me) {
            return false;
        }
        let p = TurtleBreedGoal::free_partner(sim, me);
        self.partner = p.map(|j| sim.entities[j].uid);
        self.partner.is_some() && !ext(sim, me).has_egg
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return false };
        sim.is_alive(j) && sim.animal_in_love(j) && self.love_time < 60 && !sim.is_panicking(j)
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.partner = None;
        self.love_time = 0;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.partner.and_then(|u| sim.index_of(u)) else { return };
        let x = sim.mob_max_head_x_rot(me);
        sim.mob_look_at_entity_with(me, j, 10.0, x);
        sim.mob_move_to_entity(me, j, self.speed_modifier);
        self.love_time += 1;
        if self.love_time >= adjusted_tick_delay(false, 60) && sim.dist_sqr_between(me, j) < 9.0 {
            TurtleBreedGoal::breed(sim, me, j);
        }
    }
}

/// `Turtle.TurtleLayEggGoal`: a `MoveToBlockGoal` (16 blocks) to sand with air above, near
/// home, where it digs for 200 ticks and lays one to four eggs.
#[derive(Clone, Debug)]
struct TurtleLayEggGoal {
    base: MoveToBlock,
}

impl TurtleLayEggGoal {
    /// `isValidTarget`: sand with nothing above.
    fn valid(sim: &Sim, p: Pos) -> bool {
        sim.p.is_air(sim.get(p.above())) && is_sand(sim, p)
    }
}

impl Goal for TurtleLayEggGoal {
    goal_basics!("TurtleLayEggGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        ext(sim, me).has_egg
            && home_within(sim, me, 9.0)
            && self.base.can_use(sim, me, TurtleLayEggGoal::valid, MoveToBlock::default_next_start_tick)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, &TurtleLayEggGoal::valid) && ext(sim, me).has_egg && home_within(sim, me, 9.0)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        if sim.is_in_water(me) || !self.base.is_reached_target() {
            return;
        }
        if ext(sim, me).lay_egg_counter < 1 {
            set_laying_egg(sim, me, true);
        } else if ext(sim, me).lay_egg_counter > adjusted_tick_delay(true, 200) {
            // RANDOM: `0.9F + level.getRandom().nextFloat() * 0.2F` for the sound's pitch.
            if !sim.living(me).silent {
                sim.random.next_float();
            }
            let egg_pos = self.base.block_pos.above();
            // RANDOM: `this.turtle.random.nextInt(4) + 1` eggs.
            let eggs = sim.entities[me].random.next_int(4) + 1;
            if let Some(egg) = sim.default_by_id("minecraft:turtle_egg") {
                let egg = sim.with_prop(egg, "eggs", &eggs.to_string());
                sim.set_block(egg_pos, egg, flag::ALL);
                let uid = sim.entities[me].uid;
                sim.game_event_at(GameEvent::BlockPlace, egg_pos, Context::of(Some(Source::Entity(uid)), Some(egg)));
            }
            ext_mut(sim, me).has_egg = false;
            set_laying_egg(sim, me, false);
            sim.mob_mut(me).in_love = 600;
            let p = sim.entities[me].block_pos();
            sim.chance(p, "a turtle lays a number of eggs drawn by chance");
        }
        if ext(sim, me).laying_egg {
            ext_mut(sim, me).lay_egg_counter += 1;
        }
    }
}

/// `Turtle.TurtleGoToWaterGoal`: a `MoveToBlockGoal` (24 blocks, from a layer down) to water,
/// for a turtle on land with nowhere else to be.
#[derive(Clone, Debug)]
struct TurtleGoToWaterGoal {
    base: MoveToBlock,
    reached: bool,
}

impl TurtleGoToWaterGoal {
    /// `isValidTarget`: water.
    fn valid(sim: &Sim, p: Pos) -> bool {
        sim.id_is(sim.get(p), "minecraft:water")
    }
}

impl Goal for TurtleGoToWaterGoal {
    goal_basics!("TurtleGoToWaterGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let in_water = sim.is_in_water(me);
        if sim.living(me).is_baby() && !in_water {
            return self.base.can_use(sim, me, TurtleGoToWaterGoal::valid, MoveToBlock::default_next_start_tick);
        }
        let e = ext(sim, me);
        if !e.going_home && !in_water && !e.has_egg {
            self.base.can_use(sim, me, TurtleGoToWaterGoal::valid, MoveToBlock::default_next_start_tick)
        } else {
            false
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.is_in_water(me) && self.base.try_ticks <= 1200 && TurtleGoToWaterGoal::valid(sim, self.base.block_pos)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    /// `MoveToBlockGoal.tick` with `shouldRecalculatePath` every 160 ticks away.
    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let target = self.base.block_pos.above();
        if !closer_to_center_than(target, sim.entities[me].pos, 1.0) {
            self.reached = false;
            self.base.try_ticks += 1;
            if self.base.try_ticks % 160 == 0 {
                let speed = self.base.speed_modifier;
                sim.mob_move_to(me, bottom_center(target), speed);
            }
        } else {
            self.reached = true;
            self.base.try_ticks -= 1;
        }
    }
}

/// `Turtle.TurtleGoHomeGoal`: an adult with an egg (or now and then, far from home) heads home.
#[derive(Clone, Debug)]
struct TurtleGoHomeGoal {
    speed_modifier: f64,
    stuck: bool,
    close_to_home_try_ticks: i32,
}

impl Goal for TurtleGoHomeGoal {
    goal_basics!("TurtleGoHomeGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if sim.living(me).is_baby() {
            return false;
        }
        if ext(sim, me).has_egg {
            return true;
        }
        // RANDOM: `this.turtle.getRandom().nextInt(reducedTickDelay(700)) != 0`.
        if sim.entities[me].random.next_int(reduced_tick_delay(700)) != 0 {
            return false;
        }
        !home_within(sim, me, 64.0)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).going_home = true;
        self.stuck = false;
        self.close_to_home_try_ticks = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).going_home = false;
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !home_within(sim, me, 7.0) && !self.stuck && self.close_to_home_try_ticks <= adjusted_tick_delay(false, 600)
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let home = ext(sim, me).home_pos;
        let close = home_within(sim, me, 16.0);
        if close {
            self.close_to_home_try_ticks += 1;
        }
        if sim.mob_nav_done(me) {
            let to = bottom_center(home);
            let mut next = sim.mob_default_random_pos_towards(me, 16, 3, to, std::f32::consts::PI as f64 / 10.0);
            if next.is_none() {
                next = sim.mob_default_random_pos_towards(me, 8, 7, to, std::f32::consts::PI as f64 / 2.0);
            }
            if let Some(n) = next
                && !close
                && !sim.id_is(sim.get(crate::path::containing(n[0], n[1], n[2])), "minecraft:water")
            {
                next = sim.mob_default_random_pos_towards(me, 16, 5, to, std::f32::consts::PI as f64 / 2.0);
            }
            let Some(n) = next else {
                self.stuck = true;
                return;
            };
            let speed = self.speed_modifier;
            sim.mob_move_to(me, n, speed);
        }
    }
}

/// `Turtle.TurtleTravelGoal`: in water, it picks a spot up to 512 blocks away and swims there.
#[derive(Clone, Debug)]
struct TurtleTravelGoal {
    speed_modifier: f64,
    stuck: bool,
}

impl Goal for TurtleTravelGoal {
    goal_basics!("TurtleTravelGoal");

    fn flags(&self) -> Flags {
        Flags::NONE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        !e.going_home && !e.has_egg && sim.is_in_water(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextInt(1025) - 512`, `random.nextInt(9) - 4`, `random.nextInt(1025) -
        // 512`, in that order.
        let xt = r.next_int(1025) - 512;
        let mut yt = r.next_int(9) - 4;
        let zt = r.next_int(1025) - 512;
        let p = sim.entities[me].pos;
        if yt as f64 + p[1] > (sim.dimension_type().sea_level - 1) as f64 {
            yt = 0;
        }
        let travel = crate::path::containing(xt as f64 + p[0], yt as f64 + p[1], zt as f64 + p[2]);
        ext_mut(sim, me).travel_pos = Some(travel);
        self.stuck = false;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(travel) = ext(sim, me).travel_pos else {
            self.stuck = true;
            return;
        };
        if sim.mob_nav_done(me) {
            let to = bottom_center(travel);
            let mut next = sim.mob_default_random_pos_towards(me, 16, 3, to, std::f32::consts::PI as f64 / 10.0);
            if next.is_none() {
                next = sim.mob_default_random_pos_towards(me, 8, 7, to, std::f32::consts::PI as f64 / 2.0);
            }
            // Nor where a chunk within 34 blocks is not loaded.
            let whole = |n: &[f64; 3]| {
                let (x, z) = (n[0].floor() as i32, n[2].floor() as i32);
                sim.has_chunks_at(Pos::new(x - 34, 0, z - 34), Pos::new(x + 34, 0, z + 34))
            };
            let Some(n) = next.filter(whole) else {
                self.stuck = true;
                return;
            };
            let speed = self.speed_modifier;
            sim.mob_move_to(me, n, speed);
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        !sim.mob_nav_done(me) && !self.stuck && !e.going_home && !sim.animal_in_love(me) && !e.has_egg
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        ext_mut(sim, me).travel_pos = None;
    }
}

/// `Turtle.TurtleRandomStrollGoal`: strolls only on land, with nowhere else to be.
#[derive(Clone, Debug)]
struct TurtleRandomStrollGoal {
    base: RandomStrollGoal,
}

impl Goal for TurtleRandomStrollGoal {
    goal_basics!("TurtleRandomStrollGoal");

    fn flags(&self) -> Flags {
        self.base.flags()
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let e = ext(sim, me);
        if !sim.is_in_water(me) && !e.going_home && !e.has_egg { self.base.can_use(sim, me) } else { false }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_continue_to_use(sim, me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        self.base.stop(sim, me);
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

impl Sim {
    /// A turtle's state: home, whether it has an egg, is laying it, and is going home.
    pub fn turtle_state(&self, uid: u64) -> Option<(Pos, bool, bool, bool)> {
        let i = self.index_of(uid).filter(|&i| self.is_mob(i))?;
        let e = self.mob_ext::<TurtleExt>(i)?;
        Some((e.home_pos, e.has_egg, e.laying_egg, e.going_home))
    }

    /// Sets a turtle's home and whether it carries an egg, as its NBT would.
    pub fn set_turtle_home(&mut self, uid: u64, home: Pos, has_egg: bool) -> bool {
        let Some(i) = self.index_of(uid).filter(|&i| self.is_mob(i)) else { return false };
        match self.mob_ext_mut::<TurtleExt>(i) {
            Some(e) => {
                e.home_pos = home;
                e.has_egg = has_egg;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TurtleLayEggGoal.tick`: the level draws the pitch of the sound, but not for a silent
    /// turtle.
    #[test]
    fn a_silent_turtle_draws_nothing_for_its_sound() {
        for silent in [false, true] {
            let mut sim = super::super::test_sim();
            let sand = sim.default_by_id("minecraft:sand").unwrap();
            sim.put(Pos::new(0, 0, 0), sand);
            let uid = sim.summon_mob("minecraft:turtle", [0.5, 1.0, 0.5], &Default::default()).unwrap();
            let i = sim.index_of(uid).unwrap();
            sim.living_mut(i).silent = silent;
            ext_mut(&mut sim, i).lay_egg_counter = 201;
            let mut goal = TurtleLayEggGoal { base: MoveToBlock::new(1.0, 16) };
            goal.base.block_pos = Pos::new(0, 0, 0);
            let mut want = sim.random.clone();
            if !silent {
                want.next_float();
            }
            goal.tick(&mut sim, i);
            assert_eq!(sim.p.info(sim.get(Pos::new(0, 1, 0))).id, "minecraft:turtle_egg");
            assert_eq!(sim.random.clone().next_long(), want.next_long(), "{silent}");
        }
    }
}

//! Goals of movement and looking: `FloatGoal`, `RandomStrollGoal` (and
//! `WaterAvoidingRandomStrollGoal`), `RandomLookAroundGoal`, `LookAtPlayerGoal`, `PanicGoal`,
//! `ClimbOnTopOfPowderSnowGoal`, `MoveTowardsRestrictionGoal`.

use crate::Sim;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::sensing::{EntityFilter, Targeting, inflate};
use crate::mob::util::{adjusted_tick_delay, manhattan_ordered, reduced_tick_delay};

/// `FloatGoal`: jumps, mostly, when in water deeper than it can stand in, or in lava. Making it
/// lets the navigation float (`setCanFloat(true)`): call [`FloatGoal::new`] with the mob.
#[derive(Clone, Debug)]
pub struct FloatGoal;

impl FloatGoal {
    pub fn new(sim: &mut Sim, i: usize) -> FloatGoal {
        if let Some(n) = sim.mob_mut(i).nav.as_mut() {
            n.set_can_float(true);
        }
        FloatGoal
    }
}

impl Goal for FloatGoal {
    goal_basics!("FloatGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `isInFluidDeeperThan(getFluidJumpThreshold(), ENTITY_FLOATABLE) || isInLava()`.
        let e = &sim.entities[me];
        let lava = !e.first_tick && e.in_lava > 0.0;
        e.in_water.max(e.in_lava) > sim.fluid_jump_threshold(me) || lava
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `this.mob.getRandom().nextFloat() < 0.8F`.
        if sim.entities[me].random.next_float() < 0.8 {
            sim.mob_jump(me);
        }
    }
}

/// Where a `RandomStrollGoal` looks for a place: its own `getPosition` or a subclass's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StrollPosition {
    /// `RandomStrollGoal.getPosition`: `DefaultRandomPos.getPos(mob, 10, 7)`.
    Default,
    /// `WaterAvoidingRandomStrollGoal.getPosition` with its `probability`.
    WaterAvoiding { probability: f32 },
    /// `RandomSwimmingGoal.getPosition`: `BehaviorUtils.getRandomSwimmablePos(mob, 10, 7)`.
    Swimming,
    /// `WaterAvoidingRandomFlyingGoal.getPosition`: hovering ahead, or anywhere in the air or
    /// water ahead.
    WaterAvoidingFlying,
    /// `MoveBackToVillageGoal`: only outside a village, toward the nearest village section.
    BackToVillage,
    /// `GolemRandomStrollInVillageGoal.getPosition`: toward a villager that wants a golem, a
    /// village point of interest, or anywhere.
    GolemInVillage,
}

/// `RandomStrollGoal`, and by its [`StrollPosition`] the subclasses that only change where it
/// goes: `WaterAvoidingRandomStrollGoal`, `RandomSwimmingGoal`, `WaterAvoidingRandomFlyingGoal`,
/// `MoveBackToVillageGoal`, `GolemRandomStrollInVillageGoal`.
#[derive(Clone, Debug)]
pub struct RandomStrollGoal {
    pub wanted: [f64; 3],
    pub speed_modifier: f64,
    pub interval: i32,
    pub force_trigger: bool,
    pub check_no_action_time: bool,
    pub position: StrollPosition,
}

impl RandomStrollGoal {
    /// `new RandomStrollGoal(mob, speedModifier)`: interval 120.
    pub fn new(speed_modifier: f64) -> RandomStrollGoal {
        RandomStrollGoal::with(speed_modifier, 120, true)
    }

    /// `new RandomStrollGoal(mob, speedModifier, interval, checkNoActionTime)`.
    pub fn with(speed_modifier: f64, interval: i32, check_no_action_time: bool) -> RandomStrollGoal {
        RandomStrollGoal {
            wanted: [0.0; 3],
            speed_modifier,
            interval,
            force_trigger: false,
            check_no_action_time,
            position: StrollPosition::Default,
        }
    }

    /// `new WaterAvoidingRandomStrollGoal(mob, speedModifier)`: probability 0.001.
    pub fn water_avoiding(speed_modifier: f64) -> RandomStrollGoal {
        RandomStrollGoal::water_avoiding_with(speed_modifier, 0.001)
    }

    /// `new WaterAvoidingRandomStrollGoal(mob, speedModifier, probability)`.
    pub fn water_avoiding_with(speed_modifier: f64, probability: f32) -> RandomStrollGoal {
        RandomStrollGoal { position: StrollPosition::WaterAvoiding { probability }, ..Self::new(speed_modifier) }
    }

    /// `new RandomSwimmingGoal(mob, speedModifier, interval)`.
    pub fn swimming(speed_modifier: f64, interval: i32) -> RandomStrollGoal {
        RandomStrollGoal { position: StrollPosition::Swimming, ..Self::with(speed_modifier, interval, true) }
    }

    /// `new WaterAvoidingRandomFlyingGoal(mob, speedModifier)`.
    pub fn water_avoiding_flying(speed_modifier: f64) -> RandomStrollGoal {
        RandomStrollGoal { position: StrollPosition::WaterAvoidingFlying, ..Self::new(speed_modifier) }
    }

    /// `new MoveBackToVillageGoal(mob, speedModifier, checkNoActionTime)`: interval 10.
    pub fn back_to_village(speed_modifier: f64, check_no_action_time: bool) -> RandomStrollGoal {
        RandomStrollGoal { position: StrollPosition::BackToVillage, ..Self::with(speed_modifier, 10, check_no_action_time) }
    }

    /// `new GolemRandomStrollInVillageGoal(mob, speedModifier)`: interval 240, whatever the
    /// mob's idle time.
    pub fn golem_in_village(speed_modifier: f64) -> RandomStrollGoal {
        RandomStrollGoal { position: StrollPosition::GolemInVillage, ..Self::with(speed_modifier, 240, false) }
    }

    /// `trigger`.
    pub fn trigger(&mut self) {
        self.force_trigger = true;
    }

    /// `getPosition`.
    pub fn get_position(&self, sim: &mut Sim, me: usize) -> Option<[f64; 3]> {
        match self.position {
            StrollPosition::Default => sim.mob_default_random_pos(me, 10, 7),
            StrollPosition::WaterAvoiding { probability } => {
                if sim.is_in_water(me) {
                    return sim.mob_land_random_pos(me, 15, 7).or_else(|| sim.mob_default_random_pos(me, 10, 7));
                }
                // RANDOM: `this.mob.getRandom().nextFloat() >= this.probability`.
                if sim.entities[me].random.next_float() >= probability {
                    sim.mob_land_random_pos(me, 10, 7)
                } else {
                    sim.mob_default_random_pos(me, 10, 7)
                }
            }
            StrollPosition::Swimming => super::water::random_swimmable_pos(sim, me, 10, 7),
            StrollPosition::WaterAvoidingFlying => super::water::flying_position(sim, me),
            StrollPosition::BackToVillage => super::village::back_to_village_position(sim, me),
            StrollPosition::GolemInVillage => super::village::golem_position(sim, me),
        }
    }
}

impl Goal for RandomStrollGoal {
    fn name(&self) -> &'static str {
        match self.position {
            StrollPosition::Default => "RandomStrollGoal",
            StrollPosition::WaterAvoiding { .. } => "WaterAvoidingRandomStrollGoal",
            StrollPosition::Swimming => "RandomSwimmingGoal",
            StrollPosition::WaterAvoidingFlying => "WaterAvoidingRandomFlyingGoal",
            StrollPosition::BackToVillage => "MoveBackToVillageGoal",
            StrollPosition::GolemInVillage => "GolemRandomStrollInVillageGoal",
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // `MoveBackToVillageGoal.canUse`: nothing to do in a village.
        if self.position == StrollPosition::BackToVillage
            && super::village::is_village(sim, sim.entities[me].block_pos())
        {
            return false;
        }
        if sim.mob_has_controlling_passenger(me) {
            return false;
        }
        if !self.force_trigger {
            if self.check_no_action_time && sim.living(me).no_action_time >= 100 {
                return false;
            }
            // RANDOM: `this.mob.getRandom().nextInt(reducedTickDelay(this.interval)) != 0`.
            if sim.entities[me].random.next_int(reduced_tick_delay(self.interval)) != 0 {
                return false;
            }
        }
        let Some(pos) = self.get_position(sim, me) else { return false };
        self.wanted = pos;
        self.force_trigger = false;
        true
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me) && !sim.mob_has_controlling_passenger(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.wanted, self.speed_modifier);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_nav_stop(me);
    }
}

/// `RandomLookAroundGoal`.
#[derive(Clone, Debug, Default)]
pub struct RandomLookAroundGoal {
    rel_x: f64,
    rel_z: f64,
    look_time: i32,
}

impl RandomLookAroundGoal {
    pub fn new() -> RandomLookAroundGoal {
        RandomLookAroundGoal::default()
    }
}

impl Goal for RandomLookAroundGoal {
    goal_basics!("RandomLookAroundGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        // RANDOM: `this.mob.getRandom().nextFloat() < 0.02F`.
        sim.entities[me].random.next_float() < 0.02
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.look_time >= 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        let r = &mut sim.entities[me].random;
        // RANDOM: `(Math.PI * 2) * this.mob.getRandom().nextDouble()`.
        let rnd = std::f64::consts::TAU * r.next_double();
        self.rel_x = rnd.cos();
        self.rel_z = rnd.sin();
        // RANDOM: `20 + this.mob.getRandom().nextInt(20)`.
        self.look_time = 20 + r.next_int(20);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.look_time -= 1;
        let p = sim.entities[me].pos;
        let at = [p[0] + self.rel_x, sim.eye_y(me), p[2] + self.rel_z];
        sim.mob_look_at(me, at);
    }
}

/// `EntitySelector.notRiding(mob)`: the target is not riding the mob, however indirectly.
fn not_riding(sim: &Sim, me: Option<usize>, target: usize) -> bool {
    let Some(me) = me else { return true };
    let mine = sim.entities[me].uid;
    let mut v = sim.entities[target].vehicle;
    while let Some(u) = v {
        if u == mine {
            return false;
        }
        v = sim.index_of(u).and_then(|k| sim.entities[k].vehicle);
    }
    true
}

/// `LookAtPlayerGoal`, for players or another class of living entity.
#[derive(Clone, Debug)]
pub struct LookAtPlayerGoal {
    pub look_at: Option<u64>,
    pub look_distance: f32,
    look_time: i32,
    pub probability: f32,
    pub only_horizontal: bool,
    pub look_at_type: EntityFilter,
    context: Targeting,
    pub variant: LookVariant,
}

/// The `LookAtPlayerGoal` subclasses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookVariant {
    /// `LookAtPlayerGoal` itself.
    Plain,
    /// `InteractGoal`: the same, but it also takes `MOVE`, keeping the mob still.
    Interact,
    /// `LookAtTradingPlayerGoal`: looks at the player trading with it, while there is one.
    TradingPlayer,
}

impl LookAtPlayerGoal {
    /// `new LookAtPlayerGoal(mob, type, lookDistance)`: probability 0.02.
    pub fn new(look_at_type: EntityFilter, look_distance: f32) -> LookAtPlayerGoal {
        LookAtPlayerGoal::with(look_at_type, look_distance, 0.02, false)
    }

    /// `new LookAtPlayerGoal(mob, type, lookDistance, probability, onlyHorizontal)`.
    pub fn with(look_at_type: EntityFilter, look_distance: f32, probability: f32, only_horizontal: bool) -> Self {
        let mut context = Targeting::non_combat().range(look_distance as f64);
        if look_at_type == EntityFilter::Player {
            context = context.selector(not_riding);
        }
        LookAtPlayerGoal {
            look_at: None,
            look_distance,
            look_time: 0,
            probability,
            only_horizontal,
            look_at_type,
            context,
            variant: LookVariant::Plain,
        }
    }

    /// `new InteractGoal(mob, lookAtType, lookDistance)`.
    pub fn interact(look_at_type: EntityFilter, look_distance: f32) -> LookAtPlayerGoal {
        LookAtPlayerGoal { variant: LookVariant::Interact, ..LookAtPlayerGoal::new(look_at_type, look_distance) }
    }

    /// `new InteractGoal(mob, lookAtType, lookDistance, probability)`.
    pub fn interact_with(look_at_type: EntityFilter, look_distance: f32, probability: f32) -> LookAtPlayerGoal {
        let base = LookAtPlayerGoal::with(look_at_type, look_distance, probability, false);
        LookAtPlayerGoal { variant: LookVariant::Interact, ..base }
    }

    /// `new LookAtTradingPlayerGoal(villager)`: players within 8, through
    /// [`trading_player`](crate::mob::MobKind::trading_player).
    pub fn trading_player() -> LookAtPlayerGoal {
        LookAtPlayerGoal { variant: LookVariant::TradingPlayer, ..LookAtPlayerGoal::new(EntityFilter::Player, 8.0) }
    }
}

impl Goal for LookAtPlayerGoal {
    fn name(&self) -> &'static str {
        match self.variant {
            LookVariant::Plain => "LookAtPlayerGoal",
            LookVariant::Interact => "InteractGoal",
            LookVariant::TradingPlayer => "LookAtTradingPlayerGoal",
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn flags(&self) -> Flags {
        match self.variant {
            LookVariant::Interact => Flags::LOOK | Flags::MOVE,
            _ => Flags::LOOK,
        }
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if self.variant == LookVariant::TradingPlayer {
            let kind = sim.mob_kind(me);
            self.look_at = kind.trading_player(sim, me);
            return self.look_at.is_some();
        }
        // RANDOM: `this.mob.getRandom().nextFloat() >= this.probability`.
        if sim.entities[me].random.next_float() >= self.probability {
            return false;
        }
        if let Some(t) = sim.mob_target(me) {
            self.look_at = Some(sim.entities[t].uid);
        }
        let p = sim.entities[me].pos;
        let at = [p[0], sim.eye_y(me), p[2]];
        let found = if self.look_at_type == EntityFilter::Player {
            sim.nearest_player_targeted(&self.context, Some(me), at)
        } else {
            let d = self.look_distance as f64;
            let area = inflate(&sim.entities[me].aabb(), d, 3.0, d);
            let list = sim.living_in(&area, self.look_at_type);
            sim.nearest_of(list, &self.context, Some(me), at)
        };
        self.look_at = found.map(|j| sim.entities[j].uid);
        self.look_at.is_some()
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let Some(j) = self.look_at.and_then(|u| sim.index_of(u)) else { return false };
        if !sim.is_alive(j) {
            return false;
        }
        if sim.dist_sqr_between(me, j) > (self.look_distance * self.look_distance) as f64 {
            return false;
        }
        self.look_time > 0
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        // RANDOM: `this.adjustedTickDelay(40 + this.mob.getRandom().nextInt(40))`.
        let t = 40 + sim.entities[me].random.next_int(40);
        self.look_time = adjusted_tick_delay(self.requires_update_every_tick(), t);
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.look_at = None;
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        let Some(j) = self.look_at.and_then(|u| sim.index_of(u)) else { return };
        if sim.is_alive(j) {
            let y = if self.only_horizontal { sim.eye_y(me) } else { sim.eye_y(j) };
            let p = sim.entities[j].pos;
            sim.mob_look_at(me, [p[0], y, p[2]]);
            self.look_time -= 1;
        }
    }
}

/// `PanicGoal`: runs from damage of the types in a tag (`#panic_causes` by default), toward
/// water when burning.
#[derive(Clone, Debug)]
pub struct PanicGoal {
    pub speed_modifier: f64,
    pub pos: [f64; 3],
    pub is_running: bool,
    /// The damage type tag that makes it panic.
    pub causes: &'static str,
}

impl PanicGoal {
    pub fn new(speed_modifier: f64) -> PanicGoal {
        PanicGoal::with_causes(speed_modifier, "minecraft:panic_causes")
    }

    pub fn with_causes(speed_modifier: f64, causes: &'static str) -> PanicGoal {
        PanicGoal { speed_modifier, pos: [0.0; 3], is_running: false, causes }
    }

    /// `shouldPanic`.
    pub fn should_panic(&self, sim: &Sim, me: usize) -> bool {
        sim.last_damage_source(me).is_some_and(|k| crate::living::damage_in_tag(k, self.causes))
    }

    /// `lookForWater(level, mob, xzDist)`: the first water by Manhattan distance, unless the mob
    /// stands in a block with collision.
    pub fn look_for_water(sim: &Sim, me: usize, xz: i32) -> Option<rdk_core::Pos> {
        let at = sim.entities[me].block_pos();
        let s = sim.get(at);
        if !sim.collision_boxes(s, at, &crate::mob::control::empty_ctx()).is_empty() {
            return None;
        }
        manhattan_ordered(at, xz, 1, xz, xz + 1 + xz)
            .into_iter()
            .find(|p| sim.fluid_at(*p).is_some_and(|f| f.kind == crate::fluids::FluidKind::Water))
    }

    /// `findRandomPosition`.
    pub fn find_random_position(&mut self, sim: &mut Sim, me: usize) -> bool {
        match sim.mob_default_random_pos(me, 5, 4) {
            Some(p) => {
                self.pos = p;
                true
            }
            None => false,
        }
    }
}

impl Goal for PanicGoal {
    goal_basics!("PanicGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn is_panic(&self) -> bool {
        true
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !self.should_panic(sim, me) {
            return false;
        }
        if sim.on_fire(me)
            && let Some(p) = PanicGoal::look_for_water(sim, me, 5)
        {
            self.pos = [p.x as f64, p.y as f64, p.z as f64];
            return true;
        }
        self.find_random_position(sim, me)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.pos, self.speed_modifier);
        self.is_running = true;
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.is_running = false;
    }
}

/// `ClimbOnTopOfPowderSnowGoal`.
#[derive(Clone, Debug, Default)]
pub struct ClimbOnTopOfPowderSnowGoal;

impl Goal for ClimbOnTopOfPowderSnowGoal {
    goal_basics!("ClimbOnTopOfPowderSnowGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let l = sim.living(me);
        let in_snow = l.was_in_powder_snow || l.in_powder_snow;
        if !in_snow || !sim.entity_type_is(me, "minecraft:powder_snow_walkable_mobs") {
            return false;
        }
        let above = sim.entities[me].block_pos().above();
        let s = sim.get(above);
        sim.id_is(s, "minecraft:powder_snow")
            || sim.collision_boxes(s, above, &crate::mob::control::empty_ctx()).is_empty()
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_jump(me);
    }
}

/// `MoveTowardsRestrictionGoal`: back toward home when outside it.
#[derive(Clone, Debug)]
pub struct MoveTowardsRestrictionGoal {
    wanted: [f64; 3],
    pub speed_modifier: f64,
}

impl MoveTowardsRestrictionGoal {
    pub fn new(speed_modifier: f64) -> MoveTowardsRestrictionGoal {
        MoveTowardsRestrictionGoal { wanted: [0.0; 3], speed_modifier }
    }
}

impl Goal for MoveTowardsRestrictionGoal {
    goal_basics!("MoveTowardsRestrictionGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let at = sim.entities[me].block_pos();
        if sim.mob_within_home(me, at) {
            return false;
        }
        let h = sim.mob(me).home;
        let towards = [h.x as f64 + 0.5, h.y as f64, h.z as f64 + 0.5];
        let max = std::f32::consts::FRAC_PI_2 as f64;
        match sim.mob_default_random_pos_towards(me, 16, 7, towards, max) {
            Some(p) => {
                self.wanted = p;
                true
            }
            None => false,
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        !sim.mob_nav_done(me)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        sim.mob_move_to(me, self.wanted, self.speed_modifier);
    }
}

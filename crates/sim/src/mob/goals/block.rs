//! Goals about blocks: `MoveToBlockGoal` (the shared part, [`MoveToBlock`], and a goal over a
//! plain block test), `RemoveBlockGoal`, `CatLieOnBlockGoal`, `CatSitOnBlockGoal`,
//! `EatBlockGoal`.

use crate::Sim;
use crate::blocks::P;
use crate::goal_basics;
use crate::mob::goal::{Flags, Goal};
use crate::mob::util::{adjusted_tick_delay, reduced_tick_delay};
use crate::path::closer_to_center_than;
use rdk_core::Pos;

/// `MoveToBlockGoal.isValidTarget(level, pos)`.
pub type BlockTest = fn(&Sim, Pos) -> bool;

/// `MoveToBlockGoal`'s state and its methods, for the goals built on it.
#[derive(Clone, Debug)]
pub struct MoveToBlock {
    pub speed_modifier: f64,
    pub next_start_tick: i32,
    pub try_ticks: i32,
    max_stay_ticks: i32,
    pub block_pos: Pos,
    reached_target: bool,
    pub search_range: i32,
    pub vertical_search_range: i32,
    pub vertical_search_start: i32,
    /// `acceptedDistance`: 1 unless a subclass says otherwise.
    pub accepted_distance: f64,
}

impl MoveToBlock {
    /// `new MoveToBlockGoal(mob, speedModifier, searchRange)`: vertical range 1.
    pub fn new(speed_modifier: f64, search_range: i32) -> MoveToBlock {
        MoveToBlock::with(speed_modifier, search_range, 1)
    }

    /// `new MoveToBlockGoal(mob, speedModifier, searchRange, verticalSearchRange)`.
    pub fn with(speed_modifier: f64, search_range: i32, vertical_search_range: i32) -> MoveToBlock {
        MoveToBlock {
            speed_modifier,
            next_start_tick: 0,
            try_ticks: 0,
            max_stay_ticks: 0,
            block_pos: Pos::ZERO,
            reached_target: false,
            search_range,
            vertical_search_range,
            vertical_search_start: 0,
            accepted_distance: 1.0,
        }
    }

    /// `MoveToBlockGoal.nextStartTick`: 100 to 199 goal updates.
    pub fn default_next_start_tick(sim: &mut Sim, me: usize) -> i32 {
        // RANDOM: `reducedTickDelay(200 + mob.getRandom().nextInt(200))`.
        reduced_tick_delay(200 + sim.entities[me].random.next_int(200))
    }

    /// `MoveToBlockGoal.canUse`, with the subclass's `nextStartTick` result.
    pub fn can_use(
        &mut self,
        sim: &mut Sim,
        me: usize,
        valid: impl Fn(&Sim, Pos) -> bool,
        next: fn(&mut Sim, usize) -> i32,
    ) -> bool {
        if self.next_start_tick > 0 {
            self.next_start_tick -= 1;
            return false;
        }
        self.next_start_tick = next(sim, me);
        self.find_nearest_block(sim, me, &valid)
    }

    /// `MoveToBlockGoal.canContinueToUse`.
    pub fn can_continue_to_use(&self, sim: &Sim, valid: &dyn Fn(&Sim, Pos) -> bool) -> bool {
        self.try_ticks >= -self.max_stay_ticks && self.try_ticks <= 1200 && valid(sim, self.block_pos)
    }

    /// `MoveToBlockGoal.start`.
    pub fn start(&mut self, sim: &mut Sim, me: usize) {
        self.move_mob_to_block(sim, me);
        self.try_ticks = 0;
        let r = &mut sim.entities[me].random;
        // RANDOM: `random.nextInt(random.nextInt(1200) + 1200) + 1200`, the inner draw first.
        let inner = r.next_int(1200) + 1200;
        self.max_stay_ticks = r.next_int(inner) + 1200;
    }

    /// `moveMobToBlock`: onto the block.
    pub fn move_mob_to_block(&self, sim: &mut Sim, me: usize) {
        let b = self.block_pos;
        sim.mob_move_to(me, [b.x as f64 + 0.5, (b.y + 1) as f64, b.z as f64 + 0.5], self.speed_modifier);
    }

    /// `MoveToBlockGoal.tick` with `getMoveToTarget` the block above and `acceptedDistance` 1:
    /// counts up while away (heading there again every 40), down while there.
    pub fn tick(&mut self, sim: &mut Sim, me: usize) {
        let target = self.block_pos.above();
        if !closer_to_center_than(target, sim.entities[me].pos, self.accepted_distance) {
            self.reached_target = false;
            self.try_ticks += 1;
            if self.try_ticks % 40 == 0 {
                let at = [target.x as f64 + 0.5, target.y as f64, target.z as f64 + 0.5];
                sim.mob_move_to(me, at, self.speed_modifier);
            }
        } else {
            self.reached_target = true;
            self.try_ticks -= 1;
        }
    }

    /// Sets `reachedTarget`, for a subclass's own `tick`.
    pub fn set_reached_target(&mut self, reached: bool) {
        self.reached_target = reached;
    }

    /// `isReachedTarget`.
    pub fn is_reached_target(&self) -> bool {
        self.reached_target
    }

    /// `findNearestBlock`: layers from `verticalSearchStart` outward (0, 1, -1, 2, ...), rings
    /// outward in each, the block below each spot, within the mob's home.
    pub fn find_nearest_block(&mut self, sim: &Sim, me: usize, valid: &dyn Fn(&Sim, Pos) -> bool) -> bool {
        let mob_pos = sim.entities[me].block_pos();
        let mut y = self.vertical_search_start;
        while y <= self.vertical_search_range {
            for r in 0..self.search_range {
                let mut x = 0;
                while x <= r {
                    let mut z = if x < r && x > -r { r } else { 0 };
                    while z <= r {
                        let p = Pos::new(mob_pos.x + x, mob_pos.y + y - 1, mob_pos.z + z);
                        if sim.mob_within_home(me, p) && valid(sim, p) {
                            self.block_pos = p;
                            return true;
                        }
                        z = if z > 0 { -z } else { 1 - z };
                    }
                    x = if x > 0 { -x } else { 1 - x };
                }
            }
            y = if y > 0 { -y } else { 1 - y };
        }
        false
    }
}

/// A `MoveToBlockGoal` subclass that only says which blocks it wants: walks onto the nearest
/// one and stays a while.
#[derive(Clone, Debug)]
pub struct MoveToBlockGoal {
    pub base: MoveToBlock,
    pub valid: BlockTest,
}

impl MoveToBlockGoal {
    pub fn new(speed_modifier: f64, search_range: i32, vertical_search_range: i32, valid: BlockTest) -> Self {
        MoveToBlockGoal { base: MoveToBlock::with(speed_modifier, search_range, vertical_search_range), valid }
    }
}

impl Goal for MoveToBlockGoal {
    goal_basics!("MoveToBlockGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        self.base.can_use(sim, me, self.valid, MoveToBlock::default_next_start_tick)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        self.base.can_continue_to_use(sim, &self.valid)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
    }
}

/// A sound `RemoveBlockGoal` plays (`playDestroyProgressSound`, `playBreakSound`), which a
/// subclass may draw a pitch for.
pub type BlockSound = fn(&mut Sim, usize, Pos);

/// `RemoveBlockGoal`: with mob griefing on, walks to a block of a type within 24 blocks that
/// has air above, bobs on it for 60 ticks and removes it.
#[derive(Clone, Debug)]
pub struct RemoveBlockGoal {
    pub base: MoveToBlock,
    /// `blockToRemove`, by id.
    pub block_to_remove: &'static str,
    ticks_since_reached_goal: i32,
    /// `playDestroyProgressSound`: nothing by default.
    pub play_destroy_progress_sound: BlockSound,
    /// `playBreakSound`: nothing by default.
    pub play_break_sound: BlockSound,
}

impl RemoveBlockGoal {
    /// `new RemoveBlockGoal(blockToRemove, mob, speedModifier, verticalSearchRange)`.
    pub fn new(block_to_remove: &'static str, speed_modifier: f64, vertical_search_range: i32) -> RemoveBlockGoal {
        RemoveBlockGoal {
            base: MoveToBlock::with(speed_modifier, 24, vertical_search_range),
            block_to_remove,
            ticks_since_reached_goal: 0,
            play_destroy_progress_sound: |_, _, _| {},
            play_break_sound: |_, _, _| {},
        }
    }

    fn is(&self, sim: &Sim, p: Pos) -> bool {
        sim.id_is(sim.get(p), self.block_to_remove)
    }

    /// `isValidTarget`: the block with air on the two blocks above.
    fn valid(id: &str, sim: &Sim, p: Pos) -> bool {
        sim.has_chunk_at(p)
            && sim.id_is(sim.get(p), id)
            && sim.p.is_air(sim.get(p.above()))
            && sim.p.is_air(sim.get(p.above().above()))
    }

    /// `getPosWithBlock`: the block here or beside: below, west, east, north, south, two below.
    fn pos_with_block(&self, sim: &Sim, pos: Pos) -> Option<Pos> {
        if self.is(sim, pos) {
            return Some(pos);
        }
        let b = pos.below();
        let at = |x: i32, z: i32| Pos::new(pos.x + x, pos.y, pos.z + z);
        [b, at(-1, 0), at(1, 0), at(0, -1), at(0, 1), b.below()].into_iter().find(|p| self.is(sim, *p))
    }
}

impl Goal for RemoveBlockGoal {
    goal_basics!("RemoveBlockGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        if !sim.rule_on("mob_griefing", true) {
            return false;
        }
        if self.base.next_start_tick > 0 {
            self.base.next_start_tick -= 1;
            return false;
        }
        let id = self.block_to_remove;
        if self.base.find_nearest_block(sim, me, &|s, p| RemoveBlockGoal::valid(id, s, p)) {
            self.base.next_start_tick = reduced_tick_delay(20);
            true
        } else {
            self.base.next_start_tick = MoveToBlock::default_next_start_tick(sim, me);
            false
        }
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        let id = self.block_to_remove;
        self.base.can_continue_to_use(sim, &|s, p| RemoveBlockGoal::valid(id, s, p))
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        self.ticks_since_reached_goal = 0;
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.entities[me].fall_distance = 1.0;
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        let mob_pos = sim.entities[me].block_pos();
        let eat = self.pos_with_block(sim, mob_pos);
        let (true, Some(eat)) = (self.base.is_reached_target(), eat) else { return };
        if self.ticks_since_reached_goal > 0 {
            sim.entities[me].vel[1] = 0.3;
            let r = &mut sim.entities[me].random;
            // RANDOM: `(random.nextFloat() - 0.5) * 0.08` three times, the egg particles'
            // spread.
            r.next_float();
            r.next_float();
            r.next_float();
        }
        if self.ticks_since_reached_goal % 2 == 0 {
            sim.entities[me].vel[1] = -0.3;
            if self.ticks_since_reached_goal % 6 == 0 {
                let block_pos = self.base.block_pos;
                (self.play_destroy_progress_sound)(sim, me, block_pos);
            }
        }
        if self.ticks_since_reached_goal > 60 {
            sim.remove_block(eat, false);
            for _ in 0..20 {
                let r = &mut sim.entities[me].random;
                // RANDOM: `random.nextGaussian() * 0.02` three times, a poof particle's speed.
                r.next_gaussian();
                r.next_gaussian();
                r.next_gaussian();
            }
            (self.play_break_sound)(sim, me, eat);
        }
        self.ticks_since_reached_goal += 1;
    }
}

/// `CatLieOnBlockGoal`: a tame cat not ordered to sit walks to a block it can lie on (a bed, a
/// furnace...) within reach, from 2 layers down, and lies there.
#[derive(Clone, Debug)]
pub struct CatLieOnBlockGoal {
    pub base: MoveToBlock,
}

impl CatLieOnBlockGoal {
    /// `new CatLieOnBlockGoal(cat, speedModifier, searchRange)`.
    pub fn new(speed_modifier: f64, search_range: i32) -> CatLieOnBlockGoal {
        let mut base = MoveToBlock::with(speed_modifier, search_range, 6);
        base.vertical_search_start = -2;
        CatLieOnBlockGoal { base }
    }

    /// `isValidTarget`: nothing above, and in `#cats_can_lie_on`.
    pub fn valid(sim: &Sim, p: Pos) -> bool {
        sim.p.is_air(sim.get(p.above())) && sim.p.info(sim.get(p)).has_tag("minecraft:cats_can_lie_on")
    }
}

impl Goal for CatLieOnBlockGoal {
    goal_basics!("CatLieOnBlockGoal");

    fn flags(&self) -> Flags {
        Flags::JUMP | Flags::MOVE
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let kind = sim.mob_kind(me);
        sim.is_tame(me)
            && !sim.is_ordered_to_sit(me)
            && !kind.is_lying(sim, me)
            // `nextStartTick` is 40.
            && self.base.can_use(sim, me, CatLieOnBlockGoal::valid, |_, _| 40)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        self.base.can_continue_to_use(sim, &CatLieOnBlockGoal::valid)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.set_in_sitting_pose(me, false);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        let kind = sim.mob_kind(me);
        kind.set_lying(sim, me, false);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        sim.set_in_sitting_pose(me, false);
        let kind = sim.mob_kind(me);
        if !self.base.is_reached_target() {
            kind.set_lying(sim, me, false);
        } else if !kind.is_lying(sim, me) {
            kind.set_lying(sim, me, true);
        }
    }
}

/// `CatSitOnBlockGoal`: a tame cat not ordered to sit walks to a block it can sit on within 8
/// blocks (a closed chest, a lit furnace, a bed's foot...) and sits there.
#[derive(Clone, Debug)]
pub struct CatSitOnBlockGoal {
    pub base: MoveToBlock,
}

impl CatSitOnBlockGoal {
    /// `new CatSitOnBlockGoal(cat, speedModifier)`.
    pub fn new(speed_modifier: f64) -> CatSitOnBlockGoal {
        CatSitOnBlockGoal { base: MoveToBlock::new(speed_modifier, 8) }
    }

    /// `isValidTarget`: nothing above, in `#cats_can_sit_on`, and then by `BLOCK_TYPE_VALIDATION`:
    /// a chest nobody has open, a lit furnace, the foot of a bed; any other block in the tag.
    pub fn valid(sim: &Sim, p: Pos) -> bool {
        let s = sim.get(p);
        if !sim.p.is_air(sim.get(p.above())) || !sim.p.info(s).has_tag("minecraft:cats_can_sit_on") {
            return false;
        }
        if sim.id_is(s, "minecraft:chest") {
            return sim.chest_open_count(p) < 1;
        }
        if sim.id_is(s, "minecraft:furnace") {
            return sim.p.flag(s, P::Lit);
        }
        if sim.p.info(s).has_tag("minecraft:beds") {
            return sim.p.data.get(s, "part").is_none_or(|v| v != "head");
        }
        true
    }
}

impl Goal for CatSitOnBlockGoal {
    goal_basics!("CatSitOnBlockGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        sim.is_tame(me)
            && !sim.is_ordered_to_sit(me)
            && self.base.can_use(sim, me, CatSitOnBlockGoal::valid, MoveToBlock::default_next_start_tick)
    }

    fn can_continue_to_use(&mut self, sim: &mut Sim, _me: usize) -> bool {
        self.base.can_continue_to_use(sim, &CatSitOnBlockGoal::valid)
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.base.start(sim, me);
        sim.set_in_sitting_pose(me, false);
    }

    fn stop(&mut self, sim: &mut Sim, me: usize) {
        sim.set_in_sitting_pose(me, false);
    }

    fn requires_update_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.base.tick(sim, me);
        let reached = self.base.is_reached_target();
        sim.set_in_sitting_pose(me, reached);
    }
}

/// `EatBlockGoal`: now and then (more often as a baby), a mob on grass, or on a grass block,
/// stops for 40 ticks and eats it: the grass goes, the grass block turns to dirt (with mob
/// griefing on), and the mob has [`ate`](crate::mob::MobKind::ate).
#[derive(Clone, Debug, Default)]
pub struct EatBlockGoal {
    eat_animation_tick: i32,
}

impl EatBlockGoal {
    pub fn new() -> EatBlockGoal {
        EatBlockGoal::default()
    }

    /// `getEatAnimationTick`.
    pub fn eat_animation_tick(&self) -> i32 {
        self.eat_animation_tick
    }

    fn edible(sim: &Sim, p: Pos) -> bool {
        sim.p.info(sim.get(p)).has_tag("minecraft:edible_for_sheep")
    }
}

impl Goal for EatBlockGoal {
    goal_basics!("EatBlockGoal");

    fn flags(&self) -> Flags {
        Flags::MOVE | Flags::LOOK | Flags::JUMP
    }

    fn can_use(&mut self, sim: &mut Sim, me: usize) -> bool {
        let n = adjusted_tick_delay(false, if sim.mob(me).is_baby() { 50 } else { 1000 });
        // RANDOM: `this.mob.getRandom().nextInt(this.adjustedTickDelay(this.mob.isBaby() ? 50 :
        // 1000)) != 0`.
        if sim.entities[me].random.next_int(n) != 0 {
            return false;
        }
        let pos = sim.entities[me].block_pos();
        EatBlockGoal::edible(sim, pos) || sim.id_is(sim.get(pos.below()), "minecraft:grass_block")
    }

    fn start(&mut self, sim: &mut Sim, me: usize) {
        self.eat_animation_tick = adjusted_tick_delay(false, 40);
        // `broadcastEntityEvent(mob, 10)` only tells clients.
        sim.mob_nav_stop(me);
    }

    fn stop(&mut self, _sim: &mut Sim, _me: usize) {
        self.eat_animation_tick = 0;
    }

    fn can_continue_to_use(&mut self, _sim: &mut Sim, _me: usize) -> bool {
        self.eat_animation_tick > 0
    }

    fn tick(&mut self, sim: &mut Sim, me: usize) {
        self.eat_animation_tick = (self.eat_animation_tick - 1).max(0);
        if self.eat_animation_tick != adjusted_tick_delay(false, 4) {
            return;
        }
        let pos = sim.entities[me].block_pos();
        let kind = sim.mob_kind(me);
        if EatBlockGoal::edible(sim, pos) {
            if sim.rule_on("mob_griefing", true) {
                sim.destroy_block(pos, false, crate::level::UPDATE_LIMIT);
            }
            kind.ate(sim, me);
        } else {
            let below = pos.below();
            if sim.id_is(sim.get(below), "minecraft:grass_block") {
                if sim.rule_on("mob_griefing", true) {
                    // Level event 2001, the grass breaking particles, is for clients.
                    if let Some(dirt) = sim.default_by_id("minecraft:dirt") {
                        sim.set_block(below, dirt, crate::level::flag::CLIENTS);
                    }
                }
                kind.ate(sim, me);
            }
        }
    }
}
